//! Owner-scoped original media, local or S3.
use super::{ApiError,parse_json,auth};
use axum::{Extension,extract::Path,http::{header,StatusCode},response::{IntoResponse,Response}};
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::Value;
use std::{path::PathBuf,io::Read};
use crate::system::Runtime;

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
pub(crate) fn original_key(s:&str)->bool{
    s.strip_prefix("images/src/").is_some_and(valid_filename)||crate::item_files::valid_key(s)
}
pub(crate) fn image_mime(s:&str)->bool{
    matches!(s,"image/jpeg"|"image/png"|"image/gif"|"image/webp"|"image/avif"|"image/svg+xml"|"image/bmp"|"image/x-icon"|"image/vnd.microsoft.icon")
}
#[derive(Clone)]
pub(crate) enum ImageStore{Local(PathBuf),Remote{profile:Value,cache:PathBuf}}
impl ImageStore{
    pub(crate) fn resolve(a:&crate::App,r:Option<&Runtime>)->Option<Self>{
        r.and_then(Runtime::image_storage).or_else(||a.image_root.clone().map(Self::Local))
    }
    pub(crate) fn cache(&self)->&std::path::Path{
        match self{Self::Local(root)=>root,Self::Remote{cache,..}=>cache}
    }
    pub(crate) fn read(&self,key:&str)->Result<Vec<u8>,ApiError>{
        if !original_key(key){return Err(ApiError::Missing)}
        match self{
            Self::Remote{profile,..}=>crate::s3::S3::new(profile)?.get_original(key),
            Self::Local(root)=>{
                let p=root.join(key).canonicalize().map_err(|_|ApiError::Missing)?;
                if !p.starts_with(root){return Err(ApiError::Missing)}
                let file=std::fs::File::open(p).map_err(|_|ApiError::Missing)?;
                let meta=file.metadata().map_err(|_|ApiError::Missing)?;
                if !meta.is_file()||meta.len()>20*1024*1024{return Err(ApiError::Missing)}
                let mut b=Vec::new();file.take(20*1024*1024+1).read_to_end(&mut b).map_err(|_|ApiError::Missing)?;
                if b.len()>20*1024*1024{return Err(ApiError::Missing)}
                Ok(b)
            }
        }
    }
    pub(crate) fn put(&self,key:&str,data:&[u8],mime:&str)->Result<(),ApiError>{
        if !original_key(key){return Err(ApiError::Missing)}
        match self{
            Self::Local(root)=>crate::image_write::store_file(root,key,data),
            Self::Remote{profile,..}=>crate::s3::S3::new(profile)?.put_original(key,data,mime),
        }
    }
}
pub(crate) async fn original(auth::Scoped(a):auth::Scoped,r:Option<Extension<Runtime>>,Path(filename):Path<String>)->Response{
    if !valid_filename(&filename){return StatusCode::NOT_FOUND.into_response()}
    let Some(storage)=ImageStore::resolve(&a,r.as_ref().map(|r|&r.0))else{return StatusCode::NOT_FOUND.into_response()};
    let key=format!("images/src/{filename}");
    let find=key.clone();
    let result=a.read(move|c,o|{
        let (id,mime)=c.query_row("SELECT id,mime FROM image WHERE path=?1",[find],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?.ok_or(ApiError::Missing)?;
        if !crate::image_write::read_visible(c,o,id)?{return Err(ApiError::Missing)}
        Ok(serde_json::json!(mime))
    }).await;
    let mime=match result{Ok(v)=>v.0.as_str().unwrap_or("").to_owned(),Err(e)=>return e.into_response()};
    if !image_mime(&mime){return StatusCode::NOT_FOUND.into_response()}
    match tokio::task::spawn_blocking(move||storage.read(&key)).await{
        Ok(Ok(b)) => ([
            (header::CONTENT_TYPE,mime),
            (header::X_CONTENT_TYPE_OPTIONS,"nosniff".into()),
            (header::CONTENT_SECURITY_POLICY,"sandbox; default-src 'none'; style-src 'unsafe-inline'".into())
        ],b).into_response(),
        Ok(Err(e))=>e.into_response(),
        Err(_)=>ApiError::Internal.into_response()
    }
}
