//! Administrator settings, local/remote storage and portable backups.
use super::{App,ApiError,Config,auth::{self,Scoped},backup,item_write};
use axum::{Extension,Json,Router,body::Body,extract::{Path as AxPath,Query,State},http::{header,HeaderMap,StatusCode},response::{Response,IntoResponse},routing::get};
use serde::Deserialize;
use rusqlite::OptionalExtension;
use serde_json::{json,Value};
use std::{fs,io::{self,Write},path::{Path,PathBuf},sync::{Arc,Mutex}};
use tokio_util::io::{ReaderStream,StreamReader};
use futures_util::TryStreamExt;
use tokio::io::AsyncReadExt;
type Result<T>=std::result::Result<T,ApiError>;
#[path="backup_jobs.rs"] mod jobs;
#[path="update_check.rs"] mod update_check;
#[path="update_schedule.rs"] mod update_schedule;
#[path="update_download.rs"] mod update_download;
#[path="update_install.rs"] mod update_install;
#[path="update_controller.rs"] mod update_controller;
#[path="update_prepare.rs"] mod update_prepare;
#[path="update_backup.rs"] mod update_backup;
pub(crate) fn update_mutation_guard(path:&str,method:&axum::http::Method)->Result<Option<tokio::sync::OwnedRwLockReadGuard<()>>>{
    if matches!(*method,axum::http::Method::GET|axum::http::Method::HEAD|axum::http::Method::OPTIONS)||update_prepare::control_path(path,method){return Ok(None)}
    Ok(Some(update_prepare::write_permit()?))
}
static SERVER_INSTALLATION_LOCK:std::sync::OnceLock<fs::File>=std::sync::OnceLock::new();
pub(crate) fn enable_update_controller(config:&Path,port:u16,console:bool,allowed:bool){
    if allowed&&SERVER_INSTALLATION_LOCK.get().is_some(){update_controller::enable(config,port,console);}
}
pub(crate) async fn update_shutdown(){update_controller::shutdown().await}
pub(crate) async fn run_update_handoff(path:PathBuf)->std::io::Result<()>{
    tokio::task::spawn_blocking(move||update_controller::run(path)).await.map_err(std::io::Error::other)?.map_err(update_error)
}
pub(crate) fn update_install_status()->Result<Json<Value>>{Ok(Json(update_controller::status()?))}
pub(crate) async fn update_install_start(r:Runtime,v:Value)->Result<Json<Value>>{
    let version=v["version"].as_str().ok_or(ApiError::Bad("version required"))?.to_owned();
    if v["confirm"]!="install"{return Err(ApiError::Bad("explicit update confirmation required"))}
    let backup_id=v.get("backup_id").and_then(Value::as_str).map(str::to_owned);
    let skip=v["skip_backup"].as_bool().unwrap_or(false);
    if skip&&backup_id.is_some(){return Err(ApiError::Bad("conflicting backup selection"))}
    let value=tokio::task::spawn_blocking(move||{
        let _gate=r.0.gate.try_lock().map_err(|_|invalid("update","Дождитесь завершения активных задач"))?;
        let cfg=r.load()?;r.validate_active(&cfg)?;
        if configured_port(&r.0.config,cfg["listen"].as_str()).map_err(io_error)?!=r.0.port||
            lan_address(cfg["lan_ip"].as_str())?!=r.0.lan{
            return Err(invalid("update","Сначала перезапустите программу с сохранёнными настройками"))
        }
        let jobs=serde_json::to_value(r.0.jobs.list()?).map_err(|_|ApiError::Internal)?;
        if jobs.as_array().is_some_and(|a|a.iter().any(|j|matches!(j["status"].as_str(),Some("queued"|"running"|"cancelling")))){
            return Err(invalid("update","Дождитесь завершения резервного копирования"))
        }
        update_prepare::install(&version,backup_id.as_deref(),||{
            let selection=if let Some(id)=backup_id.as_deref(){
                let job=r.0.jobs.find(id)?;
                let (_,name,receipt)=job_archive(&r,id)?;
                let context=job.update.ok_or(ApiError::Missing)?;
                if context.version!=version{return Err(invalid("update","Резервная копия создана для другой версии"))}
                Some(update_backup::Selection{context,receipt,name,include_images:job.options.include_images,include_config:job.options.include_config})
            }else{None};
            update_controller::launch(&r.0.config,r.0.port,&version,selection,skip)
        })
    }).await.map_err(|_|ApiError::Internal)??;
    Ok(Json(value))
}
async fn install_update(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;update_install_start(r,v).await
}
pub(crate) fn update_prepare_status()->Result<Json<Value>>{Ok(Json(update_prepare::status()?))}
pub(crate) fn update_prepare_release(v:Value)->Result<Json<Value>>{
    let id=v["id"].as_str().ok_or(ApiError::Bad("backup id required"))?;
    update_prepare::release(id)?;Ok(Json(json!({"released":true})))
}
async fn prepare_status(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;update_prepare_status()
}
async fn prepare_release(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;update_prepare_release(v)
}
async fn install_update_status(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;update_install_status()
}
fn update_error(e:ApiError)->std::io::Error{
    std::io::Error::other(match e{ApiError::Validation(_,s)=>s,_=>format!("HomeStore update failed: {e:?}")})
}
pub(crate) fn guard_running_installation()->std::io::Result<()>{
    if let Some(lock)=update_install::guard_running().map_err(update_error)?{
        // Keep this lock until OS process exit, including Tokio's background
        // workers after the HTTP listener has completed graceful shutdown.
        SERVER_INSTALLATION_LOCK.set(lock).map_err(|_|std::io::Error::other("Installation lock already registered"))?;
    }
    Ok(())
}
fn local_update_root(root:&Path)->Result<PathBuf>{
    let root=root.canonicalize().map_err(io_error)?;
    let current=std::env::current_exe().and_then(|p|p.canonicalize()).map_err(io_error)?;
    if path_contains(&root,&current){return Err(invalid("update","Запустите контроллер из отдельного временного каталога, не из обновляемой установки"))}
    Ok(root)
}
fn path_contains(parent:&Path,child:&Path)->bool{
    #[cfg(windows)]{PathBuf::from(child.to_string_lossy().to_lowercase()).starts_with(PathBuf::from(parent.to_string_lossy().to_lowercase()))}
    #[cfg(not(windows))]{child.starts_with(parent)}
}
fn resolved_destination(path:&Path)->Result<PathBuf>{
    if path.exists(){return path.canonicalize().map_err(io_error)}
    if fs::symlink_metadata(path).is_ok(){return Err(invalid("update","Недопустимый путь пользовательских данных"))}
    let name=path.file_name().ok_or_else(||invalid("update","Некорректный путь пользовательских данных"))?;
    let parent=path.parent().ok_or_else(||invalid("update","Некорректный путь пользовательских данных"))?;
    Ok(resolved_destination(parent)?.join(name))
}
fn protect_user_path(root:&Path,path:&Path)->Result<PathBuf>{
    let path=resolved_destination(path)?;
    for managed in ["HomeStore.exe","homestore","data/frontend","data/fonts",".homestore-update-pending",".homestore-install.lock"]{
        let managed=root.join(managed);
        if path_contains(&managed,&path)||path_contains(&path,&managed){
            return Err(invalid("update","Путь пользовательских данных пересекается с обновляемыми файлами"))
        }
    }
    Ok(path)
}
pub(crate) async fn local_update_recover(root:PathBuf)->std::io::Result<PathBuf>{
    tokio::task::spawn_blocking(move||{
        let root=local_update_root(&root)?;
        update_install::recover_pending(&root)
    }).await.map_err(std::io::Error::other)?.map_err(update_error)
}
pub(crate) async fn local_update_apply(root:PathBuf,archive:PathBuf,sha:String,version:String)->std::io::Result<PathBuf>{
    tokio::task::spawn_blocking(move||{
        let root=local_update_root(&root)?;
        update_install::local_install(&root,&archive,&sha,&version,false,||offline_update_backup(&root))
    }).await.map_err(std::io::Error::other)?.map_err(update_error)
}
// Called only with the packaged installation locked and its web server stopped.
// No migrations, setup, token changes, or database writes are performed.
fn offline_update_backup(root:&Path)->Result<Value>{offline_update_backup_at(root,None,true)}
fn offline_update_backup_at(root:&Path,context:Option<&UpdateBackupContext>,include_images:bool)->Result<Value>{
    let config_path=root.join("config.json");
    protect_user_path(root,&config_path)?;
    let meta=fs::metadata(&config_path).map_err(io_error)?;
    if !meta.is_file()||meta.len()>1024*1024{return Err(invalid("update","Некорректная конфигурация установки"))}
    let raw:Value=serde_json::from_slice(&fs::read(&config_path).map_err(io_error)?).map_err(|_|invalid("update","Некорректная конфигурация установки"))?;
    if !raw.is_object(){return Err(invalid("update","Некорректная конфигурация установки"))}
    let port=configured_port(&config_path,raw["listen"].as_str()).map_err(io_error)?;
    let mut cfg=defaults(port);overlay(&mut cfg,raw);
    let admin=cfg["admin_user_id"].as_i64().filter(|id|*id>0).ok_or_else(||invalid("update","Не указан администратор"))?;
    let owner=if cfg["single_user_mode"].as_bool().ok_or_else(||invalid("update","Некорректный пользовательский режим"))?{admin}else{0};
    if context.is_none()&&cfg["backup"]["type"]=="local"{
        let p=cfg["backup"]["path"].as_str().filter(|s|!s.trim().is_empty()).ok_or_else(||invalid("update","Не указан каталог бэкапов"))?;
        protect_user_path(root,&root.join(p))?;
    }
    let (images,remote)=match cfg["images"]["type"].as_str(){
        Some("local")=>{
            let p=cfg["images"]["path"].as_str().filter(|s|!s.trim().is_empty()).ok_or_else(||invalid("update","Не указан каталог изображений"))?;
            let path=protect_user_path(root,&root.join(p))?.canonicalize().map_err(io_error)?;
            if !path.is_dir(){return Err(invalid("update","Каталог изображений не найден"))}
            (Some(path),None)
        },
        Some("s3")=>{
            let profile=selected_s3(&cfg["s3"],cfg["images"]["s3_id"].as_str().unwrap_or(""))?;
            let cache=protect_user_path(root,&root.join("data/s3-image-cache"))?;
            (None,Some((profile,cache)))
        },
        _=>return Err(invalid("update","Неизвестное хранилище изображений"))
    };
    let (mut runtime,source)=match cfg["database"]["driver"].as_str(){
        Some("sqlite")=>{
            let path=cfg["database"]["sqlite_path"].as_str().ok_or_else(||invalid("update","Не указан путь SQLite"))?;
            let path=protect_user_path(root,&root.join(path))?.canonicalize().map_err(io_error)?;
            let db=rusqlite::Connection::open_with_flags(&path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            db.busy_timeout(std::time::Duration::from_secs(10))?;
            let app=App{db:Arc::new(Mutex::new(db)),owner:admin,port,frontend:None,image_root:images.clone(),request_token:None,login_limit:Default::default()};
            (Runtime::new(&config_path,&path,admin,owner,port,images).map_err(io_error)?,BackupSource::Sqlite(app))
        },
        Some("postgres")=>{
            let profile=crate::pg::merge_profile(&cfg["database"]["postgres"],&json!({}))?;
            (Runtime::new_postgres(&config_path,profile,admin,owner,port,images).map_err(io_error)?,BackupSource::Postgres{actor:admin,token:None})
        },
        _=>return Err(invalid("update","Неизвестный движок БД"))
    };
    if let Some((profile,cache))=remote{runtime.set_remote_images(profile,cache);}
    let opt=backup::Options{include_images,include_config:true,include_db_credentials:false,include_s3_credentials:false};
    let backup=create_backup_at(source,runtime,opt,context,&mut |stage,done,total|{
        println!("Update backup: {stage} {done}/{total}");Ok(())
    })?;
    Ok(json!({"name":backup["name"],"target":backup["receipt"]["type"],"profile":backup["receipt"]["profile"],"receipt":backup["receipt"],"reused":false}))
}
pub(crate) fn update_download_start(v:Value)->Result<Json<Value>>{
    Ok(Json(update_download::start(v["version"].as_str().ok_or(ApiError::Bad("version required"))?.to_owned())?))
}
pub(crate) fn update_download_status()->Result<Json<Value>>{Ok(Json(update_download::status()?))}
pub(crate) fn update_download_cancel()->Result<Json<Value>>{Ok(Json(update_download::cancel()?))}
async fn update_start(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;update_download_start(v)
}
async fn update_job(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;update_download_status()
}
async fn update_cancel(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;update_download_cancel()
}
pub(crate) async fn check_update(r:Runtime)->Result<Json<Value>>{update_schedule::manual(&r.0.config).await}
pub(crate) fn start_update_schedule(config:&Path){update_schedule::start(config.to_owned())}
pub(crate) async fn update_preferences(r:Runtime)->Result<Json<Value>>{Ok(Json(update_schedule::preferences(&r.0.config).await?))}
pub(crate) async fn update_preferences_save(r:Runtime,v:Value)->Result<Json<Value>>{Ok(Json(update_schedule::configure(&r.0.config,v).await?))}
pub(crate) async fn update_notice(r:Runtime)->Result<Json<Value>>{Ok(Json(update_schedule::tick(&r.0.config,true).await?))}
async fn update_status(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;check_update(r).await
}
async fn update_preferences_get(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;update_preferences(r).await
}
async fn update_preferences_put(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;update_preferences_save(r,v).await
}
async fn update_notice_post(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;update_notice(r).await
}
#[derive(Clone)]
pub(crate) struct Runtime(Arc<Inner>);
struct Inner{config:PathBuf,db:PathBuf,postgres:Option<Value>,admin:i64,owner:i64,port:u16,lan:Option<std::net::Ipv4Addr>,images:Option<PathBuf>,remote_images:Option<(Value,PathBuf)>,gate:Mutex<()>,jobs:jobs::Store}
enum BackupTarget{Local(PathBuf),S3(Value)}
// Per-job destination; never changes the installation configuration.
#[derive(Clone,Debug,serde::Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UpdateBackupContext{
    pub version:String, pub location:BackupLocation,
}
#[derive(Clone,Debug,serde::Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackupLocation{
    #[serde(rename="type")] kind:String,path:String,s3_id:String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackupJobRequest{
    include_images:bool,include_config:bool,include_db_credentials:bool,include_s3_credentials:bool,
    #[serde(default)] update:Option<UpdateBackupContext>,
}
impl BackupJobRequest{
    fn split(self)->(backup::Options,Option<UpdateBackupContext>){
        (backup::Options{include_images:self.include_images,include_config:self.include_config,
            include_db_credentials:self.include_config&&self.include_db_credentials,
            include_s3_credentials:self.include_config&&self.include_s3_credentials},self.update)
    }
}
fn update_backup_target(r:&Runtime,cfg:&Value,context:Option<&UpdateBackupContext>)->Result<BackupTarget>{
    let mut selection=cfg.clone();
    if let Some(context)=context{
        if update_check::stable(&context.version).is_none(){return Err(invalid("update","Некорректная версия обновления"))}
        let location=&context.location;
        if location.path.len()>4096||location.s3_id.len()>128{return Err(invalid("backup","Некорректное место сохранения"))}
        selection["backup"]["type"]=json!(location.kind);
        selection["backup"]["path"]=json!(location.path);
        selection["backup"]["s3_id"]=json!(location.s3_id);
    }
    let target=r.backup_target(&selection)?;
    if context.is_some(){if let BackupTarget::Local(dir)=&target{
        protect_user_path(&r.base().canonicalize().map_err(io_error)?,dir)?;
    }}
    Ok(target)
}
fn backup_receipt(target:&BackupTarget,name:&str,size:u64)->Result<Value>{
    Ok(match target{
        BackupTarget::Local(dir)=>json!({"type":"local","path":crate::web::display_path(&dir.canonicalize().map_err(io_error)?.join(name)),"size":size}),
        BackupTarget::S3(profile)=>json!({"type":"s3","profile":profile["id"],"profile_name":profile["name"],"bucket":profile["bucket"],
            "endpoint":profile["endpoint"],"key":format!("backups/{name}"),"size":size}),
    })
}
fn invalid(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
fn io_error(e:io::Error)->ApiError{eprintln!("system I/O: {e}");ApiError::Internal}
fn defaults(port:u16)->Value{json!({
    "version":1,"single_user_mode":true,"console_colors":true,"listen":format!("127.0.0.1:{port}"),"admin_user_id":1,"lan_ip":null,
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
    let mut v=defaults(port);overlay(&mut v,serde_json::to_value(c).expect("serializable config"));v["listen"]=json!(format!("127.0.0.1:{port}"));v
}
// Older Go configs default to port 8081. Preserve the Rust default 8082
// until the listener is explicitly saved in the Rust settings UI.
// The small sidecar does not add fields to Go's strict JSON schema.
fn port_marker(path:&Path)->PathBuf{path.with_extension("rust-listen")}
pub(crate) fn configured_port(path:&Path,listen:Option<&str>)->io::Result<u16>{
    let marker=port_marker(path);
    let explicit=fs::read_to_string(marker).ok().and_then(|s|s.trim().parse::<u16>().ok());
    if let Some(s)=listen{
        let (_,port)=s.rsplit_once(':').ok_or_else(||io::Error::new(io::ErrorKind::InvalidInput,"Invalid listen address"))?;
        let port=port.parse::<u16>().ok().filter(|n|*n>0).ok_or_else(||io::Error::new(io::ErrorKind::InvalidInput,"Invalid listen port"))?;
        let initialized=fs::read(path).ok().and_then(|bytes|serde_json::from_slice::<Value>(&bytes).ok()).is_some_and(|v|v["setup_completed"]==true);
        if port==8081&&explicit!=Some(port)&&!initialized{return Ok(8082)}
        return Ok(port)
    }
    Ok(8082)
}
// Enumerate the host's actual IPv4 addresses, never addresses guessed from
// the browser. No shell interpolation, external network requests or probing.
pub(crate) fn network_addresses()->Vec<std::net::Ipv4Addr>{
    use std::{net::Ipv4Addr,process::Command,sync::{OnceLock,Mutex},time::{Instant,Duration}};
    static CACHE:OnceLock<Mutex<Option<(Instant,Vec<Ipv4Addr>)>>>=OnceLock::new();
    let cache=CACHE.get_or_init(||Mutex::new(None));
    let Ok(mut cache)=cache.lock()else{return Vec::new()};
    if let Some((at,ips))=&*cache{if at.elapsed()<Duration::from_secs(5){return ips.clone()}}
    #[cfg(windows)]
    let output={
        use std::os::windows::process::CommandExt;
        Command::new("powershell.exe").creation_flags(0x08000000).args(["-NoProfile","-NonInteractive","-Command","Get-NetIPAddress -AddressFamily IPv4 | Select-Object -ExpandProperty IPAddress"]).output().ok()
    };
    #[cfg(not(windows))]
    let output=Command::new("hostname").arg("-I").output().ok().filter(|o|o.status.success())
        .or_else(||Command::new("ip").args(["-o","-4","addr","show"]).output().ok());
    let mut ips=output.filter(|o|o.status.success()).map(|o|{
        String::from_utf8_lossy(&o.stdout).split_whitespace().filter_map(|s|s.split('/').next()?.parse::<Ipv4Addr>().ok())
            .filter(|ip|!ip.is_unspecified()&&!ip.is_loopback()&&!ip.is_multicast()&&!ip.is_broadcast()).collect::<Vec<_>>()
    }).unwrap_or_default();
    ips.sort();ips.dedup();
    *cache=Some((Instant::now(),ips.clone()));ips
}
pub(crate) fn lan_address(value:Option<&str>)->Result<Option<std::net::Ipv4Addr>>{
    let Some(s)=value.filter(|s|!s.trim().is_empty())else{return Ok(None)};
    let ip=s.trim().parse::<std::net::Ipv4Addr>().map_err(|_|invalid("lan_ip","Укажите IPv4-адрес этого компьютера или 0.0.0.0"))?;
    if !ip.is_unspecified()&&!ip.is_private()&&!network_addresses().contains(&ip){return Err(invalid("lan_ip","Адрес не назначен этому компьютеру"))}
    Ok(Some(ip))
}
pub(crate) fn network_options()->Value{
    let mut ips=network_addresses().into_iter().map(|ip|ip.to_string()).collect::<Vec<_>>();
    ips.push("0.0.0.0".into());json!(ips)
}
fn local_port(v:&Value)->Result<u16>{
    let s=v.as_str().ok_or_else(||invalid("listen","Некорректный адрес"))?;
    let (host,p)=s.rsplit_once(':').ok_or_else(||invalid("listen","Некорректный адрес"))?;
    if !matches!(host,"127.0.0.1"|"localhost"){return Err(invalid("listen","Rust пока слушает только 127.0.0.1"))}
    p.parse::<u16>().ok().filter(|p|*p>0).ok_or_else(||invalid("listen","Порт от 1 до 65535"))
}
// Store profiles independently of the active storage driver. The browser
// never receives saved keys. Only reuse a redacted credential for the exact
// same destination and, for the secret key, the same access key.
pub(crate) fn merge_s3_profiles(input:&Value,old:&Value)->Result<Value>{
    let rows=input.as_array().ok_or_else(||invalid("s3","Ожидается список хранилищ"))?;
    let previous=old.as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut ids=std::collections::BTreeSet::new();
    let mut out=Vec::new();
    for row in rows{
        if !row.is_object(){return Err(invalid("s3","Некорректный профиль S3"))}
        let field=|k:&str,limit:usize|->Result<&str>{
            row[k].as_str().filter(|v|!v.trim().is_empty()&&v.len()<=limit&&!v.chars().any(char::is_control))
                .ok_or_else(||invalid("s3","Заполните корректные параметры профиля S3"))
        };
        let id=field("id",128)?;
        if !ids.insert(id){return Err(invalid("s3","Повторяющийся ID хранилища"))}
        let name=field("name",256)?.trim();
        let endpoint=field("endpoint",2048)?;
        let region=field("region",128)?;
        let bucket=field("bucket",63)?;
        let path_style=row["path_style"].as_bool().ok_or_else(||invalid("s3","Некорректный режим адресации S3"))?;
        let uri=endpoint.parse::<axum::http::Uri>().map_err(|_|invalid("s3","Некорректный URL S3"))?;
        if !matches!(uri.scheme_str(),Some("http"|"https"))||uri.host().is_none_or(str::is_empty)
            ||uri.authority().is_none_or(|a|a.as_str().contains('@'))
            ||uri.query().is_some()||endpoint.contains('#')
            ||!uri.path().bytes().all(|b|b.is_ascii_alphanumeric()||b"_./-".contains(&b))
            ||uri.path().split('/').any(|p|matches!(p,"."|"..")){
            return Err(invalid("s3","Некорректный URL S3"))
        }
        let dns=|b:u8|b.is_ascii_lowercase()||b.is_ascii_digit();
        if bucket.len()<3||!dns(bucket.as_bytes()[0])||!dns(*bucket.as_bytes().last().unwrap())
            ||!bucket.bytes().all(|b|dns(b)||b==b'-'||b==b'.')||bucket.contains("..")
            ||!region.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'||b==b'_'){
            return Err(invalid("s3","Некорректное имя bucket или региона S3"))
        }
        let same=previous.iter().find(|p|p["id"]==id&&p["endpoint"]==endpoint
            &&p["region"]==region&&p["bucket"]==bucket&&p["path_style"]==path_style);
        let mut access=row["access_key"].as_str().ok_or_else(||invalid("s3","Некорректный ключ S3"))?;
        let mut secret=row["secret_key"].as_str().ok_or_else(||invalid("s3","Некорректный ключ S3"))?;
        if let Some(p)=same{
            if access.is_empty(){access=p["access_key"].as_str().unwrap_or("");}
            if secret.is_empty()&&p["access_key"]==access{secret=p["secret_key"].as_str().unwrap_or("");}
        }
        if access.is_empty()||secret.is_empty()||access.len()>1024||secret.len()>1024
            ||!access.bytes().all(|b|b.is_ascii_alphanumeric()||b"_-".contains(&b))
            ||secret.chars().any(char::is_control){
            return Err(invalid("s3","Укажите оба ключа для нового или изменённого хранилища"))
        }
        out.push(json!({"id":id,"name":name,"endpoint":endpoint,"region":region,"bucket":bucket,
            "path_style":path_style,"access_key":access,"secret_key":secret}));
    }
    Ok(json!(out))
}
pub(crate) fn selected_s3(profiles:&Value,id:&str)->Result<Value>{
    let p=profiles.as_array().and_then(|a|a.iter().find(|p|p["id"]==id)).filter(|_|!id.is_empty())
        .ok_or_else(||invalid("s3_id","Хранилище S3 не найдено"))?;
    Ok(merge_s3_profiles(&json!([p]),&json!([]))?[0].clone())
}
pub(crate) fn password_ready(c:&rusqlite::Connection,id:i64)->Result<bool>{
    let h=c.query_row("SELECT password FROM \"user\" WHERE id=?1 AND deleted_at IS NULL AND blocked_at IS NULL",[id],|r|r.get::<_,Option<String>>(0)).optional()?;
    Ok(h.flatten().is_some_and(|s|auth::valid_password_hash(&s)))
}
impl Runtime{
    pub(crate) fn new(path:&Path,db:&Path,admin:i64,owner:i64,port:u16,images:Option<PathBuf>)->io::Result<Self>{
        let base=std::env::current_dir()?;
        let config=base.join(path);let jobs=jobs::Store::new(config.with_extension("backup-jobs.json"));
        Ok(Self(Arc::new(Inner{config,db:db.canonicalize()?,postgres:None,admin,owner,port,lan:None,images,remote_images:None,gate:Mutex::new(()),jobs})))
    }
    pub(crate) fn new_postgres(path:&Path,profile:Value,admin:i64,owner:i64,port:u16,images:Option<PathBuf>)->io::Result<Self>{
        let config=std::env::current_dir()?.join(path);let jobs=jobs::Store::new(config.with_extension("backup-jobs.json"));
        Ok(Self(Arc::new(Inner{config,db:PathBuf::new(),postgres:Some(profile),admin,owner,port,lan:None,images,remote_images:None,gate:Mutex::new(()),jobs})))
    }
    pub(crate) fn set_lan(&mut self,lan:Option<std::net::Ipv4Addr>){Arc::get_mut(&mut self.0).expect("runtime not shared before startup").lan=lan;}
    pub(crate) fn active_lan(&self)->Option<std::net::Ipv4Addr>{self.0.lan}
    pub(crate) fn set_remote_images(&mut self,profile:Value,cache:PathBuf){
        Arc::get_mut(&mut self.0).expect("runtime not shared before startup").remote_images=Some((profile,cache));
    }
    pub(crate) fn image_storage(&self)->Option<crate::media::ImageStore>{
        if let Some((profile,cache))=&self.0.remote_images{
            Some(crate::media::ImageStore::Remote{profile:profile.clone(),cache:cache.clone()})
        }else{self.0.images.clone().map(crate::media::ImageStore::Local)}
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
    fn backup_target(&self,cfg:&Value)->Result<BackupTarget>{
        match cfg["backup"]["type"].as_str(){
            Some("local")=>{
                let p=cfg["backup"]["path"].as_str().filter(|s|!s.trim().is_empty()&&s.len()<=4096).ok_or_else(||invalid("backup.path","Укажите путь к архивам"))?;
                Ok(BackupTarget::Local(self.base().join(p)))
            }
            Some("s3")=>{
                let id=cfg["backup"]["s3_id"].as_str().filter(|s|!s.is_empty()).ok_or_else(||invalid("backup.s3_id","Выберите хранилище S3"))?;
                let p=cfg["s3"].as_array().and_then(|a|a.iter().find(|p|p["id"]==id)).ok_or_else(||invalid("backup.s3_id","Хранилище S3 не найдено"))?;
                let checked=merge_s3_profiles(&json!([p]),&json!([]))?;
                Ok(BackupTarget::S3(checked[0].clone()))
            }
            _=>Err(invalid("backup.type","Некорректный тип хранилища"))
        }
    }
    fn response(&self,mut c:Value)->Value{
        let pending=self.validate_active(&c).is_err();
        c["database"]["postgres"]["password"]=json!("");
        if let Some(s)=c["s3"].as_array_mut(){for v in s{v["access_key"]=json!("");v["secret_key"]=json!("");}}
        let port=configured_port(&self.0.config,c["listen"].as_str()).unwrap_or(self.0.port);
        c["listen"]=json!(format!("127.0.0.1:{port}"));
        let lan=lan_address(c["lan_ip"].as_str());
        let pending=port!=self.0.port||pending||lan.as_ref().map_or(true,|ip|*ip!=self.0.lan);
        let mut urls=vec![format!("http://127.0.0.1:{}/",self.0.port)];
        if let Some(ip)=self.0.lan{
            if ip.is_unspecified(){for addr in network_addresses(){urls.push(format!("http://{addr}:{}/",self.0.port));}}
            else{urls.push(format!("http://{ip}:{}/",self.0.port));}
        }
        json!({"config":c,"restart_required":pending,"active_urls":urls,"network_addresses":network_options(),"active_driver":if self.0.postgres.is_some(){"postgres"}else{"sqlite"},"active_single_user_mode":self.0.owner>0})
    }
    fn save(&self,c:&Value)->Result<()>{
        let data=serde_json::to_vec_pretty(c).map_err(|_|ApiError::Internal)?;
        if data.len()>1024*1024{return Err(invalid("config","Слишком большая конфигурация"))}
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
        if let Some(profile)=&self.0.postgres{
            if c["database"]["driver"]!="postgres"||&c["database"]["postgres"]!=profile{return Err(invalid("database","Перезапустите с сохранённым профилем PostgreSQL"))}
        }else{
            if c["database"]["driver"]!="sqlite"{return Err(invalid("database","Перезапустите с активной SQLite"))}
            let path=c["database"]["sqlite_path"].as_str().ok_or_else(||invalid("database","Некорректный путь базы"))?;
            if self.base().join(path).canonicalize().ok().as_ref()!=Some(&self.0.db){return Err(invalid("database","Конфигурация указывает не на активную базу; проверьте --db и config.json"))}
        }
        let image_matches=match (&self.0.remote_images,c["images"]["type"].as_str()){
            (None,Some("local"))=>c["images"]["path"].as_str().and_then(|p|self.base().join(p).canonicalize().ok())==self.0.images,
            (Some((active,_)),Some("s3"))=>selected_s3(&c["s3"],c["images"]["s3_id"].as_str().unwrap_or("")).is_ok_and(|p|{
                ["id","endpoint","region","bucket","access_key","secret_key","path_style"].iter().all(|k|p[*k]==active[*k])
            }),
            _=>false,
        };
        if !image_matches{return Err(invalid("images","Конфигурация не соответствует активному хранилищу изображений"))}
        if c["single_user_mode"].as_bool()!=Some(self.0.owner>0)||c["admin_user_id"].as_i64()!=Some(self.0.admin){return Err(invalid("config","Конфигурация режима или администратора отличается от активной"))}
        Ok(())
    }
}
async fn authorize(a:&App,r:&Runtime)->Result<()>{
    if !r.is_admin(a.owner){return Err(ApiError::Forbidden)}
    let _=a.read(|_,_|Ok(Value::Null)).await?;Ok(())
}
async fn access(Scoped(a):Scoped,r:Option<Extension<Runtime>>)->Result<Json<Value>>{
    let allowed=r.as_ref().is_some_and(|r|r.0.is_admin(a.owner));
    if allowed{let _=a.read(|_,_|Ok(Value::Null)).await?;}
    Ok(Json(json!({"allowed":allowed})))
}
async fn settings(State(a):State<App>,Extension(r):Extension<Runtime>,headers:HeaderMap)->Result<Json<Value>>{
    job_admin(a,&r,&headers).await?;Ok(Json(r.response(r.load()?)))
}
async fn save_settings(Scoped(a):Scoped,Extension(r):Extension<Runtime>,Json(body):Json<Value>)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    let result=tokio::task::spawn_blocking(move||{
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
        {let db=a.db.lock().map_err(|_|ApiError::Internal)?;auth::check_actor(&db,a.owner,a.request_token.as_deref())?;}
        save_settings_common(&r,Some(&a),body)
    }).await.map_err(|_|ApiError::Internal)??;
    Ok(Json(result))
}
fn save_settings_common(r:&Runtime,a:Option<&App>,body:Value)->Result<Value>{
    if !body.is_object(){return Err(invalid("config","Ожидается объект JSON"))}
        let mut old=r.load()?;let exposed=r.response(old.clone())["config"].clone();
        for k in ["version","admin_user_id"]{
            if body.get(k).is_some_and(|v|v!=&exposed[k]){return Err(invalid(k,"Эта настройка пока не перенесена в Rust"))}
        }
        if let Some(v)=body.get("s3"){
            if v!=&exposed["s3"]{old["s3"]=merge_s3_profiles(v,&old["s3"])?;}
        }
        if let Some(v)=body.get("console_colors"){
            old["console_colors"]=json!(v.as_bool().ok_or_else(||invalid("console_colors","Ожидается логическое значение"))?);
        }
        let mut new_port=None;
        if let Some(v)=body.get("listen"){
            let p=local_port(v)?;
            if v!=&exposed["listen"]{new_port=Some(p);old["listen"]=json!(format!("127.0.0.1:{p}"))}
        }
        if let Some(v)=body.get("database"){
            let driver=v["driver"].as_str().filter(|s|matches!(*s,"sqlite"|"postgres")).ok_or_else(||invalid("database.driver","Неизвестный движок БД"))?;
            if let Some(p)=v.get("postgres"){
                if p!=&exposed["database"]["postgres"]{old["database"]["postgres"]=crate::pg::merge_profile(p,&old["database"]["postgres"])?;}
            }
            let path=v["sqlite_path"].as_str().filter(|s|!s.trim().is_empty()&&s.len()<=4096).ok_or_else(||invalid("database.sqlite_path","Укажите путь SQLite"))?;
            let next=r.base().join(path);
            if driver=="sqlite"&&(r.0.postgres.is_some()||next.canonicalize().ok().as_ref()!=Some(&r.0.db)){
                // Validate an existing destination before allowing restart into it.
                if next.exists(){
                    let db=rusqlite::Connection::open_with_flags(&next,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                    let ok:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM \"user\" WHERE id=?1 AND deleted_at IS NULL)",[r.0.admin],|row|row.get(0))?;
                    if !ok{return Err(invalid("database.sqlite_path","В другой базе нет действующего администратора"))}
                    if old["single_user_mode"]==false&&!password_ready(&db,r.0.admin)?{return Err(invalid("database.sqlite_path","В другой базе нет пароля администратора"))}
                }else if r.0.admin!=1||r.0.owner==0{
                    return Err(invalid("database.sqlite_path","Новая база требует локального режима и администратора ID 1"))
                }
            }
            old["database"]["sqlite_path"]=json!(path);
            old["database"]["driver"]=json!(driver);
            if driver=="postgres"&&(!r.0.postgres.as_ref().is_some_and(|p|p==&old["database"]["postgres"])){
                let profile=crate::pg::merge_profile(&old["database"]["postgres"],&json!({}))?;
                let owner=if r.0.owner>0{r.0.owner}else{0};
                tokio::runtime::Handle::current().block_on(crate::pg::prepare(profile,r.0.admin,owner,false))?;
            }
        }
        if let Some(v)=body.get("images"){
            match v["type"].as_str(){
                Some("local")=>{
                    let path=v["path"].as_str().filter(|s|!s.trim().is_empty()&&s.len()<=4096).ok_or_else(||invalid("images.path","Укажите путь изображений"))?;
                    old["images"]["type"]=json!("local");old["images"]["path"]=json!(path);
                },
                Some("s3")=>{
                    let id=v["s3_id"].as_str().unwrap_or("");
                    selected_s3(&old["s3"],id)?;
                    old["images"]["type"]=json!("s3");old["images"]["s3_id"]=json!(id);
                },
                _=>return Err(invalid("images.type","Неизвестный тип хранилища"))
            }
        }
        if old["images"]["type"]=="s3"{selected_s3(&old["s3"],old["images"]["s3_id"].as_str().unwrap_or(""))?;}
        if let Some(v)=body.get("single_user_mode"){
            let single=v.as_bool().ok_or_else(||invalid("single_user_mode","Ожидается логическое значение"))?;
            if single!=(r.0.owner>0){
                if let Some(profile)=&r.0.postgres{
                    if old["database"]["driver"]!="postgres"||&old["database"]["postgres"]!=profile{return Err(invalid("single_user_mode","Меняйте базу и режим по отдельности"))}
                    if !single{tokio::runtime::Handle::current().block_on(crate::pg::prepare(profile.clone(),r.0.admin,0,false))?;}
                }else{
                    let next=old["database"]["sqlite_path"].as_str().ok_or(ApiError::Internal)?;
                    if old["database"]["driver"]!="sqlite"||r.base().join(next).canonicalize().ok().as_ref()!=Some(&r.0.db){return Err(invalid("single_user_mode","Меняйте базу и режим по отдельности"))}
                    if !single{
                        let a=a.ok_or(ApiError::Internal)?;
                        let db=a.db.lock().map_err(|_|ApiError::Internal)?;
                        auth::check_actor(&db,a.owner,a.request_token.as_deref())?;
                        if !password_ready(&db,r.0.admin)?{return Err(invalid("single_user_mode","Сначала установите пароль администратора в профиле"))}
                    }
                }
            }
            old["single_user_mode"]=json!(single);
        }
        if let Some(v)=body.get("lan_ip"){
            if !v.is_null()&&!v.is_string(){return Err(invalid("lan_ip","Некорректный адрес"))}
            let ip=lan_address(v.as_str())?;
            if let Some(ip)=ip{
                let port=local_port(&old["listen"])?;
                if Some(ip)!=r.0.lan||port!=r.0.port{
                    // The running local/wildcard socket occupies this port.
                    // A transition on the same port is checked during restart.
                    if port!=r.0.port||(!ip.is_unspecified()&&!r.0.lan.is_some_and(|p|p.is_unspecified())){
                        std::net::TcpListener::bind((ip,port)).map_err(|_|invalid("lan_ip","Адрес недоступен или порт занят"))?;
                    }
                }
            }
            old["lan_ip"]=json!(ip.map(|ip|ip.to_string()));
        }
        if let Some(v)=body.get("backup"){
            let mut next=old["backup"].clone();overlay(&mut next,v.clone());
            let _:backup::Options=options(&next)?;
            old["backup"]=next;
        }
        // Reject removal of an actively selected backup profile.
        r.backup_target(&old)?;
        r.save(&old)?;
        crate::consolelog::set_colors(old["console_colors"].as_bool().unwrap_or(true));
        if let Some(port)=new_port{fs::write(port_marker(&r.0.config),format!("{port}\n")).map_err(io_error)?;}
        Ok(r.response(old))

}
impl Runtime{
    pub(crate) async fn pg_settings(&self)->Result<Value>{
        let r=self.clone();tokio::task::spawn_blocking(move||{
            Ok(r.response(r.load()?))
        }).await.map_err(|_|ApiError::Internal)?
    }
    pub(crate) async fn pg_save_settings(&self,actor:i64,token:Option<String>,body:Value)->Result<Value>{
        let r=self.clone();tokio::task::spawn_blocking(move||{
            let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
            r.check_pg_admin(actor,token.as_deref())?;
            save_settings_common(&r,None,body)
        }).await.map_err(|_|ApiError::Internal)?
    }
    fn check_pg_admin(&self,actor:i64,token:Option<&str>)->Result<()>{
        if actor!=self.0.admin{return Err(ApiError::Forbidden)}
        let profile=self.0.postgres.clone().ok_or(ApiError::Internal)?;
        tokio::runtime::Handle::current().block_on(crate::pg::check_active_actor(profile,actor,token))
    }
    pub(crate) async fn pg_profile(&self,actor:i64,token:Option<String>,body:Value,save:bool)->Result<Value>{
        let r=self.clone();let profile=tokio::task::spawn_blocking(move||->Result<Value>{
            let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
            let mut cfg=r.load()?;
            r.check_pg_admin(actor,token.as_deref())?;
            let profile=crate::pg::merge_profile(&body,&cfg["database"]["postgres"])?;
            if save{
                if cfg["database"]["driver"]=="postgres"&&r.0.postgres.as_ref()!=Some(&profile){
                    tokio::runtime::Handle::current().block_on(crate::pg::prepare(profile.clone(),r.0.admin,r.0.owner,false))?;
                }
                cfg["database"]["postgres"]=profile;r.save(&cfg)?;Ok(r.response(cfg))
            }else{Ok(profile)}
        }).await.map_err(|_|ApiError::Internal)??;
        if save{Ok(profile)}else{crate::pg::probe(profile,tokio::task::spawn_blocking(crate::pg::expected_schema).await.map_err(|_|ApiError::Internal)??).await}
    }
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
fn backup_entry(name:&str,size:u64)->Value{
    let s=&name[10..26];let modified=format!("{}-{}-{}T{}:{}:{}Z",&s[..4],&s[4..6],&s[6..8],&s[9..11],&s[11..13],&s[13..15]);
    json!({"name":name,"size":size,"modified":modified})
}
async fn list(Scoped(a):Scoped,Extension(r):Extension<Runtime>)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    list_archives(r).await
}
pub(crate) async fn list_archives(r:Runtime)->Result<Json<Value>>{
    let v=tokio::task::spawn_blocking(move||->Result<Value>{
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
        let mut result=Vec::new();
        let dir=match r.backup_target(&r.load()?)?{
            BackupTarget::Local(dir)=>dir,
            BackupTarget::S3(profile)=>{
                for obj in crate::s3::S3::new(&profile)?.list_backups()?{
                    if let Some(name)=obj.key.strip_prefix("backups/").filter(|n|valid_name(n)){
                        result.push(backup_entry(name,obj.size));
                    }
                }
                result.sort_by(|a,b|b["name"].as_str().cmp(&a["name"].as_str()));
                return Ok(json!(result))
            }
        };
        let rows=match fs::read_dir(dir){Ok(rows)=>rows,Err(e)if e.kind()==io::ErrorKind::NotFound=>return Ok(json!([])),Err(e)=>return Err(io_error(e))};
        for row in rows{
            let row=row.map_err(io_error)?;let name=row.file_name().to_string_lossy().to_string();
            if !valid_name(&name)||!row.file_type().map_err(io_error)?.is_file(){continue}
            let m=row.metadata().map_err(io_error)?;
            result.push(backup_entry(&name,m.len()));
        }
        result.sort_by(|a,b|b["name"].as_str().cmp(&a["name"].as_str()));Ok(json!(result))
    }).await.map_err(|_|ApiError::Internal)??;
    Ok(Json(v))
}
enum BackupSource{Sqlite(App),Postgres{actor:i64,token:Option<String>}}
fn create_backup(source:BackupSource,r:Runtime,opt:backup::Options,report:&mut backup::Report<'_>)->Result<Value>{
    create_backup_at(source,r,opt,None,report)
}
fn create_backup_at(source:BackupSource,r:Runtime,opt:backup::Options,context:Option<&UpdateBackupContext>,report:&mut backup::Report<'_>)->Result<Value>{
    let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
    report("prepare",0,1)?;
    let cfg=r.load()?;r.validate_active(&cfg)?;
    let target=update_backup_target(&r,&cfg,context)?;
    let fingerprint=if context.is_some()&&opt.include_images&&opt.include_config&&r.0.postgres.is_none()&&r.0.remote_images.is_none()&&matches!(&target,BackupTarget::Local(_)){
        update_backup::fingerprint(&r.0.config,&r.0.db)
    }else{None};
    let dir=match &target{
        BackupTarget::Local(dir)=>{fs::create_dir_all(dir).map_err(io_error)?;dir.clone()},
        BackupTarget::S3(_)=>std::env::temp_dir(),
    };
    let temp=dir.join(format!(".backup-{}.tmp",item_write::fresh_code()?));
    let result=(||->Result<Value>{
        let mut opts=fs::OpenOptions::new();opts.read(true).write(true).create_new(true);
        #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;opts.mode(0o600);}
        // Arm cleanup only after create_new succeeds, and declare it before
        // the file so Windows closes the handle before removal on errors.
        // Also remove the unpublished archive during panic unwinding.
        let _cleanup;
        let file=opts.open(&temp).map_err(io_error)?;
        _cleanup=Staged(temp.clone());
        report("prepare",1,1)?;
        // Write the consistent SQLite snapshot into the ZIP, then release
        // the transaction and DB mutex BEFORE reading remote originals.
        // The system gate still protects storage/config/restore operations.
        let (name,pending)=match source{
          BackupSource::Sqlite(a)=>{
            let db=a.db.lock().map_err(|_|ApiError::Internal)?;
            let tx=db.unchecked_transaction()?;
            auth::check_actor(&tx,a.owner,a.request_token.as_deref())?;
            let time:String=tx.query_row("SELECT strftime('%Y%m%dT%H%M%SZ','now')",[],|row|row.get(0))?;
            let name=format!("homestore-{time}-{}.zip",item_write::fresh_code()?);
            let pending=backup::begin_archive(&tx,opt,file,report)?;
            tx.commit()?;(name,pending)
          },
          BackupSource::Postgres{actor,token}=>{
            if actor!=r.0.admin{return Err(ApiError::Forbidden)}
            let profile=r.0.postgres.clone().ok_or(ApiError::Internal)?;
            let expected=crate::pg::expected_schema()?;
            let now=chrono::Utc::now();
            let name=format!("homestore-{}-{}.zip",now.format("%Y%m%dT%H%M%SZ"),item_write::fresh_code()?);
            let pending=tokio::runtime::Handle::current().block_on(crate::pg::export_archive(profile,expected,Some((actor,token)),file,&now.format("%Y-%m-%dT%H:%M:%SZ").to_string(),opt,report))?;
            (name,pending)
          }
        };
        let (m,file)=backup::finish_archive(pending,r.image_storage().as_ref(),cfg,report)?;
        file.sync_all().map_err(io_error)?;
        let size=file.metadata().map_err(io_error)?.len();
        if size>backup::MAX_ARCHIVE as u64{return Err(invalid("backup","Архив слишком большой"))}
        drop(file);
        backup::validate_archive(fs::File::open(&temp).map_err(io_error)?)?;
        report("archive",1,1)?;
        report("publish",0,1)?;
        let mut receipt=backup_receipt(&target,&name,size)?;
        if let Some(snapshot)=fingerprint.filter(|s|update_backup::fingerprint(&r.0.config,&r.0.db).as_ref()==Some(s)){
            receipt["source_fingerprint"]=json!(snapshot);
            receipt["sha256"]=json!(update_backup::archive_hash(&temp).map_err(io_error)?);
        }
        match &target{
            BackupTarget::Local(dir)=>fs::rename(&temp,dir.join(&name)).map_err(io_error)?,
            BackupTarget::S3(profile)=>crate::s3::S3::new(profile)?.put(&format!("backups/{name}"),fs::File::open(&temp).map_err(io_error)?,size)?,
        }
        if let Some(context)=context{
            let text=update_backup::recovery_text(&name,&context.version);
            let sidecar=format!("{}-RECOVERY.txt",name.trim_end_matches(".zip"));
            let recovery=(||->Result<String>{
                match &target{
                    BackupTarget::Local(dir)=>{
                        let p=dir.join(&sidecar);update_backup::write_recovery(&p,&text).map_err(io_error)?;
                        Ok(crate::web::display_path(&p))
                    }
                    BackupTarget::S3(profile)=>{
                        let (_stage,mut f)=temporary("recovery")?;
                        f.write_all(text.as_bytes()).map_err(io_error)?;
                        use std::io::{Seek,SeekFrom};f.seek(SeekFrom::Start(0)).map_err(io_error)?;
                        let key=format!("backups/{sidecar}");
                        crate::s3::S3::new(profile)?.put_text(&key,f,text.len() as u64)?;
                        Ok(key)
                    }
                }
            })();
            match recovery{Ok(path)=>receipt["recovery"]=json!(path),Err(e)=>eprintln!("Recovery instructions: {e:?}")}
        }
        // Once published, a lost response must not turn a valid archive
        // into an error or remove it. Reloading the list will find it.
        let _=report("publish",1,1);
        Ok(json!({"name":name,"manifest":m,"receipt":receipt}))
    })();
    result
}
// Job polling and cancellation must not wait on the SQLite snapshot's
// application mutex. Authenticate against a separate read-only connection.
async fn job_admin(mut a:App,r:&Runtime,h:&HeaderMap)->Result<App>{
    let path=r.0.db.clone();let admin=r.0.admin;let local=a.owner;
    let token=if local>0{None}else{Some(auth::token(h,false).ok_or(ApiError::Unauthorized)?)};
    let t=token.clone();
    let actor=tokio::task::spawn_blocking(move||->Result<i64>{
        let db=rusqlite::Connection::open_with_flags(path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        let actor=if local>0{local}else{auth::authenticated(&db,t.as_deref().ok_or(ApiError::Unauthorized)?)?};
        if actor!=admin{return Err(ApiError::Forbidden)}
        auth::check_actor(&db,actor,t.as_deref())?;Ok(actor)
    }).await.map_err(|_|ApiError::Internal)??;
    a.owner=actor;a.request_token=token;Ok(a)
}
fn launch_job(r:Runtime,source:BackupSource,opt:backup::Options,retry:Option<String>,context:Option<UpdateBackupContext>)->Result<Value>{
    let mut write=None;let mut read=None;
    if let Some(context)=&context{
        // A historical retry is a normal archive task, not authorization
        // for an unrelated future update. The update panel starts a new job.
        let download=update_download::status()?;
        if download["status"]!="ready"||download["version"]!=context.version||update_controller::status()?["available"]!=true{
            return Err(invalid("update","Сначала скачайте проверенное обновление"))
        }
        write=Some(update_prepare::begin_guard()?);
        update_backup_target(&r,&r.load()?,Some(context))?;
    }else{read=Some(update_prepare::write_permit()?);}
    let job=r.0.jobs.create_at(opt.clone(),retry,context.clone())?;
    if let (Some(context),Some(guard))=(&context,write){update_prepare::begin(job.id.clone(),context.version.clone(),guard)?;}
    drop(read);
    let id=job.id.clone();let worker=r.clone();
    tokio::task::spawn_blocking(move||{
        let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
            create_backup_at(source,worker.clone(),opt,context.as_ref(),&mut |stage,done,total|worker.0.jobs.report(&id,stage,done,total))
        })).unwrap_or(Err(ApiError::Internal));
        let success=result.is_ok();
        let persisted=worker.0.jobs.finish(&id,result);
        if context.is_some(){update_prepare::finish(&id,success&&persisted.is_ok());}
        if let Err(e)=persisted{eprintln!("Failed to persist backup job terminal state: {e:?}");}
    });
    serde_json::to_value(job).map_err(|_|ApiError::Internal)
}
pub(crate) async fn list_jobs(r:Runtime)->Result<Json<Value>>{
    let v=tokio::task::spawn_blocking(move||serde_json::to_value(r.0.jobs.list()?).map_err(|_|ApiError::Internal)).await.map_err(|_|ApiError::Internal)??;
    Ok(Json(v))
}
pub(crate) async fn cancel_job(r:Runtime,id:String)->Result<Json<Value>>{
    let v=tokio::task::spawn_blocking(move||serde_json::to_value(r.0.jobs.cancel(&id)?).map_err(|_|ApiError::Internal)).await.map_err(|_|ApiError::Internal)??;
    Ok(Json(v))
}
async fn start_job(r:Runtime,source:BackupSource,opt:Option<BackupJobRequest>,retry:Option<String>)->Result<(StatusCode,Json<Value>)>{
    let v=tokio::task::spawn_blocking(move||{
        let (opt,context)=match (opt,retry.as_deref()){(Some(o),None)=>o.split(),(None,Some(id))=>(r.0.jobs.retry_options(id)?,r.0.jobs.find(id)?.update),_=>return Err(ApiError::Internal)};
        launch_job(r,source,opt,retry,context)
    }).await.map_err(|_|ApiError::Internal)??;
    Ok((StatusCode::ACCEPTED,Json(v)))
}
pub(crate) async fn pg_start_job(r:Runtime,actor:i64,token:Option<String>,opt:Option<BackupJobRequest>,retry:Option<String>)->Result<(StatusCode,Json<Value>)>{
    if !r.is_admin(actor){return Err(ApiError::Forbidden)}
    start_job(r,BackupSource::Postgres{actor,token},opt,retry).await
}
async fn jobs_list(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;list_jobs(r).await
}
async fn jobs_create(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap,Json(opt):Json<BackupJobRequest>)->Result<(StatusCode,Json<Value>)>{
    let a=job_admin(a,&r,&h).await?;start_job(r,BackupSource::Sqlite(a),Some(opt),None).await
}
async fn jobs_cancel(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap,AxPath(id):AxPath<String>)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;cancel_job(r,id).await
}
async fn jobs_retry(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap,AxPath(id):AxPath<String>)->Result<(StatusCode,Json<Value>)>{
    let a=job_admin(a,&r,&h).await?;start_job(r,BackupSource::Sqlite(a),None,Some(id)).await
}
async fn create(Scoped(a):Scoped,Extension(r):Extension<Runtime>,Json(opt):Json<backup::Options>)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    let v=tokio::task::spawn_blocking(move||{
        create_backup(BackupSource::Sqlite(a),r,opt,&mut |_,_,_|Ok(()))
    }).await.map_err(|_|ApiError::Internal)??;
    Ok(Json(v))
}
async fn create_progress(Scoped(a):Scoped,Extension(r):Extension<Runtime>,Json(opt):Json<backup::Options>)->Result<Response>{
    authorize(&a,&r).await?;
    Ok(backup_progress(BackupSource::Sqlite(a),r,opt))
}
fn backup_progress(source:BackupSource,r:Runtime,opt:backup::Options)->Response{
    // The existing synchronous JSON route remains compatible with scripts.
    // The new NDJSON stream delivers actual server-side progress without
    // polling a locked SQLite connection or exposing a separate job token.
    let (send,recv)=tokio::sync::mpsc::channel::<std::result::Result<axum::body::Bytes,std::convert::Infallible>>(32);
    tokio::task::spawn_blocking(move||{
        let event=|v:Value|->Result<()>{
            // The PostgreSQL exporter invokes this callback inside Handle::block_on.
            // We are on the backup blocking worker, but blocking_send would panic
            // inside the runtime. Keep bounded backpressure without that API.
            let mut msg=Ok(axum::body::Bytes::from(format!("{v}\n")));
            loop {
                match send.try_send(msg) {
                    Ok(())=>return Ok(()),
                    Err(tokio::sync::mpsc::error::TrySendError::Full(v))=>{
                        msg=v;
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(tokio::sync::mpsc::error::TrySendError::Closed(_))=>
                        return Err(invalid("backup","Соединение с клиентом закрыто")),
                }
            }
        };
        let result=create_backup(source,r,opt,&mut |stage,done,total|event(json!({"type":"progress","stage":stage,"done":done,"total":total})));
        let _=match result{
            Ok(v)=>event(json!({"type":"result","name":v["name"]})),
            Err(e)=>{
                // Only safe public validation text is passed to the browser.
                let message=match e{
                    ApiError::Validation(_,s)=>s,
                    ApiError::Unauthorized=>"Необходима авторизация".into(),
                    ApiError::Forbidden=>"Доступ запрещён".into(),
                    _=>"Не удалось создать резервную копию".into(),
                };
                event(json!({"type":"error","message":message}))
            }
        };
    });
    let stream=futures_util::stream::unfold(recv,|mut recv|async move{recv.recv().await.map(|v|(v,recv))});
    ([(header::CONTENT_TYPE,"application/x-ndjson"),(header::CACHE_CONTROL,"no-store"),(header::X_CONTENT_TYPE_OPTIONS,"nosniff")],Body::from_stream(stream)).into_response()
}
pub(crate) async fn pg_create_backup(r:Runtime,actor:i64,token:Option<String>,opt:backup::Options)->Result<Json<Value>>{
    let v=tokio::task::spawn_blocking(move||create_backup(BackupSource::Postgres{actor,token},r,opt,&mut |_,_,_|Ok(()))).await.map_err(|_|ApiError::Internal)??;Ok(Json(v))
}
pub(crate) fn pg_backup_progress(r:Runtime,actor:i64,token:Option<String>,opt:backup::Options)->Response{
    backup_progress(BackupSource::Postgres{actor,token},r,opt)
}
async fn download(Scoped(a):Scoped,Extension(r):Extension<Runtime>,AxPath(name):AxPath<String>)->Result<Response>{
    authorize(&a,&r).await?;
    download_archive(r,name).await
}
pub(crate) async fn download_archive(r:Runtime,name:String)->Result<Response>{
    if !valid_name(&name){return Err(ApiError::Missing)}
    let target=r.backup_target(&r.load()?)?;
    download_at(target,name).await
}
async fn download_at(target:BackupTarget,name:String)->Result<Response>{
    let download_name=name.clone();
    let (file,size,staged)=tokio::task::spawn_blocking(move||->Result<_>{
        match target{
            BackupTarget::Local(dir)=>{
                let dir=dir.canonicalize().map_err(|_|ApiError::Missing)?;
                let p=dir.join(&name);let meta=fs::symlink_metadata(&p).map_err(|_|ApiError::Missing)?;
                if !meta.is_file()||!p.canonicalize().map_err(|_|ApiError::Missing)?.starts_with(&dir){return Err(ApiError::Missing)}
                let file=fs::File::open(p).map_err(io_error)?;let size=file.metadata().map_err(io_error)?.len();
                Ok((file,size,None))
            }
            BackupTarget::S3(profile)=>{
                let (stage,mut file)=temporary("s3-download")?;
                let size=crate::s3::S3::new(&profile)?.get(&format!("backups/{name}"),&mut file,backup::MAX_ARCHIVE as u64)?;
                use std::io::{Seek,SeekFrom};file.seek(SeekFrom::Start(0)).map_err(io_error)?;
                Ok((file,size,Some(stage)))
            }
        }
    }).await.map_err(|_|ApiError::Internal)??;
    // The guard remains alive until the response stream is dropped.
    use futures_util::StreamExt;
    let stream=ReaderStream::new(tokio::fs::File::from_std(file)).map(move|v|{let _=&staged;v});
    Ok(([(header::CONTENT_TYPE,"application/zip".into()),(header::CONTENT_DISPOSITION,format!("attachment; filename=\"{download_name}\"")),(header::CONTENT_LENGTH,size.to_string())],Body::from_stream(stream)).into_response())
}
fn job_archive(r:&Runtime,id:&str)->Result<(BackupTarget,String,Value)>{
    let job=r.0.jobs.find(id)?;
    let name=job.name.as_ref().filter(|n|valid_name(n)).ok_or(ApiError::Missing)?.clone();
    let receipt=job.receipt.ok_or(ApiError::Missing)?;
    let target=update_backup_target(r,&r.load()?,job.update.as_ref())?;
    let expected=backup_receipt(&target,&name,receipt["size"].as_u64().ok_or(ApiError::Missing)?)?;
    // Do not open a different object if the original profile or path was changed.
    for field in ["type","path","profile","bucket","endpoint","key"]{
        if receipt[field]!=expected[field]{return Err(invalid("backup","Место хранения архива изменилось; используйте сохранённый путь"))}
    }
    Ok((target,name,receipt))
}
pub(crate) async fn download_job_archive(r:Runtime,id:String)->Result<Response>{
    let (target,name,_)=tokio::task::spawn_blocking(move||job_archive(&r,&id)).await.map_err(|_|ApiError::Internal)??;
    download_at(target,name).await
}
pub(crate) async fn reveal_job_archive(r:Runtime,id:String,peer:Option<std::net::SocketAddr>)->Result<Json<Value>>{
    if !peer.is_some_and(|p|p.ip().is_loopback()){return Err(ApiError::Forbidden)}
    tokio::task::spawn_blocking(move||{
        let(target,name,_)=job_archive(&r,&id)?;
        let BackupTarget::Local(dir)=target else{return Err(ApiError::Missing)};
        let dir=dir.canonicalize().map_err(io_error)?;
        let path=dir.join(name);
        let meta=fs::symlink_metadata(&path).map_err(io_error)?;
        if !meta.is_file()||meta.file_type().is_symlink(){return Err(ApiError::Missing)}
        #[cfg(windows)]{
            std::process::Command::new("explorer.exe").arg(format!("/select,{}",crate::web::display_path(&path))).spawn().map_err(io_error)?;
        }
        #[cfg(target_os="linux")]{
            // The desktop file manager may not support selecting a particular file.
            std::process::Command::new("xdg-open").arg(dir).spawn().map_err(io_error)?;
        }
        #[cfg(not(any(windows,target_os="linux")))]{return Err(ApiError::Missing)}
        Ok(Json(json!({"opened":true})))
    }).await.map_err(|_|ApiError::Internal)?
}
async fn jobs_download(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap,AxPath(id):AxPath<String>)->Result<Response>{
    job_admin(a,&r,&h).await?;download_job_archive(r,id).await
}
async fn jobs_reveal(State(a):State<App>,Extension(r):Extension<Runtime>,h:HeaderMap,AxPath(id):AxPath<String>,peer:Option<Extension<axum::extract::ConnectInfo<crate::setup::PeerAddr>>>)->Result<Json<Value>>{
    job_admin(a,&r,&h).await?;reveal_job_archive(r,id,peer.map(|Extension(axum::extract::ConnectInfo(crate::setup::PeerAddr(addr)))|addr)).await
}
#[derive(Deserialize)]pub(crate) struct Restore{confirm:Option<String>,restore_config:Option<bool>}
struct Staged(PathBuf);
impl Drop for Staged{fn drop(&mut self){let _=fs::remove_file(&self.0);}}
fn temporary(kind:&str)->Result<(Staged,fs::File)>{
    let p=std::env::temp_dir().join(format!("homestore-{kind}-{}.tmp",item_write::fresh_code()?));
    let mut opts=fs::OpenOptions::new();opts.read(true).write(true).create_new(true);
    #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;opts.mode(0o600);}
    let file=opts.open(&p).map_err(io_error)?;
    Ok((Staged(p),file))
}
async fn stage(body:Body)->Result<Staged>{
    let (staged,file)=temporary("restore")?;
    let mut file=tokio::fs::File::from_std(file);
    let stream=body.into_data_stream().map_err(|e|io::Error::other(e.to_string()));
    let mut reader=StreamReader::new(stream).take(backup::MAX_ARCHIVE as u64+1);
    let count=tokio::io::copy(&mut reader,&mut file).await.map_err(io_error)?;
    if count==0||count>backup::MAX_ARCHIVE as u64{return Err(invalid("backup","Архив пуст или превышает 4 ГБ"))}
    file.sync_all().await.map_err(io_error)?;drop(file);Ok(staged)
}
// Restore portable preferences only. Keep the active database, image directory,
// account policy and administrator; an archive must never redirect restored data.
fn restored_preferences(r:&Runtime,old:&Value,archive:Value)->Result<(Value,Option<u16>)>{
    if !archive.is_object()||archive["version"]!=1{return Err(invalid("restore_config","Неподдерживаемая конфигурация архива"))}
    let mut next=old.clone();
    if let Some(b)=archive.get("backup"){
        let mut merged=old["backup"].clone();
        if b["type"]=="local"{overlay(&mut merged,b.clone());}
        else if b["type"]=="s3"{
            // Never adopt a remote destination or its secrets from an archive.
            for k in ["include_images","include_config","include_db_credentials","include_s3_credentials"]{
                if let Some(v)=b.get(k){merged[k]=v.clone();}
            }
        }else{return Err(invalid("restore_config","Некорректное хранилище в архиве"))}
        options(&merged)?;
        next["backup"]=merged;r.backup_target(&next)?;
    }
    let port=if let Some(v)=archive.get("listen"){
        // Retain loopback host even if archive came from a LAN installation.
        let p=v.as_str().and_then(|s|s.rsplit_once(':')).and_then(|(_,p)|p.parse::<u16>().ok()).filter(|p|*p>0).ok_or_else(||invalid("restore_config","Некорректный порт в архиве"))?;
        next["listen"]=json!(format!("127.0.0.1:{p}"));Some(p)
    }else{None};
    if let Some(v)=archive.get("console_colors").and_then(Value::as_bool){next["console_colors"]=json!(v)}
    Ok((next,port))
}
async fn restore(Scoped(a):Scoped,Extension(r):Extension<Runtime>,Query(q):Query<Restore>,body:Body)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    if q.confirm.as_deref()!=Some("replace"){return Err(invalid("confirm","Подтвердите замену данных"))}
    let staged=stage(body).await?;
    let v=tokio::task::spawn_blocking(move||->Result<Value>{
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;let cfg=r.load()?;r.validate_active(&cfg)?;
        let desired=if q.restore_config==Some(true){
            backup::archived_config(fs::File::open(&staged.0).map_err(io_error)?)?.map(|v|restored_preferences(&r,&cfg,v)).transpose()?
        }else{None};
        let mut db=a.db.lock().map_err(|_|ApiError::Internal)?;auth::check_actor(&db,a.owner,a.request_token.as_deref())?;
        backup::restore_with_storage(&mut db,r.image_storage().as_ref(),fs::File::open(&staged.0).map_err(io_error)?,r.0.admin,r.0.owner==0)?;
        let mut saved=true;let mut pending=false;let mut restored=false;
        if let Some((next,port))=desired{
            saved=r.save(&next).is_ok();
            if saved{crate::consolelog::set_colors(next["console_colors"].as_bool().unwrap_or(true));}
            if saved{if let Some(port)=port{saved=fs::write(port_marker(&r.0.config),format!("{port}\n")).is_ok();}}
            restored=saved;pending=port.is_some_and(|p|p!=r.0.port);
        }
        Ok(json!({"data_restored":true,"config_saved":saved,"config_restored":restored,"reauthenticate":r.0.owner==0,"restart_required":pending}))
    }).await.map_err(|_|ApiError::Internal)??;Ok(Json(v))
}


