//! Stream v1 JSON tables without changing the existing ZIP format.
//! Each row is bounded, and the same strict parser is used for preflight
//! validation and transactional restore. Field order within the JSON object
//! is immaterial.
use super::{bad,io,zip,ident,qi,json_bytes,revoke,columns,Table,Result,MAX_ARCHIVE};
use rusqlite::{Connection,types::ValueRef};
use serde::de::{self,DeserializeSeed,Visitor,MapAccess,SeqAccess};
use std::{cell::Cell,collections::BTreeSet,fmt,io::{Read,Write,Seek,BufReader}};
use zip::{ZipWriter,ZipArchive,write::SimpleFileOptions,CompressionMethod};
const MAX_ROW:usize=16*1024*1024;
const MAX_STREAM_TABLE:usize=1_000_000_000;
pub(super) fn write_table<W:Write+Seek>(c:&Connection,t:&str,now:&str,z:&mut ZipWriter<W>,total:&mut usize,checkpoint:&mut impl FnMut()->Result<()>)->Result<()>{
    let cols=columns(c,t)?.into_iter().map(|(n,_)|n).collect::<Vec<_>>();
    let meta=Table{columns:cols,rows:Vec::new()};
    let sql=format!("SELECT {} FROM {} ORDER BY id",meta.columns.iter().map(|n|qi(n)).collect::<Vec<_>>().join(","),qi(t));
    let mut stmt=c.prepare(&sql)?;
    let mut rows=stmt.query([])?;
    zip(z.start_file(format!("data/{t}.json"),SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).unix_permissions(0o600)))?;
    let mut table_size=0usize;
    let mut append=|b:&[u8]|->Result<()>{
        table_size=table_size.saturating_add(b.len());
        *total=total.saturating_add(b.len());
        if table_size>MAX_STREAM_TABLE||*total>MAX_ARCHIVE{return Err(bad("Превышен лимит таблицы 1 ГБ или архива 4 ГБ"))}
        io(z.write_all(b))
    };
    append(b"{\"columns\":")?;
    append(&json_bytes(&meta.columns)?)?;
    append(b",\"rows\":[")?;
    let mut count=0usize;
    while let Some(r)=rows.next()?{
        let mut row=Vec::with_capacity(meta.columns.len());
        for i in 0..meta.columns.len(){
            let v=match r.get_ref(i)?{
                ValueRef::Null=>None,
                ValueRef::Integer(n)=>Some(n.to_string()),
                ValueRef::Real(n) if n.is_finite()=>Some(n.to_string()),
                ValueRef::Text(s)=>{
                    if s.len()>MAX_ROW{return Err(bad("Поле таблицы слишком велико"))}
                    Some(std::str::from_utf8(s).map_err(|_|bad("Некорректный UTF-8"))?.to_owned())
                },
                _=>return Err(bad("Неподдерживаемое значение в таблице"))
            };
            row.push(v);
        }
        if t=="user_token"{revoke(&meta,&mut row,now)?;}
        let data=json_bytes(&row)?;
        if data.len()>MAX_ROW-1024{return Err(bad("Строка таблицы слишком велика"))}
        if count>0{append(b",")?;}
        append(&data)?;
        count+=1;
        if count%4096==0{checkpoint()?;}
    }
    append(b"]}")?;
    Ok(())
}
// serde_json's reader is byte-oriented. Buffer the decompressor underneath,
// but impose a byte budget above the buffer between individual JSON rows.
struct Budget<'a,R>{inner:R,left:&'a Cell<usize>}
impl<R:Read> Read for Budget<'_,R>{
    fn read(&mut self,out:&mut [u8])->std::io::Result<usize>{
        if out.is_empty(){return Ok(0)}
        let left=self.left.get();
        if left==0{return Err(std::io::Error::other("JSON row exceeds byte limit"))}
        let count=out.len().min(left);
        let n=self.inner.read(&mut out[..count])?;
        self.left.set(left-n);Ok(n)
    }
}
struct RowSeed<'a,F>{row:&'a mut F,width:&'a mut Option<usize>,budget:&'a Cell<usize>,failure:&'a mut Option<crate::ApiError>}
impl<'de,F:FnMut(Vec<Option<String>>)->Result<()>> DeserializeSeed<'de> for RowSeed<'_,F>{
    type Value=();
    fn deserialize<D:de::Deserializer<'de>>(self,d:D)->std::result::Result<(),D::Error>{d.deserialize_seq(self)}
}
impl<'de,F:FnMut(Vec<Option<String>>)->Result<()>> Visitor<'de> for RowSeed<'_,F>{
    type Value=();
    fn expecting(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str("array of table rows")}
    fn visit_seq<A:SeqAccess<'de>>(self,mut a:A)->std::result::Result<(),A::Error>{
        loop{
            self.budget.set(MAX_ROW);
            let Some(row)=a.next_element::<Vec<Option<String>>>()? else{break};
            if row.len()>256||self.width.is_some_and(|n|n!=row.len()){return Err(de::Error::custom("invalid row width"))}
            *self.width=Some(row.len());
            if let Err(e)=(self.row)(row){*self.failure=Some(e);return Err(de::Error::custom("row callback failed"))}
        }
        self.budget.set(MAX_ROW);
        Ok(())
    }
}
struct TableSeed<'a,F>{row:&'a mut F,budget:&'a Cell<usize>,failure:&'a mut Option<crate::ApiError>}
impl<'de,F:FnMut(Vec<Option<String>>)->Result<()>> DeserializeSeed<'de> for TableSeed<'_,F>{
    type Value=Vec<String>;
    fn deserialize<D:de::Deserializer<'de>>(self,d:D)->std::result::Result<Self::Value,D::Error>{d.deserialize_map(self)}
}
impl<'de,F:FnMut(Vec<Option<String>>)->Result<()>> Visitor<'de> for TableSeed<'_,F>{
    type Value=Vec<String>;
    fn expecting(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{f.write_str("table with columns and rows")}
    fn visit_map<A:MapAccess<'de>>(self,mut a:A)->std::result::Result<Self::Value,A::Error>{
        let mut cols:Option<Vec<String>>=None;
        let mut rows=false;
        let mut width=None;
        while let Some(key)=a.next_key::<String>()?{
            self.budget.set(MAX_ROW);
            match key.as_str(){
                "columns" if cols.is_none()=>{cols=Some(a.next_value()?);},
                "rows" if !rows=>{
                    a.next_value_seed(RowSeed{row:&mut *self.row,width:&mut width,budget:self.budget,failure:&mut *self.failure})?;
                    rows=true;
                },
                _=>return Err(de::Error::custom("unknown or duplicate table field")),
            }
        }
        let cols=cols.ok_or_else(||de::Error::custom("missing columns"))?;
        if !rows||cols.len()>256||width.is_some_and(|n|n!=cols.len())||
            cols.iter().collect::<BTreeSet<_>>().len()!=cols.len()||
            !cols.iter().any(|c|c=="id")||cols.iter().any(|c|!ident(c)){
            return Err(de::Error::custom("invalid table structure"))
        }
        Ok(cols)
    }
}
pub(super) fn scan_table<R:Read+Seek>(z:&mut ZipArchive<R>,name:&str,mut row:impl FnMut(Vec<Option<String>>)->Result<()>)->Result<Vec<String>>{
    let f=zip(z.by_name(name))?;
    if f.size()>MAX_STREAM_TABLE as u64{return Err(bad("Таблица превышает 1 ГБ"))}
    let budget=Cell::new(MAX_ROW);
    let mut failure=None;
    let input=Budget{inner:BufReader::new(f.take(MAX_STREAM_TABLE as u64+1)),left:&budget};
    let mut d=serde_json::Deserializer::from_reader(input);
    let parsed=TableSeed{row:&mut row,budget:&budget,failure:&mut failure}.deserialize(&mut d);
    if let Some(e)=failure{return Err(e)}
    let columns=parsed.map_err(|_|bad("Некорректный JSON или слишком большая строка таблицы архива"))?;
    d.end().map_err(|_|bad("Некорректный конец JSON таблицы"))?;
    Ok(columns)
}
