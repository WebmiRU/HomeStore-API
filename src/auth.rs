//! Local password login with compatible database tokens. All data handlers use a scoped actor.
use super::{App,ApiError,catalog};
use axum::{extract::{FromRequestParts,State},http::{header,request::Parts,HeaderMap,StatusCode},response::{IntoResponse,Response},routing::post,Json,Router};
use rusqlite::{Connection,OptionalExtension,params};
use serde::Deserialize;
use serde_json::{json,Value};
use std::time::{Instant,Duration};

#[derive(Default)]
pub(crate) struct LoginLimit{ window:Option<(Instant,u32)> }
impl LoginLimit{
    fn allow(&mut self)->bool{
        let now=Instant::now();
        let entry=self.window.get_or_insert((now,0));
        if now.duration_since(entry.0)>=Duration::from_secs(60){*entry=(now,0)}
        if entry.1>=10{return false}
        entry.1+=1;true
    }
}
pub(crate) fn active(c:&Connection,id:i64)->Result<(),ApiError>{
    let yes:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM \"user\" WHERE id=?1 AND deleted_at IS NULL)",[id],|r|r.get(0))?;
    if !yes{return Err(ApiError::Unauthorized)}Ok(())
}
fn token(headers:&HeaderMap,media:bool)->Option<String>{
    let raw=headers.get(header::AUTHORIZATION).and_then(|v|v.to_str().ok()).and_then(|v|v.strip_prefix("Bearer ")).map(str::trim)
        .or_else(|| if media {headers.get(header::COOKIE).and_then(|v|v.to_str().ok()).and_then(|v|v.split(';').find_map(|x|x.trim().strip_prefix("homestore_rust_media=")))}else{None})?;
    if raw.len()!=128||!raw.bytes().all(|b|b.is_ascii_hexdigit()){return None}
    Some(raw.to_ascii_lowercase())
}
fn authenticated(c:&Connection,t:&str)->Result<i64,ApiError>{
    c.query_row("SELECT t.user_id FROM user_token t JOIN \"user\" u ON u.id=t.user_id AND u.deleted_at IS NULL WHERE t.token=?1 AND t.revoked_at IS NULL AND (t.expires_at IS NULL OR t.expires_at>CURRENT_TIMESTAMP)",[t],|r|r.get(0)).optional()?.ok_or(ApiError::Unauthorized)
}
pub(crate) fn check_actor(c:&Connection,id:i64,token:Option<&str>)->Result<(),ApiError>{
    active(c,id)?;
    if let Some(t)=token{if authenticated(c,t)?!=id{return Err(ApiError::Unauthorized)}}
    Ok(())
}
pub(crate) struct Scoped(pub App);
impl FromRequestParts<App> for Scoped{
    type Rejection=ApiError;
    async fn from_request_parts(parts:&mut Parts,state:&App)->Result<Self,Self::Rejection>{
        let mut a=state.clone();
        if a.owner>0{return Ok(Self(a))}
        let t=token(&parts.headers,parts.uri.path().starts_with("/files/images/src/")).ok_or(ApiError::Unauthorized)?;
        a.request_token=Some(t.clone());
        let db=a.db.clone();
        a.owner=tokio::task::spawn_blocking(move||{
            let c=db.lock().map_err(|_|ApiError::Internal)?;
            authenticated(&c,&t)
        }).await.map_err(|_|ApiError::Internal)??;
        Ok(Self(a))
    }
}
pub(crate) fn agent(headers:&HeaderMap)->String{
    headers.get(header::USER_AGENT).and_then(|s|s.to_str().ok()).unwrap_or("").chars().take(512).collect()
}
fn audit(c:&Connection,id:i64,action:&str,agent:&str)->Result<(),ApiError>{
    let mut payload=json!({"entity_type":"user","entity_id":id});
    if action=="auth.login"{payload["method"]=json!("password")}
    c.execute("INSERT INTO audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?1,?1,?2,?3,'127.0.0.1',?4,CURRENT_TIMESTAMP)",params![id,action,payload.to_string(),agent])?;Ok(())
}
#[derive(Deserialize)]
struct Credentials{email:String,password:String}
fn invalid()->ApiError{ApiError::Validation("email".into(),"Неверный e-mail или пароль".into())}
// Match the bcrypt formats supported by the login handler; do not allow
// restoring a syntactically invalid administrator hash in password mode.
pub(crate) fn valid_password_hash(s:&str)->bool{
    s.len()==60&&matches!(s.get(..4),Some("$2a$"|"$2b$"|"$2y$"))
        &&s.as_bytes().get(6)==Some(&b'$')
        &&s.get(4..6).and_then(|n|n.parse::<u32>().ok()).is_some_and(|n|(4..=16).contains(&n))
        &&s.as_bytes()[7..].iter().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'/'))
}
fn issue(c:&mut Connection,creds:Credentials,agent:&str)->Result<Value,ApiError>{
    let row=c.query_row("SELECT id,password FROM \"user\" WHERE email=?1 AND deleted_at IS NULL",[creds.email.trim()],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<String>>(1)?))).optional()?;
    let encoded=row.as_ref().and_then(|(_,p)|p.as_deref()).unwrap_or("$2y$12$92IXUNpkjO0rOQ5byMi.Ye4oKoEa3Ro9llC/.og/at2uheWG/igi.");
    if creds.password.len()>72||!valid_password_hash(encoded){return Err(invalid())}
    let normalized=if encoded.starts_with("$2y$"){encoded.replacen("$2y$","$2b$",1)}else{encoded.to_owned()};
    let verified=bcrypt::verify(&creds.password,&normalized).unwrap_or(false);
    let Some((id,Some(hash)))=row else{return Err(invalid())};
    if !verified{return Err(invalid())}
    let mut bytes=[0u8;64];getrandom::getrandom(&mut bytes).map_err(|_|ApiError::Internal)?;
    let t:String=bytes.iter().map(|b|format!("{b:02x}")).collect();
    let tx=c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let count=tx.execute("INSERT INTO user_token(user_id,name,token,expires_at,created_at,updated_at) SELECT id,'rust-web',?1,datetime('now','+7 days'),CURRENT_TIMESTAMP,CURRENT_TIMESTAMP FROM \"user\" WHERE id=?2 AND password=?3 AND deleted_at IS NULL",params![t,id,hash])?;
    if count!=1{return Err(invalid())}
    audit(&tx,id,"auth.login",agent)?;
    let user=catalog::user(&tx,id)?;
    tx.commit()?;
    Ok(json!({"token":t,"user":user}))
}
async fn login(State(a):State<App>,headers:HeaderMap,Json(creds):Json<Credentials>)->Result<Response,ApiError>{
    if a.owner>0{return Err(ApiError::Forbidden)}
    if !a.login_limit.lock().map_err(|_|ApiError::Internal)?.allow(){return Err(ApiError::RateLimited)}
    if creds.email.trim().is_empty()||creds.email.len()>255||!creds.email.contains('@'){return Err(ApiError::Validation("email".into(),"Укажите корректный e-mail".into()))}
    if creds.password.is_empty(){return Err(ApiError::Validation("password".into(),"Укажите пароль".into()))}
    let agent=agent(&headers);
    let db=a.db.clone();
    let result=tokio::task::spawn_blocking(move||{let mut c=db.lock().map_err(|_|ApiError::Internal)?;issue(&mut c,creds,&agent)}).await.map_err(|_|ApiError::Internal)??;
    let t=result["token"].as_str().ok_or(ApiError::Internal)?;
    let cookie=format!("homestore_rust_media={t}; HttpOnly; SameSite=Strict; Path=/files/images/src/; Max-Age=604800");
    Ok(([(header::SET_COOKIE,cookie)],Json(result)).into_response())
}
async fn logout(Scoped(a):Scoped,headers:HeaderMap)->Result<Response,ApiError>{
    let t=token(&headers,false).ok_or(ApiError::Unauthorized)?;
    let agent=agent(&headers);
    let db=a.db.clone();let id=a.owner;
    tokio::task::spawn_blocking(move||{
        let mut c=db.lock().map_err(|_|ApiError::Internal)?;
        let tx=c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if tx.execute("UPDATE user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE token=?1 AND user_id=?2 AND revoked_at IS NULL",params![t,id])?==1{audit(&tx,id,"auth.logout",&agent)?;}
        tx.commit()?;Ok::<_,ApiError>(())
    }).await.map_err(|_|ApiError::Internal)??;
    Ok((StatusCode::NO_CONTENT,[(header::SET_COOKIE,"homestore_rust_media=; HttpOnly; SameSite=Strict; Path=/files/images/src/; Max-Age=0")]).into_response())
}
pub(crate) fn routes()->Router<App>{Router::new().route("/login",post(login)).route("/logout",post(logout))}
#[cfg(test)]
#[path = "tests/auth.rs"]
mod tests;
)
        &&s.get(4..6).and_then(|n|n.parse::<u32>().ok()).is_some_and(|n|(4..=16).contains(&n))
        &&s.as_bytes()[7..].iter().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'/'))
}
fn issue(c:&mut Connection,creds:Credentials,agent:&str)->Result<Value,ApiError>{
    let row=c.query_row("SELECT id,password FROM \"user\" WHERE email=?1 AND deleted_at IS NULL",[creds.email.trim()],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<String>>(1)?))).optional()?;
    let encoded=row.as_ref().and_then(|(_,p)|p.as_deref()).unwrap_or("$2y$12$92IXUNpkjO0rOQ5byMi.Ye4oKoEa3Ro9llC/.og/at2uheWG/igi.");
    if creds.password.len()>72||!encoded.get(4..6).and_then(|s|s.parse::<u32>().ok()).is_some_and(|cost|(4..=16).contains(&cost)){return Err(invalid())}
    let normalized=if encoded.starts_with("$2y$"){encoded.replacen("$2y$","$2b$",1)}else{encoded.to_owned()};
    let verified=bcrypt::verify(&creds.password,&normalized).unwrap_or(false);
    let Some((id,Some(hash)))=row else{return Err(invalid())};
    if !verified{return Err(invalid())}
    let mut bytes=[0u8;64];getrandom::getrandom(&mut bytes).map_err(|_|ApiError::Internal)?;
    let t:String=bytes.iter().map(|b|format!("{b:02x}")).collect();
    let tx=c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let count=tx.execute("INSERT INTO user_token(user_id,name,token,expires_at,created_at,updated_at) SELECT id,'rust-web',?1,datetime('now','+7 days'),CURRENT_TIMESTAMP,CURRENT_TIMESTAMP FROM \"user\" WHERE id=?2 AND password=?3 AND deleted_at IS NULL",params![t,id,hash])?;
    if count!=1{return Err(invalid())}
    audit(&tx,id,"auth.login",agent)?;
    let user=catalog::user(&tx,id)?;
    tx.commit()?;
    Ok(json!({"token":t,"user":user}))
}
async fn login(State(a):State<App>,headers:HeaderMap,Json(creds):Json<Credentials>)->Result<Response,ApiError>{
    if a.owner>0{return Err(ApiError::Forbidden)}
    if !a.login_limit.lock().map_err(|_|ApiError::Internal)?.allow(){return Err(ApiError::RateLimited)}
    if creds.email.trim().is_empty()||creds.email.len()>255||!creds.email.contains('@'){return Err(ApiError::Validation("email".into(),"Укажите корректный e-mail".into()))}
    if creds.password.is_empty(){return Err(ApiError::Validation("password".into(),"Укажите пароль".into()))}
    let agent=agent(&headers);
    let db=a.db.clone();
    let result=tokio::task::spawn_blocking(move||{let mut c=db.lock().map_err(|_|ApiError::Internal)?;issue(&mut c,creds,&agent)}).await.map_err(|_|ApiError::Internal)??;
    let t=result["token"].as_str().ok_or(ApiError::Internal)?;
    let cookie=format!("homestore_rust_media={t}; HttpOnly; SameSite=Strict; Path=/files/images/src/; Max-Age=604800");
    Ok(([(header::SET_COOKIE,cookie)],Json(result)).into_response())
}
async fn logout(Scoped(a):Scoped,headers:HeaderMap)->Result<Response,ApiError>{
    let t=token(&headers,false).ok_or(ApiError::Unauthorized)?;
    let agent=agent(&headers);
    let db=a.db.clone();let id=a.owner;
    tokio::task::spawn_blocking(move||{
        let mut c=db.lock().map_err(|_|ApiError::Internal)?;
        let tx=c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if tx.execute("UPDATE user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE token=?1 AND user_id=?2 AND revoked_at IS NULL",params![t,id])?==1{audit(&tx,id,"auth.logout",&agent)?;}
        tx.commit()?;Ok::<_,ApiError>(())
    }).await.map_err(|_|ApiError::Internal)??;
    Ok((StatusCode::NO_CONTENT,[(header::SET_COOKIE,"homestore_rust_media=; HttpOnly; SameSite=Strict; Path=/files/images/src/; Max-Age=0")]).into_response())
}
pub(crate) fn routes()->Router<App>{Router::new().route("/login",post(login)).route("/logout",post(logout))}
#[cfg(test)]
#[path = "tests/auth.rs"]
mod tests;