pub(crate) async fn pg_restore(r:Runtime,actor:i64,token:Option<String>,q:Restore,body:Body)->Result<Json<Value>>{
    if actor!=r.0.admin{return Err(ApiError::Forbidden)}
    if q.confirm.as_deref()!=Some("replace"){return Err(invalid("confirm","Подтвердите замену данных"))}
    let staged=stage(body).await?;
    let v=tokio::task::spawn_blocking(move||->Result<Value>{
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
        let cfg=r.load()?;r.validate_active(&cfg)?;
        let desired=if q.restore_config==Some(true){
            backup::archived_config(fs::File::open(&staged.0).map_err(io_error)?)?.map(|v|restored_preferences(&r,&cfg,v)).transpose()?
        }else{None};
        let profile=r.0.postgres.clone().ok_or(ApiError::Internal)?;
        r.check_pg_admin(actor,token.as_deref())?;
        let schema=crate::pg::expected_schema()?;
        let tables=backup::pg_restore_tables(fs::File::open(&staged.0).map_err(io_error)?,r.image_storage().as_ref(),&schema,r.0.admin,r.0.owner==0)?;
        tokio::runtime::Handle::current().block_on(crate::pg::restore_snapshot(profile,tables,&staged.0,r.0.admin,r.0.owner,actor,token.as_deref()))?;
        let mut saved=true;let mut pending=false;let mut restored=false;
        if let Some((next,port))=desired{
            saved=r.save(&next).is_ok();
            if saved{crate::consolelog::set_colors(next["console_colors"].as_bool().unwrap_or(true));}
            if saved{if let Some(port)=port{saved=fs::write(port_marker(&r.0.config),format!("{port}\n")).is_ok();}}
            restored=saved;pending=port.is_some_and(|p|p!=r.0.port);
        }
        Ok(json!({"data_restored":true,"config_saved":saved,"config_restored":restored,"reauthenticate":r.0.owner==0,"restart_required":pending}))
    }).await.map_err(|_|ApiError::Internal)??;Ok(Json(v))
}
pub(crate) async fn pg_export(r:Runtime,actor:i64,token:Option<String>,body:Value)->Result<Response>{
    if actor!=r.0.admin{return Err(ApiError::Forbidden)}
    if body["confirm"]!="export-data"{return Err(invalid("confirm","Подтвердите экспорт данных PostgreSQL"))}
    let profile=r.0.postgres.clone().ok_or(ApiError::Internal)?;
    for key in ["host","port","database","user","ssl_mode"]{
        if body["target"][key]!=profile[key]{return Err(invalid("database.postgres","Профиль PostgreSQL не соответствует активному"))}
    }
    let expected=tokio::task::spawn_blocking(crate::pg::expected_schema).await.map_err(|_|ApiError::Internal)??;
    let (staged,file,size,name)=tokio::task::spawn_blocking(move||->Result<_>{
        use std::io::{Seek,SeekFrom};
        let (staged,mut file)=temporary("postgres-export")?;
        let now=chrono::Utc::now();
        let opt=backup::Options{include_images:false,include_config:false,include_db_credentials:false,include_s3_credentials:false};
        let mut report=|_:&str,_:usize,_:usize|Ok(());
        let pending=tokio::runtime::Handle::current().block_on(crate::pg::export_archive(profile,expected,Some((actor,token)),&mut file,&now.format("%Y-%m-%dT%H:%M:%SZ").to_string(),opt,&mut report))?;
        backup::finish_archive(pending,None,Value::Null,&mut report)?;
        file.sync_all().map_err(io_error)?;
        let size=file.metadata().map_err(io_error)?.len();
        if size>backup::MAX_ARCHIVE as u64{return Err(invalid("backup","Архив превышает 4 ГБ"))}
        file.seek(SeekFrom::Start(0)).map_err(io_error)?;
        Ok((staged,file,size,format!("homestore-postgres-{}.zip",now.format("%Y%m%d-%H%M%S"))))
    }).await.map_err(|_|ApiError::Internal)??;
    use futures_util::StreamExt;
    let stream=ReaderStream::new(tokio::fs::File::from_std(file)).map(move|v|{let _=&staged;v});
    Ok(([(header::CONTENT_TYPE,"application/zip".into()),(header::CONTENT_DISPOSITION,format!("attachment; filename=\"{name}\"")),(header::CONTENT_LENGTH,size.to_string())],Body::from_stream(stream)).into_response())
}

