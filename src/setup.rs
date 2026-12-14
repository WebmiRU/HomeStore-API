//! First launch is a separate loopback-only server. No inventory API is
//! reachable until storage checks, initial database and config publication succeed.
use crate::{ApiError,Config,web};
use axum::{Router,Json,extract::{State,Request},http::StatusCode,middleware::{self,Next},response::{IntoResponse,Response,Redirect},routing::get};
use rusqlite::{Connection,OpenFlags,params};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{fs,io::{self,Write},path::{Path,PathBuf},sync::Arc};
use tokio::sync::{Mutex,watch};
type Result<T>=std::result::Result<T,ApiError>;
fn bad(field:&str,message:&str)->ApiError{ApiError::Validation(field.into(),message.into())}
fn io_error(_:io::Error)->ApiError{bad("setup","Не удалось записать файлы первоначальной настройки")}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input{
    locale:String,single_user_mode:bool,database:String,storage:String,
    #[serde(default)] lan_ip:Option<String>,
    #[serde(default)] listen_port:Option<u16>,
    #[serde(default)] postgres:Value,
    #[serde(default)] s3:Value,
    #[serde(default)] admin:Value,
}
#[derive(Clone)]
struct Setup{config:PathBuf,frontend:Option<PathBuf>,port:u16,done:watch::Sender<bool>,gate:Arc<Mutex<()>>,reserved:Arc<Mutex<Option<Listener>>>}
fn parent(p:&Path)->&Path{p.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new("."))}
fn db_path(p:&Path)->PathBuf{parent(p).join("data/database.sqlite")}
fn pending_path(p:&Path)->PathBuf{p.with_extension("setup-pending.json")}
fn stage_path(p:&Path,id:&str)->PathBuf{parent(p).join(format!("data/.setup-{id}.sqlite"))}
fn absent(p:&Path)->Result<bool>{match fs::symlink_metadata(p){Ok(_)=>Ok(false),Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(true),Err(e)=>Err(io_error(e))}}
fn secure_create(p:&Path)->io::Result<fs::File>{
    let mut opt=fs::OpenOptions::new();opt.create_new(true).write(true);
    #[cfg(unix)] {use std::os::unix::fs::OpenOptionsExt;opt.mode(0o600);}
    opt.open(p)
}
fn seed(db:&mut Connection,locale:&str,single:bool,admin:&Value,id:&str)->Result<()>{
    crate::migrations::apply(db).map_err(|_|bad("database","Не удалось создать схему SQLite"))?;
    crate::image_write::init(db)?;
    let owner=crate::migrations::seed_local(db).map_err(|_|bad("database","Не удалось создать администратора"))?;
    if owner!=1{return Err(bad("database","Неожиданный ID администратора"))}
    let tx=db.transaction()?;
    if !single{
        let name=crate::users::text(admin["name"].as_str().unwrap_or(""),"name")?;
        let email=crate::users::email(admin["email"].as_str().unwrap_or(""))?;
        let password=crate::users::hash(admin["password"].as_str().unwrap_or(""))?;
        tx.execute("UPDATE \"user\" SET name=?1,email=?2,password=?3,updated_at=CURRENT_TIMESTAMP WHERE id=1",params![name,email,password])?;
    }
    tx.execute("INSERT INTO option(user_id,menu_order,menu_hidden,operation_mode,locale,link_click,remember_operation_mode,theme,accent,created_at,updated_at) VALUES(1,'[]','[]','search',?1,'navigate',1,'system','blue',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",[locale])?;
    tx.execute("INSERT INTO audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) VALUES(1,1,1,'system.setup',?1,'127.0.0.1','initial setup',CURRENT_TIMESTAMP)",[json!({"setup_id":id}).to_string()])?;
    tx.commit()?;Ok(())
}
fn marker(path:&Path,id:&str)->Result<bool>{
    let db=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let found=db.query_row("SELECT EXISTS(SELECT 1 FROM audit_log WHERE action='system.setup' AND json_extract(payload,'$.setup_id')=?1)",[id],|r|r.get(0))?;
    Ok(found)
}
fn publish_config(config:&Path,pending:&Path)->Result<()>{
    fs::hard_link(pending,config).map_err(io_error)?;
    let _=fs::remove_file(pending);Ok(())
}
// A journal written before touching either database permits crash recovery
// only if the database contains the unique transaction marker we created.
async fn recover(config:&Path)->Result<bool>{
    let pending=pending_path(config);
    if absent(&pending)?{return Ok(false)}
    let metadata=fs::symlink_metadata(&pending).map_err(io_error)?;
    if !metadata.is_file()||metadata.file_type().is_symlink()||metadata.len()>1024*1024{return Err(bad("setup","Повреждён журнал настройки"))}
    let v:Value=serde_json::from_slice(&fs::read(&pending).map_err(io_error)?).map_err(|_|bad("setup","Повреждён журнал настройки"))?;
    let id=v["setup_id"].as_str().filter(|s|s.len()==36&&s.bytes().all(|b|b.is_ascii_hexdigit()||b==b'-')).ok_or_else(||bad("setup","Повреждён журнал настройки"))?;
    let complete=if v["database"]["driver"]=="postgres"{
        crate::pg::setup_state(v["database"]["postgres"].clone(),Some(id)).await?
    }else if v["database"]["driver"]=="sqlite"{
        let dest=db_path(config);let stage=stage_path(config,id);
        if !absent(&dest)?{
            if !marker(&dest,id)?{return Err(bad("database","Существующая база не принадлежит прерванной настройке"))}
            if !absent(&stage)?{let _=fs::remove_file(stage);}true
        }else if !absent(&stage)?{
            if marker(&stage,id).unwrap_or(false){
                fs::hard_link(&stage,&dest).map_err(io_error)?;let _=fs::remove_file(stage);true
            }else{fs::remove_file(stage).map_err(io_error)?;false}
        }else{false}
    }else{return Err(bad("setup","Некорректный движок в журнале настройки"))};
    if complete{publish_config(config,&pending)?;Ok(true)}else{fs::remove_file(&pending).map_err(io_error)?;Ok(false)}
}
fn write_pending(path:&Path,cfg:&Value)->Result<()>{
    let bytes=serde_json::to_vec_pretty(cfg).map_err(|_|ApiError::Internal)?;
    let mut f=secure_create(path).map_err(io_error)?;
    if let Err(e)=f.write_all(&bytes).and_then(|_|f.sync_all()){drop(f);let _=fs::remove_file(path);return Err(io_error(e))}
    Ok(())
}
async fn configure(s:&Setup,input:Input)->Result<Option<Listener>>{
    if !absent(&s.config)?{return Err(bad("setup","Программа уже настроена"))}
    if recover(&s.config).await?{return Ok(None)}
    if !web::valid_locale(&input.locale)||(!matches!(input.locale.as_str(),"ru"|"en")&&!s.frontend.as_ref().is_some_and(|p|web::locale_data(p,&input.locale).is_some())){
        return Err(bad("locale","Неизвестный язык"))
    }
    if !matches!(input.database.as_str(),"sqlite"|"postgres")||!matches!(input.storage.as_str(),"local"|"s3"){return Err(bad("setup","Некорректный режим"))}
    // Never use a missing config as permission to overwrite an existing DB.
    if !absent(&db_path(&s.config))?{return Err(bad("database","Найдена существующая SQLite. Восстановите config.json; база не изменена."))}
    let lan=crate::system::lan_address(input.lan_ip.as_deref())?;
    let port=input.listen_port.unwrap_or(s.port);
    if port==0{return Err(bad("listen_port","Порт должен быть от 1 до 65535"))}
    // Reserve the actual final sockets for a changed port, before touching
    // either database. On the existing port the wizard owns loopback;
    // never probe wildcard by binding it over that socket or bind every
    // enumerated (possibly inactive or virtual) interface separately.
    let reserved=if port!=s.port{
        Some(Listener::bind_for(port,lan).await.map_err(|e|bad("listen_port",&format!("Не удалось открыть порт {port}: {e}")))?)
    }else{
        if let Some(ip)=lan.filter(|ip|!ip.is_unspecified()){
            let probe=tokio::net::TcpListener::bind((ip,port)).await.map_err(|e|bad("lan_ip",&format!("Не удалось открыть {ip}:{port}: {e}")))?;
            drop(probe);
        }
        None
    };
    let mut c=Config{single_user_mode:input.single_user_mode,admin_user_id:1,lan_ip:lan.map(|ip|ip.to_string()),..Config::default()};
    c.database.driver=input.database;
    c.images.kind=input.storage;
    let id=crate::item_write::fresh_code()?;
    if c.database.driver=="postgres"{
        c.database.postgres=crate::pg::merge_profile(&input.postgres,&Value::Null)?;
        crate::pg::setup_state(c.database.postgres.clone(),None).await?;
    }
    if c.images.kind=="s3"{
        let mut profile=input.s3;
        if !profile.is_object(){return Err(bad("s3","Укажите профиль S3"))}
        profile["id"]=json!("initial-s3");profile["name"]=json!("S3");
        let profiles=crate::system::merge_s3_profiles(&json!([profile]),&json!([]))?;
        let profile=profiles[0].clone();
        tokio::task::spawn_blocking(move||crate::s3::S3::new(&profile)?.verify_setup()).await.map_err(|_|ApiError::Internal)??;
        c.s3=profiles.as_array().cloned().ok_or(ApiError::Internal)?;
        c.images.s3_id="initial-s3".into();
    }else{
        let dir=parent(&s.config).join(&c.images.path);
        fs::create_dir_all(&dir).map_err(io_error)?;
        let probe=dir.join(format!(".setup-{id}"));
        let mut f=secure_create(&probe).map_err(io_error)?;
        let test=f.write_all(b"HomeStore").and_then(|_|f.sync_all());drop(f);
        let read=fs::read(&probe);let remove=fs::remove_file(&probe);
        if test.is_err()||read.as_deref().ok()!=Some(b"HomeStore".as_slice())||remove.is_err(){return Err(bad("storage","Локальное хранилище недоступно"))}
    }
    fs::create_dir_all(parent(&s.config)).map_err(io_error)?;
    let mut cfg=crate::system::initial_config(&c,port);
    cfg["setup_id"]=json!(id);cfg["setup_completed"]=json!(true);cfg["locale"]=json!(input.locale);
    let pending=pending_path(&s.config);
    let locale=input.locale;let single=input.single_user_mode;let admin=input.admin;
    if c.database.driver=="sqlite"{
        let dest=db_path(&s.config);fs::create_dir_all(parent(&dest)).map_err(io_error)?;
        let stage=stage_path(&s.config,&id);
        write_pending(&pending,&cfg)?;
        let stage_for_task=stage.clone();let id_for_task=id.clone();
        let result=tokio::task::spawn_blocking(move||->Result<()>{
            secure_create(&stage_for_task).map_err(io_error)?;
            let mut db=crate::open_db(&stage_for_task)?;
            seed(&mut db,&locale,single,&admin,&id_for_task)?;
            db.close().map_err(|(_,e)|ApiError::from(e))?;
            fs::OpenOptions::new().write(true).open(&stage_for_task).and_then(|f|f.sync_all()).map_err(io_error)?;
            Ok(())
        }).await.map_err(|_|ApiError::Internal)?;
        if let Err(e)=result{let _=fs::remove_file(stage);let _=fs::remove_file(pending);return Err(e)}
        fs::hard_link(&stage,&dest).map_err(io_error)?;let _=fs::remove_file(stage);
    }else{
        // Seed an isolated transient SQLite template, then initialize the
        // empty PG schema and all rows in a single transaction.
        let id_for_task=id.clone();
        let tables=tokio::task::spawn_blocking(move||->Result<_>{
            let mut db=Connection::open_in_memory()?;db.execute_batch("PRAGMA foreign_keys=ON")?;
            seed(&mut db,&locale,single,&admin,&id_for_task)?;
            crate::backup::transfer_snapshot(&db)
        }).await.map_err(|_|ApiError::Internal)??;
        write_pending(&pending,&cfg)?;
        if let Err(e)=crate::pg::copy_to_empty(c.database.postgres.clone(),tables).await{
            // The server might have committed before a network interruption.
            // Retain the recovery journal unless we can prove no schema exists.
            if matches!(crate::pg::setup_state(c.database.postgres.clone(),Some(&id)).await,Ok(false)){let _=fs::remove_file(&pending);}
            return Err(e)
        }
    }
    publish_config(&s.config,&pending)?;
    Ok(reserved)
}
async fn complete(State(s):State<Setup>,Json(input):Json<Input>)->Result<Json<Value>>{
    let _guard=s.gate.lock().await;
    let reserved=configure(&s,input).await?;
    let saved:Value=serde_json::from_slice(&fs::read(&s.config).map_err(io_error)?).map_err(|_|ApiError::Internal)?;
    let port=crate::system::configured_port(&s.config,saved["listen"].as_str()).map_err(io_error)?;
    *s.reserved.lock().await=reserved;
    let _=s.done.send(true);
    Ok(Json(json!({"ok":true,"port":port})))
}
async fn status(State(s):State<Setup>)->Json<Value>{Json(json!({"required":true,"port":s.port}))}
async fn addresses()->Json<Value>{Json(tokio::task::spawn_blocking(crate::system::network_options).await.unwrap_or_else(|_|json!(["0.0.0.0"])))}
async fn not_ready()->Response{(StatusCode::SERVICE_UNAVAILABLE,Json(json!({"status":"setup","required":true}))).into_response()}
async fn ui(State(s):State<Setup>,req:Request)->Response{
    let path=req.uri().path();
    if path.starts_with("/locales/")||path=="/setup.html"||path=="/setup.js"||path=="/setup.css"{
        return web::frontend_at(s.frontend,req).await
    }
    if path.starts_with("/api/"){return not_ready().await}
    if s.frontend.is_some(){Redirect::temporary("/setup.html").into_response()}
    else{(StatusCode::SERVICE_UNAVAILABLE,"HomeStore requires setup. Install frontend assets or POST /api/setup.").into_response()}
}
async fn guard(State(s):State<Setup>,req:Request,next:Next)->Response{crate::guard_local(s.port,true,req,next).await}
// Both the wizard and the regular HTTP server share one Tokio listener.
// Duplicating the OS socket and registering it twice can interfere with
// Windows IOCP readiness notifications during the router handover.
#[derive(Clone)]
pub(crate) struct Listener(Arc<tokio::net::TcpListener>,Option<Arc<tokio::net::TcpListener>>);
impl Listener {
    pub(crate) async fn bind(port:u16)->io::Result<Self>{
        Ok(Self(Arc::new(tokio::net::TcpListener::bind(("127.0.0.1",port)).await?),None))
    }
}
impl Listener{
    pub(crate) async fn bind_for(port:u16,lan:Option<std::net::Ipv4Addr>)->io::Result<Self>{
        if lan.is_some_and(|ip|ip.is_unspecified()){
            return Ok(Self(Arc::new(tokio::net::TcpListener::bind(("0.0.0.0",port)).await?),None))
        }
        let mut listener=Self::bind(port).await?;
        if let Some(ip)=lan{listener.enable_lan(ip,port).await?;}
        Ok(listener)
    }
    pub(crate) fn port(&self)->io::Result<u16>{Ok(self.0.local_addr()?.port())}
    pub(crate) async fn enable_lan(&mut self,ip:std::net::Ipv4Addr,port:u16)->io::Result<()>{
        if self.0.local_addr()?.ip()==ip&&self.port()?==port{return Ok(())}
        if self.1.as_ref().and_then(|s|s.local_addr().ok()).is_some_and(|a|a.ip()==ip&&a.port()==port){return Ok(())}
        if ip.is_unspecified(){
            // The wizard held a loopback socket. After its graceful shutdown
            // release that socket before binding the wildcard on the same port.
            let placeholder=Arc::new(tokio::net::TcpListener::bind(("127.0.0.1",0)).await?);
            drop(std::mem::replace(&mut self.0,placeholder));
            self.1=None;
            self.0=Arc::new(tokio::net::TcpListener::bind((ip,port)).await?);
        }else{
            self.1=Some(Arc::new(tokio::net::TcpListener::bind((ip,port)).await?));
        }
        Ok(())
    }
}
impl axum::serve::Listener for Listener {
    type Io=tokio::net::TcpStream;
    type Addr=std::net::SocketAddr;
    async fn accept(&mut self)->(Self::Io,Self::Addr){
        loop{
            let connection=if let Some(lan)=&self.1{
                tokio::select!{r=self.0.accept()=>r,r=lan.accept()=>r}
            }else{self.0.accept().await};
            match connection{
                Ok(connection)=>return connection,
                Err(e)=>{
                    eprintln!("HomeStore listener accept: {e}");
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
            }
        }
    }
    fn local_addr(&self)->io::Result<Self::Addr>{self.0.local_addr()}
}
pub(crate) async fn serve(listener:Listener,config:PathBuf,frontend:Option<PathBuf>,port:u16)->io::Result<Option<Listener>>{
    match recover(&config).await{
        Ok(true)=>return Ok(None),
        Ok(false)=>{},
        Err(_)=>return Err(io::Error::other("Interrupted setup could not be recovered safely; restore the target connection or config.setup-pending.json. No database was reset."))
    }
    let (done,mut rx)=watch::channel(false);
    let reserved=Arc::new(Mutex::new(None));
    let s=Setup{config,frontend,port,done,gate:Arc::new(Mutex::new(())),reserved:reserved.clone()};
    let router=Router::new().route("/api/setup",get(status).post(complete)).route("/api/setup/addresses",get(addresses))
        .route("/api/health",get(not_ready)).route("/health",get(not_ready)).route("/api/version",get(crate::build_version))
        .fallback(ui).layer(axum::extract::DefaultBodyLimit::max(64*1024))
        .layer(middleware::from_fn_with_state(s.clone(),guard)).with_state(s);
    println!("HomeStore initial setup: http://127.0.0.1:{port}/");
    axum::serve(listener,router).with_graceful_shutdown(async move{let _=rx.wait_for(|done|*done).await;}).await?;
    let result=reserved.lock().await.take();Ok(result)
}

#[cfg(test)]
mod listener_tests{
    use super::*;
    #[tokio::test]
    async fn wildcard_replaces_setup_socket_and_keeps_loopback(){
        let mut listener=Listener::bind(0).await.unwrap();
        let port=listener.0.local_addr().unwrap().port();
        let wizard=listener.clone();
        let client=tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST,port)).await.unwrap();
        let (server,_)=wizard.0.accept().await.unwrap();
        drop(client);drop(server);drop(wizard);
        listener.enable_lan(std::net::Ipv4Addr::UNSPECIFIED,port).await.unwrap();
        assert_eq!(listener.0.local_addr().unwrap().ip(),std::net::Ipv4Addr::UNSPECIFIED);
        assert!(listener.1.is_none());
        let client=tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST,port)).await.unwrap();
        let (server,_)=tokio::time::timeout(std::time::Duration::from_secs(3),axum::serve::Listener::accept(&mut listener)).await.unwrap();
        assert_eq!(server.local_addr().unwrap().port(),port);drop(client);
    }
    #[tokio::test]
    async fn both_sockets_accept_connections(){
        // Use two ephemeral loopback sockets to test the accept/handover
        // mechanism without requiring a specific LAN interface on CI.
        let mut listener=Listener::bind(0).await.unwrap();
        listener.enable_lan(std::net::Ipv4Addr::LOCALHOST,0).await.unwrap();
        let local=listener.0.local_addr().unwrap();
        let second=listener.1.as_ref().unwrap().local_addr().unwrap();
        for addr in [local,second,local]{
            let client=tokio::net::TcpStream::connect(addr).await.unwrap();
            let (stream,_)=tokio::time::timeout(std::time::Duration::from_secs(3),axum::serve::Listener::accept(&mut listener)).await.unwrap();
            assert_eq!(stream.local_addr().unwrap(),addr);
            drop(client);
        }
    }
}

// The production listener multiplexes loopback and LAN sockets. Carry the
// actual peer address, not the Host header, into privileged local actions.
#[derive(Clone,Copy)]
pub(crate) struct PeerAddr(pub std::net::SocketAddr);
impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_,Listener>> for PeerAddr{
    fn connect_info(stream:axum::serve::IncomingStream<'_,Listener>)->Self{Self(*stream.remote_addr())}
}
