//! Small vector PDF generator for Data Matrix labels. Fonts remain external.
use super::{App,ApiError,ApiResult,auth::{self,Scoped},labels,writes};
use axum::{extract::{Path,Query},http::{header,HeaderMap},response::{IntoResponse,Response},routing::{get,post},Json,Router};
use datamatrix::{DataMatrix,SymbolList};
use flate2::{read::ZlibDecoder,write::ZlibEncoder,Compression};
use rusqlite::{Connection,params};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{fmt::Write as _,io::{Read,Write as _},fs,path::PathBuf};
use ttf_parser::{Face,OutlineBuilder};
const MM:f64=72.0/25.4;
const MAX:usize=10000;
fn invalid(s:&str)->ApiError{ApiError::Validation("options".into(),s.into())}
#[derive(Clone,Deserialize)]struct Label{code:String,title:String}
struct Options{pw:f64,ph:f64,mt:f64,mr:f64,mb:f64,ml:f64,cw:f64,ch:f64,pt:f64,pr:f64,pb:f64,pl:f64,size:f64,gap:f64,min:f64,max:f64,step:f64,line:f64,position:String,show:bool,borders:bool,font:String,cols:usize,rows:usize}
impl Options{
    fn read(v:&Value)->Result<Self,ApiError>{
        if !v.is_null()&&!v.is_object(){return Err(invalid("Некорректные настройки этикетки"))}
        if v.get("show_text").is_some_and(|x|!x.is_boolean()){return Err(invalid("show_text"))}
        if v.get("show_borders").is_some_and(|x|!x.is_boolean()){return Err(invalid("show_borders"))}
        if v.get("barcode_position").is_some_and(|x|!x.is_string()){return Err(invalid("barcode_position"))}
        let n=|k:&str,d:f64|->Result<f64,ApiError>{
            if v.get(k).is_none(){return Ok(d)}
            v[k].as_f64().or_else(||v[k].as_str()?.parse().ok()).filter(|n|n.is_finite()&&*n>=0.0&&*n<=2000.0).ok_or_else(||invalid(k))
        };
        let mut o=Self{pw:n("page_width",210.)?,ph:n("page_height",297.)?,mt:n("page_margin_top",10.)?,mr:n("page_margin_right",10.)?,mb:n("page_margin_bottom",10.)?,ml:n("page_margin_left",10.)?,cw:n("cell_width",78.)?,ch:n("cell_height",23.)?,pt:n("cell_pad_top",3.)?,pr:n("cell_pad_right",5.)?,pb:n("cell_pad_bottom",5.)?,pl:n("cell_pad_left",5.)?,size:n("barcode_size",13.)?,gap:n("barcode_text_gap",2.)?,min:n("font_size_min",5.)?,max:n("font_size_max",24.)?,step:n("font_size_step",0.5)?,line:n("line_height_factor",1.25)?,position:v["barcode_position"].as_str().unwrap_or("left").into(),show:v["show_text"].as_bool().unwrap_or(true),borders:v["show_borders"].as_bool().unwrap_or(true),font:v["font"]["key"].as_str().or_else(||v["font_family"].as_str()).unwrap_or("robotocondensedb").into(),cols:0,rows:0};
        let(w,h)=(o.pw-o.ml-o.mr,o.ph-o.mt-o.mb);let(iw,ih)=(o.cw-o.pl-o.pr,o.ch-o.pt-o.pb);
        if o.cw<1.||o.ch<1.||w+1e-8<o.cw||h+1e-8<o.ch||o.size<1.||iw+1e-8<o.size||ih+1e-8<o.size{return Err(invalid("Этикетка или код не помещается на листе"))}
        if !matches!(o.position.as_str(),"left"|"right"|"top"|"bottom"){return Err(invalid("Положение кода"))}
        if o.show&&if matches!(o.position.as_str(),"left"|"right"){iw-o.size-o.gap<=0.}else{ih-o.size-o.gap<=0.}{return Err(invalid("Нет места для текста"))}
        if o.min<1.||o.max<o.min||o.max>72.||o.step<0.1||o.line<0.5||o.line>5.{return Err(invalid("Размер шрифта"))}
        o.cols=((w/o.cw)+1e-9).floor() as usize;o.rows=((h/o.ch)+1e-9).floor() as usize;
        if o.cols==0||o.rows==0||o.cols*o.rows>MAX{return Err(invalid("Слишком много этикеток на листе"))}
        Ok(o)
    }
}
// The editor, blank-label generator and PDF renderer must agree on capacity.
pub(crate) fn checked_grid(v:&Value)->Result<(usize,usize),ApiError>{
    let o=Options::read(v)?;
    Ok((o.cols,o.rows))
}
fn font_key(key:&str)->String{
    let k=key.to_ascii_lowercase();let s=k.strip_prefix("pdfa").unwrap_or(&k);
    match s{
        "helvetica"=>"dejavusans","helveticab"=>"dejavusansb","helveticai"=>"dejavusansi","helveticabi"=>"dejavusansbi",
        "times"=>"dejavuserif","timesb"=>"dejavuserifb","timesi"=>"dejavuserifi","timesbi"=>"dejavuserifbi",
        "courier"=>"dejavusansmono","courierb"=>"dejavusansmonob","courieri"=>"dejavusansmonoi","courierbi"=>"dejavusansmonobi",_=>&k,
    }.into()
}
fn load_font(key:&str)->Result<Vec<u8>,ApiError>{
    let key=font_key(key);
    if key.is_empty()||key.len()>100||!key.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'){return Err(invalid("Некорректный ключ шрифта"))}
    let mut dirs=vec![PathBuf::from("data/fonts"),PathBuf::from("resources/fonts")];
    if let Ok(exe)=std::env::current_exe(){if let Some(p)=exe.parent(){dirs.insert(0,p.join("data/fonts"));}}
    for p in dirs{
        let Ok(file)=fs::File::open(p.join(format!("{key}.z")))else{continue};
        if file.metadata().map_err(|_|ApiError::Internal)?.len()>16*1024*1024{return Err(invalid("Размер файла шрифта"))}
        let mut raw=Vec::new();ZlibDecoder::new(file).take(32*1024*1024+1).read_to_end(&mut raw).map_err(|_|invalid("Повреждённый шрифт"))?;
        if raw.len()>32*1024*1024{return Err(invalid("Размер шрифта"))}return Ok(raw)
    }
    Err(invalid("Шрифт не найден: установите каталог data/fonts"))
}
// Keep the chosen font for every label it can represent. Only labels with
// unsupported characters use a compatible bundled font, so measurement and
// outline rendering always use the same face and the original text survives.
fn missing_character(face:&Face<'_>,title:&str)->Option<char>{
    title.chars().filter(|c|!c.is_whitespace()).chain(std::iter::once(' '))
        .find(|&c|face.glyph_index(c).is_none())
}
fn glyph_error(ch:char)->ApiError{
    invalid(&format!("В шрифте отсутствует символ {ch:?} (U+{:04X})",ch as u32))
}
fn print_fonts(ls:&[Label],o:&Options)->Result<Vec<Vec<u8>>,ApiError>{
    if !o.show||!ls.iter().any(|l|!l.title.trim().is_empty()){return Ok(Vec::new())}
    let primary=load_font(&o.font)?;
    let face=Face::parse(&primary,0).map_err(|_|invalid("Повреждённый шрифт"))?;
    let needs_fallback=ls.iter().any(|l|!l.title.trim().is_empty()&&missing_character(&face,&l.title).is_some());
    let mut fonts=vec![primary];
    if needs_fallback{
        let key=font_key(&o.font);
        let style=if key.ends_with("bi"){"bi"}else if key.ends_with('b'){"b"}else if key.ends_with('i'){"i"}else{""};
        for fallback in [format!("dejavusanscondensed{style}"),format!("dejavusans{style}"),"unifont".into()]{
            if fallback==key{continue}
            if let Ok(raw)=load_font(&fallback){
                if Face::parse(&raw,0).is_ok(){fonts.push(raw)}
            }
        }
    }
    Ok(fonts)
}
fn label_font<'a,'b>(faces:&'a [Face<'b>],o:&Options,l:&Label)->Result<Option<&'a Face<'b>>,ApiError>{
    if !o.show||l.title.trim().is_empty(){return Ok(None)}
    if let Some(face)=faces.iter().find(|f|missing_character(f,&l.title).is_none()){return Ok(Some(face))}
    let primary=faces.first().ok_or_else(||invalid("Шрифт отсутствует"))?;
    let ch=l.title.chars().filter(|c|!c.is_whitespace()).chain(std::iter::once(' '))
        .find(|&c|faces.iter().all(|face|face.glyph_index(c).is_none()))
        .or_else(||missing_character(primary,&l.title)).ok_or_else(||invalid("Шрифт отсутствует"))?;
    Err(invalid(&format!("Не удалось подобрать шрифт для этикетки «{}»: символ {ch:?} (U+{:04X}), выбранный шрифт: {}",l.title,ch as u32,o.font)))
}
fn width(face:&Face<'_>,s:&str,scale:f64)->Result<f64,ApiError>{
    let mut w=0.;
    for c in s.chars(){let g=face.glyph_index(c).ok_or_else(||glyph_error(c))?;w+=f64::from(face.glyph_hor_advance(g).ok_or_else(||invalid("Метрики шрифта"))?)*scale;}
    Ok(w)
}
// Keep catalog identifiers intact, and treat a number followed by a unit as
// one layout token. The original title in the catalog is never changed.
fn number_token(s:&str)->bool{
    let s=s.trim_start_matches(|c:char|matches!(c,'('|'+'|'-'|'−'|'±'|'~'));
    !s.is_empty()&&s.chars().any(|c|c.is_ascii_digit())&&
        s.chars().all(|c|c.is_ascii_digit()||matches!(c,'.'|','|'/'|'−'|'-'))
}
fn unit_token(s:&str)->bool{
    let unit=s.trim_end_matches(|c:char|matches!(c,','|'.'|';'|':'|')'|']'));
    matches!(unit.to_lowercase().as_str(),
        "в"|"мв"|"кв"|"v"|"mv"|"kv"|"а"|"ма"|"мка"|"ка"|"a"|"ma"|"µa"|"μa"|"ua"|"ka"|
        "ом"|"мом"|"ком"|"ω"|"kω"|"mω"|"ohm"|"kohm"|"mohm"|
        "ф"|"мф"|"мкф"|"нф"|"пф"|"f"|"mf"|"µf"|"μf"|"uf"|"nf"|"pf"|
        "гн"|"мгн"|"мкгн"|"нгн"|"h"|"mh"|"µh"|"μh"|"uh"|"nh"|
        "вт"|"мвт"|"квт"|"w"|"mw"|"kw"|"гц"|"кгц"|"мгц"|"ггц"|"hz"|"khz"|"mhz"|"ghz"|
        "мм"|"см"|"м"|"км"|"mm"|"cm"|"m"|"km"|"мкм"|"µm"|"μm"|"um"|"nm"|
        "г"|"кг"|"мг"|"g"|"kg"|"mg"|"л"|"мл"|"l"|"ml"|"с"|"мс"|"мкс"|"s"|"ms"|"µs"|"μs"|"us"|
        "°c"|"°с"|"°f"|"°"|"%"|"шт"|"pcs"|"dpi"|"rpm"|"об/мин"|"ач"|"ма·ч"|"мач"|"ah"|"mah"|"в·а"|"va")
}
fn text_tokens(s:&str)->Vec<String>{
    let mut tokens:Vec<String>=Vec::new();
    for word in s.split_whitespace(){
        if unit_token(word)&&tokens.last().is_some_and(|prev|number_token(prev)){
            let prev=tokens.last_mut().unwrap();
            prev.push(' ');prev.push_str(word);
        }else{
            tokens.push(word.to_owned());
        }
    }
    tokens
}
// Every part is drawn with its own size; only a word which cannot fit
// on an empty line is eligible for local font reduction.
#[derive(Clone,Debug)]
struct TextPart{text:String,size:f64,advance:f64,continuation:bool}
#[derive(Debug)]
struct TextLine{parts:Vec<TextPart>,advance:f64}
fn split_long_token(face:&Face<'_>,token:&str,scale:f64,cap:f64)->Result<Option<Vec<String>>,ApiError>{
    // Measurements are indivisible. Unknown identifiers are handled
    // conservatively: no arbitrary character cuts, only actual hyphens.
    if token.contains(' '){return Ok(None)}
    let word=token.trim_matches(|c:char|matches!(c,'('|')'|'['|']'|','|'.'|':'|';'|'!'|'?'));
    let plain=!word.is_empty()&&word.chars().all(char::is_alphabetic)&&word.chars().any(char::is_lowercase);
    let chars=token.chars().collect::<Vec<_>>();let n=chars.len();
    let mut cuts=vec![0];
    for i in 1..n{if plain||matches!(chars[i],'-'|'‐'|'‑'){cuts.push(i)}}
    cuts.push(n);
    let mut prefix=vec![0.;n+1];let mut letters=vec![0usize;n+1];
    for(i,c)in chars.iter().enumerate(){
        prefix[i+1]=prefix[i]+width(face,&c.to_string(),scale)?;
        letters[i+1]=letters[i]+if c.is_alphanumeric(){1}else{0};
    }
    let hyphen=if plain{width(face,"-",scale)?}else{0.};
    let m=cuts.len();let mut best:Vec<Option<(usize,f64,usize)>>=vec![None;m];
    best[m-1]=Some((0,0.,m-1));
    for i in (0..m-1).rev(){
        for j in i+1..m{
            let (start,end)=(cuts[i],cuts[j]);
            // Never strand one or two letters/digits (including "-C", "-CL").
            if letters[end]-letters[start]<3{continue}
            let w=prefix[end]-prefix[start]+if plain&&end<n{hyphen}else{0.};
            if w>cap+1e-8{break}
            if let Some((count,cost,_))=best[j]{
                let c=(count+1,cost+w*w,j);
                if best[i].is_none_or(|old|c.0<old.0||(c.0==old.0&&c.1<old.1-1e-8)){best[i]=Some(c)}
            }
        }
    }
    let mut pieces=Vec::new();let mut i=0;
    while i<m-1{
        let Some((_,_,j))=best[i]else{return Ok(None)};
        let end=cuts[j];let mut text=chars[cuts[i]..end].iter().copied().collect::<String>();
        // For ordinary words a printed hyphen marks the artificial split.
        // For identifiers the original hyphen starts the next fragment;
        // it is never duplicated or removed.
        if plain&&end<n{text.push('-')}
        pieces.push(text);i=j;
    }
    Ok(Some(pieces))
}
fn text_parts(face:&Face<'_>,tokens:&[String],size:f64,min:f64,cap:f64)->Result<Option<Vec<TextPart>>,ApiError>{
    let units=f64::from(face.units_per_em());let scale=size/units;
    let mut parts=Vec::new();
    for token in tokens{
        let advance=width(face,token,scale)?;
        if advance<=cap+1e-8{
            parts.push(TextPart{text:token.clone(),size,advance,continuation:false});continue
        }
        let smaller=size*cap/advance;
        // Retain a whole marking/word when a modest local reduction suffices.
        // The global font and other words stay unchanged.
        if smaller+1e-8>=min.max(size*0.8){
            parts.push(TextPart{text:token.clone(),size:smaller,advance:cap,continuation:false});continue
        }
        let Some(pieces)=split_long_token(face,token,scale,cap)?else{return Ok(None)};
        for(i,text)in pieces.into_iter().enumerate(){
            let advance=width(face,&text,scale)?;
            parts.push(TextPart{text,size,advance,continuation:i>0});
        }
    }
    Ok(Some(parts))
}
// At a fixed global font size, use the fewest possible lines, then minimize
// the sum of squared actual widths (equivalent to width variance at fixed count).
fn wrap_parts(parts:&[TextPart],space:f64,cap:f64)->Option<Vec<TextLine>>{
    let n=parts.len();
    let mut best:Vec<Option<(usize,f64,usize,f64)>>=vec![None;n+1];
    best[n]=Some((0,0.,n,0.));
    for i in (0..n).rev(){
        let mut line_width=0.;
        for j in i..n{
            if j>i&&parts[j].continuation{break}
            line_width+=parts[j].advance+if j==i{0.}else{space};
            if line_width>cap+1e-8{break}
            if let Some((count,cost,_,_))=best[j+1]{
                let c=(count+1,cost+line_width*line_width,j+1,line_width);
                if best[i].is_none_or(|old|c.0<old.0||(c.0==old.0&&c.1<old.1-1e-8)){best[i]=Some(c)}
            }
        }
    }
    let mut lines=Vec::new();let mut i=0;
    while i<n{
        let(_,_,next,advance)=best[i]?;
        lines.push(TextLine{parts:parts[i..next].to_vec(),advance});i=next;
    }
    Some(lines)
}
fn fit_text(face:&Face<'_>,o:&Options,title:&str,w:f64,h:f64)->Result<(f64,Vec<TextLine>),ApiError>{
    let tokens=text_tokens(title);let mut size=o.max;let units=f64::from(face.units_per_em());
    let cap=w*MM*0.98;
    loop{
        let space=width(face," ",size/units)?;
        if let Some(parts)=text_parts(face,&tokens,size,o.min,cap)?{
            if let Some(lines)=wrap_parts(&parts,space,cap){
                if lines.len() as f64*size*o.line<=h*MM+1e-8{return Ok((size,lines))}
            }
        }
        // Whole-label reduction is only a fallback for actual overflow.
        // Never shrink or add lines merely to obtain more equal line widths.
        if size<=o.min{return Err(invalid("Название не помещается на этикетке без некорректного разрыва: уменьшите минимальный размер шрифта или увеличьте область текста"))}
        size=(size-o.step).max(o.min);
    }
}
struct Outline<'a>{out:&'a mut String,x:f64,y:f64,scale:f64,current:(f64,f64)}
impl Outline<'_>{
    fn p(&self,x:f32,y:f32)->(f64,f64){(self.x+f64::from(x)*self.scale,self.y+f64::from(y)*self.scale)}
}
impl OutlineBuilder for Outline<'_>{
    fn move_to(&mut self,x:f32,y:f32){let p=self.p(x,y);let _=writeln!(self.out,"{:.4} {:.4} m",p.0,p.1);self.current=p;}
    fn line_to(&mut self,x:f32,y:f32){let p=self.p(x,y);let _=writeln!(self.out,"{:.4} {:.4} l",p.0,p.1);self.current=p;}
    fn quad_to(&mut self,x1:f32,y1:f32,x:f32,y:f32){
        let a=self.current;let b=self.p(x1,y1);let c=self.p(x,y);
        let _=writeln!(self.out,"{:.4} {:.4} {:.4} {:.4} {:.4} {:.4} c",a.0+(b.0-a.0)*2./3.,a.1+(b.1-a.1)*2./3.,c.0+(b.0-c.0)*2./3.,c.1+(b.1-c.1)*2./3.,c.0,c.1);self.current=c;
    }
    fn curve_to(&mut self,x1:f32,y1:f32,x2:f32,y2:f32,x:f32,y:f32){let a=self.p(x1,y1);let b=self.p(x2,y2);let c=self.p(x,y);let _=writeln!(self.out,"{:.4} {:.4} {:.4} {:.4} {:.4} {:.4} c",a.0,a.1,b.0,b.1,c.0,c.1);self.current=c;}
    fn close(&mut self){self.out.push_str("h\n")}
}
fn draw_text(out:&mut String,face:&Face<'_>,o:&Options,title:&str,x:f64,y:f64,w:f64,h:f64)->Result<(),ApiError>{
    let (size,lines)=fit_text(face,o,title,w,h)?;
    let units=f64::from(face.units_per_em());let scale=size/units;let lh=size*o.line;
    let space=width(face," ",scale)?;
    let top=(o.ph-y)*MM-(h*MM-lines.len() as f64*lh)/2.;
    for(i,line)in lines.iter().enumerate(){
        let mut left=x*MM+(w*MM-line.advance)/2.;
        let base=top-i as f64*lh-(lh-(f64::from(face.ascender())-f64::from(face.descender()))*scale)/2.-f64::from(face.ascender())*scale;
        for(j,part)in line.parts.iter().enumerate(){
            if j>0{left+=space}
            let part_scale=part.size/units;
            for ch in part.text.chars(){
                let g=face.glyph_index(ch).ok_or_else(||glyph_error(ch))?;
                let mut b=Outline{out,x:left,y:base,scale:part_scale,current:(0.,0.)};
                if face.outline_glyph(g,&mut b).is_some(){b.out.push_str("f\n")}
                left+=f64::from(face.glyph_hor_advance(g).ok_or_else(||invalid("Метрики шрифта"))?)*part_scale;
            }
        }
    }
    Ok(())
}
fn draw(out:&mut String,o:&Options,l:&Label,k:usize,face:Option<&Face<'_>>)->Result<(),ApiError>{
    if l.code.trim().is_empty()||l.code.chars().count()>255||l.title.chars().count()>500{return Err(invalid("Некорректная этикетка"))}
    let x=o.ml+(k%o.cols) as f64*o.cw;let y=o.mt+(k/o.cols) as f64*o.ch;
    let (iw,ih)=(o.cw-o.pl-o.pr,o.ch-o.pt-o.pb);let(ix,iy)=(x+o.pl,y+o.pt);
    let mut bx=ix+(iw-o.size)/2.;let mut by=iy+(ih-o.size)/2.;let(mut tx,mut ty,mut tw,mut th)=(ix,iy,iw,ih);
    if o.show{match o.position.as_str(){
        "left"=>{bx=ix;tx=ix+o.size+o.gap;tw=iw-o.size-o.gap},
        "right"=>{bx=ix+iw-o.size;tw=iw-o.size-o.gap},
        "top"=>{by=iy;ty=iy+o.size+o.gap;th=ih-o.size-o.gap},
        "bottom"=>{by=iy+ih-o.size;th=ih-o.size-o.gap},_=>{}
    }}
    if o.borders{let _=writeln!(out,"0 G 0 g {:.4} w {:.4} {:.4} {:.4} {:.4} re S",0.2*MM,x*MM,(o.ph-y-o.ch)*MM,o.cw*MM,o.ch*MM);}
    let dm=DataMatrix::encode(l.code.as_bytes(),SymbolList::default()).map_err(|_|invalid("Код не помещается в Data Matrix"))?;
    let bm=dm.bitmap();let side=o.size*MM/(bm.width().max(bm.height())+2) as f64;
    let left=bx*MM+(o.size*MM-bm.width() as f64*side)/2.;
    let bottom=(o.ph-by-o.size)*MM+(o.size*MM-bm.height() as f64*side)/2.;
    for(px,py)in bm.pixels(){let _=writeln!(out,"{:.5} {:.5} {:.5} {:.5} re",left+px as f64*side,bottom+(bm.height()-1-py) as f64*side,side,side);}
    out.push_str("f\n");
    if o.show&&!l.title.trim().is_empty(){draw_text(out,face.ok_or_else(||invalid("Шрифт отсутствует"))?,o,&l.title,tx,ty,tw,th)?;}
    Ok(())
}
fn render(ls:&[Label],o:&Options)->Result<Vec<u8>,ApiError>{
    let cap=o.cols*o.rows;
    if ls.is_empty()||ls.len()>MAX||ls.len().div_ceil(cap)>500{return Err(invalid("Некорректное количество этикеток"))}
    let raw=print_fonts(ls,o)?;
    let faces=raw.iter().map(|b|Face::parse(b,0).map_err(|_|invalid("Повреждённый шрифт"))).collect::<Result<Vec<_>,_>>()?;
    let mut objects:Vec<Vec<u8>>=vec![b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),Vec::new()];
    let mut kids=Vec::new();
    for chunk in ls.chunks(cap){
        let mut stream=String::new();
        for(k,l)in chunk.iter().enumerate(){draw(&mut stream,o,l,k,label_font(&faces,o,l)?)?;}
        let mut z=ZlibEncoder::new(Vec::new(),Compression::fast());z.write_all(stream.as_bytes()).map_err(|_|ApiError::Internal)?;let compressed=z.finish().map_err(|_|ApiError::Internal)?;
        let page=objects.len()+1;let contents=page+1;kids.push(format!("{page} 0 R"));
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.4} {:.4}] /Resources << >> /Contents {contents} 0 R >>",o.pw*MM,o.ph*MM).into_bytes());
        let mut obj=format!("<< /Length {} /Filter /FlateDecode >>\nstream\n",compressed.len()).into_bytes();obj.extend(compressed);obj.extend(b"\nendstream");objects.push(obj);
    }
    objects[1]=format!("<< /Type /Pages /Count {} /Kids [{}] >>",kids.len(),kids.join(" ")).into_bytes();
    let mut pdf=b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();let mut offsets=Vec::new();
    for(i,obj)in objects.iter().enumerate(){offsets.push(pdf.len());write!(pdf,"{} 0 obj\n",i+1).map_err(|_|ApiError::Internal)?;pdf.extend(obj);pdf.extend(b"\nendobj\n");}
    let xref=pdf.len();write!(pdf,"xref\n0 {}\n0000000000 65535 f \n",offsets.len()+1).map_err(|_|ApiError::Internal)?;
    for off in offsets{writeln!(pdf,"{off:010} 00000 n ").map_err(|_|ApiError::Internal)?;}
    write!(pdf,"trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",objects.len()+1).map_err(|_|ApiError::Internal)?;
    Ok(pdf)
}
// Reuse the exact vector geometry of the PDF renderer, but emit SVG paths
// directly into a printable HTML document. No PDF is built or decoded.
fn svg_paths(stream:&str)->Result<String,ApiError>{
    let mut svg=String::new();
    let mut path=String::new();
    for line in stream.lines(){
        let fields=line.split_whitespace().collect::<Vec<_>>();
        match fields.as_slice(){
            ["0","G","0","g",w,"w",x,y,cw,ch,"re","S"]=>{
                writeln!(svg,"<rect x=\"{x}\" y=\"{y}\" width=\"{cw}\" height=\"{ch}\" fill=\"none\" stroke=\"black\" stroke-width=\"{w}\"/>").map_err(|_|ApiError::Internal)?;
            },
            [x,y,w,h,"re"]=>{
                let dx=w.parse::<f64>().map_err(|_|ApiError::Internal)?;
                write!(path,"M{x} {y}h{w}v{h}h{}Z ",-dx).map_err(|_|ApiError::Internal)?;
            },
            [x,y,"m"]=>{write!(path,"M{x} {y} ").map_err(|_|ApiError::Internal)?;},
            [x,y,"l"]=>{write!(path,"L{x} {y} ").map_err(|_|ApiError::Internal)?;},
            [x1,y1,x2,y2,x,y,"c"]=>{write!(path,"C{x1} {y1} {x2} {y2} {x} {y} ").map_err(|_|ApiError::Internal)?;},
            ["h"]=>path.push_str("Z "),
            ["f"]=>{
                writeln!(svg,"<path fill=\"black\" d=\"{path}\"/>").map_err(|_|ApiError::Internal)?;
                path.clear();
            },
            _=>return Err(ApiError::Internal),
        }
    }
    if !path.is_empty(){return Err(ApiError::Internal)}
    Ok(svg)
}
fn render_html(ls:&[Label],o:&Options,full_only:bool)->Result<Vec<u8>,ApiError>{
    let cap=o.cols*o.rows;
    if ls.is_empty()||ls.len()>MAX||ls.len().div_ceil(cap)>500{return Err(invalid("Некорректное количество этикеток"))}
    let ls=if full_only{&ls[..ls.len()/cap*cap]}else{ls};
    if ls.is_empty(){return Err(invalid("Нет полностью заполненных листов"))}
    let raw=print_fonts(ls,o)?;
    let faces=raw.iter().map(|b|Face::parse(b,0).map_err(|_|invalid("Повреждённый шрифт"))).collect::<Result<Vec<_>,_>>()?;
    // Only validated finite dimensions and paths produced by draw() enter HTML.
    // Labels and titles are never interpolated into markup.
    let mut html=format!("<!doctype html><html><head><meta charset=\"utf-8\"><title>HomeStore</title><style>@page{{size:{}mm {}mm;margin:0}}html,body{{padding:0;margin:0}}svg{{display:block;width:{}mm;height:{}mm;break-after:page;page-break-after:always}}svg:last-child{{break-after:auto;page-break-after:auto}}</style></head><body>",o.pw,o.ph,o.pw,o.ph);
    for chunk in ls.chunks(cap){
        let mut stream=String::new();
        for(k,l)in chunk.iter().enumerate(){draw(&mut stream,o,l,k,label_font(&faces,o,l)?)?;}
        write!(html,"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\"><g transform=\"translate(0 {}) scale(1 -1)\">",o.pw*MM,o.ph*MM,o.ph*MM).map_err(|_|ApiError::Internal)?;
        html.push_str(&svg_paths(&stream)?);
        html.push_str("</g></svg>");
        if html.len()>64*1024*1024{return Err(invalid("Слишком большой документ печати"))}
    }
    html.push_str("</body></html>");
    Ok(html.into_bytes())
}
#[derive(Default,Deserialize)]
pub(crate) struct PrintFormat{
    direct:Option<bool>,
    full_only:Option<bool>,
}
pub(crate) async fn print_response(body:Value,format:PrintFormat)->Result<Response,ApiError>{
    if format.direct!=Some(true){return Ok(response(build(body).await?,"labels.pdf"))}
    let bytes=tokio::task::spawn_blocking(move||{
        let ls:Vec<Label>=serde_json::from_value(body["labels"].clone()).map_err(|_|invalid("Некорректные этикетки"))?;
        let o=Options::read(&body["options"])?;
        render_html(&ls,&o,format.full_only==Some(true))
    }).await.map_err(|_|ApiError::Internal)??;
    Ok(([(header::CONTENT_TYPE,"text/html; charset=utf-8"),(header::CACHE_CONTROL,"no-store")],bytes).into_response())
}
fn set_job(c:&Connection,o:i64,id:i64)->ApiResult{set_job_for_actor(c,o,o,id)}
fn set_job_for_actor(c:&Connection,o:i64,actor:i64,id:i64)->ApiResult{
    let set=labels::set_base(c,o,id)?;let p=set["label_preset_id"].as_i64().ok_or_else(||invalid("Шаблон не указан"))?;
    let options=labels::preset_for_actor(c,o,actor,p,true)?;
    let mut out=Vec::new();
    for q in labels::print_queries(false,set["print_all_codes"]==true){
        let sql=format!("{q} LIMIT 10001");
        let mut stmt=c.prepare(&sql)?;let rows=stmt.query_map(params![o,id],|r|Ok((json!({"code":r.get::<_,String>(0)?,"title":r.get::<_,String>(1)?}),r.get::<_,i32>(2)?)))?;
        for r in rows{let (label,copies)=r?;labels::append_copies(&mut out,label,copies)?;}
    }
    Ok(json!({"labels":out,"options":options}))
}
pub(crate) async fn build(body:Value)->Result<Vec<u8>,ApiError>{
    tokio::task::spawn_blocking(move||{
        let ls:Vec<Label>=serde_json::from_value(body["labels"].clone()).map_err(|_|invalid("Некорректные этикетки"))?;
        let o=Options::read(&body["options"])?;render(&ls,&o)
    }).await.map_err(|_|ApiError::Internal)?
}
pub(crate) fn response(pdf:Vec<u8>,name:&str)->Response{
    ([(header::CONTENT_TYPE,"application/pdf".into()),(header::CONTENT_DISPOSITION,format!("attachment; filename=\"{name}\""))],pdf).into_response()
}
async fn generate(Scoped(a):Scoped,h:HeaderMap,Json(body):Json<Value>)->Result<Response,ApiError>{
    let count=body["labels"].as_array().map(Vec::len).unwrap_or(0);
    let bytes=build(body).await?;let agent=auth::agent(&h);
    writes::run(a,move|c,o|{c.execute("INSERT INTO audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?1,'label.generate',?2,'127.0.0.1',?3,CURRENT_TIMESTAMP)",params![o,json!({"count":count}).to_string(),agent])?;Ok(Value::Null)}).await?;
    Ok(response(bytes,"labels.pdf"))
}
async fn generate_shared_set(Scoped(a):Scoped,Path(id):Path<i64>,Query(format):Query<PrintFormat>,h:HeaderMap)->Result<Response,ApiError>{
    let agent=auth::agent(&h);
    let job=writes::run(a,move|c,actor|{
        let owner=labels::shared_set_owner(c,actor,id)?;
        let job=set_job_for_actor(c,owner,actor,id)?;
        writes::audit_as(c,"label_list",actor,owner,id,"generated",json!({"count":job["labels"].as_array().map(Vec::len).unwrap_or(0),"shared":true}),&agent)?;
        Ok(job)
    }).await?;
    print_response(job,format).await
}
async fn generate_set(Scoped(a):Scoped,Path(id):Path<i64>,Query(format):Query<PrintFormat>)->Result<Response,ApiError>{
    let job=a.read(move|c,o|set_job(c,o,id)).await?.0;
    print_response(job,format).await
}
#[derive(Deserialize)]struct Age{older_than_days:Option<i64>}
async fn orphans(Scoped(a):Scoped,Query(q):Query<Age>)->Result<Response,ApiError>{
    let days=q.older_than_days.unwrap_or(0);if !(0..=36500).contains(&days){return Err(invalid("Некорректный возраст кодов"))}
    let body=a.read(move|c,o|{
        let condition="user_id=?1 AND item_id IS NULL AND store_id IS NULL AND label_list_id IS NULL AND (?2=0 OR julianday(created_at)<julianday('now','-'||?2||' days'))";
        let total:i64=c.query_row(&format!("SELECT count(*) FROM code WHERE {condition}"),params![o,days],|r|r.get(0))?;
        let mut s=c.prepare(&format!("SELECT code FROM code WHERE {condition} ORDER BY id LIMIT 2000"))?;
        let rows=s.query_map(params![o,days],|r|Ok(json!({"code":r.get::<_,String>(0)?,"title":""})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(json!({"total":total,"labels":rows,"options":{"cell_width":16,"cell_height":16,"cell_pad_top":3,"cell_pad_right":3,"cell_pad_bottom":3,"cell_pad_left":3,"barcode_size":10,"barcode_text_gap":0,"show_text":false}}))
    }).await?.0;
    let total=body["total"].as_i64().unwrap_or(0);let rendered=body["labels"].as_array().map(Vec::len).unwrap_or(0);
    let mut res=response(build(body).await?,"orphaned-codes.pdf");
    res.headers_mut().insert("x-codes-total",total.to_string().parse().map_err(|_|ApiError::Internal)?);
    res.headers_mut().insert("x-codes-rendered",rendered.to_string().parse().map_err(|_|ApiError::Internal)?);Ok(res)
}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/label/generate",post(generate)).route("/label-list/{id}/generate",get(generate_set)).route("/label-list/shared/{id}/generate",get(generate_shared_set)).route("/code/orphans/preview",get(orphans))
}
#[cfg(test)]
#[path="tests/label_pdf.rs"]
mod tests;

#[cfg(test)]
mod glyph_fallback_tests{
    use super::*;
    #[test]
    fn fallback_preserves_unicode_in_both_print_modes(){
        let o=Options::read(&json!({"font_family":"robotocondensedb"})).unwrap();
        let ordinary=Label{code:"test-1".into(),title:"Болт М6".into()};
        let special=Label{code:"test-2".into(),title:"Втулка ⌀ 6 мм →".into()};
        let labels=[ordinary,special];
        let raw=print_fonts(&labels,&o).unwrap();
        let faces=raw.iter().map(|b|Face::parse(b,0).unwrap()).collect::<Vec<_>>();
        assert!(std::ptr::eq(label_font(&faces,&o,&labels[0]).unwrap().unwrap(),&faces[0]));
        assert!(missing_character(&faces[0],&labels[1].title).is_some());
        let fallback=label_font(&faces,&o,&labels[1]).unwrap().unwrap();
        assert!(missing_character(fallback,&labels[1].title).is_none());
        assert!(render(&labels,&o).unwrap().starts_with(b"%PDF-"));
        assert!(render_html(&labels,&o,false).unwrap().starts_with(b"<!doctype html>"));
    }
    #[test]
    fn unsupported_glyph_error_names_character_and_label(){
        let o=Options::read(&json!({})).unwrap();
        let labels=[Label{code:"test-3".into(),title:"Неизвестный \u{10ffff}".into()}];
        match render(&labels,&o){
            Err(ApiError::Validation(_,message))=>{
                assert!(message.contains("U+10FFFF"));
                assert!(message.contains("Неизвестный"));
            }
            _=>panic!("expected a precise glyph error"),
        }
    }
}
