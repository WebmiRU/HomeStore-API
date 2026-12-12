//! Portable category data packs. Deliberately separate from destructive backup restore.
use crate::{ApiError,ApiResult,App,auth::{self,Scoped},writes};
use axum::{Router,Json,body::Bytes,extract::DefaultBodyLimit,http::HeaderMap,response::{Response,IntoResponse},routing::{get,post}};
use rusqlite::{Connection,params};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},io::{Cursor,Read,Write}};
use zip::{ZipArchive,ZipWriter,write::SimpleFileOptions,CompressionMethod};
pub(crate) const MAX_BYTES:usize=4*1024*1024;
const MAX_ROWS:usize=2000;
const MAX_DEPTH:usize=32;
const FORMAT:&str="homestore-data-pack-v1";
const MANIFEST:&str="manifest.json";
const CATEGORIES:&str="data/categories.json";
type Result<T>=std::result::Result<T,ApiError>;
pub(crate) type Rows=Vec<(i64,Option<i64>,String)>;
pub(crate) type Paths=Vec<Vec<String>>;
fn bad(s:&str)->ApiError{ApiError::Validation("pack".into(),s.into())}
#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest{format:String,entities:Vec<String>,category_count:usize}
fn validate(mut paths:Paths)->Result<Paths>{
    if paths.len()>MAX_ROWS{return Err(bad("Too many categories"))}
    for path in &paths{
        if path.is_empty()||path.len()>MAX_DEPTH||path.iter().any(|s|s.is_empty()||s.trim()!=s||s.chars().count()>500||s.chars().any(char::is_control)){
            return Err(bad("Invalid category path"))
        }
    }
    paths.sort_by(|a,b|a.len().cmp(&b.len()).then_with(||a.cmp(b)));
    let set:BTreeSet<_>=paths.iter().cloned().collect();
    if set.len()!=paths.len(){return Err(bad("Duplicate category path"))}
    for p in &paths{if p.len()>1&&!set.contains(&p[..p.len()-1]){return Err(bad("Missing category parent"))}}
    Ok(paths)
}
fn entry(z:&mut ZipArchive<Cursor<&[u8]>>,name:&str,limit:usize)->Result<Vec<u8>>{
    let f=z.by_name(name).map_err(|_|bad("Missing pack entry"))?;
    if !f.is_file()||f.size()>limit as u64{return Err(bad("Invalid pack entry size"))}
    let mut bytes=Vec::new();
    f.take(limit as u64+1).read_to_end(&mut bytes).map_err(|_|bad("Unreadable pack entry"))?;
    if bytes.len()>limit{return Err(bad("Pack entry too large"))}Ok(bytes)
}
pub(crate) fn decode(bytes:&[u8])->Result<Paths>{
    if bytes.len()>MAX_BYTES{return Err(bad("Pack too large"))}
    let mut z=ZipArchive::new(Cursor::new(bytes)).map_err(|_|bad("Invalid ZIP"))?;
    if z.len()!=2{return Err(bad("Unsupported pack entries"))}
    let names:BTreeSet<_>=z.file_names().collect();
    if names!=BTreeSet::from([MANIFEST,CATEGORIES]){return Err(bad("Unsupported pack entries"))}
    let m:Manifest=serde_json::from_slice(&entry(&mut z,MANIFEST,8192)?).map_err(|_|bad("Invalid manifest"))?;
    if m.format!=FORMAT||m.entities!=["categories"]{return Err(bad("Unsupported pack format"))}
    let p:Paths=serde_json::from_slice(&entry(&mut z,CATEGORIES,MAX_BYTES)?).map_err(|_|bad("Invalid category data"))?;
    if p.len()!=m.category_count{return Err(bad("Category count mismatch"))}validate(p)
}
fn encode(paths:Paths)->Result<Vec<u8>>{
    let paths=validate(paths)?;
    let m=Manifest{format:FORMAT.into(),entities:vec!["categories".into()],category_count:paths.len()};
    let raw=serde_json::to_vec(&paths).map_err(|_|ApiError::Internal)?;
    if raw.len()>MAX_BYTES{return Err(bad("Category data too large"))}
    let mut z=ZipWriter::new(Cursor::new(Vec::new()));
    let opt=SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for(name,data)in [(MANIFEST,serde_json::to_vec(&m).map_err(|_|ApiError::Internal)?),(CATEGORIES,raw)]{
        z.start_file(name,opt).map_err(|_|ApiError::Internal)?;
        z.write_all(&data).map_err(|_|ApiError::Internal)?;
    }
    let bytes=z.finish().map_err(|_|ApiError::Internal)?.into_inner();
    if bytes.len()>MAX_BYTES{return Err(bad("Pack too large"))}Ok(bytes)
}
pub(crate) fn download(rows:Rows)->Result<Response>{
    let bytes=encode(index(rows)?.into_keys().collect())?;
    Ok(([("content-type","application/zip"),("content-disposition","attachment; filename=homestore-categories.zip")],bytes).into_response())
}
// Build path indexes from active owner-only rows. IDs are never exported.
pub(crate) fn index(rows:Rows)->Result<BTreeMap<Vec<String>,i64>>{
    let by_id:BTreeMap<_,_>=rows.into_iter().map(|(id,p,t)|(id,(p,t))).collect();
    let mut out=BTreeMap::new();
    for &id in by_id.keys(){
        let mut path=Vec::new();let mut current=Some(id);
        while let Some(n)=current{
            if path.len()>=MAX_DEPTH{return Err(bad("Invalid or too deep category tree"))}
            let (parent,title)=by_id.get(&n).ok_or_else(||bad("Missing category parent in database"))?;
            path.push(title.clone());current=*parent;
        }
        path.reverse();
        if out.insert(path,id).is_some(){return Err(bad("Ambiguous category path in database"))}
    }Ok(out)
}
pub(crate) fn preview(paths:&Paths,existing:&BTreeMap<Vec<String>,i64>)->Value{
    let matched=paths.iter().filter(|p|existing.contains_key(*p)).count();
    json!({"total":paths.len(),"create":paths.len()-matched,"match":matched,
        "entries":paths.iter().map(|p|json!({"path":p,"action":if existing.contains_key(p){"match"}else{"create"}})).collect::<Vec<_>>()})
}
pub(crate) fn sqlite_rows(c:&Connection,o:i64)->Result<Rows>{
    let mut q=c.prepare("SELECT id,parent_id,title FROM category WHERE user_id=?1 AND deleted_at IS NULL ORDER BY id")?;
    let rows=q.query_map([o],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}
fn import(c:&Connection,o:i64,paths:Paths,agent:&str)->ApiResult{
    let mut existing=index(sqlite_rows(c,o)?)?;
    let plan=preview(&paths,&existing);
    for path in paths{
        if existing.contains_key(&path){continue}
        let parent=if path.len()==1{None}else{Some(*existing.get(&path[..path.len()-1]).ok_or(ApiError::Internal)?)};
        let title=path.last().ok_or(ApiError::Internal)?;
        c.execute("INSERT INTO category(user_id,title,parent_id,created_at,updated_at) VALUES(?1,?2,?3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,title,parent])?;
        let id=c.last_insert_rowid();
        writes::audit(c,"category",o,id,"created",json!({"snapshot":{"id":id,"user_id":o,"title":title,"parent_id":parent},"source":"data-pack"}),agent)?;
        existing.insert(path,id);
    }Ok(plan)
}
async fn export(Scoped(a):Scoped)->Result<Response>{
    let rows=a.read(|c,o|Ok(json!(sqlite_rows(c,o)?))).await?;
    let rows:Rows=serde_json::from_value(rows.0).map_err(|_|ApiError::Internal)?;
    download(rows)
}
async fn inspect(Scoped(a):Scoped,body:Bytes)->Result<Json<Value>>{
    let paths=decode(&body)?;
    a.read(move|c,o|Ok(preview(&paths,&index(sqlite_rows(c,o)?)?))).await
}
async fn apply(Scoped(a):Scoped,h:HeaderMap,body:Bytes)->Result<Json<Value>>{
    let paths=decode(&body)?;let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,o|import(c,o,paths,&agent)).await?))
}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/data-packs/categories",get(export))
        .route("/data-packs/preview",post(inspect).layer(DefaultBodyLimit::max(MAX_BYTES)))
        .route("/data-packs/import",post(apply).layer(DefaultBodyLimit::max(MAX_BYTES)))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn category_pack_roundtrip_and_validation(){
        let p=vec![vec!["Tools".into(),"Bolts".into()],vec!["Tools".into()]];
        let bytes=encode(p.clone()).unwrap();
        assert_eq!(decode(&bytes).unwrap(),validate(p).unwrap());
        assert!(encode(vec![vec!["Missing".into(),"Child".into()]]).is_err());
        assert!(encode(vec![vec!["A".into()],vec!["A".into()]]).is_err());
        assert!(decode(b"not a zip").is_err());
    }
    #[test]fn import_is_owner_scoped_idempotent_and_audited(){
        let mut c=crate::tests::fixture();
        c.execute("INSERT INTO category(id,user_id,title) VALUES(999,2,'Pack root')",[]).unwrap();
        let p=validate(vec![vec!["Pack root".into()],vec!["Pack root".into(),"Child".into()]]).unwrap();
        let tx=c.transaction().unwrap();
        assert_eq!(import(&tx,1,p.clone(),"test").unwrap()["create"],2);
        tx.commit().unwrap();
        let tx=c.transaction().unwrap();
        assert_eq!(import(&tx,1,p,"test").unwrap()["match"],2);
        tx.commit().unwrap();
        assert_eq!(c.query_row("SELECT count(*) FROM audit_log WHERE owner_id=1 AND action='category.created' AND payload LIKE '%data-pack%'",[],|r|r.get::<_,i64>(0)).unwrap(),2);
        assert_eq!(c.query_row("SELECT count(*) FROM category WHERE user_id=2 AND id=999",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    }
}
