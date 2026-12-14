//! One automatic network attempt and one notification per local calendar day,
//! persisted per installation; manual checks do not consume the network quota.
use super::{Result,invalid,io_error,update_check,config_file,update_prepare};
use crate::ApiError;
use chrono::{Local,NaiveDate};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::{fs,io::{self,Read},path::{Path,PathBuf}};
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
fn legacy_path(config:&Path)->PathBuf{config.with_extension("update-check.json")}
pub(super) fn defaults()->Value{serde_json::to_value(State::default()).expect("serializable update defaults")}
fn validated(value:Value)->Result<State>{
    let s:State=serde_json::from_value(value).map_err(|_|invalid("updates","Некорректный файл настроек обновлений"))?;
    if !valid_interval(s.interval_days)||s.latest.as_deref().is_some_and(|s|update_check::stable(s).is_none())||
        [&s.last_attempt,&s.last_notice].iter().any(|d|d.as_deref().is_some_and(|v|parse_date(v).is_none())){
        return Err(invalid("updates","Некорректные настройки обновлений"))
    }
    Ok(s)
}
fn legacy(config:&Path)->Result<Option<State>>{
    let p=legacy_path(config);
    let meta=match fs::symlink_metadata(&p){
        Ok(m)=>m,
        Err(e)if e.kind()==io::ErrorKind::NotFound=>return Ok(None),
        Err(e)=>return Err(io_error(e)),
    };
    if !meta.is_file()||meta.file_type().is_symlink()||meta.len()>256*1024{
        return Err(invalid("updates","Некорректный старый файл настроек обновлений"))
    }
    let mut bytes=Vec::new();fs::File::open(&p).map_err(io_error)?.take(256*1024+1).read_to_end(&mut bytes).map_err(io_error)?;
    if bytes.len()>256*1024{return Err(invalid("updates","Слишком большой файл настроек обновлений"))}
    let value=serde_json::from_slice(&bytes).map_err(|_|invalid("updates","Некорректный старый файл настроек обновлений"))?;
    Ok(Some(validated(value)?))
}
fn remove_legacy(config:&Path){
    if let Err(e)=fs::remove_file(legacy_path(config)){
        if e.kind()!=io::ErrorKind::NotFound{eprintln!("Cannot remove obsolete update configuration: {e}");}
    }
}
// The main config is authoritative once the section is committed. A failed
// migration never deletes the legacy file, and a corrupt legacy file is kept
// for manual recovery. New installations already have the default section.
pub(super) fn migrate(config:&Path)->Result<()>{
    let _guard=config_file::LOCK.lock().map_err(|_|ApiError::Internal)?;
    let mut root=config_file::read(config)?;
    if let Some(value)=root.get("updates"){
        validated(value.clone())?;
        if legacy(config)?.is_some(){remove_legacy(config);}
        return Ok(())
    }
    let old=legacy(config)?;
    let had_legacy=old.is_some();
    let state=old.unwrap_or_default();
    root["updates"]=serde_json::to_value(state).map_err(|_|ApiError::Internal)?;
    config_file::write(config,&root)?;
    if had_legacy{remove_legacy(config);}
    Ok(())
}
fn load(config:&Path)->Result<State>{
    let _guard=config_file::LOCK.lock().map_err(|_|ApiError::Internal)?;
    let root=config_file::read(config)?;
    match root.get("updates"){
        Some(value)=>validated(value.clone()),
        None=>Ok(legacy(config)?.unwrap_or_default()),
    }
}
fn save(config:&Path,s:&State)->Result<()>{
    let _guard=config_file::LOCK.lock().map_err(|_|ApiError::Internal)?;
    let mut root=config_file::read(config)?;
    root["updates"]=serde_json::to_value(s).map_err(|_|ApiError::Internal)?;
    config_file::write(config,&root)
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
    let _permit=update_prepare::write_permit()?;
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
    // Manual checks remain usable, but cannot change the confirmed backup's
    // config or the handoff hash while update preparation freezes writes.
    let Ok(_permit)=update_prepare::write_permit()else{return Ok(result)};
    let _guard=LOCK.lock().await;
    if let Ok(mut s)=load(config){
        cache(&mut s,&result.0);
        if let Err(e)=save(config,&s){eprintln!("Update cache: {e:?}");}
    }
    Ok(result)
}
pub(super) async fn tick(config:&Path,claim:bool)->Result<Value>{
    let Ok(_permit)=update_prepare::write_permit()else{return preferences(config).await};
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
    #[test]fn migrate_legacy_settings_preserves_state_and_secrets(){
        let dir=std::env::temp_dir().join(format!("homestore-schedule-migrate-{}",crate::item_write::fresh_code().unwrap()));
        fs::create_dir_all(&dir).unwrap();let config=dir.join("config.json");
        let mut root=json!({"database":{"postgres":{"password":"secret"}},"custom":42});
        fs::write(&config,serde_json::to_vec(&root).unwrap()).unwrap();
        let state=json!({"enabled":false,"interval_days":7,"last_attempt":"2026-12-14","last_notice":"2026-12-14","latest":"0.9.3","metadata":{"release_notes":"test"}});
        fs::write(legacy_path(&config),serde_json::to_vec(&state).unwrap()).unwrap();
        migrate(&config).unwrap();
        let current=config_file::read(&config).unwrap();
        assert!(!legacy_path(&config).exists());
        assert_eq!(current["database"],root["database"]);assert_eq!(current["custom"],42);
        assert_eq!(current["updates"]["enabled"],false);assert_eq!(current["updates"]["interval_days"],7);
        assert_eq!(current["updates"]["last_notice"],"2026-12-14");assert_eq!(current["updates"]["metadata"],state["metadata"]);
        // A stale settings form must not undo the migrated state or a later check.
        root["custom"]=json!(43);root["updates"]=defaults();
        config_file::save_settings(&config,&root).unwrap();
        assert_eq!(config_file::read(&config).unwrap()["updates"],current["updates"]);
        migrate(&config).unwrap();
        assert_eq!(config_file::read(&config).unwrap()["custom"],43);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]fn corrupt_legacy_is_not_deleted_or_overwritten(){
        let dir=std::env::temp_dir().join(format!("homestore-schedule-invalid-{}",crate::item_write::fresh_code().unwrap()));
        fs::create_dir_all(&dir).unwrap();let config=dir.join("config.json");
        fs::write(&config,b"{}").unwrap();fs::write(legacy_path(&config),b"invalid JSON").unwrap();
        assert!(migrate(&config).is_err());
        assert_eq!(fs::read(&config).unwrap(),b"{}");assert_eq!(fs::read(legacy_path(&config)).unwrap(),b"invalid JSON");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]fn state_survives_reload(){
        let dir=std::env::temp_dir().join(format!("homestore-schedule-{}",crate::item_write::fresh_code().unwrap()));
        fs::create_dir_all(&dir).unwrap();let config=dir.join("config.json");
        fs::write(&config,br#"{"custom":"preserved","database":{"driver":"sqlite"}}"#).unwrap();
        let mut s=State::default();s.enabled=false;s.last_notice=Some(Local::now().date_naive().to_string());
        save(&config,&s).unwrap();let read=load(&config).unwrap();
        assert!(!read.enabled);assert_eq!(read.last_notice,s.last_notice);
        assert_eq!(config_file::read(&config).unwrap()["custom"],"preserved");
        assert!(!legacy_path(&config).exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
