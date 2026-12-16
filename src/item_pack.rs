//! Portable product cards, not backups. No original IDs, stock, history or permissions.
use crate::{ApiError,ApiResult,App,auth,media,writes,data_packs::{self,CatalogRow,CatalogIndex}};
use axum::{Router,Json,Extension,body::Bytes,extract::{DefaultBodyLimit,Multipart},http::HeaderMap,response::{Response,IntoResponse},routing::post};
use rusqlite::{Connection,params};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},io::{Cursor,Read,Write}};
use zip::{ZipArchive,ZipWriter,write::SimpleFileOptions,CompressionMethod};
type Result<T>=std::result::Result<T,ApiError>;
pub(crate) const MAX_BYTES:usize=64*1024*1024;
const MAX_JSON:usize=4*1024*1024;
const MAX_ITEMS:usize=1000;
const FORMAT:&str="homestore-item-pack-v1";
fn bad(s:&str)->ApiError{ApiError::Validation("pack".into(),s.into())}
fn yes()->bool{true}
#[derive(Clone,Debug,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Options{
    #[serde(default="yes")] pub categories:bool,
    #[serde(default="yes")] pub properties:bool,
    #[serde(default="yes")] pub vendor:bool,
    #[serde(default="yes")] pub images:bool,
    #[serde(default="yes")] pub files:bool,
}
impl Default for Options{fn default()->Self{Self{categories:true,properties:true,vendor:true,images:true,files:true}}}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Export{pub ids:Vec<i64>,pub options:Options}
impl Export{pub fn check(&self)->Result<()>{
    if self.ids.is_empty()||self.ids.len()>MAX_ITEMS||self.ids.iter().any(|id|*id<=0)||self.ids.iter().collect::<BTreeSet<_>>().len()!=self.ids.len(){return Err(bad("Select 1–1000 distinct items"))}Ok(())
}}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Property{pub name:String,pub values:Vec<String>}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Asset{#[serde(default)]pub sha256:String,pub name:String,#[serde(default)]pub description:Option<String>,#[serde(default,skip_serializing_if="Option::is_none")]pub url:Option<String>}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Item{
    pub title:String,#[serde(default,skip_serializing_if="Option::is_none")]pub title_print:Option<String>,
    #[serde(default)]pub category_path:Vec<String>,
    #[serde(default)]pub vendor:Option<String>,
    #[serde(default,skip_serializing_if="Option::is_none")]pub vendor_logo:Option<Asset>,
    #[serde(default)]pub properties:Vec<Property>,
    #[serde(default)]pub images:Vec<Asset>,
    #[serde(default)]pub files:Vec<Asset>,
}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest{format:String,items:Vec<String>,#[serde(default,skip_serializing_if="Vec::is_empty")]catalog:Vec<CatalogRow>,#[serde(default,skip_serializing_if="Option::is_none")]catalog_file:Option<String>,#[serde(default,skip_serializing_if="BTreeMap::is_empty")]vendor_logos:BTreeMap<String,Asset>}
pub(crate) struct Pack{pub items:Vec<Item>,pub catalog:Vec<CatalogRow>,pub assets:BTreeMap<String,Vec<u8>>}
#[derive(Serialize,Deserialize)]
pub(crate) struct Source{pub items:Vec<Item>,pub catalog:Vec<CatalogRow>,pub keys:BTreeMap<String,String>}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Choice{pub index:usize,pub category_path:Vec<String>}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogMatch{kind:String,source:String,target:String}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selection{pub options:Options,pub selected:Vec<Choice>,pub create_categories:bool,#[serde(default)]pub download_remote:bool,#[serde(default)]pub skip_unavailable:bool,#[serde(default)]pub catalog_matches:Vec<CatalogMatch>,#[serde(default)]pub remember_matches:bool,#[serde(default)]pub duplicates:BTreeMap<usize,i64>,#[serde(default)]pub conflict_values:ConflictValues}
fn name(s:&str,max:usize)->bool{!s.is_empty()&&s.trim()==s&&s.chars().count()<=max&&!s.chars().any(char::is_control)}
fn path_ok(p:&[String])->bool{p.len()<=32&&p.iter().all(|s|name(s,500))}
fn hash_ok(h:&str)->bool{h.len()==64&&h.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))}
fn hash(data:&[u8])->String{data_packs::image_hash(data)}
fn asset_path(h:&str)->String{format!("assets/{h}.bin")}
pub(crate) fn asset_ok(a:&Asset,max:usize)->bool{(if let Some(u)=&a.url{(a.sha256.is_empty()||hash_ok(&a.sha256))&&crate::item_pack_remote::url(u).is_ok()}else{hash_ok(&a.sha256)})&&name(&a.name,255)&&!a.name.contains(['/', '\\'])&&a.name!="."&&a.name!=".."&&a.description.as_ref().is_none_or(|s|s.chars().count()<=max&&!s.contains('\0'))}
fn validate(items:&[Item])->Result<BTreeSet<String>>{
    if items.is_empty()||items.len()>MAX_ITEMS{return Err(bad("Pack must contain 1–1000 items"))}
    let mut keys=BTreeSet::new();
    for x in items{
        if !name(&x.title,500)||x.title_print.as_ref().is_some_and(|s|!name(s,500))||!path_ok(&x.category_path)||x.vendor.as_ref().is_some_and(|s|!name(s,500)){return Err(bad("Invalid item fields"))}
        if x.properties.len()>1000||x.properties.iter().map(|p|&p.name).collect::<BTreeSet<_>>().len()!=x.properties.len(){return Err(bad("Invalid item properties"))}
        for p in &x.properties{if !name(&p.name,500)||p.values.len()>1000||p.values.iter().any(|v|v.chars().count()>1000||v.contains('\0')){return Err(bad("Invalid property values"))}}
        if x.images.len()>1000||x.files.len()>1000||x.images.iter().any(|a|!asset_ok(a,255))||x.files.iter().any(|a|!asset_ok(a,1000)){return Err(bad("Invalid media references"))}
        if let Some(a)=&x.vendor_logo{if x.vendor.is_none()||!asset_ok(a,255){return Err(bad("Invalid manufacturer logo"))}if a.url.is_none(){keys.insert(a.sha256.clone());}}
        for a in x.images.iter().chain(&x.files){if a.url.is_none(){keys.insert(a.sha256.clone());}}
    }
    Ok(keys)
}
fn required<'a>(items:impl Iterator<Item=&'a Item>,rows:&[CatalogRow],opt:&Options)->Result<Vec<CatalogRow>>{
    let map=rows.iter().map(|r|(r.key(),r)).collect::<BTreeMap<_,_>>();
    let mut keys=BTreeSet::new();
    for x in items{
        if opt.vendor{if let Some(v)=&x.vendor{keys.insert(vec!["vendor".into(),v.clone()]);}}
        if opt.properties{for p in &x.properties{
            let k=vec!["property".into(),p.name.clone()];let r=map.get(&k).ok_or_else(||bad("Missing property definition"))?;
            if let Some(dict)=&r.dictionary{for value in &p.values{keys.insert(vec!["dictionary_value".into(),dict.clone(),value.clone()]);}}
            keys.insert(k);
        }}
    }
    loop{
        let mut next=keys.clone();
        for k in &keys{
            let r=map.get(k).ok_or_else(||bad("Missing catalog definition"))?;
            for(kind,v)in [("property_group",&r.group),("unit",&r.unit),("dictionary",&r.dictionary)]{if let Some(v)=v{next.insert(vec![kind.into(),v.clone()]);}}
        }
        if next==keys{break}keys=next;
    }
    data_packs::catalog_validate(keys.into_iter().map(|k|map[&k].clone()).collect())
}
fn entry(z:&mut ZipArchive<Cursor<&[u8]>>,p:&str,limit:usize)->Result<Vec<u8>>{
    let e=z.by_name(p).map_err(|_|bad("Missing ZIP entry"))?;
    if !e.is_file()||e.size()>limit as u64{return Err(bad("ZIP entry too large"))}
    let mut data=Vec::new();e.take(limit as u64+1).read_to_end(&mut data).map_err(|_|bad("Unreadable ZIP entry"))?;
    if data.len()>limit{return Err(bad("ZIP entry too large"))}Ok(data)
}
fn decode_inner(bytes:&[u8])->Result<Pack>{
    if bytes.len()>MAX_BYTES{return Err(bad("ZIP exceeds 64 MiB"))}
    let mut z=ZipArchive::new(Cursor::new(bytes)).map_err(|_|bad("Invalid ZIP"))?;
    if z.len()>10000{return Err(bad("Too many ZIP entries"))}
    let mut names=BTreeSet::new();let mut size=0u64;
    for i in 0..z.len(){
        let e=z.by_index(i).map_err(|_|bad("Invalid ZIP entry"))?;
        if !e.is_file()||e.unix_mode().is_some_and(|m|m&0o170000==0o120000)||!names.insert(e.name().to_owned()){return Err(bad("Invalid or duplicate ZIP entry"))}
        size=size.saturating_add(e.size());if size>MAX_BYTES as u64{return Err(bad("Uncompressed ZIP exceeds 64 MiB"))}
    }
    let m:Manifest=serde_json::from_slice(&entry(&mut z,"manifest.json",MAX_JSON)?).map_err(|_|bad("Invalid item pack manifest"))?;
    if m.format!=FORMAT||m.items.is_empty()||m.items.len()>MAX_ITEMS{return Err(bad("Unsupported item pack"))}
    let mut expected=BTreeSet::from(["manifest.json".to_owned()]);let mut items=Vec::new();
    for p in m.items{
        let valid=p.strip_prefix("items/").and_then(|s|s.strip_suffix(".json")).is_some_and(|s|!s.is_empty()&&s.len()<=100&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_')));
        if !valid||!expected.insert(p.clone()){return Err(bad("Invalid item JSON path"))}
        items.push(serde_json::from_slice::<Item>(&entry(&mut z,&p,MAX_JSON)?).map_err(|_|bad("Invalid item JSON"))?);
    }
    for (vendor,logo) in m.vendor_logos{
        let mut used=false;
        for x in &mut items{if x.vendor.as_deref()==Some(vendor.as_str()){
            used=true;if x.vendor_logo.is_none(){x.vendor_logo=Some(logo.clone());}
        }}
        if !used{return Err(bad("Unused manufacturer logo"))}
    }
    let hashes=validate(&items)?;
    let catalog=if let Some(path)=m.catalog_file{
        if path!="data/catalog.json"||!m.catalog.is_empty(){return Err(bad("Invalid catalog file"))}
        expected.insert(path.clone());
        serde_json::from_slice::<Vec<CatalogRow>>(&entry(&mut z,&path,MAX_JSON)?).map_err(|_|bad("Invalid catalog file"))?
    }else{m.catalog};
    let catalog=data_packs::catalog_validate(catalog)?;
    required(items.iter(),&catalog,&Options::default())?;
    let mut assets=BTreeMap::new();let mut actual_size=0usize;
    for h in hashes{
        let p=asset_path(&h);expected.insert(p.clone());
        let data=entry(&mut z,&p,crate::item_files::MAX_FILE)?;
        actual_size=actual_size.saturating_add(data.len());
        if actual_size>MAX_BYTES||data.is_empty()||hash(&data)!=h{return Err(bad("Asset checksum or size mismatch"))}
        assets.insert(h,data);
    }
    if expected!=names{return Err(bad("Unexpected ZIP entries"))}
    let mut checked=BTreeSet::new();
    for x in &items{for a in x.images.iter().chain(x.vendor_logo.iter()){if a.url.is_none()&&checked.insert(&a.sha256){crate::image_write::inspect(&assets[&a.sha256])?;}}}
    Ok(Pack{items,catalog,assets})
}
pub(crate) async fn decode(bytes:Bytes)->Result<Pack>{tokio::task::spawn_blocking(move||decode_inner(&bytes)).await.map_err(|_|ApiError::Internal)?}
fn add(z:&mut ZipWriter<Cursor<Vec<u8>>>,name:&str,data:&[u8],size:&mut usize)->Result<()>{
    *size=size.saturating_add(data.len());if *size>MAX_BYTES{return Err(bad("Pack exceeds 64 MiB"))}
    z.start_file(name,SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).unix_permissions(0o600)).map_err(|_|ApiError::Internal)?;
    z.write_all(data).map_err(|_|ApiError::Internal)
}
fn jb<T:Serialize>(v:&T)->Result<Vec<u8>>{
    let b=serde_json::to_vec_pretty(v).map_err(|_|ApiError::Internal)?;
    if b.len()>MAX_JSON{return Err(bad("JSON entry too large"))}Ok(b)
}
fn encode(source:Source,storage:Option<media::ImageStore>)->Result<Vec<u8>>{
    let hashes=validate(&source.items)?;
    let catalog=required(source.items.iter(),&source.catalog,&Options::default())?;
    let names=(1..=source.items.len()).map(|i|format!("items/{i:06}.json")).collect::<Vec<_>>();
    let mut items=source.items;
    let mut vendor_logos=BTreeMap::new();
    for x in &mut items{if let (Some(v),Some(logo))=(&x.vendor,&x.vendor_logo){
        let same=vendor_logos.get(v).is_none_or(|a:&Asset|a.sha256==logo.sha256&&a.url==logo.url);
        if same{vendor_logos.entry(v.clone()).or_insert_with(||logo.clone());x.vendor_logo=None;}
    }}
    let m=Manifest{format:FORMAT.into(),items:names.clone(),catalog:Vec::new(),catalog_file:Some("data/catalog.json".into()),vendor_logos};
    let mut z=ZipWriter::new(Cursor::new(Vec::new()));let mut size=0;
    add(&mut z,"manifest.json",&jb(&m)?,&mut size)?;
    add(&mut z,"data/catalog.json",&jb(&catalog)?,&mut size)?;
    for(p,x)in names.iter().zip(&items){add(&mut z,p,&jb(x)?,&mut size)?;}
    for h in hashes{
        let key=source.keys.get(&h).ok_or(ApiError::Internal)?;
        let b=storage.as_ref().ok_or_else(||bad("File storage unavailable"))?.read(key)?;
        if b.is_empty()||b.len()>crate::item_files::MAX_FILE||hash(&b)!=h{return Err(bad("Asset checksum or size mismatch"))}
        add(&mut z,&asset_path(&h),&b,&mut size)?;
    }
    let bytes=z.finish().map_err(|_|ApiError::Internal)?.into_inner();
    if bytes.len()>MAX_BYTES{return Err(bad("ZIP exceeds 64 MiB"))}Ok(bytes)
}
pub(crate) fn download(source:Source,storage:Option<media::ImageStore>)->Result<Response>{
    Ok(([("content-type","application/zip"),("content-disposition","attachment; filename=homestore-items.zip"),("cache-control","no-store")],encode(source,storage)?).into_response())
}
pub(crate) fn source_item(detail:Value,categories:&BTreeMap<Vec<String>,i64>,catalog:&CatalogIndex,opt:&Options,file_rows:Vec<(String,String,String,Option<String>)>,keys:&mut BTreeMap<String,String>)->Result<Item>{
    let v=&detail["data"];let p=&v["payload"];
    if v["is_owner"]!=true{return Err(ApiError::Forbidden)}
    let cat=if opt.categories{if let Some(id)=p["category_id"].as_i64(){categories.iter().find(|(_,n)|**n==id).ok_or_else(||bad("Item category unavailable"))?.0.clone()}else{Vec::new()}}else{Vec::new()};
    let vendor=if opt.vendor{if let Some(id)=p["vendor_id"].as_i64(){Some(catalog.values().find(|(n,r)|*n==id&&r.kind=="vendor").ok_or_else(||bad("Item vendor unavailable"))?.1.name.clone())}else{None}}else{None};
    let mut properties:BTreeMap<String,Vec<String>>=BTreeMap::new();
    if opt.properties{for r in v["properties"].as_array().ok_or(ApiError::Internal)?{
        let id=r["property_id"].as_i64().ok_or(ApiError::Internal)?;
        let def=&catalog.values().find(|(n,r)|*n==id&&r.kind=="property").ok_or_else(||bad("Property unavailable"))?.1;
        let val=if def.dictionary.is_some(){r["dictionary_value"]["title"].as_str()}else{r["value"].as_str()};
        if let Some(val)=val{properties.entry(def.name.clone()).or_default().push(val.to_owned());}else if !r["dictionary_value_id"].is_null(){return Err(bad("Dictionary value unavailable"))}
    }}
    let mut images=Vec::new();let mut files=Vec::new();
    if opt.images{for r in v["images"].as_array().ok_or(ApiError::Internal)?{
        let h=r["sha256"].as_str().ok_or(ApiError::Internal)?.to_owned();
        let k=r["url"].as_str().and_then(|s|s.strip_prefix("/files/")).ok_or(ApiError::Internal)?.to_owned();
        if !k.starts_with("images/src/")||!media::original_key(&k){return Err(bad("Invalid image path"))}
        keys.insert(h.clone(),k);
        images.push(Asset{sha256:h,name:r["original_name"].as_str().filter(|s|!s.is_empty()).unwrap_or("image").to_owned(),description:crate::image_write::alt(&r["alt"])?,url:None});
    }}
    if opt.files{for(k,h,n,d)in file_rows{
        if !crate::item_files::valid_key(&k){return Err(bad("Invalid file path"))}
        keys.entry(h.clone()).or_insert(k);files.push(Asset{sha256:h,name:n,description:d,url:None});
    }}
    Ok(Item{title:p["title"].as_str().ok_or(ApiError::Internal)?.to_owned(),title_print:None,category_path:cat,vendor,vendor_logo:None,properties:properties.into_iter().map(|(name,values)|Property{name,values}).collect(),images,files})
}
fn export_source(c:&Connection,o:i64,p:&Export)->Result<Source>{
    p.check()?;let categories=data_packs::index(data_packs::sqlite_rows(c,o)?)?;let catalog=data_packs::catalog_rows(c,o)?;
    let mut items=Vec::new();let mut keys=BTreeMap::new();
    for &id in &p.ids{
        let d=crate::item_detail(c,o,id)?;
        let rows=if p.options.files{let mut stmt=c.prepare("SELECT path,sha256,original_name,description FROM item_file WHERE item_id=?1 ORDER BY id")?;
            let rows=stmt.query_map([id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;rows}else{Vec::new()};
        let mut item=source_item(d,&categories,&catalog,&p.options,rows,&mut keys)?;
        if p.options.vendor&&p.options.images{if let Some(v)=&item.vendor{
            let vid=data_packs::catalog_ref(&catalog,"vendor",&Some(v.clone()))?.ok_or(ApiError::Internal)?;
            use rusqlite::OptionalExtension;
            let row=c.query_row("SELECT i.path,i.sha256,i.original_name FROM vendor v JOIN image i ON i.id=v.logo_id WHERE v.id=?1 AND v.user_id=?2",params![vid,o],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?))).optional()?;
            if let Some((key,h,n))=row{item.vendor_logo=Some(logo_asset(key,h,n,&mut keys)?);}
        }}
        items.push(item);
    }
    Ok(Source{items,keys,catalog:catalog.into_values().map(|(_,r)|r).collect()})
}
pub(crate) fn logo_asset(key:String,h:String,n:Option<String>,keys:&mut BTreeMap<String,String>)->Result<Asset>{
    if !key.starts_with("images/src/")||!media::original_key(&key)||!hash_ok(&h){return Err(bad("Invalid manufacturer logo"))}
    keys.insert(h.clone(),key);
    Ok(Asset{sha256:h,name:n.filter(|s|!s.is_empty()).unwrap_or_else(||"logo".into()),description:None,url:None})
}
// Names identify catalog records. Differences in labels/descriptions and group
// membership do not invalidate a match. Plain text can be promoted to a local
// dictionary, preserving values as dictionary entries. Never reinterpret numeric units
// or other incompatible property types.
fn normalized(s:&str)->String{s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()}
type Aliases=BTreeMap<Vec<String>,Vec<String>>;
pub(crate) type SavedMatches=BTreeMap<(String,String),i64>;
pub(crate) type MatchChanges=Vec<(String,String,Option<i64>)>;
fn text_to_dictionary(a:&CatalogRow,b:&CatalogRow)->bool{
    a.kind=="property"&&b.kind=="property"&&a.detail.as_deref()==Some("string")&&a.unit.is_none()&&a.dictionary.is_none()
        &&b.detail.as_deref()==Some("dictionary")&&b.unit.is_none()&&b.dictionary.is_some()
}
// A matching property name identifies the domain, even if its dictionary
// has a different title on the importing installation.
fn dictionary_remap(a:&CatalogRow,b:&CatalogRow)->bool{
    a.kind=="property"&&b.kind=="property"&&normalized(&a.name)==normalized(&b.name)&&
        a.detail.as_deref()==Some("dictionary")&&b.detail.as_deref()==Some("dictionary")&&
        a.unit.is_none()&&b.unit.is_none()&&a.dictionary.is_some()&&b.dictionary.is_some()&&a.dictionary!=b.dictionary
}
fn dictionary_conversion(a:&CatalogRow,b:&CatalogRow)->bool{text_to_dictionary(a,b)||dictionary_remap(a,b)}
fn compatible(a:&CatalogRow,b:&CatalogRow)->bool{a.kind==b.kind&&(a.kind!="property"||(a.detail==b.detail&&a.unit==b.unit&&a.dictionary==b.dictionary)||dictionary_conversion(a,b))}
fn reconcile_with(rows:&[CatalogRow],existing:&CatalogIndex,manual:&Aliases)->Result<(Vec<CatalogRow>,Aliases,Value)>{
    reconcile_inner(rows,existing,manual,false)
}
fn reconcile_inner(rows:&[CatalogRow],existing:&CatalogIndex,manual:&Aliases,preview:bool)->Result<(Vec<CatalogRow>,Aliases,Value)>{
    let mut known=existing.clone();
    let reserved=rows.iter().map(CatalogRow::key).collect::<BTreeSet<_>>();
    let mut inserts=Vec::new();let mut aliases=BTreeMap::new();let mut entries=Vec::new();
    let mut create=0;let mut matched=0;let mut renamed=0;let mut conflict=0;
    for original in rows{
        let mut r=original.clone();
        let k=r.key();
        if let Some(target)=manual.get(&k){
            let (_,old)=existing.get(target).ok_or_else(||bad("Catalog match target not found"))?;
            if !compatible(&r,old){return Err(bad("Incompatible catalog match"))}
            if target!=&k{aliases.insert(k.clone(),target.clone());}
            matched+=1;
            entries.push(json!({"path":k,"action":"match","destination":old.name,"dictionary_conversion":dictionary_conversion(&r,old)}));
            continue
        }
        let mut action="create";
        let candidate=if let Some(exact)=known.get(&k){Some(exact)}else if matches!(r.kind.as_str(),"vendor"|"property"){
            let mut candidates=known.values().filter(|(_,old)|old.kind==r.kind&&normalized(&old.name)==normalized(&r.name));
            let first=candidates.next();
            if candidates.next().is_some(){
                if preview{conflict+=1;entries.push(json!({"path":k,"action":"conflict","destination":r.name}));continue}
                return Err(bad("Ambiguous catalog match"))
            }
            first
        }else{None};
        if let Some((_,old))=candidate{
            if compatible(&r,old){action="match";r.name=old.name.clone();}
            else{
                let base=old.name.chars().take(450).collect::<String>();
                let mut found=false;
                for i in 1..=10000{
                    let suffix=if i==1{" [import]".to_owned()}else{format!(" [import {i}]")};
                    r.name=format!("{base}{suffix}");
                    let key=r.key();
                    if reserved.contains(&key){continue}
                    match known.get(&key){
                        Some((_,old)) if compatible(&r,old)=>{action="match";found=true;break},
                        Some(_)=>continue,
                        None=>{found=true;break},
                    }
                }
                if !found{return Err(bad("Cannot assign imported property"))}
                renamed+=1;
            }
        }
        let incompatible=r.kind=="property"&&r.name!=original.name&&candidate.is_some_and(|(_,old)|!compatible(&r,old));
        let dictionary_conversion=candidate.is_some_and(|(_,old)|dictionary_conversion(original,old));
        if r.key()!=k{aliases.insert(k.clone(),r.key());}
        if action=="create"{create+=1;known.insert(r.key(),(0,r.clone()));inserts.push(r.clone());}else{matched+=1;}
        entries.push(json!({"path":k,"action":if incompatible{"rename"}else{action},"destination":r.name,"dictionary_conversion":dictionary_conversion}));
    }
    Ok((inserts,aliases,json!({"total":rows.len(),"create":create,"match":matched,"conflict":conflict,"renamed":renamed,"entries":entries})))
}
pub(crate) fn alias_catalog(catalog:&mut CatalogIndex,aliases:&Aliases)->Result<()>{
    let mut resolved=Vec::new();
    for(from,to)in aliases{resolved.push((from.clone(),catalog.get(to).ok_or(ApiError::Internal)?.clone()));}
    catalog.extend(resolved);Ok(())
}
// Signature contains semantic constraints, not just the incoming label.
// Target is a local ID, revalidated against active owned catalog rows each time.
fn match_signature(r:&CatalogRow)->String{
    json!([normalized(&r.name),if r.kind=="property"{r.detail.as_deref()}else{None},r.unit,r.dictionary]).to_string()
}
fn match_key(r:&CatalogRow)->String{data_packs::image_hash(match_signature(r).as_bytes())}
pub(crate) fn saved_rows(c:&Connection,o:i64)->Result<SavedMatches>{
    let mut s=c.prepare("SELECT kind,source_key,target_id FROM import_catalog_match WHERE user_id=?1")?;
    let rows=s.query_map([o],|r|Ok(((r.get(0)?,r.get(1)?),r.get(2)?)))?.collect::<rusqlite::Result<SavedMatches>>()?;
    Ok(rows)
}
pub(crate) fn saved_suggestions(pack:&Pack,catalog:&CatalogIndex,saved:&SavedMatches)->Value{
    let mut out=Vec::new();
    for r in &pack.catalog{
        if !matches!(r.kind.as_str(),"vendor"|"property"){continue}
        if let Some(id)=saved.get(&(r.kind.clone(),match_key(r))).or_else(||saved.get(&(r.kind.clone(),match_signature(r)))){
            if let Some((_,target))=catalog.values().find(|(n,t)|n==id&&compatible(r,t)){
                out.push(json!({"kind":r.kind,"source":r.name,"target":target.name}));
            }
        }
    }
    json!(out)
}
pub(crate) fn save_matches(c:&Connection,o:i64,changes:&MatchChanges)->Result<()>{
    for(kind,key,target)in changes{
        if let Some(id)=target{
            c.execute("INSERT INTO import_catalog_match(user_id,kind,source_key,target_id) VALUES(?1,?2,?3,?4) ON CONFLICT(user_id,kind,source_key) DO UPDATE SET target_id=excluded.target_id",params![o,kind,key,id])?;
        }else{
            c.execute("DELETE FROM import_catalog_match WHERE user_id=?1 AND kind=?2 AND source_key=?3",params![o,kind,key])?;
        }
    }Ok(())
}
pub(crate) fn preview(pack:&Pack,categories:&BTreeMap<Vec<String>,i64>,catalog:&CatalogIndex)->Value{
    json!({"items":pack.items,"categories":categories.keys().collect::<Vec<_>>(),
        "catalog":reconcile_inner(&pack.catalog,catalog,&BTreeMap::new(),true).map(|(_,_,p)|p).unwrap_or_else(|_|data_packs::catalog_plan(&pack.catalog,catalog)),
        "catalog_sources":pack.catalog.iter().filter(|r|matches!(r.kind.as_str(),"vendor"|"property")).collect::<Vec<_>>(),
        "catalog_targets":catalog.values().map(|(_,r)|r).filter(|r|matches!(r.kind.as_str(),"vendor"|"property")).collect::<Vec<_>>()})
}

 // Duplicate detection is deliberately advisory: a similarity score is not
 // a probability of identity. Model suffixes and numeric differences must
 // never be silently merged on the basis of a fuzzy name.
