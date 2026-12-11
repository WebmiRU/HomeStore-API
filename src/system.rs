//! Local administrator settings and backup endpoints. No remote storage or
//! database switching until those backends are implemented.
use super::{App,ApiError,Config,auth::{self,Scoped},backup,item_write};
use axum::{Extension,Json,Router,body::{Body,Bytes},extract::{Path as AxPath,Query,DefaultBodyLimit},http::header,response::{Response,IntoResponse},routing::get};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{fs,io::{self,Write},path::{Path,PathBuf},sync::{Arc,Mutex}};
use tokio_util::io::ReaderStream;
type Result<T>=std::result::Result<T,ApiError>;
#[derive(Clone)]
pub(crate) struct Runtime(Arc<Inner>);
struct Inner{config:PathBuf,db:PathBuf,admin:i64,owner:i64,port:u16,images:Option<PathBuf>,gate:Mutex<()>}
fn invalid(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
fn io_error(e:io::Error)->ApiError{eprintln!("system I/O: {e}");ApiError::Internal}
fn defaults(port:u16)->Value{json!({
    "version":1,"single_user_mode":true,"console_colors":true,"listen":format!("127.0.0.1:{port}"),"admin_user_id":1,
    "database":{"driver":"sqlite","sqlite_path":"data/database.sqlite","postgres":{"host":"","port":5432,"database":"","user":"","password":"","ssl_mode":"require"}},
    "images":{"type":"local","path":"data/files","s3_id":""},
    "backup":{"type":"local","path":"data/backups","s3_id":"","include_images":true,"include_config":true,"include_db_credentials":false,"include_s3_credentials":false},"s3":[]
})}
fn overlay(base:&mut Value,patch:Value){
    if let Value::Object(map)=patch{
        if !base.is_object(){*base=json!({})}
        for(k,v)in map{overlay(&mut base[&k],v)}
    }else{*base=patch}
}
pub(crate) fn initial_config(c:&Config,port:u16)->Value{
    let mut v=defaults(port);overlay(&mut v,serde_json::to_value(c).expect("serializable config"));v
}
impl Runtime{
    pub(crate) fn new(path:&Path,db:&Path,admin:i64,owner:i64,port:u16,images:Option<PathBuf>)->io::Result<Self>{
        let base=std::env::current_dir()?;
        Ok(Self(Arc::new(Inner{config:base.join(path),db:db.canonicalize()?,admin,owner,port,images,gate:Mutex::new(())})))
    }
    pub(crate) fn is_admin(&self,id:i64)->bool{id>0&&id==self.0.admin}
    fn load(&self)->Result<Value>{
        let raw=fs::read(&self.0.config).map_err(io_error)?;
        if raw.len()>1024*1024{return Err(invalid("config","Слишком большая конфигурация"))}
        let mut v=defaults(self.0.port);
        let patch:Value=serde_json::from_slice(&raw).map_err(|_|invalid("config","Некорректная конфигурация"))?;
        if !patch.is_object(){return Err(invalid("config","Некорректная конфигурация"))}
        overlay(&mut v,patch);Ok(v)
    }
    fn base(&self)->&Path{self.0.config.parent().unwrap_or(Path::new("."))}
    fn backup_dir(&self,cfg:&Value)->Result<PathBuf>{
        if cfg["backup"]["type"]!="local"{return Err(invalid("backup","S3 пока не реализован"))}
        let p=cfg["backup"]["path"].as_str().filter(|s|!s.trim().is_empty()&&s.len()<=4096).ok_or_else(||invalid("backup.path","Укажите путь к архивам"))?;
        Ok(self.base().join(p))
    }
    fn response(&self,mut c:Value)->Value{
        c["database"]["postgres"]["password"]=json!("");
        if let Some(s)=c["s3"].as_array_mut(){for v in s{v["access_key"]=json!("");v["secret_key"]=json!("");}}
        // Until configurable listeners are ported, expose the actual address.
        c["listen"]=json!(format!("127.0.0.1:{}",self.0.port));
        json!({"config":c,"restart_required":false,"active_driver":"sqlite","active_single_user_mode":self.0.owner>0})
    }
    fn save(&self,c:&Value)->Result<()>{
        let data=serde_json::to_vec_pretty(c).map_err(|_|ApiError::Internal)?;
        let name=format!(".config-{}.tmp",item_write::fresh_code()?);
        let p=self.base().join(name);
        let result=(||->io::Result<()>{
            let mut opts=fs::OpenOptions::new();opts.write(true).create_new(true);
            #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;opts.mode(0o600);}
            let mut f=opts.open(&p)?;f.write_all(&data)?;f.sync_all()?;drop(f);
            fs::rename(&p,&self.0.config)
        })();let _=fs::remove_file(p);result.map_err(io_error)
    }
    fn validate_active(&self,c:&Value)->Result<()>{
        if c["database"]["driver"]!="sqlite"{return Err(invalid("database","Перезапустите с активной SQLite"))}
        let path=c["database"]["sqlite_path"].as_str().ok_or_else(||invalid("database","Некорректный путь базы"))?;
        if self.base().join(path).canonicalize().ok().as_ref()!=Some(&self.0.db){return Err(invalid("database","Конфигурация указывает не на активную базу; проверьте --db и config.json"))}
        if c["images"]["type"]!="local"||c["images"]["path"].as_str().and_then(|p|self.base().join(p).canonicalize().ok())!=self.0.images{return Err(invalid("images","Конфигурация не соответствует активному хранилищу изображений"))}
        if c["single_user_mode"].as_bool()!=Some(self.0.owner>0)||c["admin_user_id"].as_i64()!=Some(self.0.admin){return Err(invalid("config","Конфигурация режима или администратора отличается от активной"))}
        Ok(())
    }
}
async fn authorize(a:&App,r:&Runtime)->Result<()>{
    if !r.is_admin(a.owner){return Err(ApiError::Forbidden)}
    a.read(|_,_|Ok(Value::Null)).await?;Ok(())
}
async fn access(Scoped(a):Scoped,r:Option<Extension<Runtime>>)->Result<Json<Value>>{
    let allowed=r.as_ref().is_some_and(|r|r.0.is_admin(a.owner));
    if allowed{a.read(|_,_|Ok(Value::Null)).await?;}
    Ok(Json(json!({"allowed":allowed})))
}
async fn settings(Scoped(a):Scoped,Extension(r):Extension<Runtime>)->Result<Json<Value>>{
    authorize(&a,&r).await?;let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;Ok(Json(r.response(r.load()?)))
}
async fn save_settings(Scoped(a):Scoped,Extension(r):Extension<Runtime>,Json(body):Json<Value>)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
    let mut old=r.load()?;let exposed=r.response(old.clone())["config"].clone();
    // Only backup preferences are currently editable. Reject unsupported
    // changes rather than silently accepting a broken server configuration.
    for k in ["version","single_user_mode","console_colors","listen","admin_user_id","database","images","s3"]{
        if body.get(k).is_some_and(|v|v!=&exposed[k]){return Err(invalid(k,"Эта настройка пока не перенесена в Rust"))}
    }
    if let Some(v)=body.get("backup"){
        if v["type"]!="local"{return Err(invalid("backup.type","S3 пока не реализован"))}
        let mut next=old["backup"].clone();overlay(&mut next,v.clone());
        let _:backup::Options=options(&next)?;
        old["backup"]=next;r.backup_dir(&old)?;
    }
    r.save(&old)?;Ok(Json(r.response(old)))
}
fn options(v:&Value)->Result<backup::Options>{
    let flag=|k:&str|v[k].as_bool().ok_or_else(||invalid(k,"Ожидается логическое значение"));
    Ok(backup::Options{include_images:flag("include_images")?,include_config:flag("include_config")?,include_db_credentials:flag("include_db_credentials")?,include_s3_credentials:flag("include_s3_credentials")?})
}
fn valid_name(s:&str)->bool{
    let Some(s)=s.strip_prefix("homestore-").and_then(|s|s.strip_suffix(".zip"))else{return false};
    if s.len()!=53{return false}
    let b=s.as_bytes();b[8]==b'T'&&b[15]==b'Z'&&b[16]==b'-'&&b[..8].iter().chain(b[9..15].iter()).all(u8::is_ascii_digit)
        &&b[17..].iter().enumerate().all(|(i,x)|if matches!(i,8|13|18|23){*x==b'-'}else{x.is_ascii_hexdigit()})
}
async fn list(Scoped(a):Scoped,Extension(r):Extension<Runtime>)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    let v=tokio::task::spawn_blocking(move||->Result<Value>{
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;let dir=r.backup_dir(&r.load()?)?;
        let mut result=Vec::new();
        let rows=match fs::read_dir(dir){Ok(rows)=>rows,Err(e)if e.kind()==io::ErrorKind::NotFound=>return Ok(json!([])),Err(e)=>return Err(io_error(e))};
        for row in rows{
            let row=row.map_err(io_error)?;let name=row.file_name().to_string_lossy().to_string();
            if !valid_name(&name)||!row.file_type().map_err(io_error)?.is_file(){continue}
            let m=row.metadata().map_err(io_error)?;
            // Names have a UTC timestamp (also on existing Go backups).
            let s=&name[10..26];let modified=format!("{}-{}-{}T{}:{}:{}Z",&s[..4],&s[4..6],&s[6..8],&s[9..11],&s[11..13],&s[13..15]);
            result.push(json!({"name":name,"size":m.len(),"modified":modified}));
        }
        result.sort_by(|a,b|b["name"].as_str().cmp(&a["name"].as_str()));Ok(json!(result))
    }).await.map_err(|_|ApiError::Internal)??;
    Ok(Json(v))
}
async fn create(Scoped(a):Scoped,Extension(r):Extension<Runtime>,Json(opt):Json<backup::Options>)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    let v=tokio::task::spawn_blocking(move||->Result<Value>{
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;let cfg=r.load()?;r.validate_active(&cfg)?;
        let dir=r.backup_dir(&cfg)?;fs::create_dir_all(&dir).map_err(io_error)?;
        let db=a.db.lock().map_err(|_|ApiError::Internal)?;let tx=db.unchecked_transaction()?;
        auth::check_actor(&tx,a.owner,a.request_token.as_deref())?;
        let time:String=tx.query_row("SELECT strftime('%Y%m%dT%H%M%SZ','now')",[],|row|row.get(0))?;
        let name=format!("homestore-{time}-{}.zip",item_write::fresh_code()?);
        let temp=dir.join(format!(".backup-{}.tmp",item_write::fresh_code()?));
        let result=(||->Result<Value>{
            let mut opts=fs::OpenOptions::new();opts.read(true).write(true).create_new(true);
            #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;opts.mode(0o600);}
            let mut file=opts.open(&temp).map_err(io_error)?;
            let m=backup::create(&tx,r.0.images.as_deref(),cfg,opt,&mut file)?;
            file.sync_all().map_err(io_error)?;
            if file.metadata().map_err(io_error)?.len()>backup::MAX_ARCHIVE as u64{return Err(invalid("backup","Архив слишком большой"))}
            drop(file);tx.commit()?;
            fs::rename(&temp,dir.join(&name)).map_err(io_error)?;
            Ok(json!({"name":name,"manifest":m}))
        })();let _=fs::remove_file(temp);result
    }).await.map_err(|_|ApiError::Internal)??;Ok(Json(v))
}
async fn download(Scoped(a):Scoped,Extension(r):Extension<Runtime>,AxPath(name):AxPath<String>)->Result<Response>{
    authorize(&a,&r).await?;
    if !valid_name(&name){return Err(ApiError::Missing)}
    let dir=r.backup_dir(&r.load()?)?.canonicalize().map_err(|_|ApiError::Missing)?;
    let p=dir.join(&name);let meta=fs::symlink_metadata(&p).map_err(|_|ApiError::Missing)?;
    if !meta.is_file()||!p.canonicalize().map_err(|_|ApiError::Missing)?.starts_with(&dir){return Err(ApiError::Missing)}
    let file=tokio::fs::File::open(p).await.map_err(io_error)?;
    let size=file.metadata().await.map_err(io_error)?.len();
    Ok(([(header::CONTENT_TYPE,"application/zip".into()),(header::CONTENT_DISPOSITION,format!("attachment; filename=\"{name}\"")),(header::CONTENT_LENGTH,size.to_string())],Body::from_stream(ReaderStream::new(file))).into_response())
}
#[derive(Deserialize)]struct Restore{confirm:Option<String>,restore_config:Option<bool>}
async fn restore(Scoped(a):Scoped,Extension(r):Extension<Runtime>,Query(q):Query<Restore>,bytes:Bytes)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    if q.confirm.as_deref()!=Some("replace"){return Err(invalid("confirm","Подтвердите замену данных"))}
    if q.restore_config==Some(true){return Err(invalid("restore_config","Восстановление конфигурации пока не реализовано"))}
    let v=tokio::task::spawn_blocking(move||->Result<Value>{
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;let cfg=r.load()?;r.validate_active(&cfg)?;
        let mut db=a.db.lock().map_err(|_|ApiError::Internal)?;auth::check_actor(&db,a.owner,a.request_token.as_deref())?;
        backup::restore(&mut db,r.0.images.as_deref(),std::io::Cursor::new(bytes),r.0.admin,r.0.owner==0)?;
        Ok(json!({"data_restored":true,"config_saved":true,"reauthenticate":r.0.owner==0}))
    }).await.map_err(|_|ApiError::Internal)??;Ok(Json(v))
}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/system/access",get(access)).route("/system/settings",get(settings).put(save_settings))
        .route("/system/backups",get(list).post(create)).route("/system/backups/{name}",get(download))
        .route("/system/backups/restore",axum::routing::post(restore).layer(DefaultBodyLimit::max(backup::MAX_ARCHIVE)))
}
#[cfg(test)]
#[path="tests/system.rs"]
mod tests;
