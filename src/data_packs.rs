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
pub(crate) fn import(c:&Connection,o:i64,paths:Paths,agent:&str)->ApiResult{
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
// Catalog packs use names, never source IDs. Separate format preserves
// the existing category-only archive and makes the imported scope explicit.
const CATALOG_FORMAT:&str="homestore-catalog-pack-v1";
const CATALOG_ENTRY:&str="data/catalog.json";
#[derive(Clone,Debug,Deserialize,Serialize,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct CatalogRow{
    pub(crate) kind:String,pub(crate) name:String,
    #[serde(default)] pub(crate) detail:Option<String>,
    #[serde(default)] pub(crate) group:Option<String>,
    #[serde(default)] pub(crate) unit:Option<String>,
    #[serde(default)] pub(crate) dictionary:Option<String>,
}
pub(crate) type CatalogIndex=BTreeMap<Vec<String>,(i64,CatalogRow)>;
#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
struct CatalogManifest{format:String,entities:Vec<String>,count:usize}
const CATALOG_KINDS:[&str;6]=["unit","vendor","property_group","dictionary","dictionary_value","property"];
impl CatalogRow{
    pub(crate) fn key(&self)->Vec<String>{
        let mut key=vec![self.kind.clone()];
        if self.kind=="dictionary_value"{key.push(self.dictionary.clone().unwrap_or_default());}
        key.push(self.name.clone());key
    }
}
fn valid_name(s:&str,limit:usize)->bool{
    !s.is_empty()&&s.trim()==s&&s.chars().count()<=limit&&!s.chars().any(char::is_control)
}
pub(crate) fn catalog_validate(mut rows:Vec<CatalogRow>)->Result<Vec<CatalogRow>>{
    if rows.len()>MAX_ROWS{return Err(bad("Too many catalog entries"))}
    for x in &rows{
        if !CATALOG_KINDS.contains(&x.kind.as_str())||!valid_name(&x.name,if x.kind=="unit"{16}else{500}){return Err(bad("Invalid catalog name or kind"))}
        let valid=match x.kind.as_str(){
            "unit"=>x.detail.as_deref().is_some_and(|s|valid_name(s,255))&&x.group.is_none()&&x.unit.is_none()&&x.dictionary.is_none(),
            "vendor"=>x.detail.as_ref().is_none_or(|s|s.chars().count()<=10000&&!s.contains('\0'))&&x.group.is_none()&&x.unit.is_none()&&x.dictionary.is_none(),
            "property_group"|"dictionary"=>x.detail.is_none()&&x.group.is_none()&&x.unit.is_none()&&x.dictionary.is_none(),
            "dictionary_value"=>x.detail.is_none()&&x.group.is_none()&&x.unit.is_none()&&x.dictionary.is_some(),
            "property"=>x.detail.as_deref().is_some_and(|s|matches!(s,"string"|"int"|"float"|"bool"|"dictionary"))&&
                if x.detail.as_deref()==Some("dictionary"){x.dictionary.is_some()&&x.unit.is_none()}else{x.dictionary.is_none()},
            _=>false,
        };
        if !valid{return Err(bad("Invalid catalog fields"))}
    }
    let keys=rows.iter().map(CatalogRow::key).collect::<BTreeSet<_>>();
    if keys.len()!=rows.len(){return Err(bad("Duplicate catalog key"))}
    for x in &rows{
        for (kind,name) in [("property_group",&x.group),("unit",&x.unit),("dictionary",&x.dictionary)]{
            if let Some(name)=name{
                if !keys.contains(&vec![kind.into(),name.clone()]){return Err(bad("Missing catalog dependency"))}
            }
        }
    }
    rows.sort_by(|a,b|CATALOG_KINDS.iter().position(|k|*k==a.kind).cmp(&CATALOG_KINDS.iter().position(|k|*k==b.kind)).then_with(||a.key().cmp(&b.key())));
    Ok(rows)
}
pub(crate) fn catalog_decode(bytes:&[u8])->Result<Vec<CatalogRow>>{
    if bytes.len()>MAX_BYTES{return Err(bad("Pack too large"))}
    let mut z=ZipArchive::new(Cursor::new(bytes)).map_err(|_|bad("Invalid ZIP"))?;
    if z.len()!=2||z.file_names().collect::<BTreeSet<_>>()!=BTreeSet::from([MANIFEST,CATALOG_ENTRY]){return Err(bad("Unsupported catalog entries"))}
    let m:CatalogManifest=serde_json::from_slice(&entry(&mut z,MANIFEST,8192)?).map_err(|_|bad("Invalid catalog manifest"))?;
    if m.format!=CATALOG_FORMAT||m.entities!=CATALOG_KINDS{return Err(bad("Unsupported catalog format"))}
    let rows:Vec<CatalogRow>=serde_json::from_slice(&entry(&mut z,CATALOG_ENTRY,MAX_BYTES)?).map_err(|_|bad("Invalid catalog data"))?;
    if rows.len()!=m.count{return Err(bad("Catalog count mismatch"))}
    catalog_validate(rows)
}
fn catalog_encode(rows:Vec<CatalogRow>)->Result<Vec<u8>>{
    let rows=catalog_validate(rows)?;
    let raw=serde_json::to_vec(&rows).map_err(|_|ApiError::Internal)?;
    if raw.len()>MAX_BYTES{return Err(bad("Catalog data too large"))}
    let m=CatalogManifest{format:CATALOG_FORMAT.into(),entities:CATALOG_KINDS.iter().map(|s|s.to_string()).collect(),count:rows.len()};
    let mut z=ZipWriter::new(Cursor::new(Vec::new()));let opt=SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for(name,data)in [(MANIFEST,serde_json::to_vec(&m).map_err(|_|ApiError::Internal)?),(CATALOG_ENTRY,raw)]{
        z.start_file(name,opt).map_err(|_|ApiError::Internal)?;z.write_all(&data).map_err(|_|ApiError::Internal)?;
    }
    let bytes=z.finish().map_err(|_|ApiError::Internal)?.into_inner();
    if bytes.len()>MAX_BYTES{return Err(bad("Pack too large"))}Ok(bytes)
}
pub(crate) fn catalog_download(index:CatalogIndex)->Result<Response>{
    let bytes=catalog_encode(index.into_values().map(|(_,r)|r).collect())?;
    Ok(([("content-type","application/zip"),("content-disposition","attachment; filename=homestore-catalog.zip")],bytes).into_response())
}
// No arbitrary SQL identifiers are accepted from the archive. Every join
// is owner-scoped; an invalid foreign reference becomes an empty dependency
// and is rejected on export instead of exposing a different owner's name.
pub(crate) fn catalog_sql(pg:bool)->String{
    let (n,b)=if pg{("public.","$1")}else{("","?1")};
    let nil="CAST(NULL AS TEXT)";
    format!("SELECT id,'unit',title_short,title_full,{nil},{nil},{nil} FROM {n}unit WHERE user_id={b} AND deleted_at IS NULL
    UNION ALL SELECT id,'vendor',title,description,{nil},{nil},{nil} FROM {n}vendor WHERE user_id={b} AND deleted_at IS NULL
    UNION ALL SELECT id,'property_group',title,{nil},{nil},{nil},{nil} FROM {n}property_group WHERE user_id={b} AND deleted_at IS NULL
    UNION ALL SELECT id,'dictionary',title,{nil},{nil},{nil},{nil} FROM {n}dictionary WHERE user_id={b} AND deleted_at IS NULL
    UNION ALL SELECT v.id,'dictionary_value',v.title,{nil},{nil},{nil},d.title FROM {n}dictionary_value v JOIN {n}dictionary d ON d.id=v.dictionary_id WHERE d.user_id={b} AND d.deleted_at IS NULL AND v.deleted_at IS NULL
    UNION ALL SELECT p.id,'property',p.title,p.type,CASE WHEN p.group_id IS NOT NULL THEN COALESCE(g.title,'') END,CASE WHEN p.unit_id IS NOT NULL THEN COALESCE(u.title_short,'') END,CASE WHEN p.dictionary_id IS NOT NULL THEN COALESCE(d.title,'') END
    FROM {n}property p LEFT JOIN {n}property_group g ON g.id=p.group_id AND g.user_id=p.user_id AND g.deleted_at IS NULL LEFT JOIN {n}unit u ON u.id=p.unit_id AND u.user_id=p.user_id AND u.deleted_at IS NULL LEFT JOIN {n}dictionary d ON d.id=p.dictionary_id AND d.user_id=p.user_id AND d.deleted_at IS NULL WHERE p.user_id={b} AND p.deleted_at IS NULL")
}
pub(crate) fn catalog_index(rows:Vec<(i64,CatalogRow)>)->Result<CatalogIndex>{
    let mut result=BTreeMap::new();
    for(id,row)in rows{if result.insert(row.key(),(id,row)).is_some(){return Err(bad("Ambiguous catalog key in database"))}}
    Ok(result)
}
pub(crate) fn catalog_plan(rows:&[CatalogRow],existing:&CatalogIndex)->Value{
    let mut create=0;let mut matched=0;let mut conflict=0;
    let entries=rows.iter().map(|r|{
        let key=r.key();
        let action=match existing.get(&key){None=>{create+=1;"create"},Some((_,old)) if old==r=>{matched+=1;"match"},Some(_)=>{conflict+=1;"conflict"}};
        json!({"path":key,"action":action})
    }).collect::<Vec<_>>();
    json!({"total":rows.len(),"create":create,"match":matched,"conflict":conflict,"entries":entries})
}
pub(crate) fn catalog_ref(index:&CatalogIndex,kind:&str,name:&Option<String>)->Result<Option<i64>>{
    name.as_ref().map(|name|index.get(&vec![kind.into(),name.clone()]).map(|(id,_)|*id).ok_or_else(||bad("Missing catalog dependency"))).transpose()
}
pub(crate) fn catalog_rows(c:&Connection,o:i64)->Result<CatalogIndex>{
    let mut stmt=c.prepare(&catalog_sql(false))?;
    let rows=stmt.query_map([o],|r|Ok((r.get(0)?,CatalogRow{kind:r.get(1)?,name:r.get(2)?,detail:r.get(3)?,group:r.get(4)?,unit:r.get(5)?,dictionary:r.get(6)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    catalog_index(rows)
}
pub(crate) fn catalog_import(c:&Connection,o:i64,rows:Vec<CatalogRow>,agent:&str)->ApiResult{
    let mut existing=catalog_rows(c,o)?;let plan=catalog_plan(&rows,&existing);
    if plan["conflict"]!=0{return Err(bad("Catalog conflicts: existing records would change"))}
    for x in rows{
        if existing.contains_key(&x.key()){continue}
        let group=catalog_ref(&existing,"property_group",&x.group)?;
        let unit=catalog_ref(&existing,"unit",&x.unit)?;
        let dict=catalog_ref(&existing,"dictionary",&x.dictionary)?;
        match x.kind.as_str(){
            "unit"=>c.execute("INSERT INTO unit(user_id,title_short,title_full,created_at,updated_at) VALUES(?1,?2,?3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,x.name,x.detail])?,
            "vendor"=>c.execute("INSERT INTO vendor(user_id,title,description,created_at,updated_at) VALUES(?1,?2,?3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,x.name,x.detail])?,
            "property_group"|"dictionary"=>c.execute(&format!("INSERT INTO {}(user_id,title,created_at,updated_at) VALUES(?1,?2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",x.kind),params![o,x.name])?,
            "dictionary_value"=>c.execute("INSERT INTO dictionary_value(dictionary_id,title,created_at,updated_at) VALUES(?1,?2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![dict,x.name])?,
            "property"=>c.execute("INSERT INTO property(user_id,title,type,group_id,unit_id,dictionary_id,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,x.name,x.detail,group,unit,dict])?,
            _=>return Err(ApiError::Internal),
        };
        let id=c.last_insert_rowid();
        writes::audit(c,&x.kind,o,id,"created",json!({"snapshot":{"id":id,"record":x},"source":"catalog-pack"}),agent)?;
        existing.insert(x.key(),(id,x));
    }Ok(plan)
}
async fn export_catalog(Scoped(a):Scoped)->Result<Response>{
    let rows=a.read(|c,o|Ok(json!(catalog_rows(c,o)?.into_values().collect::<Vec<_>>()))).await?;
    let rows:Vec<(i64,CatalogRow)>=serde_json::from_value(rows.0).map_err(|_|ApiError::Internal)?;
    catalog_download(catalog_index(rows)?)
}
async fn inspect_catalog(Scoped(a):Scoped,body:Bytes)->Result<Json<Value>>{
    let rows=catalog_decode(&body)?;
    a.read(move|c,o|Ok(catalog_plan(&rows,&catalog_rows(c,o)?))).await
}
async fn apply_catalog(Scoped(a):Scoped,h:HeaderMap,body:Bytes)->Result<Json<Value>>{
    let rows=catalog_decode(&body)?;let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,o|catalog_import(c,o,rows,&agent)).await?))
}
const LOCATION_FORMAT:&str="homestore-location-pack-v1";
const LOCATION_ENTRY:&str="data/locations.json";
#[derive(Clone,Debug,Deserialize,Serialize,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct LocationRow{
    pub(crate) warehouse:Option<String>,
    pub(crate) path:Vec<String>,
    pub(crate) print_title:Option<String>,
}
pub(crate) type LocationIndex=BTreeMap<Vec<String>,(i64,LocationRow)>;
pub(crate) type WarehouseRows=Vec<(i64,String)>;
pub(crate) type StoreRows=Vec<(i64,Option<i64>,Option<i64>,Option<i64>,String,Option<String>)>;
impl LocationRow{
    pub(crate) fn key(&self)->Vec<String>{
        let mut key=if let Some(w)=&self.warehouse{vec!["warehouse".into(),w.clone()]}else{vec!["free".into()]};
        key.extend(self.path.clone());key
    }
}
fn locations_validate(mut rows:Vec<LocationRow>)->Result<Vec<LocationRow>>{
    if rows.len()>MAX_ROWS{return Err(bad("Too many locations"))}
    for x in &rows{
        if x.path.len()>MAX_DEPTH||x.path.iter().any(|s|!valid_name(s,500))||
            x.warehouse.as_ref().is_some_and(|s|!valid_name(s,500))||
            (x.path.is_empty()&&(x.warehouse.is_none()||x.print_title.is_some()))||
            x.print_title.as_ref().is_some_and(|s|!valid_name(s,500)){return Err(bad("Invalid location"))}
    }
    let keys=rows.iter().map(LocationRow::key).collect::<BTreeSet<_>>();
    if keys.len()!=rows.len(){return Err(bad("Duplicate location path"))}
    for x in &rows{
        if x.path.len()>1||(x.path.len()==1&&x.warehouse.is_some()){
            let mut k=x.key();k.pop();
            if !keys.contains(&k){return Err(bad("Missing location parent"))}
        }
    }
    rows.sort_by(|a,b|a.key().len().cmp(&b.key().len()).then_with(||a.key().cmp(&b.key())));Ok(rows)
}
pub(crate) fn locations_decode(bytes:&[u8])->Result<Vec<LocationRow>>{
    if bytes.len()>MAX_BYTES{return Err(bad("Pack too large"))}
    let mut z=ZipArchive::new(Cursor::new(bytes)).map_err(|_|bad("Invalid ZIP"))?;
    if z.len()!=2||z.file_names().collect::<BTreeSet<_>>()!=BTreeSet::from([MANIFEST,LOCATION_ENTRY]){return Err(bad("Unsupported location entries"))}
    let m:CatalogManifest=serde_json::from_slice(&entry(&mut z,MANIFEST,8192)?).map_err(|_|bad("Invalid location manifest"))?;
    if m.format!=LOCATION_FORMAT||m.entities!=["warehouse","store"]{return Err(bad("Unsupported location format"))}
    let rows:Vec<LocationRow>=serde_json::from_slice(&entry(&mut z,LOCATION_ENTRY,MAX_BYTES)?).map_err(|_|bad("Invalid location data"))?;
    if rows.len()!=m.count{return Err(bad("Location count mismatch"))}
    locations_validate(rows)
}
fn locations_encode(rows:Vec<LocationRow>)->Result<Vec<u8>>{
    let rows=locations_validate(rows)?;
    let raw=serde_json::to_vec(&rows).map_err(|_|ApiError::Internal)?;
    if raw.len()>MAX_BYTES{return Err(bad("Location data too large"))}
    let m=CatalogManifest{format:LOCATION_FORMAT.into(),entities:vec!["warehouse".into(),"store".into()],count:rows.len()};
    let mut z=ZipWriter::new(Cursor::new(Vec::new()));let opt=SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for(name,data)in [(MANIFEST,serde_json::to_vec(&m).map_err(|_|ApiError::Internal)?),(LOCATION_ENTRY,raw)]{
        z.start_file(name,opt).map_err(|_|ApiError::Internal)?;z.write_all(&data).map_err(|_|ApiError::Internal)?;
    }
    let bytes=z.finish().map_err(|_|ApiError::Internal)?.into_inner();
    if bytes.len()>MAX_BYTES{return Err(bad("Pack too large"))}Ok(bytes)
}
pub(crate) fn locations_download(index:LocationIndex)->Result<Response>{
    let bytes=locations_encode(index.into_values().map(|(_,r)|r).collect())?;
    Ok(([("content-type","application/zip"),("content-disposition","attachment; filename=homestore-locations.zip")],bytes).into_response())
}
// Active owner-only tree. Reject missing parents, cycles, stale roots and
// ambiguous names rather than interpreting them as a different location.
pub(crate) fn locations_index(warehouses:WarehouseRows,stores:StoreRows)->Result<LocationIndex>{
    let ws=warehouses.into_iter().collect::<BTreeMap<_,_>>();
    let ss=stores.into_iter().map(|(id,p,w,r,t,print)|(id,(p,w,r,t,print))).collect::<BTreeMap<_,_>>();
    let mut index=BTreeMap::new();
    for (&id,title) in &ws{
        let row=LocationRow{warehouse:Some(title.clone()),path:vec![],print_title:None};
        if index.insert(row.key(),(id,row)).is_some(){return Err(bad("Ambiguous warehouse title"))}
    }
    for (&id,(_,_,root,_,print)) in &ss{
        let mut path=Vec::new();let mut current=id;
        let warehouse_id=loop{
            if path.len()>=MAX_DEPTH{return Err(bad("Invalid or too deep location tree"))}
            let (parent,warehouse,_,title,_)=ss.get(&current).ok_or_else(||bad("Missing store parent"))?;
            path.push(title.clone());
            if let Some(p)=parent{
                if warehouse.is_some(){return Err(bad("Store has two parents"))}
                current=*p;
            }else{break *warehouse}
        };
        if *root!=warehouse_id{return Err(bad("Inconsistent warehouse root"))}
        let warehouse=warehouse_id.map(|w|ws.get(&w).cloned().ok_or_else(||bad("Missing warehouse"))).transpose()?;
        path.reverse();
        let row=LocationRow{warehouse,path,print_title:print.clone()};
        if index.insert(row.key(),(id,row)).is_some(){return Err(bad("Ambiguous store path"))}
    }
    Ok(index)
}
pub(crate) fn locations_plan(rows:&[LocationRow],existing:&LocationIndex)->Value{
    let mut create=0;let mut matched=0;let mut conflict=0;
    let entries=rows.iter().map(|r|{
        let key=r.key();
        let action=match existing.get(&key){None=>{create+=1;"create"},Some((_,old)) if old==r=>{matched+=1;"match"},Some(_)=>{conflict+=1;"conflict"}};
        json!({"path":key,"action":action})
    }).collect::<Vec<_>>();
    json!({"total":rows.len(),"create":create,"match":matched,"conflict":conflict,"entries":entries})
}
pub(crate) fn location_parent(x:&LocationRow,index:&LocationIndex)->Result<(Option<i64>,Option<i64>,Option<i64>)>{
    let root=x.warehouse.as_ref().map(|w|index.get(&vec!["warehouse".into(),w.clone()]).map(|(id,_)|*id).ok_or_else(||bad("Missing warehouse"))).transpose()?;
    let parent=if x.path.len()>1{let mut key=x.key();key.pop();Some(index.get(&key).ok_or_else(||bad("Missing store parent"))?.0)}else{None};
    Ok((parent,if parent.is_none(){root}else{None},root))
}
fn locations_rows(c:&Connection,o:i64)->Result<LocationIndex>{
    let mut w=c.prepare("SELECT id,title FROM warehouse WHERE user_id=?1 AND deleted_at IS NULL")?;
    let warehouses=w.query_map([o],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<WarehouseRows>>()?;
    let mut s=c.prepare("SELECT id,parent_id,warehouse_id,warehouse_root_id,title,title_print FROM store WHERE user_id=?1 AND deleted_at IS NULL")?;
    let stores=s.query_map([o],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?.collect::<rusqlite::Result<StoreRows>>()?;
    locations_index(warehouses,stores)
}
fn locations_import(c:&Connection,o:i64,rows:Vec<LocationRow>,agent:&str)->ApiResult{
    let mut existing=locations_rows(c,o)?;let plan=locations_plan(&rows,&existing);
    if plan["conflict"]!=0{return Err(bad("Location conflicts: existing records would change"))}
    for x in rows{
        if existing.contains_key(&x.key()){continue}
        let (table,id)=if x.path.is_empty(){
            c.execute("INSERT INTO warehouse(user_id,title,created_at,updated_at) VALUES(?1,?2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,x.warehouse])?;
            ("warehouse",c.last_insert_rowid())
        }else{
            let(parent,warehouse,root)=location_parent(&x,&existing)?;
            c.execute("INSERT INTO store(user_id,title,title_print,parent_id,warehouse_id,warehouse_root_id,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,x.path.last(),x.print_title,parent,warehouse,root])?;
            let id=c.last_insert_rowid();
            crate::entities::bind(c,o,id,&crate::item_write::fresh_code()?)?;
            ("store",id)
        };
        writes::audit(c,table,o,id,"created",json!({"snapshot":{"id":id,"record":x},"source":"location-pack"}),agent)?;
        existing.insert(x.key(),(id,x));
    }Ok(plan)
}
async fn export_locations(Scoped(a):Scoped)->Result<Response>{
    let rows=a.read(|c,o|Ok(json!(locations_rows(c,o)?.into_values().collect::<Vec<_>>()))).await?;
    let rows:Vec<(i64,LocationRow)>=serde_json::from_value(rows.0).map_err(|_|ApiError::Internal)?;
    locations_download(rows.into_iter().map(|(id,r)|(r.key(),(id,r))).collect())
}
async fn inspect_locations(Scoped(a):Scoped,body:Bytes)->Result<Json<Value>>{
    let rows=locations_decode(&body)?;
    a.read(move|c,o|Ok(locations_plan(&rows,&locations_rows(c,o)?))).await
}
async fn apply_locations(Scoped(a):Scoped,h:HeaderMap,body:Bytes)->Result<Json<Value>>{
    let rows=locations_decode(&body)?;let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,o|locations_import(c,o,rows,&agent)).await?))
}
// Content-addressed media travels with category paths, never source database IDs.
#[derive(Clone,Debug,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PackImage{
    pub(crate) path:Vec<String>,
    pub(crate) hash:String,
    pub(crate) name:String,
    pub(crate) alt:Option<String>,
    pub(crate) data:String,
}
pub(crate) fn image_hash(data:&[u8])->String{
    use sha2::{Digest,Sha256};
    format!("{:x}",Sha256::digest(data))
}
pub(crate) fn hex_bytes(s:&str)->Result<Vec<u8>>{
    if s.len()>MAX_BYTES||s.len()%2!=0||!s.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f')){return Err(bad("Invalid image data"))}
    (0..s.len()).step_by(2).map(|i|u8::from_str_radix(&s[i..i+2],16).map_err(|_|bad("Invalid image data"))).collect()
}
pub(crate) fn pack_image(path:Vec<String>,v:&Value,storage:&crate::media::ImageStore)->Result<PackImage>{
    let key=v["url"].as_str().and_then(|s|s.strip_prefix("/files/")).ok_or_else(||bad("Missing image path"))?;
    let data=storage.read(key)?;
    if data.len()>MAX_BYTES/2{return Err(bad("Image exceeds pack size limit"))}
    crate::image_write::inspect(&data)?;
    let hash=image_hash(&data);
    if v["sha256"].as_str()!=Some(hash.as_str()){return Err(bad("Image checksum mismatch"))}
    let mut encoded=String::with_capacity(data.len()*2);
    use std::fmt::Write as _;
    for b in data{write!(&mut encoded,"{b:02x}").map_err(|_|ApiError::Internal)?;}
    Ok(PackImage{path,hash,name:v["original_name"].as_str().unwrap_or("image").to_owned(),alt:crate::image_write::alt(&v["alt"])?,data:encoded})
}
fn validate_pack_images(rows:Vec<PackImage>,categories:Option<&Paths>)->Result<Vec<PackImage>>{
    let paths=categories.ok_or_else(||bad("Category images require categories"))?.iter().collect::<BTreeSet<_>>();
    let mut seen=BTreeSet::new();let mut size=0usize;
    if rows.len()>MAX_ROWS{return Err(bad("Too many category images"))}
    for r in &rows{
        size=size.checked_add(r.data.len()).ok_or_else(||bad("Pack too large"))?;
        if size>MAX_BYTES||!paths.contains(&r.path)||!seen.insert((&r.path,&r.hash))||r.name.chars().count()>255{return Err(bad("Invalid category image"))}
        crate::image_write::alt(&json!(r.alt))?;
        let data=hex_bytes(&r.data)?;
        if image_hash(&data)!=r.hash{return Err(bad("Image checksum mismatch"))}
        crate::image_write::inspect(&data)?;
    }
    Ok(rows)
}
pub(crate) fn image_plan(rows:&[PackImage],existing:&BTreeMap<(Vec<String>,String),Option<String>>)->Value{
    let(mut create,mut matched,mut conflict)=(0,0,0);
    let entries=rows.iter().map(|r|{
        let action=match existing.get(&(r.path.clone(),r.hash.clone())){
            None=>{create+=1;"create"},
            Some(alt) if alt==&r.alt=>{matched+=1;"match"},
            Some(_)=>{conflict+=1;"conflict"}
        };
        let mut path=r.path.clone();path.push(r.hash.clone());
        json!({"path":path,"action":action})
    }).collect::<Vec<_>>();
    json!({"total":rows.len(),"create":create,"match":matched,"conflict":conflict,"entries":entries})
}
pub(crate) fn location_image_kind(row:&LocationRow)->&'static str{if row.path.is_empty(){"warehouse"}else{"store"}}
fn sqlite_location_image_index(c:&Connection,o:i64)->Result<BTreeMap<(Vec<String>,String),Option<String>>>{
    let mut out=BTreeMap::new();
    for(path,(id,row))in locations_rows(c,o)?{for v in crate::media::images(c,o,location_image_kind(&row),id)?{
        let hash=v["sha256"].as_str().ok_or(ApiError::Internal)?.to_owned();out.insert((path.clone(),hash),crate::image_write::alt(&v["alt"])?);
    }}Ok(out)
}
fn sqlite_image_index(c:&Connection,o:i64)->Result<BTreeMap<(Vec<String>,String),Option<String>>>{
    let mut out=BTreeMap::new();
    for(path,id)in index(sqlite_rows(c,o)?)?{
        for v in crate::media::images(c,o,"category",id)?{
            let hash=v["sha256"].as_str().ok_or(ApiError::Internal)?.to_owned();
            out.insert((path.clone(),hash),crate::image_write::alt(&v["alt"])?);
        }
    }
    Ok(out)
}
const BUNDLE_FORMAT:&str="homestore-bundle-pack-v1";
const BUNDLE_ENTRY:&str="data/bundle.json";
#[derive(Default,Deserialize)]
#[serde(default,deny_unknown_fields)]
pub(crate) struct BundleSelection{pub(crate) categories:bool,pub(crate) catalog:bool,pub(crate) locations:bool,pub(crate) category_images:bool,pub(crate) location_images:bool}
impl BundleSelection{
    pub(crate) fn check(&self)->Result<()>{
        if self.location_images&&!self.locations{return Err(bad("Location images require locations"))}if self.category_images&&!self.categories{return Err(bad("Category images require categories"))}if !self.categories&&!self.catalog&&!self.locations{return Err(bad("Select at least one pack section"))}Ok(())
    }
}
#[derive(Clone,Default,Deserialize,Serialize)]
#[serde(default,deny_unknown_fields)]
pub(crate) struct Bundle{
    #[serde(skip_serializing_if="Option::is_none")] pub(crate) categories:Option<Paths>,
    #[serde(skip_serializing_if="Option::is_none")] pub(crate) catalog:Option<Vec<CatalogRow>>,
    #[serde(skip_serializing_if="Option::is_none")] pub(crate) locations:Option<Vec<LocationRow>>,
    #[serde(skip_serializing_if="Option::is_none")] pub(crate) category_images:Option<Vec<PackImage>>,
    #[serde(skip_serializing_if="Option::is_none")] pub(crate) location_images:Option<Vec<PackImage>>,
}
impl Bundle{
    fn sections(&self)->Vec<String>{
        [("categories",self.categories.is_some()),("catalog",self.catalog.is_some()),("locations",self.locations.is_some()),("category_images",self.category_images.is_some()),("location_images",self.location_images.is_some())].into_iter().filter(|(_,b)|*b).map(|(k,_)|k.into()).collect()
    }
    fn count(&self)->usize{
        self.categories.as_ref().map_or(0,Vec::len)+self.catalog.as_ref().map_or(0,Vec::len)+self.locations.as_ref().map_or(0,Vec::len)+self.category_images.as_ref().map_or(0,Vec::len)+self.location_images.as_ref().map_or(0,Vec::len)
    }
    fn validate(self)->Result<Self>{
        if self.sections().is_empty(){return Err(bad("Empty bundle selection"))}
        let categories=self.categories.map(validate).transpose()?;
        let category_images=self.category_images.map(|rows|validate_pack_images(rows,categories.as_ref())).transpose()?;
        let locations=self.locations.map(locations_validate).transpose()?;
        let location_paths=locations.as_ref().map(|rows|rows.iter().map(LocationRow::key).collect::<Paths>());
        let location_images=self.location_images.map(|rows|validate_pack_images(rows,location_paths.as_ref())).transpose()?;
        Ok(Self{categories,catalog:self.catalog.map(catalog_validate).transpose()?,locations,category_images,location_images})
    }
}
pub(crate) fn bundle_decode(bytes:&[u8])->Result<Bundle>{
    if bytes.len()>MAX_BYTES{return Err(bad("Pack too large"))}
    let mut z=ZipArchive::new(Cursor::new(bytes)).map_err(|_|bad("Invalid ZIP"))?;
    if z.len()!=2||z.file_names().collect::<BTreeSet<_>>()!=BTreeSet::from([MANIFEST,BUNDLE_ENTRY]){return Err(bad("Unsupported bundle entries"))}
    let m:CatalogManifest=serde_json::from_slice(&entry(&mut z,MANIFEST,8192)?).map_err(|_|bad("Invalid bundle manifest"))?;
    let bundle:Bundle=serde_json::from_slice(&entry(&mut z,BUNDLE_ENTRY,MAX_BYTES)?).map_err(|_|bad("Invalid bundle data"))?;
    if m.format!=BUNDLE_FORMAT||m.entities!=bundle.sections()||m.count!=bundle.count(){return Err(bad("Bundle manifest mismatch"))}
    bundle.validate()
}
pub(crate) fn bundle_encode(bundle:Bundle)->Result<Vec<u8>>{
    let bundle=bundle.validate()?;
    let raw=serde_json::to_vec(&bundle).map_err(|_|ApiError::Internal)?;
    if raw.len()>MAX_BYTES{return Err(bad("Bundle too large"))}
    let m=CatalogManifest{format:BUNDLE_FORMAT.into(),entities:bundle.sections(),count:bundle.count()};
    let mut z=ZipWriter::new(Cursor::new(Vec::new()));let opt=SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for(name,data)in [(MANIFEST,serde_json::to_vec(&m).map_err(|_|ApiError::Internal)?),(BUNDLE_ENTRY,raw)]{
        z.start_file(name,opt).map_err(|_|ApiError::Internal)?;z.write_all(&data).map_err(|_|ApiError::Internal)?;
    }
    let bytes=z.finish().map_err(|_|ApiError::Internal)?.into_inner();
    if bytes.len()>MAX_BYTES{return Err(bad("Pack too large"))}Ok(bytes)
}
pub(crate) fn bundle_download(bundle:Bundle)->Result<Response>{
    Ok(([("content-type","application/zip"),("content-disposition","attachment; filename=homestore-bundle.zip")],bundle_encode(bundle)?).into_response())
}
pub(crate) fn bundle_plan(plans:Vec<(&str,Value)>)->Value{
    let mut totals=[0u64;4];let mut entries=Vec::new();let mut sections=serde_json::Map::new();
    for (kind,plan) in plans{
        for (i,key) in ["total","create","match","conflict"].into_iter().enumerate(){totals[i]+=plan[key].as_u64().unwrap_or(0)}
        sections.insert(kind.into(),json!({"total":plan["total"],"create":plan["create"],"match":plan["match"],"conflict":plan["conflict"].as_u64().unwrap_or(0)}));
        if let Some(rows)=plan["entries"].as_array(){for r in rows{
            let mut path=vec![json!(kind)];
            if let Some(p)=r["path"].as_array(){path.extend(p.clone());}
            entries.push(json!({"path":path,"action":r["action"]}));
        }}
    }
    json!({"total":totals[0],"create":totals[1],"match":totals[2],"conflict":totals[3],"entries":entries,"sections":sections})
}
fn bundle_read(c:&Connection,o:i64,p:&BundleSelection,storage:Option<&crate::media::ImageStore>)->Result<Bundle>{
    p.check()?;
    Ok(Bundle{
        categories:if p.categories{Some(index(sqlite_rows(c,o)?)?.into_keys().collect())}else{None},
        catalog:if p.catalog{Some(catalog_rows(c,o)?.into_values().map(|(_,r)|r).collect())}else{None},
        locations:if p.locations{Some(locations_rows(c,o)?.into_values().map(|(_,r)|r).collect())}else{None},
        location_images:if p.location_images{
            let storage=storage.ok_or_else(||bad("Image storage unavailable"))?;
            let mut rows=Vec::new();let mut size=0usize;
            for(path,(id,row))in locations_rows(c,o)?{for v in crate::media::images(c,o,location_image_kind(&row),id)?{
                let r=pack_image(path.clone(),&v,storage)?;size+=r.data.len();if size>MAX_BYTES{return Err(bad("Pack too large"))}rows.push(r);
            }}Some(rows)
        }else{None},
        category_images:if p.category_images{
            let storage=storage.ok_or_else(||bad("Image storage unavailable"))?;
            let mut rows=Vec::new();let mut size=0usize;
            for(path,id)in index(sqlite_rows(c,o)?)?{for v in crate::media::images(c,o,"category",id)?{
                let r=pack_image(path.clone(),&v,storage)?;size+=r.data.len();if size>MAX_BYTES{return Err(bad("Pack too large"))}rows.push(r);
            }}Some(rows)
        }else{None},
    })
}
fn bundle_preview(c:&Connection,o:i64,b:&Bundle)->ApiResult{
    let mut plans=Vec::new();
    if let Some(p)=&b.categories{plans.push(("categories",preview(p,&index(sqlite_rows(c,o)?)?)));}
    if let Some(p)=&b.catalog{plans.push(("catalog",catalog_plan(p,&catalog_rows(c,o)?)));}
    if let Some(p)=&b.locations{plans.push(("locations",locations_plan(p,&locations_rows(c,o)?)));}
    if let Some(p)=&b.category_images{plans.push(("category_images",image_plan(p,&sqlite_image_index(c,o)?)));}
    if let Some(p)=&b.location_images{plans.push(("location_images",image_plan(p,&sqlite_location_image_index(c,o)?)));}
    Ok(bundle_plan(plans))
}
fn bundle_import_with_media(c:&Connection,o:i64,b:Bundle,agent:&str,storage:Option<&crate::media::ImageStore>)->ApiResult{
    let plan=bundle_preview(c,o,&b)?;
    if plan["conflict"]!=0{return Err(bad("Bundle conflicts: existing records would change"))}
    if let Some(rows)=b.categories{import(c,o,rows,agent)?;}
    if let Some(rows)=b.catalog{catalog_import(c,o,rows,agent)?;}
    if let Some(rows)=b.locations{locations_import(c,o,rows,agent)?;}
    if let Some(rows)=b.category_images{
        let storage=storage.ok_or_else(||bad("Image storage unavailable"))?;
        let ids=index(sqlite_rows(c,o)?)?;let existing=sqlite_image_index(c,o)?;
        for r in rows{
            if existing.contains_key(&(r.path.clone(),r.hash.clone())){continue}
            let id=*ids.get(&r.path).ok_or(ApiError::Internal)?;
            let data=hex_bytes(&r.data)?;let meta=crate::image_write::inspect(&data)?;
            let image=crate::image_write::persist_in(c,o,storage,&r.name,&data,meta)?;
            crate::image_write::attach_input(c,o,"category",id,&json!([{"id":image["id"],"alt":r.alt}]),agent)?;
        }
    }
    if let Some(rows)=b.location_images{
        let storage=storage.ok_or_else(||bad("Image storage unavailable"))?;
        let ids=locations_rows(c,o)?;let existing=sqlite_location_image_index(c,o)?;
        for r in rows{
            if existing.contains_key(&(r.path.clone(),r.hash.clone())){continue}
            let (id,row)=ids.get(&r.path).ok_or(ApiError::Internal)?;
            let data=hex_bytes(&r.data)?;let meta=crate::image_write::inspect(&data)?;
            let image=crate::image_write::persist_in(c,o,storage,&r.name,&data,meta)?;
            crate::image_write::attach_input(c,o,location_image_kind(row),*id,&json!([{"id":image["id"],"alt":r.alt}]),agent)?;
        }
    }
    Ok(plan)
}
#[cfg(test)]
fn bundle_import(c:&Connection,o:i64,b:Bundle,agent:&str)->ApiResult{bundle_import_with_media(c,o,b,agent,None)}
async fn export_bundle(Scoped(a):Scoped,r:Option<axum::Extension<crate::system::Runtime>>,axum::extract::Query(p):axum::extract::Query<BundleSelection>)->Result<Response>{
    let storage=crate::media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0));
    let data=a.read(move|c,o|Ok(json!(bundle_read(c,o,&p,storage.as_ref())?))).await?;
    bundle_download(serde_json::from_value(data.0).map_err(|_|ApiError::Internal)?)
}
async fn inspect_bundle(Scoped(a):Scoped,body:Bytes)->Result<Json<Value>>{
    let b=bundle_decode(&body)?;a.read(move|c,o|bundle_preview(c,o,&b)).await
}
async fn apply_bundle(Scoped(a):Scoped,r:Option<axum::Extension<crate::system::Runtime>>,h:HeaderMap,body:Bytes)->Result<Json<Value>>{
    let b=bundle_decode(&body)?;let agent=auth::agent(&h);let storage=crate::media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0));
    Ok(Json(writes::run(a,move|c,o|bundle_import_with_media(c,o,b,&agent,storage.as_ref())).await?))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DemoCategory{name:String,children:Vec<DemoCategory>}
fn demo_paths(kind:&str)->Result<Paths>{
    let source=match kind{
        "electronics"=>include_str!("../demo_data/electronics/electronics_categories.json"),
        "fastener"=>include_str!("../demo_data/fastener/fastener_categories.json"),
        "food"=>include_str!("../demo_data/food/food_categories.json"),
        _=>return Err(ApiError::Missing),
    };
    let roots:Vec<DemoCategory>=serde_json::from_str(source).map_err(|_|ApiError::Internal)?;
    fn walk(rows:Vec<DemoCategory>,parent:&[String],out:&mut Paths)->Result<()>{
        for r in rows{
            if parent.len()>=MAX_DEPTH||out.len()>=MAX_ROWS{return Err(ApiError::Internal)}
            let mut path=parent.to_vec();path.push(r.name);out.push(path.clone());
            walk(r.children,&path,out)?;
        }Ok(())
    }
    let mut out=Vec::new();walk(roots,&[],&mut out)?;validate(out)
}
// A small, explicitly namespaced starter workshop. No inventory balances,
 // accounts, secrets or source identifiers are included.
fn workshop_demo()->Bundle{
    let catalog:Vec<CatalogRow>=serde_json::from_value(json!([
        {"kind":"unit","name":"демо-шт","detail":"Демо: штука"},
        {"kind":"property_group","name":"Демо: размеры"},
        {"kind":"property","name":"Демо: длина","detail":"float","group":"Демо: размеры"},
        {"kind":"dictionary","name":"Демо: состояние"},
        {"kind":"dictionary_value","name":"Новое","dictionary":"Демо: состояние"}
    ])).expect("static workshop catalog");
    Bundle{
        categories:Some(vec![vec!["Демо: мастерская".into()],vec!["Демо: мастерская".into(),"Инструменты".into()],vec!["Демо: мастерская".into(),"Радиодетали".into()]]),
        catalog:Some(catalog),
        locations:Some(vec![
            LocationRow{warehouse:Some("Демо: мастерская".into()),path:vec![],print_title:None},
            LocationRow{warehouse:Some("Демо: мастерская".into()),path:vec!["Стеллаж".into()],print_title:None},
            LocationRow{warehouse:Some("Демо: мастерская".into()),path:vec!["Стеллаж".into(),"Ящик".into()],print_title:None},
        ]),category_images:None,location_images:None,
    }
}
pub(crate) fn demo_download(kind:&str)->Result<Response>{
    if kind=="workshop"{return bundle_download(workshop_demo())}
    let bytes=encode(demo_paths(kind)?)?;
    Ok(([("content-type","application/zip"),("content-disposition","attachment; filename=homestore-demo-categories.zip")],bytes).into_response())
}
async fn demo(Scoped(_):Scoped,axum::extract::Path(kind):axum::extract::Path<String>)->Result<Response>{demo_download(&kind)}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/data-packs/categories",get(export))
        .route("/data-packs/demo/{kind}",get(demo))
        .route("/data-packs/bundle",get(export_bundle))
        .route("/data-packs/bundle/preview",post(inspect_bundle).layer(DefaultBodyLimit::max(MAX_BYTES)))
        .route("/data-packs/bundle/import",post(apply_bundle).layer(DefaultBodyLimit::max(MAX_BYTES)))
        .route("/data-packs/locations",get(export_locations))
        .route("/data-packs/locations/preview",post(inspect_locations).layer(DefaultBodyLimit::max(MAX_BYTES)))
        .route("/data-packs/locations/import",post(apply_locations).layer(DefaultBodyLimit::max(MAX_BYTES)))
        .route("/data-packs/catalog",get(export_catalog))
        .route("/data-packs/catalog/preview",post(inspect_catalog).layer(DefaultBodyLimit::max(MAX_BYTES)))
        .route("/data-packs/catalog/import",post(apply_catalog).layer(DefaultBodyLimit::max(MAX_BYTES)))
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

#[cfg(test)]
mod catalog_tests{
    use super::*;
    #[test]fn catalog_pack_rebinds_dependencies_and_never_overwrites(){
        let mut c=crate::tests::fixture();
        c.execute_batch("INSERT INTO unit(id,user_id,title_short,title_full) VALUES(90,2,'pack-mm','Millimetre'); INSERT INTO property_group(id,user_id,title) VALUES(90,2,'Pack group'); INSERT INTO dictionary(id,user_id,title) VALUES(90,2,'Pack colors'); INSERT INTO dictionary_value(id,dictionary_id,title) VALUES(90,90,'Red'); INSERT INTO property(id,user_id,title,type,group_id,unit_id) VALUES(90,2,'Pack length','float',90,90); INSERT INTO property(id,user_id,title,type,dictionary_id) VALUES(91,2,'Pack color','dictionary',90); INSERT INTO vendor(id,user_id,title,description) VALUES(90,2,'Pack vendor','Description');").unwrap();
        let source=catalog_rows(&c,2).unwrap();
        let bytes=catalog_encode(source.into_values().map(|(_,r)|r).collect()).unwrap();
        let rows=catalog_decode(&bytes).unwrap();
        assert_eq!(rows.len(),7);
        let tx=c.transaction().unwrap();
        assert_eq!(catalog_import(&tx,1,rows.clone(),"test").unwrap()["create"],7);tx.commit().unwrap();
        let target=catalog_rows(&c,1).unwrap();
        assert_eq!(catalog_plan(&rows,&target)["match"],7);
        let id=target[&vec!["property".into(),"Pack length".into()]].0;
        let unit=target[&vec!["unit".into(),"pack-mm".into()]].0;
        assert_ne!(unit,90);
        assert_eq!(c.query_row("SELECT unit_id FROM property WHERE id=?1",[id],|r|r.get::<_,i64>(0)).unwrap(),unit);
        let tx=c.transaction().unwrap();
        assert_eq!(catalog_import(&tx,1,rows.clone(),"test").unwrap()["create"],0);tx.commit().unwrap();
        c.execute("UPDATE unit SET title_full='Different' WHERE id=?1",[unit]).unwrap();
        let plan=catalog_plan(&rows,&catalog_rows(&c,1).unwrap());
        assert_eq!(plan["conflict"],1);
        let mut invalid=rows.clone();invalid.retain(|r|r.kind!="unit");
        assert!(catalog_encode(invalid).is_err());
        let tx=c.transaction().unwrap();
        assert!(catalog_import(&tx,1,rows,"test").is_err());drop(tx);
        assert_eq!(c.query_row("SELECT title_full FROM unit WHERE id=?1",[unit],|r|r.get::<_,String>(0)).unwrap(),"Different");
        assert_eq!(c.query_row("SELECT count(*) FROM audit_log WHERE owner_id=1 AND payload LIKE '%catalog-pack%'",[],|r|r.get::<_,i64>(0)).unwrap(),7);
    }
}

#[cfg(test)]
mod location_tests{
    use super::*;
    #[test]fn location_roundtrip_rebuilds_tree_and_generates_codes(){
        let mut c=crate::tests::fixture();
        c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(90,2,'Pack warehouse'); INSERT INTO store(id,user_id,title,title_print,warehouse_id,warehouse_root_id) VALUES(90,2,'Pack shelf','Shelf label',90,90); INSERT INTO store(id,user_id,title,parent_id,warehouse_root_id) VALUES(91,2,'Pack box',90,90); INSERT INTO store(id,user_id,title) VALUES(92,2,'Pack free');").unwrap();
        let source=locations_rows(&c,2).unwrap();
        let rows=locations_decode(&locations_encode(source.into_values().map(|(_,r)|r).collect()).unwrap()).unwrap();
        assert_eq!(rows.len(),4);
        let tx=c.transaction().unwrap();
        assert_eq!(locations_import(&tx,1,rows.clone(),"test").unwrap()["create"],4);tx.commit().unwrap();
        let target=locations_rows(&c,1).unwrap();
        assert_eq!(locations_plan(&rows,&target)["match"],4);
        let root=target[&vec!["warehouse".into(),"Pack warehouse".into()]].0;
        let shelf=target[&vec!["warehouse".into(),"Pack warehouse".into(),"Pack shelf".into()]].0;
        let box_id=target[&vec!["warehouse".into(),"Pack warehouse".into(),"Pack shelf".into(),"Pack box".into()]].0;
        assert_ne!(root,90);
        assert_eq!(c.query_row("SELECT parent_id FROM store WHERE id=?1",[box_id],|r|r.get::<_,i64>(0)).unwrap(),shelf);
        assert_eq!(c.query_row("SELECT warehouse_root_id FROM store WHERE id=?1",[box_id],|r|r.get::<_,i64>(0)).unwrap(),root);
        assert_eq!(c.query_row("SELECT count(*) FROM code WHERE user_id=1 AND store_id IN(?1,?2)",params![shelf,box_id],|r|r.get::<_,i64>(0)).unwrap(),2);
        let tx=c.transaction().unwrap();assert_eq!(locations_import(&tx,1,rows.clone(),"test").unwrap()["create"],0);tx.commit().unwrap();
        c.execute("UPDATE store SET title_print='Different' WHERE id=?1",[shelf]).unwrap();
        assert_eq!(locations_plan(&rows,&locations_rows(&c,1).unwrap())["conflict"],1);
        let tx=c.transaction().unwrap();assert!(locations_import(&tx,1,rows,"test").is_err());drop(tx);
        assert_eq!(c.query_row("SELECT title_print FROM store WHERE id=?1",[shelf],|r|r.get::<_,String>(0)).unwrap(),"Different");
    }
    #[test]fn location_index_rejects_cycles_and_foreign_parents(){
        assert!(locations_index(vec![],vec![(1,Some(1),None,None,"Loop".into(),None)]).is_err());
        assert!(locations_index(vec![],vec![(1,Some(2),None,None,"Missing".into(),None)]).is_err());
        assert!(locations_index(vec![(1,"W".into())],vec![(1,None,Some(1),None,"Stale".into(),None)]).is_err());
    }
}