fn duplicate_name(s:&str)->String{
    s.to_lowercase().chars().filter(|c|c.is_alphanumeric()||matches!(c,'.'|','|'-'|'/')).map(|c|if c==','{'.'}else{c}).collect()
}
fn grams(s:&str)->BTreeSet<String>{
    let c=s.chars().collect::<Vec<_>>();
    if c.len()<3{return BTreeSet::from([s.to_owned()])}
    c.windows(3).map(|w|w.iter().collect()).collect()
}
pub(crate) fn duplicate_score(a:&str,b:&str)->u32{
    let a=duplicate_name(a);let b=duplicate_name(b);
    if a.is_empty()||b.is_empty(){return 0}
    if a==b{return 100}
    let a=grams(&a);let b=grams(&b);
    ((200*a.intersection(&b).count()/(a.len()+b.len())) as u32).min(99)
}
pub(crate) fn duplicate_shortlists(pack:&Pack,titles:Vec<(i64,String)>)->Vec<Vec<(i64,u32)>>{
    // Build an inverted index once, not a quadratic edit-distance matrix.
    let mut index=BTreeMap::<String,Vec<usize>>::new();
    let mut names=Vec::new();let mut sizes=Vec::new();
    for (i,(_,title)) in titles.iter().enumerate(){
        let n=duplicate_name(title);let g=grams(&n);sizes.push(g.len());names.push(n);
        for k in g{index.entry(k).or_default().push(i);}
    }
    pack.items.iter().enumerate().map(|(item_index,x)|{
        let n=duplicate_name(&x.title);let g=grams(&n);let mut hits=BTreeMap::<usize,usize>::new();
        for k in &g{if let Some(v)=index.get(k){for i in v{*hits.entry(*i).or_default()+=1;}}}
        let mut out=hits.into_iter().filter_map(|(i,count)|{
            if titles[i].0<0&&archive_index(titles[i].0).is_none_or(|j|j>=item_index){return None}
            let score=if n==names[i]&&!n.is_empty(){100}else{((200*count/(g.len()+sizes[i])) as u32).min(99)};
            (score>=65).then_some((titles[i].0,score))
        }).collect::<Vec<_>>();
        out.sort_by_key(|(id,score)|(std::cmp::Reverse(*score),id.unsigned_abs()));out.truncate(8);out
    }).collect()
}
fn value_set(values:&[String])->BTreeSet<String>{
    values.iter().map(|s|normalized(s)).filter(|s|!s.is_empty()).collect()
}
type ComparableProperties=BTreeMap<String,(String,Vec<String>,Option<String>,String,bool)>;
pub(crate) fn duplicate_candidate(x:&Item,id:i64,score:u32,detail:&Value,catalog:&CatalogIndex,defs:&[CatalogRow])->Value{
    let data=&detail["data"];let payload=&data["payload"];
    let mut local=ComparableProperties::new();
    let protected=data["partial"].as_array().map(|rows|rows.iter().filter_map(|r|r["property_id"].as_i64()).collect::<BTreeSet<_>>()).unwrap_or_default();
    if let Some(rows)=data["properties"].as_array(){for r in rows{
        if let Some(pid)=r["property_id"].as_i64(){
            if let Some((_,def))=catalog.values().find(|(n,d)|*n==pid&&d.kind=="property"){
                let value=if def.dictionary.is_some(){r["dictionary_value"]["title"].as_str()}else{r["value"].as_str()};
                if let Some(v)=value{local.entry(normalized(&def.name)).or_insert_with(||(def.name.clone(),Vec::new(),def.unit.clone(),def.detail.clone().unwrap_or_default(),!protected.contains(&pid))).1.push(v.to_owned());}
            }
        }
    }}
    let vendor=payload["vendor_id"].as_i64().and_then(|vid|catalog.values().find(|(n,d)|*n==vid&&d.kind=="vendor")).map(|(_,d)|d.name.as_str());
    compare_duplicate(x,id,score,payload["title"].as_str().unwrap_or(""),&local,vendor,defs)
}
fn compare_duplicate(x:&Item,id:i64,score:u32,title:&str,local:&ComparableProperties,vendor:Option<&str>,defs:&[CatalogRow])->Value{
    let mut conflicts=Vec::new();let mut matches=0;
    for p in &x.properties{
        if let Some((name,values,unit,kind,editable))=local.get(&normalized(&p.name)){
            let source=defs.iter().find(|d|d.kind=="property"&&d.name==p.name);
            let comparable=source.is_some_and(|d|d.unit==*unit&&(d.detail.as_deref()==Some(kind.as_str())||(kind=="dictionary"&&d.detail.as_deref()==Some("string"))));
            let norm=|vs:&[String]|if matches!(kind.as_str(),"int"|"float"|"bool"){vs.iter().map(|v|crate::properties::typed(kind,v).unwrap_or_else(||normalized(v))).collect::<BTreeSet<_>>()}else{value_set(vs)};
            if !comparable||norm(&p.values)!=norm(values){
                conflicts.push(json!({"name":name,"source_name":p.name,"existing":values,"incoming":p.values,"existing_unit":unit,"incoming_unit":source.and_then(|d|d.unit.as_ref()),"can_replace":comparable&&*editable&&p.values.iter().any(|v|!v.trim().is_empty())}));
            }else{matches+=1;}
        }
    }
    if let (Some(v),Some(old))=(&x.vendor,vendor){
        if normalized(v)!=normalized(old){conflicts.push(json!({"name":"vendor","existing":[old],"incoming":[v],"can_replace":false}));}
    }
    let compared=matches+conflicts.len();
    let confidence=if compared==0{score}else{(85*score+15*(100*matches/compared) as u32)/100};
    // Fuzzy names may be auto-selected only with an independently matching
    // model identifier, not merely a common category or a common prefix.
    let same_model=x.properties.iter().any(|p|matches!(normalized(&p.name).as_str(),"модель"|"model"|"mpn")&&
        local.get(&normalized(&p.name)).is_some_and(|(_,v,_,_,_)|!value_set(v).is_empty()&&value_set(v)==value_set(&p.values)));
    json!({"id":id,"title":title,"score":confidence,"title_score":score,"matches":matches,"conflicts":conflicts,
        "recommended":conflicts.is_empty()&&(score==100||(confidence>=90&&same_model))})
}

 // Negative target IDs are archive row indices encoded as -(index+1).
 // They cannot refer to local database records or later rows.
