//! Hand off a verified update to a separate local process after graceful HTTP shutdown.
use super::{Result,update_download,update_install,offline_update_backup_at,update_backup,local_update_root,configured_port,path_contains,update_policy};
use crate::ApiError;
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{fs::{self,File},io::{Read,Write},path::{Path,PathBuf},process::{Command,Stdio},sync::OnceLock,time::{Duration,Instant}};

const STATUS:&str=".homestore-update-status.json";
static CONTEXT:OnceLock<Context>=OnceLock::new();
static SHUTDOWN:tokio::sync::Notify=tokio::sync::Notify::const_new();
struct Context{root:PathBuf,config:PathBuf,port:u16,mode:String}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Handoff{root:PathBuf,archive:PathBuf,sha256:String,version:String,config_sha256:String,port:u16,mode:String,log:String,
    #[serde(default)] selection:Option<update_backup::Selection>,#[serde(default)] skip_backup:bool,#[serde(default)] requires_images:bool}
fn bad(s:&str)->ApiError{ApiError::Validation("update".into(),s.into())}
fn io<T>(r:std::io::Result<T>)->Result<T>{r.map_err(|e|{eprintln!("update controller: {e}");bad("Не удалось запустить контроллер обновления")})}
fn local_file(path:&Path,max:u64)->Result<Vec<u8>>{
    let meta=io(fs::symlink_metadata(path))?;
    if !meta.is_file()||meta.file_type().is_symlink()||meta.len()>max{return Err(bad("Недопустимый файл контроллера"))}
    let mut bytes=Vec::new();io(io(File::open(path))?.take(max+1).read_to_end(&mut bytes))?;
    if bytes.len() as u64>max{return Err(bad("Недопустимый файл контроллера"))}Ok(bytes)
}
fn config_hash(path:&Path)->Result<String>{Ok(format!("{:x}",Sha256::digest(local_file(path,1024*1024)?)))}
fn write_new(path:&Path,bytes:&[u8])->Result<()>{
    let mut opts=fs::OpenOptions::new();opts.write(true).create_new(true);
    #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;opts.mode(0o600);}
    let mut f=io(opts.open(path))?;io(f.write_all(bytes))?;io(f.sync_all())
}
fn set_status(h:&Handoff,phase:&str,message:Option<&str>)->Result<()>{set_status_pid(h,phase,message,None)}
fn set_status_pid(h:&Handoff,phase:&str,message:Option<&str>,pid:Option<u32>)->Result<()>{
    let dest=h.root.join(STATUS);
    if let Ok(m)=fs::symlink_metadata(&dest){if !m.is_file()||m.file_type().is_symlink(){return Err(bad("Недопустимый файл статуса обновления"))}}
    let tmp=h.root.join(format!(".homestore-update-status-{}.tmp",crate::item_write::fresh_code()?));
    let bytes=serde_json::to_vec(&json!({"version":h.version,"status":phase,"message":message,"log":h.log,
        "updated_at":chrono::Utc::now().to_rfc3339(),"server_pid":pid})).map_err(|_|ApiError::Internal)?;
    write_new(&tmp,&bytes)?;
    let result=io(fs::rename(&tmp,&dest));if result.is_err(){let _=fs::remove_file(tmp);}result
}
pub(super) fn enable(config:&Path,port:u16,console:bool){
    let Ok(exe)=std::env::current_exe().and_then(|p|p.canonicalize()) else{return};
    let Some(root)=exe.parent() else{return};
    if update_policy::require(root,true).is_err(){return}
    let Ok(config)=config.canonicalize() else{return};
    if root.join("config.json").canonicalize().ok().as_ref()!=Some(&config){return}
    let mode=if cfg!(windows)&&cfg!(feature="desktop")&&!console{"background"}else{"console"};
    let _=CONTEXT.set(Context{root:root.to_owned(),config,port,mode:mode.into()});
}
pub(super) async fn shutdown(){SHUTDOWN.notified().await}
pub(super) fn status()->Result<Value>{
    let Some(c)=CONTEXT.get()else{
        let reason=std::env::current_exe().ok().and_then(|p|p.parent().and_then(|root|update_policy::block_reason(root,true))).unwrap_or("launch_mode");
        return Ok(json!({"available":false,"last":null,"distribution":update_policy::installation_kind(),"reason":reason}))
    };
    let path=c.root.join(STATUS);
    let last=if path.exists(){serde_json::from_slice::<Value>(&local_file(&path,16*1024)?).map_err(|_|bad("Некорректный статус обновления"))?}else{Value::Null};
    let reason=update_policy::block_reason(&c.root,true);
    Ok(json!({"available":reason.is_none(),"last":last,"distribution":update_policy::installation_kind(),"reason":reason}))
}
pub(super) fn launch(config:&Path,port:u16,version:&str,selection:Option<update_backup::Selection>,skip_backup:bool)->Result<Value>{
    let c=CONTEXT.get().ok_or_else(||bad("Для этого режима запуска требуется локальная установка обновления"))?;
    update_policy::require(&c.root,true)?;
    if io(config.canonicalize())?!=c.config||port!=c.port{return Err(bad("Конфигурация установки изменилась"))}
    let artifact=update_download::reserve(version)?;
    let result=launch_reserved(c,artifact,selection,skip_backup);
    if result.is_err(){update_download::release_reservation();}
    result
}
fn launch_reserved(c:&Context,a:update_download::Artifact,selection:Option<update_backup::Selection>,skip_backup:bool)->Result<Value>{
    let dir=io(std::env::temp_dir().canonicalize())?.join(format!("homestore-controller-{}",crate::item_write::fresh_code()?));
    if path_contains(&c.root,&dir){return Err(bad("Временный каталог расположен внутри установки"))}
    let builder=fs::DirBuilder::new();
    #[cfg(unix)]
    let builder={use std::os::unix::fs::DirBuilderExt;let mut builder=builder;builder.mode(0o700);builder};
    io(builder.create(&dir))?;
    let mut launched=false;
    let result=(||->Result<Value>{
        let helper=dir.join(if cfg!(windows){"controller.exe"}else{"controller"});
        io(fs::copy(io(std::env::current_exe())?,&helper))?;
        io(io(fs::OpenOptions::new().write(true).open(&helper))?.sync_all())?;
        let log=format!(".homestore-update-{}.log",crate::item_write::fresh_code()?);
        let h=Handoff{root:c.root.clone(),archive:a.archive,sha256:a.sha256,version:a.version,
            config_sha256:config_hash(&c.config)?,port:c.port,mode:c.mode.clone(),log,selection,skip_backup,
            requires_images:update_download::images_required(a.metadata.as_ref(),env!("HOMESTORE_VERSION"))};
        let request=dir.join("request.json");
        write_new(&request,&serde_json::to_vec(&h).map_err(|_|ApiError::Internal)?)?;
        let mut opts=fs::OpenOptions::new();opts.write(true).create_new(true);
        #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;opts.mode(0o600);}
        let log_file=io(opts.open(c.root.join(&h.log)))?;
        set_status(&h,"waiting",None)?;
        let child=Command::new(&helper).arg("--update-handoff").arg(&request).current_dir(&dir)
            .stdin(Stdio::null()).stdout(Stdio::from(io(log_file.try_clone())?)).stderr(Stdio::from(log_file)).spawn();
        if let Err(e)=child{let _=set_status(&h,"failed",Some("controller_launch"));return io(Err(e))}
        launched=true;
        // A stored permit prevents races with the shutdown future's first poll.
        // Axum drains requests before the old process and its lock disappear.
        SHUTDOWN.notify_one();
        Ok(json!({"accepted":true,"version":h.version}))
    })();
    if !launched{let _=fs::remove_dir_all(&dir);}
    result
}
fn valid_log(name:&str)->bool{
    name.starts_with(".homestore-update-")&&name.ends_with(".log")&&name.len()<=100&&
        name.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'-'))
}
fn check_config(h:&Handoff)->Result<()>{
    let path=h.root.join("config.json");
    if config_hash(&path)?!=h.config_sha256{return Err(bad("Конфигурация изменена после подтверждения обновления"))}
    let cfg:Value=serde_json::from_slice(&local_file(&path,1024*1024)?).map_err(|_|bad("Некорректная конфигурация"))?;
    if io(configured_port(&path,cfg["listen"].as_str()))?!=h.port{return Err(bad("Порт установки изменён"))}
    Ok(())
}
fn restart(h:&Handoff,version:&str,commit:&str)->Result<u32>{
    let exe=h.root.join(update_install::executable_name()?);
    let mut command=Command::new(exe);
    command.current_dir(&h.root).stdin(Stdio::null());
    if h.mode=="background"{command.arg("--background");}else{command.arg("--console");}
    let mut child=io(command.spawn())?;
    let client=reqwest::blocking::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2)).build().map_err(|_|ApiError::Internal)?;
    let url=format!("http://127.0.0.1:{}/api/health",h.port);
    let deadline=Instant::now()+Duration::from_secs(120);
    loop{
        if io(child.try_wait())?.is_some(){return Err(bad("Программа завершилась при запуске"))}
        if let Ok(response)=client.get(&url).send(){
            if response.status().is_success(){
                let mut bytes=Vec::new();
                if response.take(16385).read_to_end(&mut bytes).is_ok()&&bytes.len()<=16384{
                    if let Ok(v)=serde_json::from_slice::<Value>(&bytes){
                        if v["status"]=="ok"&&v["version"]==version&&v["commit"]==commit{return Ok(child.id())}
                    }
                }
            }
        }
        if Instant::now()>=deadline{return Err(bad("Не удалось подтвердить запуск программы"))}
        std::thread::sleep(Duration::from_millis(500));
    }
}
// Explicit refusal skips ALL data/config archives. Retaining replaced
// program files for transactional recovery is independent of this choice.
fn backup_or_skip(skip:bool,has_selection:bool,backup:impl FnOnce()->Result<Value>)->Result<Value>{
    if skip{
        if has_selection{return Err(bad("Противоречивый выбор резервного копирования"))}
        return Ok(json!({"skipped":true,"reason":"user_confirmed"}))
    }
    backup()
}
pub(super) fn run(request:PathBuf)->Result<()>{
    let mut h:Handoff=serde_json::from_slice(&local_file(&request,32768)?).map_err(|_|bad("Некорректный запрос контроллера"))?;
    h.root=local_update_root(&h.root)?;
    update_policy::require(&h.root,true)?;
    if h.port==0||!matches!(h.mode.as_str(),"console"|"background")||!valid_log(&h.log)||h.skip_backup&&h.selection.is_some(){return Err(bad("Некорректный запрос контроллера"))}
    let result=update_install::local_install(&h.root,&h.archive,&h.sha256,&h.version,true,||{
        check_config(&h)?;
        let receipt=backup_or_skip(h.skip_backup,h.selection.is_some(),||{
            set_status(&h,"backup",None)?;
            let reused=match h.selection.as_ref(){Some(s)=>update_backup::try_reuse(&h.root,s)?,None=>None};
            match reused{
                Some(receipt)=>{println!("Using verified pre-update archive");Ok(receipt)},
                None=>{
                    let include_images=h.requires_images||h.selection.as_ref().map_or(true,|s|s.include_images);
                    offline_update_backup_at(&h.root,h.selection.as_ref().map(|s|&s.context),include_images)
                }
            }
        })?;
        if h.skip_backup{println!("User confirmed update without data backup");}
        set_status(&h,"installing",None)?;
        Ok(receipt)
    });
    let retained=match result{
        Ok(path)=>path,
        Err(e)=>{
            eprintln!("Update failed before new database startup: {e:?}");
            let _=set_status(&h,"failed",Some("install_failed"));
            // Restart the old server only if the previous executable is
            // confirmed, no recovery journal remains, and settings are unchanged.
            if let Ok(lock)=update_install::install_lock(&h.root){
                let safe=update_install::verify_current_locked(&h.root).is_ok()&&check_config(&h).is_ok();
                drop(lock);
                if safe{
                    if restart(&h,env!("HOMESTORE_VERSION"),env!("HOMESTORE_COMMIT")).is_err(){
                        let _=set_status(&h,"failed_start",Some("old_restart_failed"));
                    }
                }
            }
            return Err(e)
        }
    };
    let journal:Value=serde_json::from_slice(&local_file(&retained.join("journal.json"),16384)?).map_err(|_|ApiError::Internal)?;
    let commit=journal["commit"].as_str().ok_or(ApiError::Internal)?;
    set_status(&h,"starting",None)?;
    let pid=match restart(&h,&h.version,commit){
        Ok(pid)=>pid,
        Err(e)=>{
            // The new process may have migrated the database. Never downgrade
            // just the executable at this point; keep the backup and old files.
            let _=set_status(&h,"failed_start",Some("new_restart_failed"));
            return Err(e)
        }
    };
    set_status_pid(&h,"complete",None,Some(pid))?;
    Ok(())
}

#[cfg(test)]
mod backup_choice_tests{
    use super::*;
    #[test]fn explicit_skip_never_calls_backup(){
        let receipt=backup_or_skip(true,false,||panic!("Backup must not run after explicit refusal")).unwrap();
        assert_eq!(receipt["skipped"],true);assert_eq!(receipt["reason"],"user_confirmed");
        assert!(backup_or_skip(true,true,||panic!("Conflicting selection must be rejected")).is_err());
    }
    #[test]fn normal_update_runs_backup_and_preserves_errors(){
        assert_eq!(backup_or_skip(false,false,||Ok(json!({"name":"archive.zip"}))).unwrap()["name"],"archive.zip");
        assert!(backup_or_skip(false,true,||Err(ApiError::Internal)).is_err());
    }
}
