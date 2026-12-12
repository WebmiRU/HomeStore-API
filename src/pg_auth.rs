//! Native password sessions. No secrets in JSON resources or SQL logs.
//! Future HTTP handlers must apply the same LoginLimit as SQLite.
use super::{require_version,Result};
use crate::{auth,ApiError};
use serde_json::{json,Value};
use tokio_postgres::{Client,GenericClient,Transaction};

fn db_error(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL auth SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));
    ApiError::Internal
}
pub(super) const PROFILE:&str=r#"SELECT jsonb_build_object(
    'id',u.id,'name',u.name,'email',u.email,'blocked_at',u.blocked_at::text,
    'avatar_url','/files/'||i.path,'avatar_sha',i.sha256,'avatar_width',i.width,'avatar_height',i.height,
    'avatar_thumbs',CASE WHEN i.mime IN('image/png','image/jpeg','image/webp','image/gif') AND i.width>0 AND i.height>0
        THEN jsonb_build_object('cover',least(i.width,i.height),'contain',greatest(i.width,i.height)) ELSE NULL END,
    'created_at',u.created_at::text,'updated_at',u.updated_at::text)::text
    FROM public."user" u LEFT JOIN public.image i ON i.id=u.avatar_id WHERE u.deleted_at IS NULL"#;
pub(super) async fn profile(c:&impl GenericClient,id:i64)->Result<Value>{
    let row=c.query_opt(&format!("{PROFILE} AND u.id=$1"),&[&id]).await.map_err(db_error)?.ok_or(ApiError::Missing)?;
    crate::parse_json(row.get(0))
}
fn valid_token(t:&str)->bool{t.len()==128&&t.bytes().all(|b|b.is_ascii_hexdigit())}
pub(super) async fn authenticated(c:&impl GenericClient,t:&str)->Result<i64>{
    if !valid_token(t){return Err(ApiError::Unauthorized)}
    let t=t.to_ascii_lowercase();
    Ok(c.query_opt("SELECT t.user_id FROM public.user_token t JOIN public.\"user\" u ON u.id=t.user_id AND u.deleted_at IS NULL AND u.blocked_at IS NULL
        WHERE t.token=$1 AND t.revoked_at IS NULL AND (t.expires_at IS NULL OR t.expires_at>CURRENT_TIMESTAMP)",&[&t]).await.map_err(db_error)?.ok_or(ApiError::Unauthorized)?.get(0))
}
// Must be used inside the transaction that performs the protected mutation.
// Consistent user -> token lock order also used by logout and account edits.
pub(super) async fn check_actor(tx:&Transaction<'_>,id:i64,token:Option<&str>)->Result<()>{
    if tx.query_opt("SELECT id FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL AND blocked_at IS NULL FOR SHARE",&[&id]).await.map_err(db_error)?.is_none(){return Err(ApiError::Unauthorized)}
    if let Some(t)=token{
        if !valid_token(t){return Err(ApiError::Unauthorized)}
        let t=t.to_ascii_lowercase();
        if tx.query_opt("SELECT id FROM public.user_token WHERE user_id=$1 AND token=$2 AND revoked_at IS NULL
            AND (expires_at IS NULL OR expires_at>CURRENT_TIMESTAMP) FOR SHARE",&[&id,&t]).await.map_err(db_error)?.is_none(){return Err(ApiError::Unauthorized)}
    }
    Ok(())
}
async fn audit(tx:&Transaction<'_>,id:i64,action:&str,agent:&str)->Result<()>{
    let mut payload=json!({"entity_type":"user","entity_id":id});
    if action=="auth.login"{payload["method"]=json!("password")}
    tx.execute("INSERT INTO public.audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at)
        VALUES($1,$1,$1,$2,$3::text::jsonb,'127.0.0.1',$4,CURRENT_TIMESTAMP)",&[&id,&action,&payload.to_string(),&agent]).await.map_err(db_error)?;
    Ok(())
}
pub(super) async fn issue(c:&mut Client,email:&str,password:&str,agent:&str)->Result<Value>{
    require_version(c).await?;
    if email.trim().is_empty()||email.len()>255||!email.contains('@')||password.is_empty()||password.len()>72{return Err(auth::invalid())}
    let row=c.query_opt("SELECT id,password FROM public.\"user\" WHERE email=$1 AND deleted_at IS NULL AND blocked_at IS NULL",&[&email.trim()]).await.map_err(db_error)?;
    let candidate=row.map(|r|(r.get::<_,i64>(0),r.get::<_,Option<String>>(1)));
    let encoded=candidate.as_ref().and_then(|(_,p)|p.as_deref()).unwrap_or(auth::DUMMY_HASH).to_owned();
    let pw=password.to_owned();
    let verified=tokio::task::spawn_blocking(move||auth::verify_password(&pw,&encoded)).await.map_err(|_|ApiError::Internal)?;
    let Some((id,Some(hash)))=candidate else{return Err(auth::invalid())};
    if !verified{return Err(auth::invalid())}
    let t=auth::random_token()?;
    let tx=c.transaction().await.map_err(db_error)?;
    // Recheck the exact hash under a lock, after expensive bcrypt verification.
    if tx.query_opt("SELECT id FROM public.\"user\" WHERE id=$1 AND password=$2 AND deleted_at IS NULL AND blocked_at IS NULL FOR SHARE",&[&id,&hash]).await.map_err(db_error)?.is_none(){return Err(auth::invalid())}
    tx.execute("INSERT INTO public.user_token(user_id,name,token,expires_at,created_at,updated_at)
        VALUES($1,'rust-web',$2,CURRENT_TIMESTAMP+interval '7 days',CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",&[&id,&t]).await.map_err(db_error)?;
    audit(&tx,id,"auth.login",agent).await?;
    let user=profile(&tx,id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(json!({"token":t,"user":user}))
}
pub(super) async fn logout(c:&mut Client,id:i64,t:&str,agent:&str)->Result<()>{
    require_version(c).await?;
    if !valid_token(t){return Err(ApiError::Unauthorized)}
    let t=t.to_ascii_lowercase();
    let tx=c.transaction().await.map_err(db_error)?;
    check_actor(&tx,id,None).await?;
    if tx.execute("UPDATE public.user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE token=$1 AND user_id=$2 AND revoked_at IS NULL",&[&t,&id]).await.map_err(db_error)?==1{audit(&tx,id,"auth.logout",agent).await?;}
    tx.commit().await.map_err(db_error)?;
    Ok(())
}