fn archive_index(target:i64)->Option<usize>{
    if target>=0{return None}
    target.checked_neg()?.checked_sub(1).and_then(|n|usize::try_from(n).ok())
}
pub(crate) fn archive_duplicates(pack:&Pack)->Vec<Vec<Value>>{
    let titles=pack.items.iter().enumerate().map(|(i,x)|(-1-i as i64,x.title.clone())).collect();
    duplicate_shortlists(pack,titles).into_iter().enumerate().map(|(i,choices)|{
        choices.into_iter().filter_map(|(id,score)|{
            let other=pack.items.get(archive_index(id)?)?;
            let mut local=ComparableProperties::new();
            for prop in &other.properties{
                if let Some(def)=pack.catalog.iter().find(|d|d.kind=="property"&&d.name==prop.name){
                    local.insert(normalized(&prop.name),(prop.name.clone(),prop.values.clone(),def.unit.clone(),def.detail.clone().unwrap_or_default(),true));
                }
            }
            Some(compare_duplicate(&pack.items[i],id,score,&other.title,&local,other.vendor.as_deref(),&pack.catalog))
        }).collect()
    }).collect()
}
pub(crate) fn resolve_duplicate(target:i64,saved:&BTreeMap<usize,i64>)->Result<i64>{
    if target>0{Ok(target)}else{archive_index(target).and_then(|i|saved.get(&i).copied()).ok_or_else(||bad("Archive duplicate target is not selected"))}
}
// An override carries the previewed old values, not arbitrary new values.
// New values must originate from the selected archive card and its resolved
// property definition. Refuse stale previews and incompatible definitions.
pub(crate) fn replacement_properties(body:&Value,detail:&Value,catalog:&CatalogIndex,incoming:&Item,choices:Option<&BTreeMap<String,Vec<String>>>)->Result<Vec<(i64,Value)>>{
    let Some(choices)=choices else{return Ok(Vec::new())};
    let mut result=Vec::new();let mut seen=BTreeSet::new();
    for (name,expected) in choices{
        let prop=incoming.properties.iter().find(|p|&p.name==name).ok_or_else(||bad("Invalid property conflict selection"))?;
        let (pid,def)=catalog.get(&vec!["property".into(),name.clone()]).ok_or_else(||bad("Invalid property conflict selection"))?;
        if !seen.insert(*pid){return Err(bad("Duplicate property conflict selection"))}
        let row=body["properties"].as_array().and_then(|rows|rows.iter().find(|r|r["property_id"].as_i64()==Some(*pid))).ok_or_else(||bad("Invalid property conflict selection"))?;
        let old=detail["data"]["properties"].as_array().ok_or(ApiError::Internal)?.iter().filter(|r|r["property_id"].as_i64()==Some(*pid)).filter_map(|r|{
            if def.dictionary.is_some(){r["dictionary_value"]["title"].as_str()}else{r["value"].as_str()}
        }).map(str::to_owned).collect::<Vec<_>>();
        let norm=|vs:&[String]|vs.iter().map(|v|crate::properties::typed(def.detail.as_deref().unwrap_or(""),v).unwrap_or_else(||normalized(v))).collect::<BTreeSet<_>>();
        if old.is_empty()||norm(&old)!=norm(expected)||!prop.values.iter().any(|v|!v.trim().is_empty()){return Err(bad("Property conflict changed; preview the archive again"))}
        result.push((*pid,row.clone()));
    }
    Ok(result)
}

