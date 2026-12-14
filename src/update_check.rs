//! Explicit, administrator-initiated check of the public release channel.
use crate::{ApiError,system::Result};
use serde_json::{json,Value};
use std::io::Read;

pub(super) fn stable(s:&str)->Option<(u32,u32,u32)>{
    let mut parts=s.split('.');
    fn part(s:&str)->Option<u32>{
        if s.is_empty() || (s.len()>1 && s.starts_with('0')) || !s.bytes().all(|c|c.is_ascii_digit()){return None}
        s.parse().ok()
    }
    let v=(part(parts.next()?)?,part(parts.next()?)?,part(parts.next()?)?);
    if parts.next().is_some(){None}else{Some(v)}
}
pub(super) fn result(current:&str,release:Option<&Value>)->Result<Value>{
    let Some(release)=release else{return Ok(json!({"current":current,"latest":null,"available":false,"url":null,
        "current_schema_sqlite":crate::migrations::VERSION,"current_schema_postgres":crate::pg::SCHEMA_VERSION}))};
    let tag=release["tag_name"].as_str().and_then(|s|s.strip_prefix('v')).ok_or(ApiError::Internal)?;
    let v=stable(tag).ok_or(ApiError::Internal)?;
    if release["draft"].as_bool()!=Some(false)||release["prerelease"].as_bool()!=Some(false){return Err(ApiError::Internal)}
    let available=stable(current).is_none_or(|c|v>c);
    Ok(json!({"current":current,"latest":tag,"available":available,
        "current_schema_sqlite":crate::migrations::VERSION,"current_schema_postgres":crate::pg::SCHEMA_VERSION,
        "url":format!("https://github.com/WebmiRU/HomeStore-API/releases/tag/v{tag}")}))
}
pub(super) async fn check()->Result<axum::Json<Value>>{
    let value=tokio::task::spawn_blocking(||->Result<Value>{
        let client=reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("HomeStore release check").build().map_err(|_|ApiError::Internal)?;
        let response=client.get("https://api.github.com/repos/WebmiRU/HomeStore-API/releases/latest")
            .header("Accept","application/vnd.github+json").send().map_err(|_|ApiError::Internal)?;
        if response.status()==reqwest::StatusCode::NOT_FOUND{return result(env!("HOMESTORE_VERSION"),None)}
        let response=response.error_for_status().map_err(|_|ApiError::Internal)?;
        let mut bytes=Vec::new();
        response.take(1024*1024+1).read_to_end(&mut bytes).map_err(|_|ApiError::Internal)?;
        if bytes.len()>1024*1024{return Err(ApiError::Internal)}
        let value:Value=serde_json::from_slice(&bytes).map_err(|_|ApiError::Internal)?;
        let mut out=result(env!("HOMESTORE_VERSION"),Some(&value))?;
        if out["available"]==true{
            if let Some(version)=out["latest"].as_str(){
                if let Some(metadata)=super::update_download::release_metadata(&value,version){out["metadata"]=metadata;}
            }
            if out["metadata"].is_null(){
                if let Some(body)=value["body"].as_str(){
                    out["release_notes"]=json!(body.chars().take(8192).collect::<String>());
                }
            }
        }
        Ok(out)
    }).await.map_err(|_|ApiError::Internal)??;
    Ok(axum::Json(value))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn stable_release_comparison(){
        let release=json!({"tag_name":"v1.10.0","draft":false,"prerelease":false});
        assert_eq!(result("1.9.9",Some(&release)).unwrap()["available"],true);
        assert_eq!(result("1.10.0",Some(&release)).unwrap()["available"],false);
        assert_eq!(result("2.0.0",Some(&release)).unwrap()["available"],false);
        assert_eq!(result("0.0.0-dev+abc",Some(&release)).unwrap()["available"],true);
        assert!(stable("01.0.0").is_none());
        assert_eq!(result("1.0.0",None).unwrap()["available"],false);
    }
}
