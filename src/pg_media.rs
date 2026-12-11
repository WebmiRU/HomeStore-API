//! Native PostgreSQL image metadata with the existing local/S3 file store.
use super::{Result,native,write_pg,catalog_pg};
use crate::{ApiError,image_write,media};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use tokio_postgres::{GenericClient,Transaction};
use axum::{extract::Multipart,http::header,response::{Response,IntoResponse}};
fn err(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL media SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));ApiError::Internal
}
fn bad(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
async fn target(c:&impl GenericClient,o:i64,k:&str,id:i64)->Result<()>{
    if !matches!(k,"item"|"store"|"category"|"warehouse"){return Err(ApiError::Missing)}
    write_pg::reference(c,o,k,Some(id)).await
}
async fn mutation_owner(tx:&Transaction<'_>,actor:i64,k:&str,id:i64)->Result<i64>{
    let o=if matches!(k,"item"|"store"|"warehouse"){super::access_pg::owner(tx,actor,k,id).await?}else{actor};
    write_pg::catalog_lock(tx,o,true).await?;
    if matches!(k,"item"|"store"|"warehouse"){
        if super::access_pg::authorize(tx,actor,k,id,"modify").await?!=o{return Err(ApiError::Forbidden)}
    }else{target(tx,o,k,id).await?;}
    Ok(o)
}
pub(super) async fn audit(c:&impl GenericClient,o:i64,k:&str,id:i64,action:&str,v:Value,agent:&str)->Result<()>{audit_as(c,o,o,k,id,action,v,agent).await}
pub(super) async fn audit_as(c:&impl GenericClient,actor:i64,o:i64,k:&str,id:i64,action:&str,mut v:Value,agent:&str)->Result<()>{
    if !matches!(k,"item"|"store"|"category"|"warehouse"){return Err(ApiError::Missing)}
    v["entity_type"]=json!(k);v["entity_id"]=json!(id);
    c.execute(&format!("INSERT INTO public.audit_log(actor_id,owner_id,{k}_id,action,payload,client_ip,user_agent,created_at) VALUES($1,$2,$3,$4,$5::text::jsonb,'127.0.0.1',$6,CURRENT_TIMESTAMP)"),&[&actor,&o,&id,&action,&v.to_string(),&agent]).await.map_err(err)?;Ok(())
}
pub(super) async fn multipart(mut m:Multipart)->Result<(String,Vec<u8>)>{
    let mut file=None;
    while let Some(field)=m.next_field().await.map_err(|_|bad("file","Ошибка загрузки"))?{
        if field.name()==Some("file"){
            if file.is_some(){return Err(bad("file","Требуется один файл"))}
            let name=field.file_name().unwrap_or("image").to_owned();
            let b=field.bytes().await.map_err(|_|bad("file","Ошибка загрузки"))?;
            file=Some((name,b.to_vec()));
        }
    }
    file.ok_or_else(||bad("file","Файл не выбран"))
}
async fn row(c:&impl GenericClient,id:i64)->Result<Value>{
    let r=c.query_opt("SELECT jsonb_build_object('id',id,'url','/files/'||path,'sha256',sha256,'mime',mime,'width',width,'height',height,'size',size,'original_name',original_name,'alt',NULL,'weight',NULL,'created_at',created_at::text,'thumbs',CASE WHEN mime IN('image/png','image/jpeg','image/webp','image/gif') AND width>0 AND height>0 THEN jsonb_build_object('cover',least(width,height),'contain',greatest(width,height)) ELSE NULL END)::text FROM public.image WHERE id=$1",&[&id]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    crate::parse_json(r.get(0))
}
pub(super) async fn persist(c:&Transaction<'_>,o:i64,storage:media::ImageStore,name:String,data:Vec<u8>)->Result<Value>{
    let (meta,data,hash)=tokio::task::spawn_blocking(move||{
        let meta=image_write::inspect(&data)?;let hash=format!("{:x}",Sha256::digest(&data));Ok::<_,ApiError>((meta,data,hash))
    }).await.map_err(|_|ApiError::Internal)??;
    let key=format!("images/src/{}.{}",hash,meta.ext);
    let name=name.rsplit(['\\','/']).next().unwrap_or("image").chars().filter(|c|!c.is_control()).take(255).collect::<String>();
    let id=native::image_record(c,&key,&hash,meta.mime,meta.w.map(i64::from),meta.h.map(i64::from),&name,data.len() as i64).await?;
    tokio::task::spawn_blocking(move||storage.put(&key,&data,meta.mime)).await.map_err(|_|ApiError::Internal)??;
    c.execute("INSERT INTO public.rust_image_upload(user_id,image_id) VALUES($1,$2) ON CONFLICT DO NOTHING",&[&o,&id]).await.map_err(err)?;
    row(c,id).await
}
async fn attached(c:&impl GenericClient,o:i64,k:&str,id:i64,img:i64)->Result<Value>{
    catalog_pg::images(c,o,k,id).await?.into_iter().find(|r|r["id"].as_i64()==Some(img)).ok_or(ApiError::Missing)
}
pub(super) async fn upload(c:&Transaction<'_>,actor:i64,storage:media::ImageStore,name:String,data:Vec<u8>,entity:Option<(&str,i64)>,agent:&str)->Result<Value>{
    let o=if let Some((k,id))=entity{mutation_owner(c,actor,k,id).await?}else{write_pg::catalog_lock(c,actor,true).await?;actor};
    let v=persist(c,actor,storage,name,data).await?;
    if let Some((k,id))=entity{
        let iid=v["id"].as_i64().ok_or(ApiError::Internal)?;
        let added=write_pg::attach_as(c,actor,o,k,id,iid,None,agent).await?;
        Ok(json!({"data":attached(c,o,k,id,iid).await?,"attached":added,"duplicates_removed":0}))
    }else{Ok(json!({"data":v}))}
}
pub(super) async fn edit(c:&Transaction<'_>,actor:i64,k:&str,id:i64,img:i64,body:Value,agent:&str)->Result<Value>{
    let o=mutation_owner(c,actor,k,id).await?;let desc=image_write::alt(&body["alt"])?;
    if c.execute(&format!("UPDATE public.image_m2m_{k} SET alt=$1,updated_at=CURRENT_TIMESTAMP WHERE {k}_id=$2 AND image_id=$3"),&[&desc,&id,&img]).await.map_err(err)?==0{return Err(ApiError::Missing)}
    audit_as(c,actor,o,k,id,"image.alt_updated",json!({"image_id":img,"alt":desc}),agent).await?;
    Ok(json!({"data":attached(c,o,k,id,img).await?}))
}
pub(super) async fn remove(c:&Transaction<'_>,actor:i64,k:&str,id:i64,img:i64,agent:&str)->Result<()>{
    let o=mutation_owner(c,actor,k,id).await?;
    if c.execute(&format!("DELETE FROM public.image_m2m_{k} WHERE {k}_id=$1 AND image_id=$2"),&[&id,&img]).await.map_err(err)?>0{audit_as(c,actor,o,k,id,"image.detached",json!({"image_id":img}),agent).await?;}
    Ok(())
}
pub(super) async fn reorder(c:&Transaction<'_>,actor:i64,k:&str,id:i64,body:Value,agent:&str)->Result<Value>{
    let o=mutation_owner(c,actor,k,id).await?;
    let existing=catalog_pg::images(c,o,k,id).await?.iter().filter_map(|v|v["id"].as_i64()).collect::<Vec<_>>();
    let mut order=Vec::new();let mut seen=std::collections::HashSet::new();
    for v in body["ids"].as_array().filter(|v|v.len()<=10000).ok_or_else(||bad("ids","Некорректный список"))?{
        let n=v.as_i64().filter(|n|existing.contains(n)&&seen.insert(*n)).ok_or_else(||bad("ids","Некорректный ID"))?;order.push(n);
    }
    for n in existing{if seen.insert(n){order.push(n)}}
    for(i,n)in order.iter().enumerate(){c.execute(&format!("UPDATE public.image_m2m_{k} SET weight=$1,updated_at=CURRENT_TIMESTAMP WHERE {k}_id=$2 AND image_id=$3"),&[&(i as i64),&id,n]).await.map_err(err)?;}
    audit_as(c,actor,o,k,id,"image.reordered",json!({"ids":order}),agent).await?;Ok(json!({"ids":order}))
}
pub(super) async fn logo(c:&Transaction<'_>,o:i64,id:i64,img:Option<i64>,agent:&str)->Result<Value>{
    let before:Option<i64>=c.query_opt("SELECT logo_id FROM public.vendor WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL",&[&id,&o]).await.map_err(err)?.ok_or(ApiError::Missing)?.get(0);
    if let Some(i)=img{if !write_pg::image_visible(c,o,i).await?{return Err(ApiError::Missing)}}
    c.execute("UPDATE public.vendor SET logo_id=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2 AND user_id=$3",&[&img,&id,&o]).await.map_err(err)?;
    if before!=img{write_pg::audit(c,"vendor",o,id,"updated",json!({"changes":{"logo_id":[before,img]}}),agent).await?;}
    let v=catalog_pg::records(c,o,"vendor").await?.into_iter().find(|v|v["id"].as_i64()==Some(id)).ok_or(ApiError::Missing)?;
    Ok(json!({"data":v}))
}
async fn visible(c:&impl GenericClient,o:i64,id:i64)->Result<bool>{
    Ok(write_pg::image_visible(c,o,id).await?||super::access_pg::image_read(c,o,id).await?||c.query_one("SELECT EXISTS(SELECT 1 FROM public.\"user\" WHERE avatar_id=$1 AND deleted_at IS NULL)",&[&id]).await.map_err(err)?.get::<_,bool>(0))
}
pub(super) async fn original_mime(c:&impl GenericClient,o:i64,filename:&str)->Result<String>{
    if !media::valid_filename(filename){return Err(ApiError::Missing)}
    let key=format!("images/src/{filename}");
    let r=c.query_opt("SELECT id,mime FROM public.image WHERE path=$1",&[&key]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    let id:i64=r.get(0);let mime:String=r.get(1);
    if !media::image_mime(&mime)||!visible(c,o,id).await?{return Err(ApiError::Missing)}
    Ok(mime)
}
pub(super) async fn original(storage:media::ImageStore,filename:String,mime:String)->Result<Response>{
    let key=format!("images/src/{filename}");
    let b=tokio::task::spawn_blocking(move||storage.read(&key)).await.map_err(|_|ApiError::Internal)??;
    Ok(([(header::CONTENT_TYPE,mime),(header::X_CONTENT_TYPE_OPTIONS,"nosniff".into()),(header::CONTENT_SECURITY_POLICY,"sandbox; default-src 'none'; style-src 'unsafe-inline'".into())],b).into_response())
}
pub(super) async fn thumb_info(c:&impl GenericClient,o:i64,key:&str,hash:&str)->Result<Value>{
    if !crate::thumbnails::valid_key(key,hash){return Err(ApiError::Missing)}
    let r=c.query_opt("SELECT id,path,mime FROM public.image WHERE sha256=$1",&[&hash]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    let id:i64=r.get(0);let path:String=r.get(1);let mime:String=r.get(2);
    if !visible(c,o,id).await?||!path.strip_prefix("images/src/").is_some_and(|p|media::valid_filename(p)&&p.starts_with(hash)){return Err(ApiError::Missing)}
    let r=c.query_opt("SELECT width,height,crop FROM public.thumbnail WHERE key=$1",&[&key]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    let w:i64=r.get(0);let h:i64=r.get(1);let crop:String=r.get(2);
    if !(1..=1600).contains(&w)||!(1..=1600).contains(&h)||!matches!(crop.as_str(),"cover"|"contain"){return Err(ApiError::Missing)}
    Ok(json!({"path":path,"mime":mime,"w":w,"h":h,"crop":crop}))
}