fn sqlite_duplicates(c:&Connection,o:i64,pack:&Pack,catalog:&CatalogIndex)->Result<Value>{
    let mut stmt=c.prepare("SELECT id,title FROM item WHERE user_id=?1 AND deleted_at IS NULL ORDER BY id")?;
    let titles=stmt.query_map([o],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let internal=archive_duplicates(pack);
    let mut out=Vec::new();
    for (i,choices) in duplicate_shortlists(pack,titles).into_iter().enumerate(){
        let mut candidates=internal[i].clone();
        for (id,score) in choices{let detail=crate::item_detail(c,o,id)?;candidates.push(duplicate_candidate(&pack.items[i],id,score,&detail,catalog,&pack.catalog));}
        candidates.sort_by_key(|c|(c["recommended"]!=true,std::cmp::Reverse(c["score"].as_u64().unwrap_or(0))));
        if !candidates.is_empty(){out.push(json!({"index":i,"candidates":candidates}));}
    }Ok(json!(out))
}
// Filter by resolved local property ID as well as normalized name. Existing
// nonempty values, even conflicting ones, are never replaced during import.
pub(crate) fn merge_missing_properties(body:&Value,detail:&Value,catalog:&CatalogIndex,incoming:&Item)->Value{
    let mut ids=BTreeSet::new();let mut names=BTreeSet::new();
    if let Some(rows)=detail["data"]["properties"].as_array(){for row in rows{
        if let Some(id)=row["property_id"].as_i64(){
            ids.insert(id);
            if let Some((_,d))=catalog.values().find(|(n,d)|*n==id&&d.kind=="property"){names.insert(normalized(&d.name));}
        }
    }}
    let mut result=Vec::new();
    if let Some(rows)=body["properties"].as_array(){for row in rows{
        if let Some(id)=row["property_id"].as_i64(){
            let name=catalog.values().find(|(n,d)|*n==id&&d.kind=="property").map(|(_,d)|normalized(&d.name));
            let conflicts_with_source_name=incoming.properties.iter().any(|prop|catalog.get(&vec!["property".into(),prop.name.clone()]).is_some_and(|(pid,_)|*pid==id)&&names.contains(&normalized(&prop.name)));
            if !ids.contains(&id)&&!conflicts_with_source_name&&!name.as_ref().is_some_and(|n|names.contains(n)){result.push(row.clone());ids.insert(id);if let Some(n)=name{names.insert(n);}}
        }
    }}
    json!(result)
}
pub(crate) fn validate_duplicate(x:&Item,detail:&Value)->Result<()>{
    if detail["data"]["is_owner"]!=true{return Err(ApiError::Forbidden)}
    let title=detail["data"]["payload"]["title"].as_str().ok_or(ApiError::Missing)?;
    if duplicate_score(&x.title,title)<65{return Err(bad("Duplicate target changed; preview the archive again"))}
    Ok(())
}

pub(crate) type ConflictValues=BTreeMap<usize,BTreeMap<String,Vec<String>>>;
pub(crate) struct Plan{pub choices:Vec<Choice>,pub categories:Vec<Vec<String>>,pub catalog:Vec<CatalogRow>,pub aliases:Aliases,pub options:Options,pub match_changes:MatchChanges,pub duplicates:BTreeMap<usize,i64>,pub conflict_values:ConflictValues}
pub(crate) fn plan(pack:&Pack,selection:Selection,existing:&BTreeMap<Vec<String>,i64>,catalog:&CatalogIndex)->Result<Plan>{
    let mut seen=BTreeSet::new();let mut paths=BTreeSet::new();
    if selection.selected.is_empty()||selection.selected.len()>pack.items.len(){return Err(bad("Select items to import"))}
    let mut choices=selection.selected;
    if selection.duplicates.len()>choices.len()||selection.duplicates.iter().any(|(i,id)|{
        *id==0||*i>=pack.items.len()||!choices.iter().any(|c|c.index==*i)||
        (*id<0&&archive_index(*id).is_none_or(|j|j>=*i||!choices.iter().any(|c|c.index==j)||duplicate_score(&pack.items[*i].title,&pack.items[j].title)<65))
    }){return Err(bad("Invalid duplicate selection"))}
    if selection.conflict_values.iter().any(|(i,values)|!selection.options.properties||!selection.duplicates.contains_key(i)||values.len()>1000||values.iter().any(|(key,v)|!name(key,500)||v.len()>1000||v.iter().any(|s|s.chars().count()>1000))){
        return Err(bad("Invalid property conflict selection"))
    }
    choices.sort_by_key(|c|c.index);
    for choice in &mut choices{
        if choice.index>=pack.items.len()||!seen.insert(choice.index){return Err(bad("Invalid or duplicate item selection"))}
        let mut resolved=Vec::new();
        for part in &choice.category_path{
            let mut exact=resolved.clone();exact.push(part.clone());
            if existing.contains_key(&exact){resolved=exact;continue}
            let candidates=existing.keys().filter(|p|p.len()==exact.len()&&p[..p.len()-1]==resolved[..]&&normalized(&p[p.len()-1])==normalized(part)).collect::<Vec<_>>();
            if candidates.len()==1{resolved=candidates[0].clone();}else{resolved.push(part.clone());}
        }
        choice.category_path=resolved;
        let p=&choice.category_path;
        if !path_ok(p){return Err(bad("Invalid destination category"))}
        if !p.is_empty()&&!selection.create_categories&&!existing.contains_key(p){return Err(bad("Destination category does not exist"))}
        for n in 1..=p.len(){paths.insert(p[..n].to_vec());}
    }
    let mut categories=paths.into_iter().collect::<Vec<_>>();categories.sort_by(|a,b|a.len().cmp(&b.len()).then_with(||a.cmp(b)));
    let defs=required(choices.iter().map(|s|&pack.items[s.index]),&pack.catalog,&selection.options)?;
    let mut manual=BTreeMap::new();
    if selection.catalog_matches.len()>2000{return Err(bad("Too many catalog matches"))}
    for m in selection.catalog_matches{
        if !matches!(m.kind.as_str(),"vendor"|"property")||!name(&m.source,500)||!name(&m.target,500){return Err(bad("Invalid catalog match"))}
        let key=vec![m.kind.clone(),m.source];
        if !defs.iter().any(|r|r.key()==key){continue}
        if manual.insert(key,vec![m.kind,m.target]).is_some(){return Err(bad("Invalid catalog match"))}
    }
    let mut match_changes=Vec::new();
    if selection.remember_matches{
        for r in &defs{
            if !matches!(r.kind.as_str(),"vendor"|"property"){continue}
            let target=manual.get(&r.key()).map(|key|catalog.get(key).filter(|(_,t)|compatible(r,t)).map(|(id,_)|*id).ok_or_else(||bad("Incompatible catalog match"))).transpose()?;
            match_changes.push((r.kind.clone(),match_signature(r),None));
            match_changes.push((r.kind.clone(),match_key(r),target));
        }
    }
    let (mut inserts,mut aliases,_)=reconcile_with(&defs,catalog,&manual)?;
    promote_dictionary_values(pack,&choices,&defs,catalog,&mut inserts,&mut aliases)?;
    Ok(Plan{choices,categories,catalog:inserts,aliases,options:selection.options,match_changes,duplicates:selection.duplicates,conflict_values:selection.conflict_values})
}
// A property alias points to the local definition, not the incoming text type.
// Prepare all required dictionary entries before either engine writes product cards.
fn promote_dictionary_values(pack:&Pack,choices:&[Choice],defs:&[CatalogRow],catalog:&CatalogIndex,inserts:&mut Vec<CatalogRow>,aliases:&mut Aliases)->Result<()>{
    let mut targets=BTreeMap::new();
    let mut used_dictionaries=BTreeSet::new();
    let mut remapped_dictionaries=BTreeSet::new();
    for r in defs.iter().filter(|r|r.kind=="property"){
        let key=r.key();
        let target=aliases.get(&key).unwrap_or(&key);
        let definition=catalog.get(target).map(|(_,r)|r).or_else(||inserts.iter().find(|r|r.key()==*target));
        if let Some(t)=definition{
            if let Some(d)=&t.dictionary{used_dictionaries.insert(d.clone());}
            if dictionary_conversion(r,t){
                if let Some(d)=&t.dictionary{targets.insert(r.name.clone(),d.clone());}
                if dictionary_remap(r,t){if let Some(d)=&r.dictionary{remapped_dictionaries.insert(d.clone());}}
            }
        }
    }
    if targets.is_empty(){return Ok(())}
    // Do not create the source dictionary or its values if all selected
    // properties using it are mapped to existing local dictionaries.
    inserts.retain(|r|{
        let dict=match r.kind.as_str(){"dictionary"=>Some(&r.name),"dictionary_value"=>r.dictionary.as_ref(),_=>None};
        !dict.is_some_and(|d|remapped_dictionaries.contains(d)&&!used_dictionaries.contains(d))
    });
    let mut known=BTreeSet::new();
    let mut by_normal=BTreeMap::<(String,String),BTreeSet<Vec<String>>>::new();
    for r in catalog.values().map(|(_,r)|r).chain(inserts.iter()).filter(|r|r.kind=="dictionary_value"){
        if let Some(d)=&r.dictionary{
            let k=r.key();known.insert(k.clone());
            by_normal.entry((d.clone(),normalized(&r.name))).or_default().insert(k);
        }
    }
    for choice in choices{for p in &pack.items[choice.index].properties{
        let Some(dict)=targets.get(&p.name) else{continue};
        for v in &p.values{
            let raw=vec!["dictionary_value".into(),dict.clone(),v.clone()];
            if known.contains(&raw)||aliases.contains_key(&raw){continue}
            let trimmed=v.trim();
            if !name(trimmed,500){return Err(bad("Invalid dictionary conversion value"))}
            let key=(dict.clone(),normalized(trimmed));
            let exact=vec!["dictionary_value".into(),dict.clone(),trimmed.to_owned()];
            let resolved=if known.contains(&exact){exact}
            else if let Some(matches)=by_normal.get(&key){
                if matches.len()!=1{return Err(bad("Ambiguous dictionary conversion value"))}
                matches.iter().next().cloned().ok_or(ApiError::Internal)?
            }else{
                if inserts.len()>=10000{return Err(bad("Too many catalog entries"))}
                let row=CatalogRow{kind:"dictionary_value".into(),name:trimmed.into(),detail:None,group:None,unit:None,dictionary:Some(dict.clone())};
                known.insert(exact.clone());by_normal.entry(key).or_default().insert(exact.clone());inserts.push(row);
                exact
            };
            if raw!=resolved{aliases.insert(raw,resolved);}
        }
    }}
    Ok(())
}
pub(crate) fn item_body(x:&Item,choice:&Choice,opt:&Options,categories:&BTreeMap<Vec<String>,i64>,catalog:&CatalogIndex)->Result<Value>{
    let category=if choice.category_path.is_empty(){None}else{Some(*categories.get(&choice.category_path).ok_or(ApiError::Internal)?)};
    let vendor=if opt.vendor{data_packs::catalog_ref(catalog,"vendor",&x.vendor)?}else{None};
    let mut properties=Vec::new();
    if opt.properties{for p in &x.properties{
        let(id,r)=catalog.get(&vec!["property".into(),p.name.clone()]).ok_or(ApiError::Internal)?;
        let mut values=Vec::new();
        for v in &p.values{
            if let Some(dict)=&r.dictionary{
                let(did,_)=catalog.get(&vec!["dictionary_value".into(),dict.clone(),v.clone()]).ok_or(ApiError::Internal)?;
                values.push(json!({"dictionary_value_id":did}));
            }else{values.push(json!({"value":v}));}
        }
        properties.push(json!({"property_id":id,"values":values}));
    }}
    Ok(json!({"title":x.title,"title_print":Value::Null,"category_id":category,"vendor_id":vendor,"quantity":0,"properties":properties}))
}
#[cfg(test)]
pub(crate) fn apply(c:&Connection,o:i64,pack:Pack,sel:Selection,storage:Option<media::ImageStore>,agent:&str)->ApiResult{
    apply_progress(c,o,pack,sel,storage,agent,None,&[])
}
fn apply_progress(c:&Connection,o:i64,pack:Pack,sel:Selection,storage:Option<media::ImageStore>,agent:&str,progress:Option<&crate::item_pack_remote::Progress>,failures:&[crate::item_pack_remote::FailedAsset])->ApiResult{
    if let Some(p)=progress{p.check()?;p.set("catalog",0,0,None);}
    let plan=plan(&pack,sel,&data_packs::index(data_packs::sqlite_rows(c,o)?)?,&data_packs::catalog_rows(c,o)?)?;
    if let Some(p)=progress{p.set("categories",0,0,None);}
    data_packs::import(c,o,plan.categories.clone(),agent)?;
    if let Some(p)=progress{p.check()?;}
    if let Some(p)=progress{p.set("catalog",0,0,None);}
    data_packs::catalog_import(c,o,plan.catalog.clone(),agent)?;
    let cats=data_packs::index(data_packs::sqlite_rows(c,o)?)?;let mut catalog=data_packs::catalog_rows(c,o)?;
    alias_catalog(&mut catalog,&plan.aliases)?;
    let mut ids=Vec::new();let mut saved=BTreeMap::new();let mut merged=0usize;
    for choice in &plan.choices{
        let x=&pack.items[choice.index];
        if let Some(p)=progress{p.check()?;p.set("saving",ids.len(),plan.choices.len(),Some(&x.title));}
        if plan.options.vendor{if let Some(vendor)=&x.vendor{
            let vid=data_packs::catalog_ref(&catalog,"vendor",&Some(vendor.clone()))?.ok_or(ApiError::Internal)?;
            if let Some(detail)=pack.catalog.iter().find(|r|r.kind=="vendor"&&r.name==*vendor).and_then(|r|r.detail.as_ref()){
                let changed=c.execute("UPDATE vendor SET description=?1,updated_at=CURRENT_TIMESTAMP WHERE id=?2 AND user_id=?3 AND (description IS NULL OR trim(description)='')",params![detail,vid,o])?;
                if changed>0{writes::audit(c,"vendor",o,vid,"updated",json!({"source":"item-pack","changes":{"description":[Value::Null,detail]}}),agent)?;}
            }
            if plan.options.images{if let Some(a)=&x.vendor_logo{
                let missing:bool=c.query_row("SELECT logo_id IS NULL FROM vendor WHERE id=?1 AND user_id=?2",params![vid,o],|r|r.get(0))?;
                if missing{
                    if let Some(p)=progress{p.detail("logo",&a.name);}
                    let bytes=&pack.assets[&a.sha256];
                    let img=crate::image_write::persist_in(c,o,storage.as_ref().ok_or_else(||bad("File storage unavailable"))?,&a.name,bytes,crate::image_write::inspect(bytes)?)?;
                    crate::image_write::set_logo(c,o,vid,Some(img["id"].as_i64().ok_or(ApiError::Internal)?),agent)?;
                }
            }}
        }}
        let body=item_body(x,choice,&plan.options,&cats,&catalog)?;
        let id=if let Some(&target)=plan.duplicates.get(&choice.index){
            let id=resolve_duplicate(target,&saved)?;
            let detail=crate::item_detail(c,o,id)?;
            if target>0{validate_duplicate(x,&detail)?;}else if detail["data"]["is_owner"]!=true{return Err(ApiError::Forbidden)}
            let missing=merge_missing_properties(&body,&detail,&catalog,x);
            let replacements=replacement_properties(&body,&detail,&catalog,x,plan.conflict_values.get(&choice.index))?;
            for (pid,row) in &replacements{
                if c.query_row("SELECT EXISTS(SELECT 1 FROM item_partial_property WHERE item_id=?1 AND property_id=?2)",params![id,pid],|r|r.get::<_,bool>(0))?{return Err(bad("Stock accounting property cannot be replaced during import"))}
                c.execute("DELETE FROM item_property WHERE item_id=?1 AND property_id=?2",params![id,pid])?;
                crate::properties::append_missing(c,o,id,&json!([row]))?;
            }
            crate::properties::append_missing(c,o,id,&missing)?;
            if detail["data"]["payload"]["vendor_id"].is_null(){if let Some(v)=body["vendor_id"].as_i64(){
                c.execute("UPDATE item SET vendor_id=?1 WHERE id=?2 AND user_id=?3 AND vendor_id IS NULL",params![v,id,o])?;
            }}
            c.execute("UPDATE item SET updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND user_id=?2",params![id,o])?;
            writes::audit(c,"item",o,id,"updated",json!({"source":"item-pack","changes":{"properties_added":missing,"properties_replaced":replacements,"previous_values":plan.conflict_values.get(&choice.index),"merged":true}}),agent)?;
            merged+=1;id
        }else{
            let v=crate::item_write::save(c,o,None,body,agent)?;
            v["data"]["payload"]["id"].as_i64().ok_or(ApiError::Internal)?
        };
        if plan.options.images{for a in &x.images{
            if let Some(p)=progress{p.check()?;p.detail("image",&a.name);}
            let bytes=&pack.assets[&a.sha256];
            let img=crate::image_write::persist_in(c,o,storage.as_ref().ok_or_else(||bad("File storage unavailable"))?,&a.name,bytes,crate::image_write::inspect(bytes)?)?;
            crate::image_write::attach_input_as(c,o,o,"item",id,&json!([{"id":img["id"],"alt":a.description}]),agent)?;
        }}
        if plan.options.files{for a in &x.files{
            if let Some(p)=progress{p.check()?;p.detail("file",&a.name);}
            let u=crate::item_files::prepare(a.name.clone(),pack.assets[&a.sha256].clone())?;
            let v=crate::item_files::persist(c,o,id,storage.as_ref().ok_or_else(||bad("File storage unavailable"))?,u,agent)?;
            let fid=v["data"]["id"].as_i64().ok_or(ApiError::Internal)?;
            if v["attached"]==true{c.execute("UPDATE item_file SET description=?1 WHERE id=?2 AND item_id=?3",params![a.description,fid,id])?;}
        }}
        let vendor=data_packs::catalog_ref(&catalog,"vendor",&if plan.options.vendor{x.vendor.clone()}else{None})?;
        crate::item_pack_pending::enqueue(c,o,id,vendor,choice.index,failures)?;
        saved.insert(choice.index,id);
        ids.push(id);
        if let Some(p)=progress{p.set("saving",ids.len(),plan.choices.len(),Some(&x.title));}
    }
    save_matches(c,o,&plan.match_changes)?;
    if let Some(p)=progress{p.begin_commit()?;}
    Ok(json!({"created":ids.len()-merged,"merged":merged,"ids":ids}))
}
pub(crate) async fn import_payload(mut m:Multipart)->Result<(Pack,Selection)>{
    let mut bytes=None;let mut selection=None;
    while let Some(field)=m.next_field().await.map_err(|_|bad("Invalid import request"))?{
        match field.name(){
            Some("archive") if bytes.is_none()=>{bytes=Some(field.bytes().await.map_err(|_|bad("Invalid archive upload"))?);},
            Some("selection") if selection.is_none()=>{let b=field.bytes().await.map_err(|_|bad("Invalid selection"))?;if b.len()>MAX_JSON{return Err(bad("Selection too large"))}selection=Some(serde_json::from_slice::<Selection>(&b).map_err(|_|bad("Invalid selection"))?);},
            _=>return Err(bad("Unexpected import field")),
        }
    }
    Ok((decode(bytes.ok_or_else(||bad("Missing archive"))?).await?,selection.ok_or_else(||bad("Missing selection"))?))
}
async fn export(auth::Scoped(a):auth::Scoped,r:Option<Extension<crate::system::Runtime>>,Json(p):Json<Export>)->Result<Response>{
    let storage=media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0));
    let Json(v)=a.read(move|c,o|Ok(json!(export_source(c,o,&p)?))).await?;
    let source=serde_json::from_value(v).map_err(|_|ApiError::Internal)?;
    tokio::task::spawn_blocking(move||download(source,storage)).await.map_err(|_|ApiError::Internal)?
}
async fn inspect(auth::Scoped(a):auth::Scoped,body:Bytes)->Result<Json<Value>>{
    let p=decode(body).await?;
    a.read(move|c,o|{
        let catalog=data_packs::catalog_rows(c,o)?;
        let mut value=preview(&p,&data_packs::index(data_packs::sqlite_rows(c,o)?)?,&catalog);
        value["duplicates"]=sqlite_duplicates(c,o,&p,&catalog)?;
        value["saved_matches"]=saved_suggestions(&p,&catalog,&saved_rows(c,o)?);Ok(value)
    }).await
}
async fn import(auth::Scoped(a):auth::Scoped,r:Option<Extension<crate::system::Runtime>>,h:HeaderMap,m:Multipart)->Result<Json<Value>>{
    let job=crate::item_pack_remote::Job::start(a.owner,a.request_token.clone(),&h)?;
    let(mut p,s)=tokio::select!{
        biased;
        _=job.progress.cancelled()=>return Err(bad("Import cancelled")),
        result=import_payload(m)=>result?,
    };
    let warnings=crate::item_pack_remote::prepare(&mut p,&s,&job.progress).await?;
    job.progress.set("catalog",0,0,None);
    let storage=media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0));let agent=auth::agent(&h);
    let progress=job.progress.clone();
    let summary=crate::item_pack_remote::warning_summary(&warnings);
    let mut result=writes::run(a,move|c,o|apply_progress(c,o,p,s,storage,&agent,Some(&progress),&warnings)).await?;
    result["warnings"]=summary;Ok(Json(result))
}
async fn progress(axum::extract::State(a):axum::extract::State<App>,h:HeaderMap,axum::extract::Path(id):axum::extract::Path<String>)->Result<Json<Value>>{
    Ok(Json(crate::item_pack_remote::status(a.owner,id,&h)?))
}
async fn cancel(axum::extract::State(a):axum::extract::State<App>,h:HeaderMap,axum::extract::Path(id):axum::extract::Path<String>)->Result<Json<Value>>{
    Ok(Json(crate::item_pack_remote::cancel(a.owner,id,&h)?))
}
pub(crate) fn routes()->Router<App>{
    Router::new().merge(crate::item_pack_pending::routes()).route("/item-packs/export",post(export))
        .route("/item-packs/progress/{id}",axum::routing::get(progress))
        .route("/item-packs/cancel/{id}",post(cancel))
        .route("/item-packs/preview",post(inspect).layer(DefaultBodyLimit::max(MAX_BYTES)))
        .route("/item-packs/import",post(import).layer(DefaultBodyLimit::max(MAX_BYTES+MAX_JSON+1024*1024)))
}
#[cfg(test)]
mod tests{
    use super::*;



