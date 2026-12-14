//! Process-local write barrier for the two-step update. Completed archives
//! outlive this lease, but cannot authorize installation after a restart.
use super::{Result,invalid};
use crate::ApiError;
use serde_json::{json,Value};
use std::{sync::{Arc,Mutex,OnceLock},time::{Duration,Instant}};
use tokio::sync::{RwLock,OwnedRwLockReadGuard,OwnedRwLockWriteGuard};
static LOCK:OnceLock<Arc<RwLock<()>>>=OnceLock::new();
static LEASE:Mutex<Option<Lease>>=Mutex::new(None);
const CONFIRM_TIMEOUT:Duration=Duration::from_secs(20*60);
struct Lease{id:String,version:String,ready:Option<Instant>,installing:bool,_guard:OwnedRwLockWriteGuard<()>}
fn lock()->Arc<RwLock<()>>{LOCK.get_or_init(||Arc::new(RwLock::new(()))).clone()}
fn expire(lease:&mut Option<Lease>){
    if lease.as_ref().is_some_and(|l|!l.installing&&l.ready.is_some_and(|t|t.elapsed()>=CONFIRM_TIMEOUT)){*lease=None;}
}
fn busy()->ApiError{invalid("update","Подготовка обновления: запись данных временно запрещена")}
pub(super) fn write_permit()->Result<OwnedRwLockReadGuard<()>>{
    expire(&mut *LEASE.lock().map_err(|_|ApiError::Internal)?);
    lock().try_read_owned().map_err(|_|busy())
}
pub(super) fn begin_guard()->Result<OwnedRwLockWriteGuard<()>>{
    expire(&mut *LEASE.lock().map_err(|_|ApiError::Internal)?);
    lock().try_write_owned().map_err(|_|invalid("update","Завершите активные операции и повторите подготовку обновления"))
}
pub(super) fn begin(id:String,version:String,guard:OwnedRwLockWriteGuard<()>)->Result<()>{
    let mut lease=LEASE.lock().map_err(|_|ApiError::Internal)?;
    if lease.is_some(){return Err(busy())}
    *lease=Some(Lease{id,version,ready:None,installing:false,_guard:guard});Ok(())
}
pub(super) fn finish(id:&str,success:bool){
    if let Ok(mut lease)=LEASE.lock(){if let Some(l)=lease.as_mut(){
        if l.id==id&&!l.installing{if success{l.ready=Some(Instant::now())}else{*lease=None;}}
    }}
}
pub(super) fn status()->Result<Value>{
    let mut lease=LEASE.lock().map_err(|_|ApiError::Internal)?;expire(&mut lease);
    Ok(match lease.as_ref(){Some(l)=>json!({"id":l.id,"version":l.version,"ready":l.ready.is_some(),"installing":l.installing}),None=>Value::Null})
}
pub(super) fn release(id:&str)->Result<()>{
    let mut lease=LEASE.lock().map_err(|_|ApiError::Internal)?;expire(&mut lease);
    if let Some(l)=lease.as_ref(){
        if l.id!=id||l.installing||l.ready.is_none(){return Err(busy())}
        *lease=None;
    }
    Ok(())
}
// Execute launch under the lease mutex: cancellation cannot slip between
// verification and handoff. The write guard remains until process exit.
pub(super) fn install<T>(version:&str,id:Option<&str>,launch:impl FnOnce()->Result<T>)->Result<T>{
    let mut lease=LEASE.lock().map_err(|_|ApiError::Internal)?;expire(&mut lease);
    match (lease.as_mut(),id){
        (Some(l),Some(id))if l.id==id&&l.version==version&&l.ready.is_some()&&!l.installing=>{
            let value=launch()?;l.installing=true;Ok(value)
        }
        (None,None)=>{
            // Legacy/explicit skip: drain mutations before handoff too.
            let guard=lock().try_write_owned().map_err(|_|busy())?;
            let value=launch()?;
            *lease=Some(Lease{id:String::new(),version:version.into(),ready:None,installing:true,_guard:guard});
            Ok(value)
        }
        _=>Err(invalid("update","Подготовка устарела или не завершена. Создайте резервную копию заново либо явно откажитесь от неё.")),
    }
}
// Only control endpoints can bypass the mutation barrier; backup-job
// creation takes its own permit, and release/install validate the lease.
pub(super) fn control_path(path:&str,method:&axum::http::Method)->bool{
    let p=path.strip_prefix("/api").unwrap_or(path);
    use axum::http::Method;
    if *method==Method::POST&&matches!(p,"/system/backups/jobs"|"/system/update/install"|"/system/update/notice"){return true}
    if *method==Method::DELETE&&p=="/system/update/prepare"{return true}
    if *method==Method::POST{
        if let Some(p)=p.strip_prefix("/system/backups/jobs/"){
            if let Some((id,action))=p.split_once('/'){
                return id.len()==36&&matches!(action,"cancel"|"retry"|"reveal")
            }
        }
    }
    false
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn completed_lease_expires_and_releases_writer(){
        let gate=Arc::new(RwLock::new(()));
        let guard=gate.clone().try_write_owned().unwrap();
        let mut lease=Some(Lease{id:"test".into(),version:"0.9.2".into(),ready:None,installing:false,_guard:guard});
        expire(&mut lease);
        assert!(gate.clone().try_read_owned().is_err());
        lease.as_mut().unwrap().ready=Instant::now().checked_sub(CONFIRM_TIMEOUT+Duration::from_secs(1));
        expire(&mut lease);
        assert!(lease.is_none());
        assert!(gate.try_read_owned().is_ok());
    }
    #[test]fn control_routes_are_narrow(){
        use axum::http::Method;
        assert!(control_path("/api/system/update/install",&Method::POST));
        assert!(control_path("/system/update/prepare",&Method::DELETE));
        assert!(!control_path("/api/system/settings",&Method::PUT));
        assert!(!control_path("/api/system/backups/restore",&Method::POST));
        assert!(!control_path("/api/item/1",&Method::DELETE));
        assert!(!control_path("/api/system/update/download",&Method::DELETE));
    }
}
