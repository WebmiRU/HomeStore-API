//! One automatic network attempt and one notification per local calendar day,
//! persisted per installation; manual checks do not consume the network quota.
use super::{Result,invalid,io_error,update_check};
use crate::ApiError;
use chrono::{Local,NaiveDate};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::{fs,io::{self,Write},path::{Path,PathBuf}};
static LOCK:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());
#[derive(Clone,Debug,Deserialize,Serialize)]
#[serde(default,deny_unknown_fields)]
struct State{
    enabled:bool,interval_days:u32,last_attempt:Option<String>,
    last_notice:Option<String>,latest:Option<String>,metadata:Option<Value>,release_notes:Option<String>,
}
impl Default for State{
    fn default()->Self{Self{enabled:true,interval_days:1,last_attempt:None,last_notice:None,latest:None,metadata:None,release_notes:None}}
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preferences{enabled:bool,interval_days:u32}
fn valid_interval(n:u32)->bool{matches!(n,1|3|7|30)}
fn path(config:&Path)->PathBuf{config.with_extension("update-check.json")}
fn load(config:&Path)->Result<State>{
    let p=path(config);
    let bytes=match fs::symlink_metadata(&p){
        Ok(m)if m.is_file()&&!m.file_type().is_symlink()&&m.len()<=256*1024=>fs::read(p).map_err(io_error)?,
        Ok(_)=>return Err(invalid("updates","Некорректный файл настроек обновлений")),
        Err(e)if e.kind()==io::ErrorKind::NotFound=>return Ok(State::default()),
        Err(e)=>return Err(io_error(e)),
    };
    let s:State=serde_json::from_slice(&bytes).map_err(|_|invalid("updates","Некорректный файл настроек обновлений"))?;
    if !valid_interval(s.interval_days)||s.latest.as_deref().is_some_and(|s|update_check::stable(s).is_none())||
        [&s.last_attempt,&s.last_notice].iter().any(|d|d.as_deref().is_some_and(|v|parse_date(v).is_none())){
        return Err(invalid("updates","Некорректные настройки обновлений"))
    }
    Ok(s)
}
fn save(config:&Path,s:&State)->Result<()>{
    let dest=path(config);
    let tmp=dest.with_extension(format!("{}.tmp",crate::item_write::fresh_code()?));
    let bytes=serde_json::to_vec_pretty(s).map_err(|_|ApiError::Internal)?;
    let result=(||->io::Result<()>{
        let mut opts=fs::OpenOptions::new();opts.write(true).create_new(true);
        #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;opts.mode(0o600);}
        let mut f=opts.open(&tmp)?;f.write_all(&bytes)?;f.sync_all()?;drop(f);
        fs::rename(&tmp,&dest)
    })();let _=fs::remove_file(tmp);result.map_err(io_error)
}
fn parse_date(value:&str)->Option<NaiveDate>{NaiveDate::parse_from_str(value,"%Y-%m-%d").ok()}
fn due(s:&State,today:NaiveDate)->bool{
    s.enabled&&s.last_attempt.as_deref().and_then(parse_date).is_none_or(|d|today.signed_duration_since(d).num_days()>=i64::from(s.interval_days))
}
fn available(s:&State,current:&str)->bool{
    s.latest.as_deref().and_then(update_check::stable).is_some_and(|v|update_check::stable(current).is_none_or(|c|v>c))
}
fn notice_due(s:&State,today:NaiveDate,current:&str)->bool{
    s.enabled&&available(s,current)&&s.last_notice.as_deref().and_then(parse_date).is_none_or(|d|today>d)
}
fn response(s:&State,notify:bool)->Value{
    let current=env!("HOMESTORE_VERSION");
    let url=s.latest.as_ref().map(|v|format!("https://github.com/WebmiRU/HomeStore-API/releases/tag/v{v}"));
    json!({"enabled":s.enabled,"interval_days":s.interval_days,"last_attempt":s.last_attempt,
        "notify":notify,"current":current,"latest":s.latest,"available":available(s,current),"url":url,
        "metadata":s.metadata,"release_notes":s.release_notes,
        "current_schema_sqlite":crate::migrations::VERSION,"current_schema_postgres":crate::pg::SCHEMA_VERSION})
}
pub(super) async fn preferences(config:&Path)->Result<Value>{
    let _guard=LOCK.lock().await;Ok(response(&load(config)?,false))
}
pub(super) async fn configure(config:&Path,v:Value)->Result<Value>{
    let p:Preferences=serde_json::from_value(v).map_err(|_|invalid("updates","Некорректные настройки обновлений"))?;
    if !valid_interval(p.interval_days){return Err(invalid("updates","Недопустимый интервал проверки"))}
    let _guard=LOCK.lock().await;let mut s=load(config)?;
    s.enabled=p.enabled;s.interval_days=p.interval_days;save(config,&s)?;Ok(response(&s,false))
}
fn cache(s:&mut State,result:&Value){
    s.latest=result["latest"].as_str().map(str::to_owned);
    s.metadata=result.get("metadata").filter(|v|!v.is_null()).cloned();
    s.release_notes=result["release_notes"].as_str().map(str::to_owned);
}
pub(super) async fn manual(config:&Path)->Result<axum::Json<Value>>{
    let result=update_check::check().await?;
    // Manual checks remain usable even when the schedule is disabled.
    let _guard=LOCK.lock().await;
    if let Ok(mut s)=load(config){
        cache(&mut s,&result.0);
        if let Err(e)=save(config,&s){eprintln!("Update cache: {e:?}");}
    }
    Ok(result)
}
pub(super) async fn tick(config:&Path,claim:bool)->Result<Value>{
    let _guard=LOCK.lock().await;
    let mut s=load(config)?;let today=Local::now().date_naive();
    if due(&s,today){
        // Record even a failed attempt BEFORE making the network request.
        // Restarting the process cannot cause repeated automatic requests.
        s.last_attempt=Some(today.to_string());save(config,&s)?;
        if let Ok(result)=update_check::check().await{
            cache(&mut s,&result.0);save(config,&s)?;
        }
    }
    let today=Local::now().date_naive();
    let notify=claim&&notice_due(&s,today,env!("HOMESTORE_VERSION"));
    if notify{s.last_notice=Some(today.to_string());save(config,&s)?;}
    Ok(response(&s,notify))
}
pub(super) fn start(config:PathBuf){
    tokio::spawn(async move{
        let mut timer=tokio::time::interval(std::time::Duration::from_secs(60));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop{timer.tick().await;if let Err(e)=tick(&config,false).await{eprintln!("Automatic update check: {e:?}");}}
    });
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn calendar_quota_and_disabled_notice(){
        let day=NaiveDate::from_ymd_opt(2026,12,14).unwrap();
        let next=day.succ_opt().unwrap();
        let mut s=State::default();assert!(due(&s,day));s.last_attempt=Some(day.to_string());
        assert!(!due(&s,day));assert!(due(&s,next));
        s.interval_days=7;assert!(!due(&s,next));
        s.latest=Some("1.2.0".into());assert!(notice_due(&s,day,"1.1.0"));
        s.last_notice=Some(day.to_string());assert!(!notice_due(&s,day,"1.1.0"));assert!(notice_due(&s,next,"1.1.0"));
        s.enabled=false;assert!(!notice_due(&s,next,"1.1.0"));assert!(!due(&s,next));
        s.enabled=true;assert!(!notice_due(&s,next,"1.2.0"));
    }
    #[test]fn state_survives_reload(){
        let dir=std::env::temp_dir().join(format!("homestore-schedule-{}",crate::item_write::fresh_code().unwrap()));
        fs::create_dir_all(&dir).unwrap();let config=dir.join("config.json");
        let mut s=State::default();s.enabled=false;s.last_notice=Some(Local::now().date_naive().to_string());
        save(&config,&s).unwrap();let read=load(&config).unwrap();
        assert!(!read.enabled);assert_eq!(read.last_notice,s.last_notice);
        fs::remove_dir_all(dir).unwrap();
    }
}
