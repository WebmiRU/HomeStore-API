//! Shared, atomic config.json access for settings and the update scheduler.
//! Hold LOCK for read/modify/write; never hold it across network/DB calls.
use super::{Result,invalid,io_error};
use crate::ApiError;
use serde_json::Value;
use std::{fs,io::{self,Write},path::Path,sync::Mutex};
pub(super) static LOCK:Mutex<()>=Mutex::new(());
const MAX:usize=1024*1024;
pub(super) fn read(path:&Path)->Result<Value>{
    let m=fs::symlink_metadata(path).map_err(io_error)?;
    if !m.is_file()||m.file_type().is_symlink()||m.len()>MAX as u64{return Err(invalid("config","Некорректный файл конфигурации"))}
    use std::io::Read;
    let mut raw=Vec::new();fs::File::open(path).map_err(io_error)?.take(MAX as u64+1).read_to_end(&mut raw).map_err(io_error)?;
    if raw.len()>MAX{return Err(invalid("config","Слишком большая конфигурация"))}
    let v:Value=serde_json::from_slice(&raw).map_err(|_|invalid("config","Некорректная конфигурация"))?;
    if !v.is_object(){return Err(invalid("config","Некорректная конфигурация"))}
    Ok(v)
}
pub(super) fn write(path:&Path,value:&Value)->Result<()>{
    let data=serde_json::to_vec_pretty(value).map_err(|_|ApiError::Internal)?;
    if data.len()>MAX{return Err(invalid("config","Слишком большая конфигурация"))}
    let p=path.parent().unwrap_or(Path::new(".")).join(format!(".config-{}.tmp",crate::item_write::fresh_code()?));
    let result=(||->io::Result<()>{
        let mut opts=fs::OpenOptions::new();opts.write(true).create_new(true);
        #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;opts.mode(0o600);}
        let mut f=opts.open(&p)?;f.write_all(&data)?;f.sync_all()?;drop(f);
        fs::rename(&p,path)
    })();let _=fs::remove_file(p);result.map_err(io_error)
}
// The scheduler owns the updates section. A settings form may have been
// loaded before a daily check; never overwrite newer dates/cache/preferences.
pub(super) fn save_settings(path:&Path,value:&Value)->Result<()>{
    let _guard=LOCK.lock().map_err(|_|ApiError::Internal)?;
    let current=read(path)?;
    let mut value=value.clone();
    if let Some(updates)=current.get("updates"){value["updates"]=updates.clone();}
    else if let Some(obj)=value.as_object_mut(){obj.remove("updates");}
    write(path,&value)
}
