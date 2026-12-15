//! Item attachments. Shared local/S3 originals, content-addressed independently of images.
use crate::{ApiError,ApiResult,App,auth,media,parse_json,writes};
use axum::{Extension,Json,Router,extract::{DefaultBodyLimit,Multipart,Path},http::{header,HeaderMap,StatusCode},response::{IntoResponse,Response},routing::get};
use rusqlite::{Connection,OptionalExtension,params};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};

pub(crate) const MAX_FILE:usize=20*1024*1024;
pub(crate) const MAX_CREATE_BYTES:usize=64*1024*1024;
pub(crate) const MAX_CREATE_FILES:usize=32;
fn bad(s:&'static str)->ApiError{ApiError::Bad(s)}
pub(crate) fn valid_key(key:&str)->bool{
    key.strip_prefix("documents/").and_then(|n|n.strip_suffix(".bin")).is_some_and(|h|h.len()==64&&h.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)))
}
pub(crate) fn mime_allowed(s:&str)->bool{matches!(s,"application/pdf"|"application/octet-stream")}
pub(crate) struct Upload{pub name:String,pub bytes:Vec<u8>,pub hash:String,pub key:String,pub mime:&'static str}
pub(crate) fn prepare(name:String,bytes:Vec<u8>)->Result<Upload,ApiError>{
    let name=name.rsplit(['/', '\\']).next().unwrap_or("").trim().to_owned();
    if name.is_empty()||name=="."||name==".."||name.chars().count()>255||name.chars().any(char::is_control){return Err(bad("Некорректное имя файла"))}
    if bytes.is_empty()||bytes.len()>MAX_FILE{return Err(bad("Размер файла должен быть от 1 байта до 20 МиБ"))}
    let hash=format!("{:x}",Sha256::digest(&bytes));
    let key=format!("documents/{hash}.bin");
    let mime=if bytes.starts_with(b"%PDF-"){"application/pdf"}else{"application/octet-stream"};
    Ok(Upload{name,bytes,hash,key,mime})
}
pub(crate) async fn multipart(mut m:Multipart)->Result<Upload,ApiError>{
    let mut result=None;
    while let Some(field)=m.next_field().await.map_err(|_|bad("Ошибка загрузки файла"))?{
        if field.name()!=Some("file"){continue}
        if result.is_some(){return Err(bad("Требуется один файл"))}
        let name=field.file_name().unwrap_or("").to_owned();
        let data=field.bytes().await.map_err(|_|bad("Ошибка загрузки файла"))?.to_vec();
        result=Some(prepare(name,data)?);
    }
    result.ok_or_else(||bad("Файл не выбран"))
}
pub(crate) async fn create_payload(mut m:Multipart)->Result<(Value,Vec<Upload>),ApiError>{
    let mut body=None;
    let mut uploads=Vec::new();
    let mut total=0usize;
    while let Some(field)=m.next_field().await.map_err(|_|bad("Ошибка загрузки файлов"))?{
        match field.name(){
            Some("item")=>{
                if body.is_some(){return Err(bad("Повторные данные товара"))}
                let b=field.bytes().await.map_err(|_|bad("Ошибка чтения данных товара"))?;
                if b.len()>1024*1024{return Err(bad("Данные товара слишком велики"))}
                body=Some(serde_json::from_slice::<Value>(&b).map_err(|_|bad("Некорректные данные товара"))?);
            },
            Some("file")=>{
                if uploads.len()>=MAX_CREATE_FILES{return Err(bad("Не более 32 файлов за одну операцию"))}
                let name=field.file_name().unwrap_or("").to_owned();
                let b=field.bytes().await.map_err(|_|bad("Ошибка загрузки файла"))?.to_vec();
                total=total.saturating_add(b.len());
                if total>MAX_CREATE_BYTES{return Err(bad("Общий размер файлов превышает 64 МиБ"))}
                uploads.push(prepare(name,b)?);
            },
            _=>return Err(bad("Неизвестное поле загрузки")),
        }
    }
    Ok((body.ok_or_else(||bad("Данные товара не переданы"))?,uploads))
}
pub(crate) fn description(v:&Value)->Result<Option<String>,ApiError>{
    if v.is_null(){return Ok(None)}
    let s=v.as_str().filter(|s|s.chars().count()<=1000).ok_or_else(||bad("Некорректное описание файла"))?.trim();
    Ok((!s.is_empty()).then(||s.to_owned()))
}
pub(crate) fn response(key:&str,b:Vec<u8>)->Result<Response,ApiError>{
    if !valid_key(key)||b.is_empty()||b.len()>MAX_FILE||key!=format!("documents/{:x}.bin",Sha256::digest(&b)){return Err(ApiError::Missing)}
    Ok(([(header::CONTENT_TYPE,"application/octet-stream"),(header::CONTENT_DISPOSITION,"attachment"),(header::X_CONTENT_TYPE_OPTIONS,"nosniff"),(header::CACHE_CONTROL,"private, no-store"),(header::CONTENT_SECURITY_POLICY,"sandbox; default-src 'none'")],b).into_response())
}
const ROW:&str="SELECT json_object('id',id,'original_name',original_name,'mime',mime,'size',size,'description',description,'sha256',sha256,'created_at',CAST(created_at AS TEXT)) FROM item_file WHERE item_id=?1";
fn row(c:&Connection,item:i64,id:i64)->ApiResult{
    c.query_row(&format!("{ROW} AND id=?2"),params![item,id],|r|r.get::<_,String>(0)).optional()?.map(parse_json).transpose()?.ok_or(ApiError::Missing)
}
fn list(c:&Connection,actor:i64,item:i64)->ApiResult{
    crate::access::authorize(c,actor,"item",item,"view")?;
    let mut s=c.prepare(&format!("{ROW} ORDER BY id"))?;
    let rows=s.query_map([item],|r|r.get::<_,String>(0))?;
    let data=rows.map(|r|parse_json(r?)).collect::<Result<Vec<_>,_>>()?;
    Ok(json!({"data":data}))
}
fn audit(c:&Connection,actor:i64,owner:i64,item:i64,id:i64,action:&str,agent:&str)->Result<(),ApiError>{
    let data=json!({"entity_type":"item","entity_id":item,"file_id":id});
    c.execute("INSERT INTO audit_log(actor_id,owner_id,item_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?2,?3,?4,?5,'127.0.0.1',?6,CURRENT_TIMESTAMP)",params![actor,owner,item,action,data.to_string(),agent])?;
    Ok(())
}
pub(crate) fn persist(c:&Connection,actor:i64,item:i64,storage:&media::ImageStore,u:Upload,agent:&str)->ApiResult{
    let owner=crate::access::authorize(c,actor,"item",item,"modify")?;
    storage.put(&u.key,&u.bytes,u.mime)?;
    let changed=c.execute("INSERT INTO item_file(item_id,path,sha256,mime,original_name,size) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(item_id,sha256) DO NOTHING",params![item,u.key,u.hash,u.mime,u.name,u.bytes.len() as i64])?;
    let id=c.query_row("SELECT id FROM item_file WHERE item_id=?1 AND sha256=?2",params![item,u.hash],|r|r.get(0))?;
    if changed>0{audit(c,actor,owner,item,id,"file.attached",agent)?;}
    Ok(json!({"data":row(c,item,id)?,"attached":changed>0}))
}
fn key(c:&Connection,actor:i64,item:i64,id:i64)->ApiResult{
    crate::access::authorize(c,actor,"item",item,"view")?;
    let key:String=c.query_row("SELECT path FROM item_file WHERE item_id=?1 AND id=?2",params![item,id],|r|r.get(0)).optional()?.ok_or(ApiError::Missing)?;
    if !valid_key(&key){return Err(ApiError::Missing)}
    Ok(json!(key))
}
pub(crate) fn copy(c:&Connection,actor:i64,source:i64,target:i64)->Result<(),ApiError>{
    crate::access::authorize(c,actor,"item",source,"view")?;
    c.execute("INSERT INTO item_file(item_id,path,sha256,mime,original_name,size,description) SELECT ?1,path,sha256,mime,original_name,size,description FROM item_file WHERE item_id=?2",params![target,source])?;
    Ok(())
}
async fn listing(auth::Scoped(a):auth::Scoped,Path(item):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,o|list(c,o,item)).await}
async fn upload(auth::Scoped(a):auth::Scoped,r:Option<Extension<crate::system::Runtime>>,Path(item):Path<i64>,h:HeaderMap,m:Multipart)->Result<(StatusCode,Json<Value>),ApiError>{
    let storage=media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0)).ok_or(ApiError::Missing)?;
    let u=multipart(m).await?;let agent=auth::agent(&h);
    let v=writes::run(a,move|c,o|persist(c,o,item,&storage,u,&agent)).await?;
    Ok((if v["attached"]==true{StatusCode::CREATED}else{StatusCode::OK},Json(v)))
}
async fn download(auth::Scoped(a):auth::Scoped,r:Option<Extension<crate::system::Runtime>>,Path((item,id)):Path<(i64,i64)>)->Result<Response,ApiError>{
    let storage=media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0)).ok_or(ApiError::Missing)?;
    let Json(v)=a.read(move|c,o|key(c,o,item,id)).await?;
    let key=v.as_str().ok_or(ApiError::Internal)?.to_owned();
    tokio::task::spawn_blocking(move||response(&key,storage.read(&key)?)).await.map_err(|_|ApiError::Internal)?
}
async fn edit(auth::Scoped(a):auth::Scoped,Path((item,id)):Path<(i64,i64)>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>,ApiError>{
    let d=description(v.get("description").ok_or_else(||bad("Требуется описание файла"))?)?;let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,actor|{
        let owner=crate::access::authorize(c,actor,"item",item,"modify")?;
        if c.execute("UPDATE item_file SET description=?1,updated_at=CURRENT_TIMESTAMP WHERE item_id=?2 AND id=?3",params![d,item,id])?==0{return Err(ApiError::Missing)}
        audit(c,actor,owner,item,id,"file.updated",&agent)?;
        Ok(json!({"data":row(c,item,id)?}))
    }).await?))
}
async fn remove(auth::Scoped(a):auth::Scoped,Path((item,id)):Path<(i64,i64)>,h:HeaderMap)->Result<StatusCode,ApiError>{
    let agent=auth::agent(&h);
    writes::run(a,move|c,actor|{
        let owner=crate::access::authorize(c,actor,"item",item,"modify")?;
        if c.execute("DELETE FROM item_file WHERE item_id=?1 AND id=?2",params![item,id])?==0{return Err(ApiError::Missing)}
        audit(c,actor,owner,item,id,"file.detached",&agent)?;
        Ok(Value::Null)
    }).await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn create_with_files(auth::Scoped(a):auth::Scoped,r:Option<Extension<crate::system::Runtime>>,h:HeaderMap,m:Multipart)->Result<(StatusCode,Json<Value>),ApiError>{
    let (body,uploads)=create_payload(m).await?;
    let storage=media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0));
    let agent=auth::agent(&h);
    let result=writes::run(a,move|c,actor|{
        let result=crate::item_write::save(c,actor,None,body,&agent)?;
        let item=result["data"]["payload"]["id"].as_i64().ok_or(ApiError::Internal)?;
        for u in uploads{
            persist(c,actor,item,storage.as_ref().ok_or(ApiError::Missing)?,u,&agent)?;
        }
        Ok(result)
    }).await?;
    Ok((StatusCode::CREATED,Json(result)))
}
pub(crate) fn routes()->Router<App>{
    Router::new()
        .route("/item/with-files",axum::routing::post(create_with_files).layer(DefaultBodyLimit::max(MAX_CREATE_BYTES+2*1024*1024)))
        .route("/item/{item}/files",get(listing).post(upload).layer(DefaultBodyLimit::max(MAX_FILE+1024*1024)))
        .route("/item/{item}/files/{id}",get(download).patch(edit).delete(remove))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn attachments_are_deduplicated_scoped_and_cloned(){
        let mut c=Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        crate::migrations::apply(&mut c).unwrap();
        crate::migrations::seed_local(&mut c).unwrap();
        c.execute_batch("INSERT INTO \"user\"(id,name,email) VALUES(2,'Other','other@test.invalid'); INSERT INTO item(id,user_id,title) VALUES(10,1,'A'),(11,1,'B'),(12,2,'Private');").unwrap();
        let root=std::env::temp_dir().join(format!("homestore-item-files-{}",crate::item_write::fresh_code().unwrap()));
        std::fs::create_dir_all(&root).unwrap();let root=root.canonicalize().unwrap();
        let storage=media::ImageStore::Local(root.clone());
        let bytes=b"%PDF-1.4 fixture".to_vec();
        let a=persist(&c,1,10,&storage,prepare("datasheet.pdf".into(),bytes.clone()).unwrap(),"test").unwrap();
        let id=a["data"]["id"].as_i64().unwrap();
        assert_eq!(a["attached"],true);
        assert_eq!(persist(&c,1,10,&storage,prepare("second.pdf".into(),bytes.clone()).unwrap(),"test").unwrap()["attached"],false);
        assert!(list(&c,2,10).is_err());assert!(key(&c,2,10,id).is_err());
        assert!(persist(&c,2,10,&storage,prepare("private.pdf".into(),bytes.clone()).unwrap(),"test").is_err());
        copy(&c,1,10,11).unwrap();
        assert_eq!(list(&c,1,11).unwrap()["data"][0]["sha256"],a["data"]["sha256"]);
        let k=key(&c,1,10,id).unwrap();let k=k.as_str().unwrap();
        assert_eq!(storage.read(k).unwrap(),bytes);
        assert!(response(k,b"changed".to_vec()).is_err());
        assert!(prepare("..".into(),vec![1]).is_err());assert!(!valid_key("documents/../bad.bin"));
        c.execute("DELETE FROM item WHERE id=10",[]).unwrap();
        assert_eq!(list(&c,1,11).unwrap()["data"].as_array().unwrap().len(),1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