async fn check_postgres(Scoped(a):Scoped,Extension(r):Extension<Runtime>,Json(body):Json<Value>)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    let profile={
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
        crate::pg::merge_profile(&body,&r.load()?["database"]["postgres"])?
    };
    let expected=a.read(|c,_|backup::compatibility_schema(c)).await?.0;
    Ok(Json(crate::pg::probe(profile,expected).await?))
}
async fn save_postgres(Scoped(a):Scoped,Extension(r):Extension<Runtime>,Json(body):Json<Value>)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    let v=tokio::task::spawn_blocking(move||->Result<Value>{
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
        {let db=a.db.lock().map_err(|_|ApiError::Internal)?;auth::check_actor(&db,a.owner,a.request_token.as_deref())?;}
        let mut cfg=r.load()?;
        cfg["database"]["postgres"]=crate::pg::merge_profile(&body,&cfg["database"]["postgres"])?;
        r.save(&cfg)?;
        Ok(r.response(cfg))
    }).await.map_err(|_|ApiError::Internal)??;
    Ok(Json(v))
}
async fn copy_postgres(Scoped(a):Scoped,Extension(r):Extension<Runtime>,Json(body):Json<Value>)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    if body["confirm"]!="copy-to-empty"{return Err(invalid("confirm","Подтвердите копирование в пустую PostgreSQL"))}
    let profile={
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
        let cfg=r.load()?;r.validate_active(&cfg)?;
        let profile=crate::pg::merge_profile(&cfg["database"]["postgres"],&json!({}))?;
        let target=&body["target"];
        for key in ["host","port","database","user","ssl_mode"]{
            if target[key]!=profile[key]{return Err(invalid("database.postgres","Профиль PostgreSQL изменился; обновите настройки и подтвердите операцию снова"))}
        }
        profile
    };
    let tables=tokio::task::spawn_blocking(move||->Result<_>{
        let db=a.db.lock().map_err(|_|ApiError::Internal)?;
        let tx=db.unchecked_transaction()?;
        auth::check_actor(&tx,a.owner,a.request_token.as_deref())?;
        let tables=backup::transfer_snapshot(&tx)?;
        tx.commit()?;Ok(tables)
    }).await.map_err(|_|ApiError::Internal)??;
    Ok(Json(crate::pg::copy_to_empty(profile,tables).await?))
}
async fn export_postgres(Scoped(a):Scoped,Extension(r):Extension<Runtime>,Json(body):Json<Value>)->Result<Response>{
    authorize(&a,&r).await?;
    if body["confirm"]!="export-data"{return Err(invalid("confirm","Подтвердите экспорт данных PostgreSQL"))}
    let profile={
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
        let cfg=r.load()?;r.validate_active(&cfg)?;
        let profile=crate::pg::merge_profile(&cfg["database"]["postgres"],&json!({}))?;
        let target=&body["target"];
        for key in ["host","port","database","user","ssl_mode"]{
            if target[key]!=profile[key]{return Err(invalid("database.postgres","Профиль PostgreSQL изменился; обновите настройки и подтвердите операцию снова"))}
        }
        profile
    };
    let expected=tokio::task::spawn_blocking(move||->Result<Value>{
        let db=a.db.lock().map_err(|_|ApiError::Internal)?;
        auth::check_actor(&db,a.owner,a.request_token.as_deref())?;
        backup::compatibility_schema(&db)
    }).await.map_err(|_|ApiError::Internal)??;
    let (staged,file,size,name)=tokio::task::spawn_blocking(move||->Result<_>{
        use std::io::{Seek,SeekFrom};
        let (staged,mut file)=temporary("postgres-export")?;
        let now=chrono::Utc::now();
        let opt=backup::Options{include_images:false,include_config:false,include_db_credentials:false,include_s3_credentials:false};
        let mut report=|_:&str,_:usize,_:usize|Ok(());
        let pending=tokio::runtime::Handle::current().block_on(crate::pg::export_archive(profile,expected,None,&mut file,&now.format("%Y-%m-%dT%H:%M:%SZ").to_string(),opt,&mut report))?;
        backup::finish_archive(pending,None,Value::Null,&mut report)?;
        file.sync_all().map_err(io_error)?;
        let size=file.metadata().map_err(io_error)?.len();
        if size>backup::MAX_ARCHIVE as u64{return Err(invalid("backup","Архив превышает 4 ГБ"))}
        file.seek(SeekFrom::Start(0)).map_err(io_error)?;
        Ok((staged,file,size,format!("homestore-postgres-{}.zip",now.format("%Y%m%d-%H%M%S"))))
    }).await.map_err(|_|ApiError::Internal)??;
    use futures_util::StreamExt;
    let stream=ReaderStream::new(tokio::fs::File::from_std(file)).map(move|v|{let _=&staged;v});
    Ok(([(header::CONTENT_TYPE,"application/zip".into()),(header::CONTENT_DISPOSITION,format!("attachment; filename=\"{name}\"")),(header::CONTENT_LENGTH,size.to_string())],Body::from_stream(stream)).into_response())
}
async fn check_s3(Scoped(a):Scoped,Extension(r):Extension<Runtime>,AxPath(id):AxPath<String>)->Result<Json<Value>>{
    authorize(&a,&r).await?;
    check_s3_profile(r,id).await
}
pub(crate) async fn check_s3_profile(r:Runtime,id:String)->Result<Json<Value>>{
    let v=tokio::task::spawn_blocking(move||->Result<Value>{
        let _g=r.0.gate.lock().map_err(|_|ApiError::Internal)?;
        let cfg=r.load()?;
        let profile=cfg["s3"].as_array().and_then(|a|a.iter().find(|p|p["id"]==id)).ok_or(ApiError::Missing)?;
        let objects=crate::s3::S3::new(profile)?.list_backups()?;
        Ok(json!({"ok":true,"objects":objects.len()}))
    }).await.map_err(|_|ApiError::Internal)??;
    Ok(Json(v))
}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/system/access",get(access)).route("/system/settings",get(settings).put(save_settings))
        .route("/system/update",get(update_status)).route("/system/update/preferences",get(update_preferences_get).put(update_preferences_put)).route("/system/update/notice",axum::routing::post(update_notice_post)).route("/system/update/download",get(update_job).post(update_start).delete(update_cancel)).route("/system/update/install",get(install_update_status).post(install_update)).route("/system/update/prepare",get(prepare_status).delete(prepare_release)).route("/system/backups",get(list).post(create)).route("/system/backups/progress",axum::routing::post(create_progress))
        .route("/system/backups/jobs",get(jobs_list).post(jobs_create)).route("/system/backups/jobs/{id}/cancel",axum::routing::post(jobs_cancel)).route("/system/backups/jobs/{id}/retry",axum::routing::post(jobs_retry)).route("/system/backups/jobs/{id}/archive",get(jobs_download)).route("/system/backups/jobs/{id}/reveal",axum::routing::post(jobs_reveal)).route("/system/backups/{name}",get(download))
        .route("/system/backups/restore",axum::routing::post(restore))
        .route("/system/s3/{id}/check",axum::routing::post(check_s3))
        .route("/system/postgres/check",axum::routing::post(check_postgres))
        .route("/system/postgres/profile",axum::routing::post(save_postgres))
        .route("/system/postgres/copy",axum::routing::post(copy_postgres))
        .route("/system/postgres/export",axum::routing::post(export_postgres))
}
#[cfg(test)]
#[path="tests/system.rs"]
mod tests;
