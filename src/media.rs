//! Owner-scoped local original media.
use super::{ApiError,parse_json,auth};
use axum::{extract::Path,http::{header,StatusCode},response::{IntoResponse,Response}};
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::Value;

pub(crate) fn images(c:&Connection,owner:i64,kind:&str,id:i64)->Result<Vec<Value>,ApiError>{
    if !matches!(kind,"item"|"store"|"category"|"warehouse"){return Err(ApiError::Internal)}
    let sql=format!("SELECT json_object('id',i.id,'url','/files/'||i.path,'sha256',i.sha256,'mime',i.mime,'width',i.width,'height',i.height,'size',i.size,'original_name',i.original_name,'alt',p.alt,'weight',p.weight,'created_at',CAST(i.created_at AS TEXT),'thumbs',CASE WHEN i.mime IN('image/png','image/jpeg','image/webp','image/gif') AND i.width>0 AND i.height>0 THEN json_object('cover',min(i.width,i.height),'contain',max(i.width,i.height)) ELSE NULL END) FROM image i JOIN image_m2m_{kind} p ON p.image_id=i.id JOIN {kind} e ON e.id=p.{kind}_id WHERE e.user_id=?1 AND e.id=?2 AND i.path IS NOT NULL ORDER BY p.weight,p.id");
    let mut stmt=c.prepare(&sql)?;
    let rows=stmt.query_map(params![owner,id],|r|r.get::<_,String>(0))?;
    rows.map(|r|parse_json(r?)).collect()
}
pub(crate) fn valid_filename(s:&str)->bool{
    let Some((hash,ext))=s.split_once('.')else{return false};
    hash.len()==64&&hash.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))&&!ext.is_empty()&&ext.len()<=10&&ext.bytes().all(|b|b.is_ascii_alphanumeric())
}
fn image_mime(s:&str)->bool{
    matches!(s,"image/jpeg"|"image/png"|"image/gif"|"image/webp"|"image/avif"|"image/svg+xml"|"image/bmp"|"image/x-icon"|"image/vnd.microsoft.icon")
}
pub(crate) async fn original(auth::Scoped(a):auth::Scoped,Path(filename):Path<String>)->Response{
    if !valid_filename(&filename){return StatusCode::NOT_FOUND.into_response()}
    let Some(root)=a.image_root.clone()else{return StatusCode::NOT_FOUND.into_response()};
    let key=format!("images/src/{filename}");
    let find=key.clone();
    let result=a.read(move|c,o|{
        let sql=r#"SELECT mime FROM image i WHERE i.path=?2 AND (
        EXISTS(SELECT 1 FROM rust_image_upload p WHERE p.image_id=i.id AND p.user_id=?1) OR
        EXISTS(SELECT 1 FROM "user" u WHERE u.avatar_id=i.id AND u.deleted_at IS NULL) OR
        EXISTS(SELECT 1 FROM image_m2m_item p JOIN item e ON e.id=p.item_id WHERE p.image_id=i.id AND e.user_id=?1 AND e.deleted_at IS NULL) OR
        EXISTS(SELECT 1 FROM image_m2m_store p JOIN store e ON e.id=p.store_id WHERE p.image_id=i.id AND e.user_id=?1 AND e.deleted_at IS NULL) OR
        EXISTS(SELECT 1 FROM image_m2m_category p JOIN category e ON e.id=p.category_id WHERE p.image_id=i.id AND e.user_id=?1 AND e.deleted_at IS NULL) OR
        EXISTS(SELECT 1 FROM image_m2m_warehouse p JOIN warehouse e ON e.id=p.warehouse_id WHERE p.image_id=i.id AND e.user_id=?1 AND e.deleted_at IS NULL))"#;
        let mime=c.query_row(sql,params![o,find],|r|r.get::<_,String>(0)).optional()?.ok_or(ApiError::Missing)?;
        Ok(serde_json::json!(mime))
    }).await;
    let mime=match result{Ok(v)=>v.0.as_str().unwrap_or("").to_owned(),Err(e)=>return e.into_response()};
    if !image_mime(&mime){return StatusCode::NOT_FOUND.into_response()}
    let Ok(path)=tokio::fs::canonicalize(root.join(&key)).await else{return StatusCode::NOT_FOUND.into_response()};
    if !path.starts_with(&root){return StatusCode::NOT_FOUND.into_response()}
    let Ok(meta)=tokio::fs::metadata(&path).await else{return StatusCode::NOT_FOUND.into_response()};
    if !meta.is_file()||meta.len()>20*1024*1024{return StatusCode::NOT_FOUND.into_response()}
    match tokio::fs::read(path).await{
        Ok(b) if b.len()<=20*1024*1024 => ([
            (header::CONTENT_TYPE,mime),
            (header::X_CONTENT_TYPE_OPTIONS,"nosniff".into()),
            (header::CONTENT_SECURITY_POLICY,"sandbox; default-src 'none'; style-src 'unsafe-inline'".into())
        ],b).into_response(),
        _=>StatusCode::NOT_FOUND.into_response()
    }
}