#[cfg(test)]
mod bundle_tests{
    use super::*;
    fn bundle()->Bundle{
        Bundle{categories:Some(vec![vec!["Bundle category".into()]]),
            catalog:Some(vec![CatalogRow{kind:"unit".into(),name:"bundle-u".into(),detail:Some("Bundle unit".into()),group:None,unit:None,dictionary:None}]),
            locations:Some(vec![LocationRow{warehouse:Some("Bundle warehouse".into()),path:vec![],print_title:None}]),category_images:None,location_images:None}
    }
    #[test]fn bundle_import_is_atomic_across_sections(){
        let mut c=crate::tests::fixture();
        let b=bundle_decode(&bundle_encode(bundle()).unwrap()).unwrap();
        assert_eq!(bundle_preview(&c,1,&b).unwrap()["create"],3);
        c.execute_batch("CREATE TRIGGER reject_bundle BEFORE INSERT ON warehouse WHEN NEW.title='Bundle warehouse' BEGIN SELECT RAISE(ABORT,'test failure'); END;").unwrap();
        {let tx=c.transaction().unwrap();assert!(bundle_import(&tx,1,b.clone(),"test").is_err());}
        assert_eq!(bundle_preview(&c,1,&b).unwrap()["create"],3);
        c.execute_batch("DROP TRIGGER reject_bundle").unwrap();
        let tx=c.transaction().unwrap();assert_eq!(bundle_import(&tx,1,b.clone(),"test").unwrap()["create"],3);tx.commit().unwrap();
        assert_eq!(bundle_preview(&c,1,&b).unwrap()["match"],3);
        c.execute("UPDATE unit SET title_full='Conflict' WHERE title_short='bundle-u' AND user_id=1",[]).unwrap();
        let mut b=b;b.categories.as_mut().unwrap().push(vec!["New category".into()]);
        let tx=c.transaction().unwrap();assert!(bundle_import(&tx,1,b,"test").is_err());drop(tx);
        assert_eq!(c.query_row("SELECT count(*) FROM category WHERE title='New category'",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }
    #[test]fn bundle_selection_is_explicit(){
        assert!(BundleSelection::default().check().is_err());
        assert!(bundle_encode(Bundle::default()).is_err());
        let b=bundle_decode(&bundle_encode(Bundle{categories:Some(vec![]),..Bundle::default()}).unwrap()).unwrap();
        assert_eq!(b.sections(),vec!["categories"]);assert_eq!(b.count(),0);
    }
}

