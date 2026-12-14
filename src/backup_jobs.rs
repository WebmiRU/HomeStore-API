//! Durable backup task history. Never persist authentication tokens, profiles,
 //! secrets or file contents. A process restart marks unfinished tasks interrupted;
 //! retry is explicit and uses the currently configured storage.
use super::{Result,backup,item_write,invalid,io_error};
use crate::ApiError;
use serde::{Deserialize,Serialize};
use std::{collections::BTreeMap,fs,io::{self,Write},path::PathBuf,sync::Mutex,time::{Duration,Instant}};
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="snake_case")]
enum Status{Queued,Running,Cancelling,Cancelled,Completed,Failed,Interrupted}
impl Status{
    fn active(self)->bool{matches!(self,Self::Queued|Self::Running|Self::Cancelling)}
    fn retryable(self)->bool{matches!(self,Self::Cancelled|Self::Failed|Self::Interrupted)}
}
#[derive(Clone,Debug,Serialize,Deserialize)]
struct Progress{done:usize,total:usize}
#[derive(Clone,Debug,Serialize,Deserialize)]
pub(super) struct Job{
    pub id:String,status:Status,created_at:String,updated_at:String,
    pub options:backup::Options,stage:Option<String>,progress:BTreeMap<String,Progress>,
    pub name:Option<String>,error:Option<String>,can_cancel:bool,retry_of:Option<String>,
    #[serde(default)] pub update:Option<super::UpdateBackupContext>,
    #[serde(default)] pub source_version:Option<String>,
    #[serde(default)] pub receipt:Option<serde_json::Value>,
}
#[derive(Serialize,Deserialize)]
struct History{version:u32,jobs:Vec<Job>}
struct State{history:History,last_save:Instant}
pub(super) struct Store{path:PathBuf,state:Mutex<Option<State>>}
fn now()->String{chrono::Utc::now().to_rfc3339()}
fn valid_id(id:&str)->bool{id.len()==36&&id.bytes().enumerate().all(|(i,b)|if matches!(i,8|13|18|23){b==b'-'}else{b.is_ascii_hexdigit()})}
impl Store{
    pub(super) fn new(path:PathBuf)->Self{Self{path,state:Mutex::new(None)}}
    fn save(&self,s:&mut State)->Result<()>{
        let data=serde_json::to_vec_pretty(&s.history).map_err(|_|ApiError::Internal)?;
        let p=self.path.with_extension(format!("{}.tmp",item_write::fresh_code()?));
        let result=(||->io::Result<()>{
            let mut opts=fs::OpenOptions::new();opts.write(true).create_new(true);
            #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;opts.mode(0o600);}
            let mut f=opts.open(&p)?;f.write_all(&data)?;f.sync_all()?;drop(f);
            fs::rename(&p,&self.path)
        })();let _=fs::remove_file(p);result.map_err(io_error)?;
        s.last_save=Instant::now();Ok(())
    }
    fn with<T>(&self,f:impl FnOnce(&mut State)->Result<T>)->Result<T>{
        let mut g=self.state.lock().map_err(|_|ApiError::Internal)?;
        if g.is_none(){
            let mut history=match fs::metadata(&self.path){
                Ok(m)=>{
                    if m.len()>2*1024*1024{return Err(invalid("backup_jobs","История задач слишком велика"))}
                    let h:History=serde_json::from_slice(&fs::read(&self.path).map_err(io_error)?).map_err(|_|invalid("backup_jobs","Не удалось прочитать историю задач; исходный файл сохранён"))?;
                    if h.version!=1||h.jobs.len()>100||h.jobs.iter().any(|j|!valid_id(&j.id)){return Err(invalid("backup_jobs","Неподдерживаемая история задач"))}h
                },
                Err(e)if e.kind()==io::ErrorKind::NotFound=>History{version:1,jobs:Vec::new()},
                Err(e)=>return Err(io_error(e)),
            };
            let mut interrupted=false;
            for j in &mut history.jobs{if j.status.active(){
                j.status=Status::Interrupted;j.error=Some("Программа была остановлена до завершения задачи".into());
                j.can_cancel=false;j.updated_at=now();interrupted=true;
            }}
            let mut s=State{history,last_save:Instant::now()};
            if interrupted{self.save(&mut s)?;}
            *g=Some(s);
        }
        f(g.as_mut().ok_or(ApiError::Internal)?)
    }
    pub(super) fn list(&self)->Result<Vec<Job>>{self.with(|s|Ok(s.history.jobs.clone()))}
    #[cfg(test)]
    pub(super) fn create(&self,opt:backup::Options,retry:Option<String>)->Result<Job>{self.create_at(opt,retry,None)}
    pub(super) fn create_at(&self,opt:backup::Options,retry:Option<String>,update:Option<super::UpdateBackupContext>)->Result<Job>{
        self.with(|s|{
            if s.history.jobs.iter().any(|j|j.status.active()){return Err(invalid("backup_jobs","Уже выполняется задача резервного копирования"))}
            let old=s.history.jobs.clone();
            let time=now();let j=Job{id:item_write::fresh_code()?,status:Status::Queued,created_at:time.clone(),updated_at:time,options:opt,stage:None,progress:BTreeMap::new(),name:None,error:None,can_cancel:true,retry_of:retry,source_version:update.as_ref().map(|_|env!("HOMESTORE_VERSION").to_owned()),update,receipt:None};
            s.history.jobs.insert(0,j.clone());s.history.jobs.truncate(50);
            if let Err(e)=self.save(s){s.history.jobs=old;return Err(e)}
            Ok(j)
        })
    }
    pub(super) fn find(&self,id:&str)->Result<Job>{self.with(|s|s.history.jobs.iter().find(|j|j.id==id).cloned().ok_or(ApiError::Missing))}
    pub(super) fn retry_options(&self,id:&str)->Result<backup::Options>{
        self.with(|s|{
            let j=s.history.jobs.iter().find(|j|j.id==id).ok_or(ApiError::Missing)?;
            if !j.status.retryable(){return Err(invalid("backup_jobs","Повтор доступен для отменённых или неуспешных задач"))}
            Ok(j.options.clone())
        })
    }
    pub(super) fn cancel(&self,id:&str)->Result<Job>{
        self.with(|s|{
            let j=s.history.jobs.iter_mut().find(|j|j.id==id).ok_or(ApiError::Missing)?;
            if j.status==Status::Cancelling{return Ok(j.clone())}
            if !j.status.active()||!j.can_cancel{return Err(invalid("backup_jobs","Задача уже завершена или началась публикация архива"))}
            let old=j.clone();j.status=Status::Cancelling;j.can_cancel=false;j.updated_at=now();let out=j.clone();
            if let Err(e)=self.save(s){if let Some(j)=s.history.jobs.iter_mut().find(|j|j.id==id){*j=old}return Err(e)}
            Ok(out)
        })
    }
    pub(super) fn report(&self,id:&str,stage:&str,done:usize,total:usize)->Result<()>{
        self.with(|s|{
            let j=s.history.jobs.iter_mut().find(|j|j.id==id).ok_or(ApiError::Missing)?;
            if j.status==Status::Cancelling{return Err(invalid("backup_jobs","Задача отменена"))}
            if !j.status.active(){return Err(ApiError::Internal)}
            let changed=j.stage.as_deref()!=Some(stage)||j.status==Status::Queued;
            j.status=Status::Running;j.stage=Some(stage.into());j.updated_at=now();
            j.progress.insert(stage.into(),Progress{done,total});
            if stage=="publish"{j.can_cancel=false;}
            if changed||s.last_save.elapsed()>=Duration::from_secs(1){self.save(s)?;}
            Ok(())
        })
    }
    pub(super) fn finish(&self,id:&str,result:Result<serde_json::Value>)->Result<()>{
        self.with(|s|{
            let j=s.history.jobs.iter_mut().find(|j|j.id==id).ok_or(ApiError::Missing)?;
            match result{
                Ok(v)=>{j.status=Status::Completed;j.name=v["name"].as_str().map(str::to_owned);j.receipt=v.get("receipt").cloned();j.error=None;j.stage=None;},
                Err(_) if j.status==Status::Cancelling=>{j.status=Status::Cancelled;j.error=None;},
                Err(e)=>{j.status=Status::Failed;j.error=Some(match e{
                    ApiError::Validation(_,s)=>s,ApiError::Unauthorized=>"Необходима авторизация".into(),
                    ApiError::Forbidden=>"Доступ запрещён".into(),_=>"Не удалось создать резервную копию".into(),
                });},
            }
            j.can_cancel=false;j.updated_at=now();self.save(s)
        })
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn opt()->backup::Options{backup::Options{include_images:false,include_config:false,include_db_credentials:false,include_s3_credentials:false}}
    #[test]
    fn history_cancel_restart_and_publication_boundary(){
        let dir=std::env::temp_dir().join(format!("homestore-job-{}",item_write::fresh_code().unwrap()));
        fs::create_dir_all(&dir).unwrap();let path=dir.join("jobs.json");
        let s=Store::new(path.clone());let a=s.create(opt(),None).unwrap();
        assert!(s.create(opt(),None).is_err());s.report(&a.id,"database",1,2).unwrap();
        assert_eq!(s.cancel(&a.id).unwrap().status,Status::Cancelling);
        assert!(s.report(&a.id,"database",2,2).is_err());s.finish(&a.id,Err(ApiError::Internal)).unwrap();
        assert_eq!(s.list().unwrap()[0].status,Status::Cancelled);
        let b=s.create(s.retry_options(&a.id).unwrap(),Some(a.id)).unwrap();s.report(&b.id,"publish",0,1).unwrap();
        assert!(s.cancel(&b.id).is_err());s.finish(&b.id,Ok(serde_json::json!({"name":"archive.zip"}))).unwrap();
        let c=s.create(opt(),None).unwrap();s.report(&c.id,"images",1,10).unwrap();drop(s);
        let s=Store::new(path);let history=s.list().unwrap();
        assert_eq!(history[0].status,Status::Interrupted);assert_eq!(history[1].status,Status::Completed);
        assert!(s.retry_options(&c.id).is_ok());fs::remove_dir_all(dir).unwrap();
    }
}
