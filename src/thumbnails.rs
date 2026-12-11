//! Generate bounded, disk-cached WebP previews without an AVIF encoder.
use super::{ApiError,auth::Scoped,image_write,media};
use axum::{Extension,extract::Path,http::header,response::{Response,IntoResponse}};
use rusqlite::OptionalExtension;
use serde_json::json;
use std::{fs,io::Cursor,path::Path as FsPath,sync::Mutex};
static RENDER:Mutex<()>=Mutex::new(());
const MAX: u64=20*1024*1024;
fn read(root:&FsPath,key:&str)->Result<Vec<u8>,ApiError>{
    let p=root.join(key).canonicalize().map_err(|_|ApiError::Missing)?;
    if !p.starts_with(root){return Err(ApiError::Forbidden)}
    let m=fs::metadata(&p).map_err(|_|ApiError::Missing)?;
    if !m.is_file()||m.len()>MAX{return Err(ApiError::Missing)}
    let b=fs::read(p).map_err(|_|ApiError::Missing)?;
    if b.len() as u64>MAX{return Err(ApiError::Missing)}Ok(b)
}
fn render(b:&[u8],w:u32,h:u32,cover:bool)->Result<Vec<u8>,ApiError>{
    let mut r=image::ImageReader::new(Cursor::new(b)).with_guessed_format().map_err(|_|ApiError::Missing)?;
    let mut l=image::Limits::default();l.max_image_width=Some(12000);l.max_image_height=Some(12000);l.max_alloc=Some(256*1024*1024);r.limits(l);
    let im=r.decode().map_err(|_|ApiError::Missing)?;
    let thumb=if cover{if im.width()<w||im.height()<h{return Err(ApiError::Missing)}im.resize_to_fill(w,h,image::imageops::FilterType::Triangle)}
        else{if im.width()<=w&&im.height()<=h{return Err(ApiError::Missing)}im.resize(w,h,image::imageops::FilterType::Triangle)};
    let mut out=Cursor::new(Vec::new());
    thumb.write_to(&mut out,image::ImageFormat::WebP).map_err(|_|ApiError::Internal)?;
    Ok(out.into_inner())
}
pub(crate) fn valid_key(key:&str,hash:&str)->bool{
    hash.len()==64&&hash.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))&&!key.is_empty()&&key.len()<=40&&key.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_')
}
pub(crate) async fn legacy_redirect(Path((key,hash)):Path<(String,String)>)->Result<axum::response::Redirect,ApiError>{
    if !valid_key(&key,&hash){return Err(ApiError::Missing)}
    Ok(axum::response::Redirect::temporary(&format!("/files/images/src/thumb/{key}/{hash}")))
}
fn cached_mime(b:&[u8])->Option<&'static str>{
    if b.len()>=16&&&b[4..8]==b"ftyp"&&matches!(&b[8..12],b"avif"|b"avis"){return Some("image/avif")}
    match image::guess_format(b).ok()?{
        image::ImageFormat::WebP=>Some("image/webp"),
        image::ImageFormat::Jpeg=>Some("image/jpeg"),
        image::ImageFormat::Png=>Some("image/png"),
        _=>None,
    }
}
// Rust writes lossless WebP. Reject truncated files, wrong formats and
// dimensions before serving the cache. Reading the header is much cheaper
// than decoding and resizing the original again.
fn rust_cached(root:&FsPath,key:&str,w:u32,h:u32,cover:bool)->Option<Vec<u8>>{
    let b=read(root,key).ok()?;
    if b.len()<12||&b[..4]!=b"RIFF"||&b[8..12]!=b"WEBP"{return None}
    let length=u32::from_le_bytes(b[4..8].try_into().ok()?) as u64+8;
    if length!=b.len() as u64{return None}
    let (x,y)=image::ImageReader::with_format(Cursor::new(&b),image::ImageFormat::WebP).into_dimensions().ok()?;
    if x==0||y==0||x>w||y>h||(cover&&(x!=w||y!=h)){return None}
    Some(b)
}
// Only remove the derived cache entry, never an original or a path whose
// parent resolves outside the configured image directory.
fn discard_cache(root:&FsPath,key:&str){
    let p=root.join(key);
    let Some(parent)=p.parent().and_then(|p|p.canonicalize().ok())else{return};
    if !parent.starts_with(root){return}
    if let Some(name)=p.file_name(){
        let _=fs::remove_file(parent.join(name));
    }
}
pub(crate) async fn get(Scoped(a):Scoped,r:Option<Extension<crate::system::Runtime>>,Path((key,hash)):Path<(String,String)>)->Result<Response,ApiError>{
    if !valid_key(&key,&hash){return Err(ApiError::Missing)}
    let storage=media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0)).ok_or(ApiError::Missing)?;
    let k=key.clone();let h=hash.clone();
    let v=a.read(move|c,o|{
        let (id,path,mime):(i64,String,String)=c.query_row("SELECT id,path,mime FROM image WHERE sha256=?1",[&h],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(ApiError::Missing)?;
        if !image_write::read_visible(c,o,id)?{return Err(ApiError::Missing)}
        let filename=path.strip_prefix("images/src/").filter(|p|media::valid_filename(p)).ok_or(ApiError::Missing)?;
        if !filename.starts_with(&h){return Err(ApiError::Missing)}
        let (w,h,crop):(u32,u32,String)=c.query_row("SELECT width,height,crop FROM thumbnail WHERE key=?1",[k],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(ApiError::Missing)?;
        if w==0||h==0||w>1600||h>1600||!matches!(crop.as_str(),"cover"|"contain"){return Err(ApiError::Missing)}
        Ok(json!({"path":path,"mime":mime,"w":w,"h":h,"crop":crop}))
    }).await?.0;
    preview(storage,key,hash,v).await
}
pub(crate) async fn preview(storage:media::ImageStore,key:String,hash:String,v:serde_json::Value)->Result<Response,ApiError>{
    let data=tokio::task::spawn_blocking(move||{
        let root=storage.cache();
        let path=v["path"].as_str().ok_or(ApiError::Internal)?;
        let mime=v["mime"].as_str().ok_or(ApiError::Internal)?;
        // Reuse cached previews produced by the Go backend before decoding originals.
        if mime!="image/svg+xml" {
            if let Ok(b)=read(root,&format!("images/thumbnails/{key}/{hash}")){
                if let Some(m)=cached_mime(&b){return Ok((b,m.into()))}
            }
        }
        // Legacy AVIF and SVG are served unmodified; no heavy decoder or renderer.
        if !matches!(mime,"image/jpeg"|"image/png"|"image/webp"|"image/gif"){
            if mime=="image/svg+xml"{return Ok((storage.read(path)?,mime.to_owned()))}
            return Err(ApiError::Missing)
        }
        let cache=format!("images/rust-thumbnails/{key}/{hash}.webp");
        let w=v["w"].as_u64().ok_or(ApiError::Internal)? as u32;let h=v["h"].as_u64().ok_or(ApiError::Internal)? as u32;
        let cover=v["crop"]=="cover";
        if let Some(b)=rust_cached(root,&cache,w,h,cover){return Ok((b,"image/webp".into()))}
        let _guard=RENDER.lock().map_err(|_|ApiError::Internal)?;
        if let Some(b)=rust_cached(root,&cache,w,h,cover){return Ok((b,"image/webp".into()))}
        let b=storage.read(path)?;
        let thumb=render(&b,w,h,cover)?;
        discard_cache(root,&cache);
        // A read-only or broken cache should not prevent viewing a valid
        // original. The next request can attempt to cache it again.
        if image_write::store_file(root,&cache,&thumb).is_err(){warnln!("Could not cache thumbnail: {key}");}
        Ok((thumb,"image/webp".into()))
    }).await.map_err(|_|ApiError::Internal)??;
    Ok(([(header::CONTENT_TYPE,data.1),(header::X_CONTENT_TYPE_OPTIONS,"nosniff".into()),(header::CONTENT_SECURITY_POLICY,"sandbox; default-src 'none'; style-src 'unsafe-inline'".into())],data.0).into_response())
}
#[cfg(test)]
#[path="tests/thumbnails.rs"]
mod tests;
