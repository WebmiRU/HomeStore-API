use super::App;
use axum::{extract::{Request,State},http::{header,Method,StatusCode},response::{IntoResponse,Response},Json};
use serde_json::json;
use std::{io,path::{Component,Path,PathBuf}};

// Presentation only: keep canonical paths intact for filesystem access.
#[cfg(any(windows,test))]
fn friendly_windows_path(path:&str)->std::borrow::Cow<'_,str>{
    if let Some(unc)=path.strip_prefix(r"\\?\UNC\"){
        return std::borrow::Cow::Owned(format!(r"\\{unc}"));
    }
    if let Some(rest)=path.strip_prefix(r"\\?\"){
        let b=rest.as_bytes();
        if b.len()>=3&&b[0].is_ascii_alphabetic()&&b[1]==b':'&&b[2]==b'\\'{
            return std::borrow::Cow::Borrowed(rest);
        }
    }
    std::borrow::Cow::Borrowed(path)
}
pub(crate) fn display_path(path:&Path)->String{
    let text=path.to_string_lossy();
    #[cfg(windows)]
    {friendly_windows_path(&text).into_owned()}
    #[cfg(not(windows))]
    {text.into_owned()}
}

#[cfg(test)]
mod path_tests{
    use super::*;
    #[test]
    fn only_display_prefixes_are_removed(){
        for(input,expected)in [
            (r"\\?\C:\Users\Test\data\frontend",r"C:\Users\Test\data\frontend"),
            (r"\\?\UNC\server\share\frontend",r"\\server\share\frontend"),
            (r"C:\Users\Test",r"C:\Users\Test"),
            (r"\\server\share",r"\\server\share"),
            (r"\\?\Volume{abc}\data",r"\\?\Volume{abc}\data"),
            ("/tmp/frontend","/tmp/frontend"),
        ]{assert_eq!(friendly_windows_path(input),expected);}
    }
}

pub(crate) async fn not_implemented()->Response{
    (StatusCode::NOT_IMPLEMENTED,Json(json!({"message":"Rust endpoint not yet migrated"}))).into_response()
}
pub(crate) fn default_config_path()->PathBuf{
    if let Ok(exe)=std::env::current_exe(){
        if let Some(dir)=exe.parent(){
            // A packaged binary carries external static assets next to itself.
            // Development builds under target/release keep the project CWD.
            if dir.join("data/frontend/index.html").is_file(){return dir.join("config.json")}
        }
    }
    PathBuf::from("config.json")
}
pub(crate) fn find_frontend(explicit:Option<PathBuf>)->io::Result<Option<PathBuf>>{
    if let Some(p)=explicit{
        if !p.join("index.html").is_file(){return Err(io::Error::new(io::ErrorKind::NotFound,"Frontend index.html not found"))}
        return Ok(Some(p.canonicalize()?))
    }
    let mut paths=Vec::new();
    if let Ok(exe)=std::env::current_exe(){if let Some(p)=exe.parent(){paths.push(p.join("data/frontend"));}}
    paths.extend([PathBuf::from("frontend/.output/public"),PathBuf::from("data/frontend")]);
    for p in paths{if p.join("index.html").is_file(){return Ok(Some(p.canonicalize()?))}}
    Ok(None)
}
pub(crate) async fn frontend(State(a):State<App>,req:Request)->Response{
    frontend_at(a.frontend,req).await
}
pub(crate) async fn frontend_at(frontend:Option<PathBuf>,req:Request)->Response{
    if req.method()!=Method::GET && req.method()!=Method::HEAD{return StatusCode::METHOD_NOT_ALLOWED.into_response()}
    let Some(root)=frontend else{return StatusCode::NOT_FOUND.into_response()};
    let raw=req.uri().path().trim_start_matches('/');
    if raw.starts_with("api/")||raw=="api"||raw.starts_with("image/")||raw.starts_with("files/"){return not_implemented().await}
    let rel=Path::new(raw);
    if rel.components().any(|c|!matches!(c,Component::Normal(_)))||raw.contains('\\')||raw.contains('%'){return StatusCode::NOT_FOUND.into_response()}
    let candidate=root.join(if raw.is_empty(){"index.html"}else{raw});
    let path=match tokio::fs::canonicalize(candidate).await{
        Ok(p) if p.starts_with(&root)&&p.is_file()=>p,
        _ if rel.extension().is_none()&&!raw.starts_with("_nuxt/")=>root.join("index.html"),
        _=>return StatusCode::NOT_FOUND.into_response(),
    };
    let Ok(path)=tokio::fs::canonicalize(path).await else{return StatusCode::NOT_FOUND.into_response()};
    if !path.starts_with(&root){return StatusCode::NOT_FOUND.into_response()}
    let mime=mime_guess::from_path(&path).first_or_octet_stream().to_string();
    match tokio::fs::read(path).await{
        Ok(bytes)=>([(header::CONTENT_TYPE,mime),(header::X_CONTENT_TYPE_OPTIONS,"nosniff".into())],if req.method()==Method::HEAD{Vec::new()}else{bytes}).into_response(),
        Err(_)=>StatusCode::NOT_FOUND.into_response(),
    }
}

// The standalone scanner is a replaceable static resource, not part of EXE.
// With a selected frontend root, never fall back to another installation.
pub(crate) async fn scanner(State(a):State<App>)->Response{
    scanner_at(a.frontend).await
}
pub(crate) async fn scanner_at(frontend:Option<PathBuf>)->Response{
    let roots=if let Some(root)=frontend{vec![root]}else{
        let mut roots=Vec::new();
        if let Ok(exe)=std::env::current_exe(){if let Some(dir)=exe.parent(){roots.push(dir.join("data/frontend"));}}
        roots.push(PathBuf::from("frontend/public"));roots.push(PathBuf::from("data/frontend"));roots
    };
    for root in roots{
        let Ok(root)=tokio::fs::canonicalize(root).await else{continue};
        let Ok(path)=tokio::fs::canonicalize(root.join("scanner.html")).await else{continue};
        if !path.starts_with(&root){continue}
        let Ok(meta)=tokio::fs::metadata(&path).await else{continue};
        if !meta.is_file()||meta.len()>1024*1024{continue}
        if let Ok(bytes)=tokio::fs::read(path).await{
            return ([(header::CONTENT_TYPE,"text/html; charset=utf-8"),(header::X_CONTENT_TYPE_OPTIONS,"nosniff")],bytes).into_response()
        }
    }
    (StatusCode::NOT_FOUND,"scanner.html not installed; install data/frontend").into_response()
}
