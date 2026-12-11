//! Content-addressed uploads and transactional image links.
use super::{App,ApiError,ApiResult,auth::{self,Scoped},media,parse_json,writes};
use axum::{Extension,extract::{Path,Multipart,DefaultBodyLimit},http::{HeaderMap,StatusCode},routing::{post,patch,delete},Json,Router};
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{collections::HashSet,fs,io::Write,path::Path as FsPath};
const MAX:usize=20*1024*1024;
fn bad(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
pub(crate) fn init(c:&Connection)->rusqlite::Result<()>{
    c.execute_batch("CREATE TABLE IF NOT EXISTS rust_image_upload(user_id INTEGER NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE,image_id INTEGER NOT NULL REFERENCES image(id) ON DELETE CASCADE,PRIMARY KEY(user_id,image_id))")
}
fn kind(k:&str)->Result<&str,ApiError>{if matches!(k,"item"|"store"|"category"|"warehouse"){Ok(k)}else{Err(ApiError::Missing)}}
fn target(c:&Connection,o:i64,k:&str,id:i64)->Result<(),ApiError>{
    let k=kind(k)?;
    if !c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {k} WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL)"),params![id,o],|r|r.get::<_,bool>(0))?{return Err(ApiError::Missing)}Ok(())
}
fn mutation_owner(c:&Connection,actor:i64,k:&str,id:i64)->Result<i64,ApiError>{
    if matches!(k,"item"|"store"|"warehouse"){crate::access::authorize(c,actor,k,id,"modify")}
    else{target(c,actor,k,id)?;Ok(actor)}
}
pub(crate) fn visible(c:&Connection,o:i64,id:i64)->Result<bool,ApiError>{
    if c.query_row("SELECT EXISTS(SELECT 1 FROM rust_image_upload WHERE user_id=?1 AND image_id=?2)",params![o,id],|r|r.get::<_,bool>(0))?{return Ok(true)}
    if c.query_row("SELECT EXISTS(SELECT 1 FROM \"user\" WHERE id=?2 AND avatar_id=?1 AND deleted_at IS NULL)",params![id,o],|r|r.get::<_,bool>(0))?{return Ok(true)}
    if c.query_row("SELECT EXISTS(SELECT 1 FROM vendor WHERE user_id=?2 AND logo_id=?1 AND deleted_at IS NULL)",params![id,o],|r|r.get::<_,bool>(0))?{return Ok(true)}
    for k in ["item","store","category","warehouse"]{
        if c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM image_m2m_{k} p JOIN {k} e ON e.id=p.{k}_id WHERE p.image_id=?1 AND e.user_id=?2 AND e.deleted_at IS NULL)"),params![id,o],|r|r.get::<_,bool>(0))?{return Ok(true)}
    }Ok(false)
}
pub(crate) fn read_visible(c:&Connection,o:i64,id:i64)->Result<bool,ApiError>{
    Ok(visible(c,o,id)?||c.query_row("SELECT EXISTS(SELECT 1 FROM \"user\" WHERE avatar_id=?1 AND deleted_at IS NULL)",[id],|r|r.get::<_,bool>(0))?||crate::access::image_read(c,o,id)?)
}
pub(crate) struct Meta{pub mime:&'static str,pub ext:&'static str,pub w:Option<u32>,pub h:Option<u32>}
fn safe_svg(data:&[u8])->Result<(),ApiError>{
    let invalid=||bad("file","Недопустимый или небезопасный SVG");
    let s=std::str::from_utf8(data).map_err(|_|invalid())?;
    if s.contains("<!DOCTYPE")||s.contains("<!ENTITY"){return Err(invalid())}
    let d=roxmltree::Document::parse(s).map_err(|_|invalid())?;
    if d.root_element().tag_name().name()!="svg"{return Err(invalid())}
    for n in d.descendants().filter(|n|n.is_element()){
        if !matches!(n.tag_name().name(),"svg"|"g"|"path"|"rect"|"circle"|"ellipse"|"line"|"polyline"|"polygon"|"defs"|"linearGradient"|"radialGradient"|"stop"|"clipPath"|"mask"|"pattern"|"symbol"|"use"|"title"|"desc"|"text"|"tspan"|"metadata"){return Err(invalid())}
        if n.tag_name().namespace().is_some_and(|ns|ns!="http://www.w3.org/2000/svg"){return Err(invalid())}
        for a in n.attributes(){
            let name=a.name().to_ascii_lowercase();let value=a.value().trim().to_ascii_lowercase();
            if name.starts_with("on")||name=="base"||name=="src"||value.contains("javascript:")||value.contains("@import")||value.contains('\\')||value.contains("/*"){return Err(invalid())}
            if name=="href"&&!value.starts_with('#'){return Err(invalid())}
            for tail in value.split("url(").skip(1){if !tail.trim_start_matches([' ','\'','"']).starts_with('#'){return Err(invalid())}}
        }
    }Ok(())
}
pub(crate) fn inspect(data:&[u8])->Result<Meta,ApiError>{
    if data.is_empty()||data.len()>MAX{return Err(bad("file","Размер изображения не должен превышать 20 МБ"))}
    if let Ok(format)=image::guess_format(data){
        let(mime,ext)=match format{image::ImageFormat::Png=>("image/png","png"),image::ImageFormat::Jpeg=>("image/jpeg","jpg"),image::ImageFormat::Gif=>("image/gif","gif"),image::ImageFormat::WebP=>("image/webp","webp"),_=>return Err(bad("file","Неподдерживаемый формат изображения"))};
        let(w,h)=image::ImageReader::with_format(std::io::Cursor::new(data),format).into_dimensions().map_err(|_|bad("file","Повреждённое изображение"))?;
        if w==0||h==0||w>12000||h>12000||u64::from(w)*u64::from(h)>32_000_000{return Err(bad("file","Слишком большое разрешение изображения"))}
        let mut reader=image::ImageReader::with_format(std::io::Cursor::new(data),format);
        let mut limits=image::Limits::default();limits.max_image_width=Some(12000);limits.max_image_height=Some(12000);limits.max_alloc=Some(256*1024*1024);reader.limits(limits);
        reader.decode().map_err(|_|bad("file","Повреждённое изображение"))?;
        return Ok(Meta{mime,ext,w:Some(w),h:Some(h)})
    }
    safe_svg(data)?;Ok(Meta{mime:"image/svg+xml",ext:"svg",w:None,h:None})
}
pub(crate) fn store_file(root:&FsPath,key:&str,data:&[u8])->Result<(),ApiError>{
    let path=root.join(key);let parent=path.parent().ok_or(ApiError::Internal)?;
    fs::create_dir_all(parent).map_err(|_|ApiError::Internal)?;
    let parent=parent.canonicalize().map_err(|_|ApiError::Internal)?;
    if !parent.starts_with(root){return Err(ApiError::Forbidden)}
    let path=parent.join(path.file_name().ok_or(ApiError::Internal)?);
    if path.exists(){
        if !path.canonicalize().map_err(|_|ApiError::Internal)?.starts_with(root){return Err(ApiError::Forbidden)}
        if fs::metadata(&path).map_err(|_|ApiError::Internal)?.len()==data.len() as u64 && fs::read(&path).map_err(|_|ApiError::Internal)?==data{return Ok(())}
        return Err(bad("file","Файл с этим хешем уже существует, но повреждён"))
    }
    let tmp=parent.join(format!(".upload-{}",crate::item_write::fresh_code()?));
    let result=(||->std::io::Result<()>{
        let mut f=fs::OpenOptions::new().create_new(true).write(true).open(&tmp)?;
        f.write_all(data)?;f.sync_all()?;drop(f);fs::rename(&tmp,&path)
    })();
    if result.is_err(){let _=fs::remove_file(tmp);return Err(ApiError::Internal)}Ok(())
}
fn image_row(c:&Connection,id:i64)->ApiResult{
    c.query_row("SELECT json_object('id',id,'url','/files/'||path,'sha256',sha256,'mime',mime,'width',width,'height',height,'size',size,'original_name',original_name,'alt',NULL,'weight',NULL,'created_at',CAST(created_at AS TEXT),'thumbs',CASE WHEN mime IN('image/png','image/jpeg','image/webp','image/gif') AND width>0 AND height>0 THEN json_object('cover',min(width,height),'contain',max(width,height)) ELSE NULL END) FROM image WHERE id=?1",[id],|r|r.get::<_,String>(0)).optional()?.map(parse_json).transpose()?.ok_or(ApiError::Missing)
}
pub(crate) fn alt(v:&Value)->Result<Option<String>,ApiError>{
    if v.is_null(){return Ok(None)}
    let s=v.as_str().filter(|s|s.chars().count()<=255).ok_or_else(||bad("alt","Некорректное описание"))?.trim();
    Ok((!s.is_empty()).then(||s.to_owned()))
}
fn attached(c:&Connection,o:i64,k:&str,id:i64,img:i64)->ApiResult{
    media::images(c,o,k,id)?.into_iter().find(|r|r["id"].as_i64()==Some(img)).ok_or(ApiError::Missing)
}
fn audit(c:&Connection,o:i64,k:&str,id:i64,action:&str,v:Value,agent:&str)->Result<(),ApiError>{audit_as(c,o,o,k,id,action,v,agent)}
fn audit_as(c:&Connection,actor:i64,o:i64,k:&str,id:i64,action:&str,mut v:Value,agent:&str)->Result<(),ApiError>{
    v["entity_type"]=json!(k);v["entity_id"]=json!(id);
    c.execute(&format!("INSERT INTO audit_log(actor_id,owner_id,{k}_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?2,?3,?4,?5,'127.0.0.1',?6,CURRENT_TIMESTAMP)"),params![actor,o,id,action,v.to_string(),agent])?;Ok(())
}
fn attach(c:&Connection,o:i64,k:&str,id:i64,img:i64,description:Option<String>,agent:&str)->Result<bool,ApiError>{attach_as(c,o,o,k,id,img,description,agent)}
fn attach_as(c:&Connection,actor:i64,o:i64,k:&str,id:i64,img:i64,description:Option<String>,agent:&str)->Result<bool,ApiError>{
    target(c,o,k,id)?;
    if !visible(c,actor,img)?{return Err(bad("images","Изображение недоступно"))}
    if c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM image_m2m_{k} WHERE {k}_id=?1 AND image_id=?2)"),params![id,img],|r|r.get::<_,bool>(0))?{return Ok(false)}
    c.execute(&format!("INSERT INTO image_m2m_{k}({k}_id,image_id,alt,weight,created_at,updated_at) VALUES(?1,?2,?3,(SELECT COALESCE(max(weight),-1)+1 FROM image_m2m_{k} WHERE {k}_id=?1),CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)"),params![id,img,description])?;
    audit_as(c,actor,o,k,id,"image.attached",json!({"image_id":img}),agent)?;Ok(true)
}
pub(crate) fn attach_input(c:&Connection,o:i64,k:&str,id:i64,v:&Value,agent:&str)->Result<(),ApiError>{attach_input_as(c,o,o,k,id,v,agent)}
pub(crate) fn attach_input_as(c:&Connection,actor:i64,o:i64,k:&str,id:i64,v:&Value,agent:&str)->Result<(),ApiError>{
    if v.is_null(){return Ok(())}
    let rows=v.as_array().filter(|r|r.len()<=1000).ok_or_else(||bad("images","Некорректный список изображений"))?;
    if rows.is_empty(){return Ok(())}
    kind(k)?;let mut seen=HashSet::new();
    for row in rows{
        let img=row["id"].as_i64().filter(|n|*n>0).ok_or_else(||bad("images","Некорректный ID изображения"))?;
        if seen.insert(img){attach_as(c,actor,o,k,id,img,alt(&row["alt"])?,agent)?;}
    }Ok(())
}
#[cfg(test)]
pub(crate) fn persist(c:&Connection,o:i64,root:&FsPath,name:&str,data:&[u8],meta:Meta)->ApiResult{
    persist_in(c,o,&media::ImageStore::Local(root.to_owned()),name,data,meta)
}
pub(crate) fn persist_in(c:&Connection,o:i64,storage:&media::ImageStore,name:&str,data:&[u8],meta:Meta)->ApiResult{
    let hash=format!("{:x}",Sha256::digest(data));let key=format!("images/src/{}.{}",hash,meta.ext);
    let name=name.rsplit(['\\','/']).next().unwrap_or("image").chars().filter(|c|!c.is_control()).take(255).collect::<String>();
    c.execute("INSERT INTO image(path,sha256,mime,width,height,original_name,size,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) ON CONFLICT(sha256) DO NOTHING",params![key,hash,meta.mime,meta.w,meta.h,name,data.len() as i64])?;
    let id:i64=c.query_row("SELECT id FROM image WHERE sha256=?1",[&hash],|r|r.get(0))?;
    let existing=image_row(c,id)?;
    let path=existing["url"].as_str().and_then(|s|s.strip_prefix("/files/")).filter(|s|s.starts_with("images/src/")&&s.rsplit('/').next().is_some_and(|n|n.starts_with(&hash)&&n.len()<=76)&&s.matches('/').count()==2&&!s.contains('\\')).ok_or_else(||bad("file","Некорректный путь существующего изображения"))?;
    storage.put(path,data,meta.mime)?;
    c.execute("INSERT OR IGNORE INTO rust_image_upload(user_id,image_id) VALUES(?1,?2)",params![o,id])?;
    Ok(existing)
}
async fn upload_body(a:App,r:Option<Extension<crate::system::Runtime>>,h:HeaderMap,mut multipart:Multipart,target_entity:Option<(String,i64)>)->Result<(StatusCode,Json<Value>),ApiError>{
    let storage=media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0)).ok_or_else(||bad("file","Хранилище изображений не настроено"))?;
    let agent=auth::agent(&h);let mut file=None;
    while let Some(field)=multipart.next_field().await.map_err(|_|bad("file","Ошибка загрузки"))?{
        if field.name()==Some("file"){
            if file.is_some(){return Err(bad("file","Требуется один файл"))}
            let name=field.file_name().unwrap_or("image").to_owned();
            let bytes=field.bytes().await.map_err(|_|bad("file","Ошибка загрузки"))?;
            file=Some((name,bytes));
        }
    }
    let(name,bytes)=file.ok_or_else(||bad("file","Файл не выбран"))?;
    let meta=tokio::task::spawn_blocking({let b=bytes.clone();move||inspect(&b)}).await.map_err(|_|ApiError::Internal)??;
    let v=writes::run(a,move|c,actor|{
        let o=if let Some((k,id))=&target_entity{mutation_owner(c,actor,k,*id)?}else{actor};
        let img=persist_in(c,actor,&storage,&name,&bytes,meta)?;
        let iid=img["id"].as_i64().ok_or(ApiError::Internal)?;
        if let Some((k,id))=target_entity{
            let added=attach_as(c,actor,o,&k,id,iid,None,&agent)?;
            Ok(json!({"data":attached(c,o,&k,id,iid)?,"attached":added,"duplicates_removed":0}))
        }else{Ok(json!({"data":img}))}
    }).await?;
    Ok((if v["attached"]==false{StatusCode::OK}else{StatusCode::CREATED},Json(v)))
}
async fn upload(Scoped(a):Scoped,r:Option<Extension<crate::system::Runtime>>,h:HeaderMap,m:Multipart)->Result<(StatusCode,Json<Value>),ApiError>{upload_body(a,r,h,m,None).await}
async fn upload_link(Scoped(a):Scoped,r:Option<Extension<crate::system::Runtime>>,Path((k,id)):Path<(String,i64)>,h:HeaderMap,m:Multipart)->Result<(StatusCode,Json<Value>),ApiError>{upload_body(a,r,h,m,Some((k,id))).await}
async fn edit(Scoped(a):Scoped,Path((k,id,img)):Path<(String,i64,i64)>,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>,ApiError>{
    let agent=auth::agent(&h);let desc=alt(&body["alt"])?;
    Ok(Json(writes::run(a,move|c,actor|{let o=mutation_owner(c,actor,&k,id)?;
        if c.execute(&format!("UPDATE image_m2m_{k} SET alt=?1,updated_at=CURRENT_TIMESTAMP WHERE {k}_id=?2 AND image_id=?3"),params![desc,id,img])?==0{return Err(ApiError::Missing)}
        audit_as(c,actor,o,&k,id,"image.alt_updated",json!({"image_id":img,"alt":desc}),&agent)?;
        Ok(json!({"data":attached(c,o,&k,id,img)?}))
    }).await?))
}
async fn remove(Scoped(a):Scoped,Path((k,id,img)):Path<(String,i64,i64)>,h:HeaderMap)->Result<StatusCode,ApiError>{
    let agent=auth::agent(&h);
    writes::run(a,move|c,actor|{let o=mutation_owner(c,actor,&k,id)?;
        if c.execute(&format!("DELETE FROM image_m2m_{k} WHERE {k}_id=?1 AND image_id=?2"),params![id,img])?>0{audit_as(c,actor,o,&k,id,"image.detached",json!({"image_id":img}),&agent)?;}
        Ok(Value::Null)
    }).await?;Ok(StatusCode::NO_CONTENT)
}
async fn reorder(Scoped(a):Scoped,Path((k,id)):Path<(String,i64)>,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>,ApiError>{
    let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,actor|{let o=mutation_owner(c,actor,&k,id)?;
        let mut order=Vec::new();let mut seen=HashSet::new();
        let existing=media::images(c,o,&k,id)?.iter().filter_map(|v|v["id"].as_i64()).collect::<Vec<_>>();
        for v in body["ids"].as_array().filter(|v|v.len()<=10000).ok_or_else(||bad("ids","Некорректный список"))?{
            let n=v.as_i64().filter(|n|existing.contains(n)&&seen.insert(*n)).ok_or_else(||bad("ids","Некорректный ID"))?;order.push(n);
        }
        for n in existing{if seen.insert(n){order.push(n)}}
        for (i,n) in order.iter().enumerate(){c.execute(&format!("UPDATE image_m2m_{k} SET weight=?1,updated_at=CURRENT_TIMESTAMP WHERE {k}_id=?2 AND image_id=?3"),params![i as i64,id,n])?;}
        audit_as(c,actor,o,&k,id,"image.reordered",json!({"ids":order}),&agent)?;Ok(json!({"ids":order}))
    }).await?))
}
fn set_logo(c:&Connection,o:i64,id:i64,logo:Option<i64>,agent:&str)->ApiResult{
    let before=c.query_row("SELECT logo_id FROM vendor WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL",params![id,o],|r|r.get::<_,Option<i64>>(0)).optional()?.ok_or(ApiError::Missing)?;
    if let Some(img)=logo{if !visible(c,o,img)?{return Err(ApiError::Missing)}}
    c.execute("UPDATE vendor SET logo_id=?1,updated_at=CURRENT_TIMESTAMP WHERE id=?2 AND user_id=?3",params![logo,id,o])?;
    if before!=logo{writes::audit(c,"vendor",o,id,"updated",json!({"changes":{"logo_id":[before,logo]}}),agent)?;}
    let v=crate::catalog::records(c,o,"vendor")?.into_iter().find(|v|v["id"].as_i64()==Some(id)).ok_or(ApiError::Missing)?;
    Ok(json!({"data":v}))
}
async fn logo(Scoped(a):Scoped,r:Option<Extension<crate::system::Runtime>>,Path(id):Path<i64>,h:HeaderMap,mut m:Multipart)->Result<Json<Value>,ApiError>{
    let storage=media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0)).ok_or_else(||bad("file","Хранилище изображений не настроено"))?;
    let mut file=None;
    while let Some(field)=m.next_field().await.map_err(|_|bad("file","Ошибка загрузки"))?{
        if field.name()==Some("file"){
            if file.is_some(){return Err(bad("file","Требуется один файл"))}
            let name=field.file_name().unwrap_or("logo").to_owned();
            file=Some((name,field.bytes().await.map_err(|_|bad("file","Ошибка загрузки"))?));
        }
    }
    let(name,bytes)=file.ok_or_else(||bad("file","Файл не выбран"))?;
    let meta=tokio::task::spawn_blocking({let b=bytes.clone();move||inspect(&b)}).await.map_err(|_|ApiError::Internal)??;
    let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,o|{
        crate::item_write::reference(c,o,"vendor",Some(id))?;
        let img=persist_in(c,o,&storage,&name,&bytes,meta)?;
        set_logo(c,o,id,Some(img["id"].as_i64().ok_or(ApiError::Internal)?),&agent)
    }).await?))
}
async fn remove_logo(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap)->Result<StatusCode,ApiError>{
    let agent=auth::agent(&h);writes::run(a,move|c,o|set_logo(c,o,id,None,&agent)).await?;Ok(StatusCode::NO_CONTENT)
}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/vendor/{id}/logo",post(logo).delete(remove_logo)).route("/image",post(upload)).route("/image/{kind}/{id}",post(upload_link).get(crate::thumbnails::legacy_redirect))
      .route("/image/{kind}/{id}/image/{image}/alt",patch(edit))
      .route("/image/{kind}/{id}/image/{image}",delete(remove))
      .route("/image/{kind}/{id}/image/reorder",post(reorder))
      .layer(DefaultBodyLimit::max(MAX+1024*1024))
}
#[cfg(test)]
#[path="tests/image_write.rs"]
mod tests;