    #[test]fn internal_duplicate_targets_must_precede_selected_rows(){
        let items:Vec<Item>=serde_json::from_value(json!([{"title":"Same item"},{"title":"Same item"}])).unwrap();
        let pack=Pack{items,catalog:vec![],assets:BTreeMap::new()};
        let preview=archive_duplicates(&pack);
        assert!(preview[0].is_empty());
        assert_eq!(preview[1][0]["recommended"],true);
        let sel=|pairs:BTreeMap<usize,i64>,selected:Vec<usize>|Selection{options:Options::default(),selected:selected.into_iter().map(|index|Choice{index,category_path:vec![]}).collect(),create_categories:false,download_remote:false,skip_unavailable:false,catalog_matches:vec![],remember_matches:false,duplicates:pairs,conflict_values:BTreeMap::new()};
        assert!(plan(&pack,sel(BTreeMap::from([(0,-2)]),vec![0,1]),&BTreeMap::new(),&BTreeMap::new()).is_err());
        assert!(plan(&pack,sel(BTreeMap::from([(1,-1)]),vec![1]),&BTreeMap::new(),&BTreeMap::new()).is_err());
        assert!(plan(&pack,sel(BTreeMap::from([(1,i64::MIN)]),vec![0,1]),&BTreeMap::new(),&BTreeMap::new()).is_err());
    }
    #[test]fn internal_duplicates_merge_and_resolve_values(){
        let mut c=crate::tests::fixture();
        let defs:Vec<CatalogRow>=serde_json::from_value(json!([{"kind":"property","name":"Import voltage","detail":"string"},{"kind":"property","name":"Extra info","detail":"string"}])).unwrap();
        let items:Vec<Item>=serde_json::from_value(json!([
            {"title":"Archive-only test component","properties":[{"name":"Import voltage","values":["3"]}]},
            {"title":"Archive-only test component","properties":[{"name":"Import voltage","values":["5"]},{"name":"Extra info","values":["new"]}]}
        ])).unwrap();
        let pack=Pack{items,catalog:defs,assets:BTreeMap::new()};
        let preview=archive_duplicates(&pack);
        assert!(preview[0].is_empty());assert_eq!(preview[1][0]["id"],-1);
        assert_eq!(preview[1][0]["recommended"],false);
        assert_eq!(preview[1][0]["conflicts"][0]["can_replace"],true);
        let sel=Selection{options:Options::default(),selected:vec![Choice{index:1,category_path:vec![]},Choice{index:0,category_path:vec![]}],create_categories:false,download_remote:false,skip_unavailable:false,catalog_matches:vec![],remember_matches:false,duplicates:BTreeMap::from([(1,-1)]),conflict_values:BTreeMap::from([(1,BTreeMap::from([("Import voltage".into(),vec!["3".into()])]))])};
        let tx=c.transaction().unwrap();
        let result=apply(&tx,1,pack,sel,None,"test").unwrap();
        assert_eq!(result["created"],1);assert_eq!(result["merged"],1);assert_eq!(result["ids"][0],result["ids"][1]);
        let id=result["ids"][0].as_i64().unwrap();
        let val:String=tx.query_row("SELECT ip.value FROM item_property ip JOIN property p ON p.id=ip.property_id WHERE ip.item_id=?1 AND p.title='Import voltage'",[id],|r|r.get(0)).unwrap();
        assert_eq!(val,"5");
        assert_eq!(tx.query_row("SELECT count(*) FROM item_property WHERE item_id=?1",[id],|r|r.get::<_,i64>(0)).unwrap(),2);
        tx.commit().unwrap();
    }
    #[test]fn duplicate_similarity_and_conflict_preservation(){
        assert_eq!(duplicate_score("Транзистор BC337-25","транзистор BC337-25"),100);
        assert!(duplicate_score("Транзистор BC337-25","Транзистор BC337-40")<100);
        assert!(duplicate_score("Резистор 10 кОм","Резистор 100 кОм")<100);
        assert!(duplicate_score("Резистор 1000 Ом","Резистор 10000 Ом")<100);
        let c=crate::tests::fixture();
        let detail=crate::item_detail(&c,1,1).unwrap();
        let catalog=data_packs::catalog_rows(&c,1).unwrap();
        let body=json!({"properties":[{"property_id":1,"values":[{"value":"999"}]}]});
        let incoming:Item=serde_json::from_value(json!({"title":"test"})).unwrap();
        assert_eq!(merge_missing_properties(&body,&detail,&catalog,&incoming),json!([]));
    }

    #[test]fn duplicate_import_merges_missing_properties_and_media_without_stock_changes(){
        let mut c=crate::tests::fixture();
        let dir=std::env::temp_dir().join(format!("homestore-item-merge-{}",crate::item_write::fresh_code().unwrap()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage=media::ImageStore::Local(dir.canonicalize().unwrap());
        let title:String=c.query_row("SELECT title FROM item WHERE id=1",[],|r|r.get(0)).unwrap();
        let codes:i64=c.query_row("SELECT count(*) FROM code WHERE item_id=1",[],|r|r.get(0)).unwrap();
        let image=br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><path d="M1 1L15 15"/></svg>"#;
        let pdf=b"%PDF-1.4 fixture document";
        let x:Item=serde_json::from_value(json!({"title":title,"properties":[{"name":"New imported property","values":["new"]}],"images":[{"name":"new.svg","sha256":hash(image)}],"files":[{"name":"new.pdf","sha256":hash(pdf)}]})).unwrap();
        let defs:Vec<CatalogRow>=serde_json::from_value(json!([{"kind":"property","name":"New imported property","detail":"string"}])).unwrap();
        for _ in 0..2{
            let pack=Pack{items:vec![x.clone()],catalog:defs.clone(),assets:BTreeMap::from([(hash(image),image.to_vec()),(hash(pdf),pdf.to_vec())])};
            let sel=Selection{options:Options::default(),selected:vec![Choice{index:0,category_path:vec![]}],create_categories:false,download_remote:false,skip_unavailable:false,catalog_matches:vec![],remember_matches:false,duplicates:BTreeMap::from([(0,1)]),conflict_values:BTreeMap::new()};
            let tx=c.transaction().unwrap();
            let result=apply(&tx,1,pack,sel,Some(storage.clone()),"test").unwrap();
            assert_eq!(result["created"],0);assert_eq!(result["merged"],1);assert_eq!(result["ids"],json!([1]));
            tx.commit().unwrap();
        }
        assert_eq!(c.query_row("SELECT quantity FROM item WHERE id=1",[],|r|r.get::<_,i64>(0)).unwrap(),12);
        assert_eq!(c.query_row("SELECT count(*) FROM code WHERE item_id=1",[],|r|r.get::<_,i64>(0)).unwrap(),codes);
        assert_eq!(c.query_row("SELECT count(*) FROM item_property WHERE item_id=1",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        assert_eq!(c.query_row("SELECT count(*) FROM image_m2m_item WHERE item_id=1",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        assert_eq!(c.query_row("SELECT count(*) FROM item_file WHERE item_id=1",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]fn archive_roundtrip_and_group_destination(){
        let mut c=crate::tests::fixture();
        let x=Item{title:"BC547".into(),title_print:None,category_path:vec!["Electronics".into(),"Transistors".into()],vendor:None,vendor_logo:None,properties:vec![],images:vec![],files:vec![]};
        let source=Source{items:vec![x.clone(),Item{title:"BC557".into(),..x}],catalog:vec![],keys:BTreeMap::new()};
        let p=decode_inner(&encode(source,None).unwrap()).unwrap();assert_eq!(p.items.len(),2);
        let sel=Selection{options:Options::default(),selected:vec![Choice{index:0,category_path:vec!["Radio parts".into()]},Choice{index:1,category_path:vec!["Other".into()]}],create_categories:true,download_remote:false,skip_unavailable:false,catalog_matches:vec![],remember_matches:false,duplicates:BTreeMap::new(),conflict_values:BTreeMap::new()};
        let tx=c.transaction().unwrap();
        let result=apply(&tx,1,p,sel,None,"test").unwrap();assert_eq!(result["created"],2);tx.commit().unwrap();
        assert_eq!(c.query_row("SELECT c.title FROM item i JOIN category c ON c.id=i.category_id WHERE i.title='BC547'",[],|r|r.get::<_,String>(0)).unwrap(),"Radio parts");
        assert_eq!(c.query_row("SELECT quantity FROM item WHERE title='BC547'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert!(decode_inner(b"not zip").is_err());
    }
    #[test]fn selected_media_and_properties_roundtrip_without_stock_or_original_codes(){
        let mut c=crate::tests::fixture();
        let dir=std::env::temp_dir().join(format!("homestore-item-pack-{}",crate::item_write::fresh_code().unwrap()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage=media::ImageStore::Local(dir.canonicalize().unwrap());
        let img=br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><path d="M1 1L15 15"/></svg>"#;
        let img_row=crate::image_write::persist_in(&c,1,&storage,"component.svg",img,crate::image_write::inspect(img).unwrap()).unwrap();
        crate::image_write::attach_input_as(&c,1,1,"item",1,&json!([{"id":img_row["id"],"alt":"Component"}]),"test").unwrap();
        let pdf=b"%PDF-1.4 fixture document";
        let upload=crate::item_files::prepare("datasheet.pdf".into(),pdf.to_vec()).unwrap();
        let file=crate::item_files::persist(&c,1,1,&storage,upload,"test").unwrap();
        c.execute("UPDATE item_file SET description='Datasheet' WHERE id=?1",[file["data"]["id"].as_i64().unwrap()]).unwrap();
        let source=export_source(&c,1,&Export{ids:vec![1],options:Options::default()}).unwrap();
        let bytes=encode(source,Some(storage.clone())).unwrap();
        let pack=decode_inner(&bytes).unwrap();
        assert_eq!(pack.items[0].images.len(),1);
        assert_eq!(pack.items[0].files.len(),1);
        assert_eq!(pack.items[0].properties[0].values,vec!["10".to_owned()]);
        assert_eq!(pack.assets[&hash(pdf)],pdf);
        assert_eq!(pack.assets[&hash(img)],img);
        let sel=Selection{options:Options::default(),selected:vec![Choice{index:0,category_path:vec!["Imported".into()]}],create_categories:true,download_remote:false,skip_unavailable:false,catalog_matches:vec![],remember_matches:false,duplicates:BTreeMap::new(),conflict_values:BTreeMap::new()};
        let tx=c.transaction().unwrap();
        let result=apply(&tx,1,pack,sel,Some(storage.clone()),"test").unwrap();
        let id=result["ids"][0].as_i64().unwrap();
        tx.commit().unwrap();
        assert_ne!(id,1);
        assert_eq!(c.query_row("SELECT quantity FROM item WHERE id=?1",[id],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert_eq!(c.query_row("SELECT quantity FROM item WHERE id=1",[],|r|r.get::<_,i64>(0)).unwrap(),12);
        assert_eq!(c.query_row("SELECT count(*) FROM image_m2m_item WHERE item_id=?1",[id],|r|r.get::<_,i64>(0)).unwrap(),1);
        assert_eq!(c.query_row("SELECT description FROM item_file WHERE item_id=?1",[id],|r|r.get::<_,String>(0)).unwrap(),"Datasheet");
        assert_eq!(c.query_row("SELECT count(*) FROM item_property WHERE item_id=?1",[id],|r|r.get::<_,i64>(0)).unwrap(),1);
        assert_eq!(c.query_row("SELECT count(*) FROM code a JOIN code b ON a.code=b.code WHERE a.item_id=?1 AND b.item_id=1",[id],|r|r.get::<_,i64>(0)).unwrap(),0);
        let mut opt=Options::default();opt.files=false;opt.images=false;opt.properties=false;opt.vendor=false;opt.categories=false;
        let source=export_source(&c,1,&Export{ids:vec![1],options:opt.clone()}).unwrap();
        let pack=decode_inner(&encode(source,None).unwrap()).unwrap();
        assert!(pack.assets.is_empty()&&pack.catalog.is_empty());
        assert!(pack.items[0].category_path.is_empty()&&pack.items[0].properties.is_empty());
        let pack=decode_inner(&bytes).unwrap();
        let tx=c.transaction().unwrap();
        let skipped=apply(&tx,1,pack,Selection{options:opt,selected:vec![Choice{index:0,category_path:vec![]}],create_categories:false,download_remote:false,skip_unavailable:false,catalog_matches:vec![],remember_matches:false,duplicates:BTreeMap::new(),conflict_values:BTreeMap::new()},None,"test").unwrap()["ids"][0].as_i64().unwrap();
        tx.commit().unwrap();
        assert_eq!(c.query_row("SELECT count(*) FROM item_file WHERE item_id=?1",[skipped],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert_eq!(c.query_row("SELECT count(*) FROM image_m2m_item WHERE item_id=?1",[skipped],|r|r.get::<_,i64>(0)).unwrap(),0);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]fn catalog_conflicts_are_non_destructive_and_manufacturer_logo_roundtrips(){
        let mut c=crate::tests::fixture();
        c.execute("INSERT INTO unit(id,user_id,title_short,title_full) VALUES(99,1,'В','вольт')",[]).unwrap();
        c.execute("INSERT INTO vendor(id,user_id,title,description) VALUES(99,1,'International Rectifier','Existing local description')",[]).unwrap();
        let dir=std::env::temp_dir().join(format!("homestore-item-pack-merge-{}",crate::item_write::fresh_code().unwrap()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage=media::ImageStore::Local(dir.canonicalize().unwrap());
        let img=br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><path d="M1 1L15 15"/></svg>"#;
        let h=hash(img);
        let logo=Asset{sha256:h.clone(),name:"logo.svg".into(),description:None,url:None};
        let item=Item{title:"Imported MOSFET".into(),title_print:None,category_path:vec!["Electronics".into(),"MOSFET".into()],vendor:Some("International Rectifier".into()),vendor_logo:Some(logo),properties:vec![Property{name:"Объём".into(),values:vec!["55".into()]}],images:vec![],files:vec![]};
        let defs:Vec<CatalogRow>=serde_json::from_value(json!([
            {"kind":"unit","name":"В","detail":"Вольт"},
            {"kind":"vendor","name":"International Rectifier","detail":"Archive description"},
            {"kind":"property","name":"Объём","detail":"int","unit":"В"}
        ])).unwrap();
        let make_pack=||Pack{items:vec![item.clone()],catalog:defs.clone(),assets:BTreeMap::from([(h.clone(),img.to_vec())])};
        let make_sel=||Selection{options:Options::default(),selected:vec![Choice{index:0,category_path:item.category_path.clone()}],create_categories:true,download_remote:false,skip_unavailable:false,catalog_matches:vec![],remember_matches:false,duplicates:BTreeMap::new(),conflict_values:BTreeMap::new()};
        let initial=data_packs::catalog_rows(&c,1).unwrap();
        let preview=preview(&make_pack(),&data_packs::index(data_packs::sqlite_rows(&c,1).unwrap()).unwrap(),&initial);
        assert_eq!(preview["catalog"]["conflict"],0);
        assert_eq!(preview["catalog"]["renamed"],1);
        for _ in 0..2{
            let tx=c.transaction().unwrap();
            let result=apply(&tx,1,make_pack(),make_sel(),Some(storage.clone()),"test").unwrap();
            let id=result["ids"][0].as_i64().unwrap();
            tx.commit().unwrap();
            let def=c.query_row("SELECT p.title,p.type,p.unit_id FROM item_property ip JOIN property p ON p.id=ip.property_id WHERE ip.item_id=?1",[id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?))).unwrap();
            assert_eq!(def,("Объём [import]".into(),"int".into(),99));
            let source=export_source(&c,1,&Export{ids:vec![id],options:Options::default()}).unwrap();
            let pack=decode_inner(&encode(source,Some(storage.clone())).unwrap()).unwrap();
            assert_eq!(pack.items[0].vendor_logo.as_ref().unwrap().sha256,h);
            assert_eq!(pack.catalog.iter().find(|r|r.kind=="vendor").unwrap().detail.as_deref(),Some("Existing local description"));
        }
        assert_eq!(c.query_row("SELECT count(*) FROM property WHERE title='Объём [import]'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        assert_eq!(c.query_row("SELECT type FROM property WHERE id=1",[],|r|r.get::<_,String>(0)).unwrap(),"float");
        assert_eq!(c.query_row("SELECT title_full FROM unit WHERE id=99",[],|r|r.get::<_,String>(0)).unwrap(),"вольт");
        assert_eq!(c.query_row("SELECT description FROM vendor WHERE id=99",[],|r|r.get::<_,String>(0)).unwrap(),"Existing local description");
        assert!(c.query_row("SELECT logo_id FROM vendor WHERE id=99",[],|r|r.get::<_,Option<i64>>(0)).unwrap().is_some());
        assert_eq!(c.query_row("SELECT count(*) FROM category WHERE user_id=1 AND title='MOSFET'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        std::fs::remove_dir_all(dir).unwrap();
    }


    #[test]fn imported_package_dictionary_with_different_title_reuses_local_property(){
        let mut c=crate::tests::fixture();
        c.execute("INSERT INTO dictionary(id,user_id,title) VALUES(99,1,'Корпус электронных компонентов')",[]).unwrap();
        c.execute("INSERT INTO dictionary_value(id,dictionary_id,title) VALUES(99,99,'TO-92')",[]).unwrap();
        c.execute("INSERT INTO property(id,user_id,title,type,dictionary_id) VALUES(99,1,'Корпус','dictionary',99)",[]).unwrap();
        c.execute("INSERT INTO property(id,user_id,title,type) VALUES(100,1,'Корпус [import]','string')",[]).unwrap();
        let defs:Vec<CatalogRow>=serde_json::from_value(json!([
            {"kind":"dictionary","name":"Корпуса"},
            {"kind":"dictionary_value","name":"to-92","dictionary":"Корпуса"},
            {"kind":"dictionary_value","name":"TO-247","dictionary":"Корпуса"},
            {"kind":"property","name":"Корпус","detail":"dictionary","dictionary":"Корпуса"}
        ])).unwrap();
        let pack=Pack{items:vec![
            serde_json::from_value(json!({"title":"BJT test","properties":[{"name":"Корпус","values":["to-92"]}]})).unwrap(),
            serde_json::from_value(json!({"title":"MOSFET test","properties":[{"name":"Корпус","values":["TO-247"]}]})).unwrap()
        ],catalog:defs,assets:BTreeMap::new()};
        let preview=preview(&pack,&BTreeMap::new(),&data_packs::catalog_rows(&c,1).unwrap());
        assert_eq!(preview["catalog"]["renamed"],0);
        let sel=Selection{options:Options::default(),selected:vec![Choice{index:0,category_path:vec![]},Choice{index:1,category_path:vec![]}],create_categories:false,download_remote:false,skip_unavailable:false,catalog_matches:vec![],remember_matches:false,duplicates:BTreeMap::new(),conflict_values:BTreeMap::new()};
        let tx=c.transaction().unwrap();
        let result=apply(&tx,1,pack,sel,None,"test").unwrap();
        let id=result["ids"][0].as_i64().unwrap();
        assert_eq!(tx.query_row("SELECT dictionary_value_id FROM item_property WHERE item_id=?1 AND property_id=99",[id],|r|r.get::<_,i64>(0)).unwrap(),99);
        tx.commit().unwrap();
        assert_eq!(c.query_row("SELECT count(*) FROM property WHERE title LIKE 'Корпус%'",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        assert_eq!(c.query_row("SELECT count(*) FROM dictionary WHERE title='Корпуса'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert_eq!(c.query_row("SELECT count(*) FROM dictionary_value WHERE dictionary_id=99",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    }
    #[test]fn imported_text_package_reuses_local_dictionary_and_creates_only_missing_values(){
        let mut c=crate::tests::fixture();
        c.execute("INSERT INTO dictionary(id,user_id,title) VALUES(99,1,'Корпус электронных компонентов')",[]).unwrap();
        c.execute("INSERT INTO dictionary_value(id,dictionary_id,title) VALUES(99,99,'TO-220')",[]).unwrap();
        c.execute("INSERT INTO property(id,user_id,title,type,dictionary_id) VALUES(99,1,'Корпус','dictionary',99)",[]).unwrap();
        let defs:Vec<CatalogRow>=serde_json::from_value(json!([{"kind":"property","name":"Корпус","detail":"string"}])).unwrap();
        let make_pack=||Pack{items:vec![
            serde_json::from_value(json!({"title":"MOSFET A","properties":[{"name":"Корпус","values":["to-220"]}]})).unwrap(),
            serde_json::from_value(json!({"title":"MOSFET B","properties":[{"name":"Корпус","values":["TO-247"]}]})).unwrap()
        ],catalog:defs.clone(),assets:BTreeMap::new()};
        let make_sel=||Selection{options:Options::default(),selected:vec![Choice{index:0,category_path:vec![]},Choice{index:1,category_path:vec![]}],create_categories:false,download_remote:false,skip_unavailable:false,catalog_matches:vec![],remember_matches:false,duplicates:BTreeMap::new(),conflict_values:BTreeMap::new()};
        let catalog=data_packs::catalog_rows(&c,1).unwrap();
        let preview=preview(&make_pack(),&BTreeMap::new(),&catalog);
        assert_eq!(preview["catalog"]["renamed"],0);
        assert_eq!(preview["catalog"]["entries"][0]["dictionary_conversion"],true);
        for _ in 0..2{
            let tx=c.transaction().unwrap();
            let result=apply(&tx,1,make_pack(),make_sel(),None,"test").unwrap();
            let ids=result["ids"].as_array().unwrap().iter().map(|id|id.as_i64().unwrap()).collect();
            tx.commit().unwrap();
            let source=export_source(&c,1,&Export{ids,options:Options::default()}).unwrap();
            assert!(source.catalog.iter().any(|r|r.kind=="property"&&r.name=="Корпус"&&r.detail.as_deref()==Some("dictionary")));
            assert!(source.items.iter().any(|i|i.properties[0].values==vec!["TO-220".to_owned()]));
            assert!(source.items.iter().any(|i|i.properties[0].values==vec!["TO-247".to_owned()]));
        }
        assert_eq!(c.query_row("SELECT count(*) FROM property WHERE user_id=1 AND title LIKE 'Корпус%'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        assert_eq!(c.query_row("SELECT count(*) FROM dictionary_value WHERE dictionary_id=99",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    }

    #[test]fn external_references_and_shared_catalog_roundtrip_without_network(){
        let x:Item=serde_json::from_value(json!({"title":"Remote test","vendor":"Acme","images":[{"name":"part.jpg","url":"https://example.com/part.jpg"}],"vendor_logo":{"name":"logo.png","url":"https://example.com/logo.png"}})).unwrap();
        let defs:Vec<CatalogRow>=serde_json::from_value(json!([{"kind":"vendor","name":"Acme"}])).unwrap();
        let source=Source{items:vec![x.clone(),Item{title:"Second".into(),..x}],catalog:defs,keys:BTreeMap::new()};
        let bytes=encode(source,None).unwrap();
        let mut zip=ZipArchive::new(Cursor::new(&bytes[..])).unwrap();
        assert_eq!(zip.len(),4);
        assert!(zip.by_name("data/catalog.json").is_ok());
        let p=decode_inner(&bytes).unwrap();
        assert!(p.assets.is_empty());
        assert_eq!(p.items[0].images[0].url.as_deref(),Some("https://example.com/part.jpg"));
        assert_eq!(p.items[1].vendor_logo.as_ref().unwrap().url.as_deref(),Some("https://example.com/logo.png"));
        let c=crate::tests::fixture();
        let mut defs=p.catalog.clone();defs[0].name="ACME".into();
        let existing=BTreeMap::from([(vec!["vendor".into(),"Acme".into()],(100,p.catalog[0].clone()))]);
        let (new,aliases,_)=reconcile_with(&defs,&existing,&BTreeMap::new()).unwrap();
        assert!(new.is_empty());assert_eq!(aliases[&vec!["vendor".into(),"ACME".into()]],vec!["vendor","Acme"]);
        drop(c);
    }

    #[test]fn explicit_manufacturer_and_property_mapping_reuses_existing_rows(){
        let rows:Vec<CatalogRow>=serde_json::from_value(json!([
            {"kind":"vendor","name":"International Rectifier"},
            {"kind":"property","name":"VDS","detail":"int","unit":"V"}
        ])).unwrap();
        let target:Vec<CatalogRow>=serde_json::from_value(json!([
            {"kind":"vendor","name":"IR"},
            {"kind":"property","name":"Drain voltage","detail":"int","unit":"V"},
            {"kind":"property","name":"Current","detail":"int","unit":"A"}
        ])).unwrap();
        let existing:CatalogIndex=target.into_iter().enumerate().map(|(i,r)|(r.key(),(i as i64+1,r))).collect();
        let manual=Aliases::from([
            (vec!["vendor".into(),"International Rectifier".into()],vec!["vendor".into(),"IR".into()]),
            (vec!["property".into(),"VDS".into()],vec!["property".into(),"Drain voltage".into()])
        ]);
        let(new,aliases,_)=reconcile_with(&rows,&existing,&manual).unwrap();
        assert!(new.is_empty());assert_eq!(aliases,manual);
        let mut incompatible=manual;incompatible.insert(vec!["property".into(),"VDS".into()],vec!["property".into(),"Current".into()]);
        assert!(reconcile_with(&rows,&existing,&incompatible).is_err());
    }

    #[test]fn remembered_matches_use_ids_and_respect_semantic_constraints(){
        let c=crate::tests::fixture();
        let rows:Vec<CatalogRow>=serde_json::from_value(json!([
            {"kind":"vendor","name":"International Rectifier"},
            {"kind":"property","name":"VDS","detail":"int","unit":"V"}
        ])).unwrap();
        let target:Vec<CatalogRow>=serde_json::from_value(json!([
            {"kind":"vendor","name":"IR"},
            {"kind":"property","name":"Drain voltage","detail":"int","unit":"V"}
        ])).unwrap();
        let catalog:CatalogIndex=target.into_iter().enumerate().map(|(i,r)|(r.key(),(i as i64+1,r))).collect();
        let changes=rows.iter().enumerate().map(|(i,r)|(r.kind.clone(),match_key(r),Some(i as i64+1))).collect();
        save_matches(&c,1,&changes).unwrap();
        let mut pack=Pack{items:vec![],catalog:rows,assets:BTreeMap::new()};
        let saved=saved_rows(&c,1).unwrap();
        assert_eq!(saved_suggestions(&pack,&catalog,&saved).as_array().unwrap().len(),2);
        assert!(saved_rows(&c,2).unwrap().is_empty());
        pack.catalog[1].unit=Some("A".into());
        assert_eq!(saved_suggestions(&pack,&catalog,&saved).as_array().unwrap().len(),1);
        save_matches(&c,1,&vec![("vendor".into(),match_key(&pack.catalog[0]),None)]).unwrap();
        assert_eq!(saved_suggestions(&pack,&catalog,&saved_rows(&c,1).unwrap()).as_array().unwrap().len(),0);
    }

    #[test]fn exchange_uses_full_product_title_for_printing(){
        let c=crate::tests::fixture();
        c.execute("UPDATE item SET title='Transistor IRFZ44N',title_print='IRFZ44N' WHERE id=1",[]).unwrap();
        let mut source=export_source(&c,1,&Export{ids:vec![1],options:Options{categories:false,properties:false,vendor:false,images:false,files:false}}).unwrap();
        assert!(source.items[0].title_print.is_none());
        assert!(serde_json::to_value(&source.items[0]).unwrap().get("title_print").is_none());
        source.items[0].title_print=Some("IRFZ44N".into());
        let body=item_body(&source.items[0],&Choice{index:0,category_path:vec![]},&Options::default(),&BTreeMap::new(),&BTreeMap::new()).unwrap();
        assert_eq!(body["title"],"Transistor IRFZ44N");assert!(body["title_print"].is_null());
    }

    #[test]fn preview_marks_only_ambiguous_rows_as_conflicting(){
        let rows:Vec<CatalogRow>=serde_json::from_value(json!([
            {"kind":"vendor","name":"AcME"},
            {"kind":"property","name":"Voltage","detail":"int","unit":"V"}
        ])).unwrap();
        let local:Vec<CatalogRow>=serde_json::from_value(json!([
            {"kind":"vendor","name":"Acme"},
            {"kind":"vendor","name":"ACME"},
            {"kind":"property","name":"Voltage","detail":"int","unit":"V","group":"Other"}
        ])).unwrap();
        let catalog:CatalogIndex=local.into_iter().enumerate().map(|(i,r)|(r.key(),(i as i64+1,r))).collect();
        let(_,_,plan)=reconcile_inner(&rows,&catalog,&BTreeMap::new(),true).unwrap();
        assert_eq!(plan["conflict"],1);assert_eq!(plan["match"],1);
        assert!(reconcile_with(&rows,&catalog,&BTreeMap::new()).is_err());
    }

}