#[test]
fn existing_demo_category_trees_are_valid_packs(){
    for(kind,count)in [("electronics",457),("fastener",253),("food",300)]{
        let paths=demo_paths(kind).unwrap();assert_eq!(paths.len(),count);
        let bytes=encode(paths.clone()).unwrap();assert_eq!(decode(&bytes).unwrap(),paths);
    }
    assert!(matches!(demo_paths("unknown"),Err(ApiError::Missing)));
}

#[test]
fn workshop_demo_is_valid_and_repeatable(){
    let b=bundle_decode(&bundle_encode(workshop_demo()).unwrap()).unwrap();
    assert_eq!(b.count(),11);
    let mut c=crate::tests::fixture();
    assert_eq!(bundle_preview(&c,1,&b).unwrap()["create"],11);
    let tx=c.transaction().unwrap();
    assert_eq!(bundle_import(&tx,1,b.clone(),"test").unwrap()["create"],11);
    tx.commit().unwrap();
    assert_eq!(bundle_preview(&c,1,&b).unwrap()["match"],11);
    assert_eq!(bundle_preview(&c,2,&b).unwrap()["create"],11);
}

#[test]
fn category_image_pack_rejects_tampering_and_missing_dependencies(){
    let svg=br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="blue"/></svg>"#;
    let r=PackImage{path:vec!["Media".into()],hash:image_hash(svg),name:"sample.svg".into(),alt:Some("Icon".into()),data:svg.iter().map(|b|format!("{b:02x}")).collect()};
    let b=Bundle{categories:Some(vec![vec!["Media".into()]]),category_images:Some(vec![r.clone()]),..Bundle::default()};
    let decoded=bundle_decode(&bundle_encode(b.clone()).unwrap()).unwrap();
    assert_eq!(decoded.count(),2);
    assert_eq!(image_plan(&[r.clone()],&BTreeMap::new())["create"],1);
    let mut existing=BTreeMap::new();existing.insert((r.path.clone(),r.hash.clone()),r.alt.clone());
    assert_eq!(image_plan(&[r.clone()],&existing)["match"],1);
    let mut changed=r.clone();changed.alt=Some("Different".into());
    assert_eq!(image_plan(&[changed],&existing)["conflict"],1);
    let mut broken=b.clone();broken.category_images.as_mut().unwrap()[0].hash="0".repeat(64);
    assert!(bundle_encode(broken).is_err());
    let mut broken=b;broken.categories=None;
    assert!(bundle_encode(broken).is_err());
}
