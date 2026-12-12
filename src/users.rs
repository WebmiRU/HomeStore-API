//! Account CRUD: authenticated user directory; only the administrator can
//! create or remove accounts. Password hashes never leave this module.
use super::{App,ApiError,ApiResult,auth::{self,Scoped},catalog,image_write,parse_json,system::Runtime,writes};
use axum::{Extension,Json,Router,extract::{Path,Query,Multipart,DefaultBodyLimit},http::{HeaderMap,StatusCode},routing::{get,post}};
use rusqlite::{Connection,OptionalExtension,params};
use serde::Deserialize;
use serde_json::{json,Value};
const SELECT:&str=r#"SELECT json_object('id',u.id,'name',u.name,'email',u.email,'blocked_at',CAST(u.blocked_at AS TEXT),'avatar_url','/files/'||i.path,'avatar_sha',i.sha256,'avatar_width',i.width,'avatar_height',i.height,'avatar_thumbs',CASE WHEN i.mime IN('image/png','image/jpeg','image/webp','image/gif') AND i.width>0 AND i.height>0 THEN json_object('cover',min(i.width,i.height),'contain',max(i.width,i.height)) ELSE NULL END,'created_at',CAST(u.created_at AS TEXT),'updated_at',CAST(u.updated_at AS TEXT)) FROM "user" u LEFT JOIN image i ON i.id=u.avatar_id WHERE u.deleted_at IS NULL"#;
fn bad(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
pub(crate) fn profile(c:&Connection,id:i64)->ApiResult{
    c.query_row(&format!("{SELECT} AND u.id=?1"),[id],|r|r.get::<_,String>(0)).optional()?.map(parse_json).transpose()?.ok_or(ApiError::Missing)
}
fn listing(c:&Connection,page:Option<u32>)->ApiResult{
    let total:i64=c.query_row("SELECT count(*) FROM \"user\" WHERE deleted_at IS NULL",[],|r|r.get(0))?;
    let sql=format!("{SELECT} ORDER BY u.id{}",if page.is_some(){" LIMIT 15 OFFSET ?1"}else{""});
    let mut s=c.prepare(&sql)?;
    let args=page.map(|p|vec![i64::from(p.max(1)-1)*15]).unwrap_or_default();
    let rows=s.query_map(rusqlite::params_from_iter(args),|r|r.get::<_,String>(0))?;
    let data=rows.map(|r|parse_json(r?)).collect::<Result<Vec<_>,ApiError>>()?;
    Ok(if let Some(p)=page{catalog::pagination(data,p.max(1),15,total)}else{json!({"data":data})})
}
fn audit(c:&Connection,actor:i64,target:i64,action:&str,mut v:Value,agent:&str)->Result<(),ApiError>{
    v["entity_type"]=json!("user");v["entity_id"]=json!(target);
    // The target also sees changes to their own account.
    for owner in if actor==target{vec![actor]}else{vec![actor,target]}{
        c.execute("INSERT INTO audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?2,?3,?4,?5,'127.0.0.1',?6,CURRENT_TIMESTAMP)",params![actor,owner,target,format!("user.{action}"),v.to_string(),agent])?;
    }Ok(())
}
#[derive(Default,Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Patch{pub(crate) name:Option<String>,pub(crate) email:Option<String>,pub(crate) password:Option<String>,pub(crate) current_password:Option<String>}
pub(crate) fn text(s:&str,k:&str)->Result<String,ApiError>{
    let s=s.trim();if s.is_empty()||s.chars().count()>255||s.chars().any(char::is_control){return Err(bad(k,"Некорректное значение"))}Ok(s.to_owned())
}
pub(crate) fn email(s:&str)->Result<String,ApiError>{
    let s=text(s,"email")?;
    let valid=s.split_once('@').is_some_and(|(a,b)|!a.is_empty()&&!b.is_empty()&&!b.contains('@')&&b.contains('.')&&!s.chars().any(char::is_whitespace));
    if !valid{return Err(bad("email","Некорректный e-mail"))}Ok(s)
}
pub(crate) fn hash(p:&str)->Result<String,ApiError>{
    if p.chars().count()<6||p.len()>72||p.trim().is_empty(){return Err(bad("password","Пароль должен содержать не менее 6 символов и не более 72 байт"))}
    bcrypt::hash(p,12).map_err(|_|ApiError::Internal)
}
pub(crate) fn require_password(password:&str,encoded:Option<&str>)->Result<(),ApiError>{
    if !encoded.is_some_and(|h|auth::verify_password(password,h)){
        return Err(bad("current_password","Неверный текущий пароль или пароль не установлен"))
    }Ok(())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoveryConfirmation{pub(crate) password:String,pub(crate) reason:String}
pub(crate) fn recovery_reason(reason:&str)->Result<String,ApiError>{text(reason,"reason")}
fn root_password(c:&Connection,id:i64)->Result<Option<String>,ApiError>{
    Ok(c.query_row("SELECT password FROM \"user\" WHERE id=?1 AND deleted_at IS NULL AND blocked_at IS NULL",[id],|r|r.get(0))?)
}
fn save(c:&Connection,actor:i64,id:Option<i64>,p:Patch,encoded:Option<String>,admin:bool,token:Option<&str>,agent:&str)->ApiResult{
    if id.is_none()&&!admin||id.is_some_and(|id|id!=actor&&!admin){return Err(ApiError::Forbidden)}
    if admin&&id==Some(actor)&&encoded.is_some(){
        let old=root_password(c,actor)?;
        // A fresh local installation may set its first password.
        if old.as_deref().is_some_and(|s|!s.is_empty())||token.is_some(){
            require_password(p.current_password.as_deref().unwrap_or(""),old.as_deref())?;
        }
    }
    let before=if let Some(id)=id{profile(c,id)?}else{Value::Null};
    let name=if let Some(s)=p.name{text(&s,"name")?}else{before["name"].as_str().ok_or_else(||bad("name","Укажите имя"))?.to_owned()};
    let email=if let Some(s)=p.email{email(&s)?}else{before["email"].as_str().ok_or_else(||bad("email","Укажите e-mail"))?.to_owned()};
    if c.query_row("SELECT EXISTS(SELECT 1 FROM \"user\" WHERE lower(email)=lower(?1) AND id<>?2)",params![email,id.unwrap_or(0)],|r|r.get::<_,bool>(0))?{return Err(bad("email","Этот e-mail уже используется"))}
    let id=if let Some(id)=id{
        c.execute("UPDATE \"user\" SET name=?1,email=?2,updated_at=CURRENT_TIMESTAMP WHERE id=?3 AND deleted_at IS NULL",params![name,email,id])?;
        if let Some(h)=encoded.as_ref(){
            c.execute("UPDATE \"user\" SET password=?1 WHERE id=?2",params![h,id])?;
            // Keep the initiating session only for a self-service password change.
            c.execute("UPDATE user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE user_id=?1 AND revoked_at IS NULL AND (?2 IS NULL OR token<>?2)",params![id,if id==actor{token}else{None}])?;
        }id
    }else{
        let h=encoded.as_ref().ok_or_else(||bad("password","Укажите пароль"))?;
        c.execute("INSERT INTO \"user\"(name,email,password,created_at,updated_at) VALUES(?1,?2,?3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![name,email,h])?;c.last_insert_rowid()
    };
    let after=profile(c,id)?;
    let mut data=if before.is_null(){json!({"snapshot":after})}else{json!({"changes":writes::changes(&before,&after)})};
    if encoded.is_some(){data["password_changed"]=json!(true);}
    audit(c,actor,id,if before.is_null(){"created"}else{"updated"},data,agent)?;
    Ok(json!({"data":after}))
}
fn remove(c:&Connection,actor:i64,id:i64,admin_id:i64,agent:&str)->ApiResult{
    if actor!=admin_id||id==admin_id{return Err(ApiError::Forbidden)}
    let before=profile(c,id)?;
    c.execute("UPDATE \"user\" SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1",[id])?;
    c.execute("UPDATE user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE user_id=?1 AND revoked_at IS NULL",[id])?;
    audit(c,actor,id,"deleted",json!({"snapshot":before}),agent)?;Ok(Value::Null)
}
fn set_blocked(c:&Connection,actor:i64,admin:i64,id:i64,blocked:bool,agent:&str)->ApiResult{
    if actor!=admin||id==admin{return Err(ApiError::Forbidden)}
    let before=profile(c,id)?;
    if before["blocked_at"].is_null()==blocked{
        c.execute("UPDATE \"user\" SET blocked_at=CASE WHEN ?1 THEN CURRENT_TIMESTAMP ELSE NULL END,updated_at=CURRENT_TIMESTAMP WHERE id=?2 AND deleted_at IS NULL",params![blocked,id])?;
        c.execute("UPDATE user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE user_id=?1 AND revoked_at IS NULL",[id])?;
        audit(c,actor,id,if blocked{"blocked"}else{"unblocked"},json!({"blocked":blocked}),agent)?;
    }
    Ok(json!({"data":profile(c,id)?}))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BlockPatch{pub(crate) blocked:bool}
async fn block(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(id):Path<i64>,h:HeaderMap,Json(p):Json<BlockPatch>)->Result<Json<Value>,ApiError>{
    if !is_admin(&a,&r){return Err(ApiError::Forbidden)}
    let admin=a.owner;let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,o|set_blocked(c,o,admin,id,p.blocked,&agent)).await?))
}
// Read-only inventory of direct ownership and dependencies, including trash.
// Fixed table names only. Account credentials and historic actors are never returned.
pub(crate) const OWNED_TABLES: &[&str]=&["warehouse","store","item","category","vendor","unit","property_group","property","dictionary","label_preset","label_list"];
pub(crate) const DEPENDENCY_COUNTS: &[(&str,&str,&str)]=&[
    ("codes","code","user_id"),("incoming_grants","access_grant","user_id"),
    ("outgoing_grants","access_grant","owner_id"),("movement_rows","stock_operation_item","owner_id"),
];
fn ownership_preview(c:&Connection,actor:i64,admin:i64,id:i64)->ApiResult{
    if actor!=admin||id==admin{return Err(ApiError::Forbidden)}
    let exists:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM \"user\" WHERE id=?1)",[id],|r|r.get(0))?;
    if !exists{return Err(ApiError::Missing)}
    let mut counts=serde_json::Map::new();
    let mut trash=0i64;
    for &table in OWNED_TABLES{
        let (active,deleted):(i64,i64)=c.query_row(&format!("SELECT count(*)-count(deleted_at),count(deleted_at) FROM {table} WHERE user_id=?1"),[id],|r|Ok((r.get(0)?,r.get(1)?)))?;
        counts.insert(table.into(),json!(active));trash+=deleted;
    }
    counts.insert("trash".into(),json!(trash));
    for &(key,table,column) in DEPENDENCY_COUNTS{
        let n:i64=c.query_row(&format!("SELECT count(*) FROM {table} WHERE {column}=?1"),[id],|r|r.get(0))?;
        counts.insert(key.into(),json!(n));
    }
    Ok(json!({"data":counts}))
}
async fn preview_ownership(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{
    if !is_admin(&a,&r){return Err(ApiError::Forbidden)}
    let admin=a.owner;
    a.read(move|c,o|ownership_preview(c,o,admin,id)).await
}
// Whole-account transfer: existing recipient objects are never overwritten or merged.
// The source must remain deleted; the recipient must be active and conflict-free.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TransferTarget{pub(crate) target_id:i64}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TransferConfirmation{
    pub(crate) target_id:i64,pub(crate) expected:Value,pub(crate) password:String,
    pub(crate) reason:String,pub(crate) confirm_revoke:bool,
}
pub(crate) fn transfer_error(msg:&str)->ApiError{bad("transfer",msg)}
pub(crate) fn transfer_plan(source:i64,target:i64,counts:Value,target_counts:Value,blockers:Vec<String>)->Value{
    json!({"source_id":source,"target_id":target,"counts":counts,"target_counts":target_counts,"allowed":blockers.is_empty(),"blockers":blockers})
}
pub(crate) fn validate_transfer(actor:i64,admin:i64,source:i64,target:i64)->Result<(),ApiError>{
    if actor!=admin||source==admin{return Err(ApiError::Forbidden)}
    if source<=0||target<=0||source==target{return Err(transfer_error("Выберите другого действующего пользователя"))}
    Ok(())
}
// Reject any link crossing the source ownership boundary, including legacy
// inconsistent foreign keys. System label presets are the sole shared exception.
// SQL comes exclusively from this fixed schema list, not request parameters.
pub(crate) fn transfer_checks(bind:&str)->Vec<(&'static str,String)>{
    let mut checks=Vec::new();
    for (a,af,ao,b,bo,extra) in [
        ("category","parent_id","user_id","category","user_id",""),
        ("store","parent_id","user_id","store","user_id",""),
        ("store","warehouse_id","user_id","warehouse","user_id",""),
        ("store","warehouse_root_id","user_id","warehouse","user_id",""),
        ("item","store_id","user_id","store","user_id",""),
        ("item","category_id","user_id","category","user_id",""),
        ("item","vendor_id","user_id","vendor","user_id",""),
        ("property","group_id","user_id","property_group","user_id",""),
        ("property","unit_id","user_id","unit","user_id",""),
        ("property","dictionary_id","user_id","dictionary","user_id",""),
        ("code","item_id","user_id","item","user_id",""),
        ("code","store_id","user_id","store","user_id",""),
        ("code","label_list_id","user_id","label_list","user_id",""),
        ("label_list","label_preset_id","user_id","label_preset","user_id"," AND NOT COALESCE(b.is_system,FALSE)"),
        ("stock_operation_item","item_id","owner_id","item","user_id",""),
        ("stock_operation_item","property_id","owner_id","property","user_id",""),
        ("stock_operation_item","released_code_id","owner_id","code","user_id",""),
        ("stock_operation_item","source_row_id","owner_id","stock_operation_item","owner_id",""),
    ]{
        checks.push((a,format!("SELECT EXISTS(SELECT 1 FROM {a} a LEFT JOIN {b} b ON a.{af}=b.id WHERE a.{af} IS NOT NULL AND ((COALESCE(a.{ao},0)={bind})<>(COALESCE(b.{bo},0)={bind})){extra})")));
    }
    for (link,af,a,bf,b) in [
        ("item_property","item_id","item","property_id","property"),
        ("item_partial_property","item_id","item","property_id","property"),
        ("item_partial_remaining","item_id","item","property_id","property"),
        ("label_list_m2m_item","label_list_id","label_list","item_id","item"),
        ("label_list_m2m_store","label_list_id","label_list","store_id","store"),
    ]{
        checks.push((link,format!("SELECT EXISTS(SELECT 1 FROM {link} l LEFT JOIN {a} a ON a.id=l.{af} LEFT JOIN {b} b ON b.id=l.{bf} WHERE (COALESCE(a.user_id,0)={bind})<>(COALESCE(b.user_id,0)={bind}))")));
    }
    checks.push(("dictionary_value",format!("SELECT EXISTS(SELECT 1 FROM item_property ip JOIN item a ON a.id=ip.item_id LEFT JOIN dictionary_value dv ON dv.id=ip.dictionary_value_id LEFT JOIN dictionary b ON b.id=dv.dictionary_id WHERE ip.dictionary_value_id IS NOT NULL AND (COALESCE(a.user_id,0)={bind})<>(COALESCE(b.user_id,0)={bind}))")));
    checks.push(("mixed_stock_operation",format!("SELECT EXISTS(SELECT 1 FROM stock_operation_item a JOIN stock_operation_item b ON b.operation_id=a.operation_id WHERE a.owner_id={bind} AND COALESCE(b.owner_id,0)<>{bind})")));
    checks.push(("system_label",format!("SELECT EXISTS(SELECT 1 FROM label_preset WHERE user_id={bind} AND is_system)")));
    checks.push(("foreign_grant",format!("SELECT EXISTS(SELECT 1 FROM access_grant g JOIN warehouse w ON w.id=g.entity_id WHERE g.entity_type='warehouse' AND w.user_id={bind} AND g.owner_id<>{bind})")));
    checks
}
// Refuse any catalog/name or scan-code collision across both owners; never merge
// even when records look identical. Include trash and blank labels conservatively.
pub(crate) fn transfer_conflicts(source:&str,target:&str)->Vec<(&'static str,String)>{
    let mut checks=Vec::new();
    for (table,key,extra) in [
        ("warehouse","title",""),("vendor","title",""),("unit","title_short",""),
        ("property_group","title",""),("property","title",""),("dictionary","title",""),
        ("category","title"," AND a.parent_id IS NULL AND b.parent_id IS NULL"),
        ("label_preset","title",""),("label_list","title",""),
    ]{
        checks.push((table,format!("SELECT EXISTS(SELECT 1 FROM {table} a JOIN {table} b ON a.{key}=b.{key} WHERE a.user_id={source} AND b.user_id={target}{extra})")));
    }
    checks.push(("codes",format!("SELECT EXISTS(SELECT 1 FROM code WHERE user_id IN({source},{target}) GROUP BY CASE WHEN length(replace(code,'-',''))=32 THEN lower(replace(code,'-','')) ELSE code END HAVING count(DISTINCT user_id)=2)")));
    checks
}
fn transfer_preview(c:&Connection,actor:i64,admin:i64,source:i64,target:i64)->ApiResult{
    validate_transfer(actor,admin,source,target)?;
    let source_deleted:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM \"user\" WHERE id=?1 AND deleted_at IS NOT NULL)",[source],|r|r.get(0))?;
    let target_active:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM \"user\" WHERE id=?1 AND deleted_at IS NULL AND blocked_at IS NULL)",[target],|r|r.get(0))?;
    let mut blockers=Vec::new();
    if !source_deleted{blockers.push("source_not_deleted".into())}
    if !target_active{blockers.push("target_not_active".into())}
    let mut counts=serde_json::Map::new();
    let mut target_counts=serde_json::Map::new();
    for (key,table,column) in OWNED_TABLES.iter().map(|&t|(t,t,"user_id")).chain([
        ("codes","code","user_id"),("movement_rows","stock_operation_item","owner_id"),
        ("upload_access","rust_image_upload","user_id"),("outgoing_grants","access_grant","owner_id")
    ]){
        let sql=format!("SELECT count(*) FROM {table} WHERE {column}=?1");
        let n:i64=c.query_row(&sql,[source],|r|r.get(0))?;
        counts.insert(key.into(),json!(n));
        target_counts.insert(key.into(),json!(c.query_row(&sql,[target],|r|r.get::<_,i64>(0))?));
    }
    let incoming:i64=c.query_row("SELECT count(*) FROM access_grant WHERE user_id=?1",[source],|r|r.get(0))?;
    counts.insert("incoming_grants".into(),json!(incoming));
    target_counts.insert("incoming_grants".into(),json!(c.query_row("SELECT count(*) FROM access_grant WHERE user_id=?1",[target],|r|r.get::<_,i64>(0))?));
    if counts.values().all(|n|n.as_i64()==Some(0)){blockers.push("source_empty".into())}
    for (key,sql) in transfer_conflicts("?1","?2"){
        if c.query_row(&sql,params![source,target],|r|r.get::<_,bool>(0))?{blockers.push(format!("conflict:{key}"))}
    }
    for (key,sql) in transfer_checks("?1"){
        if c.query_row(&sql,[source],|r|r.get::<_,bool>(0))?{blockers.push(format!("cross_owner:{key}"))}
    }
    Ok(transfer_plan(source,target,Value::Object(counts),Value::Object(target_counts),blockers))
}
fn transfer(c:&Connection,actor:i64,admin:i64,source:i64,p:TransferConfirmation,agent:&str)->ApiResult{
    validate_transfer(actor,admin,source,p.target_id)?;
    let reason=recovery_reason(&p.reason)?;
    require_password(&p.password,root_password(c,actor)?.as_deref())?;
    if !p.confirm_revoke{return Err(transfer_error("Подтвердите отзыв прежних разрешений"))}
    let plan=transfer_preview(c,actor,admin,source,p.target_id)?;
    if plan!=p.expected||plan["allowed"]!=true{return Err(transfer_error("План изменился или перенос невозможен; обновите предпросмотр"))}
    for &table in OWNED_TABLES{
        c.execute(&format!("UPDATE {table} SET user_id=?2,updated_at=CURRENT_TIMESTAMP WHERE user_id=?1"),params![source,p.target_id])?;
    }
    c.execute("UPDATE code SET user_id=?2,updated_at=CURRENT_TIMESTAMP WHERE user_id=?1",params![source,p.target_id])?;
    c.execute("UPDATE stock_operation_item SET owner_id=?2 WHERE owner_id=?1",params![source,p.target_id])?;
    c.execute("DELETE FROM access_grant WHERE owner_id=?1 OR user_id=?1",[source])?;
    c.execute("DELETE FROM rust_image_upload WHERE user_id=?1",[source])?;
    c.execute("UPDATE user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE user_id=?1 AND revoked_at IS NULL",[source])?;
    let data=json!({"source_id":source,"target_id":p.target_id,"reason":reason,"counts":plan["counts"],"old_grants_revoked":true});
    audit(c,actor,source,"ownership_transferred",data.clone(),agent)?;
    audit(c,actor,p.target_id,"ownership_received",data,agent)?;
    Ok(json!({"data":plan}))
}
async fn preview_transfer(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(id):Path<i64>,Json(p):Json<TransferTarget>)->Result<Json<Value>,ApiError>{
    if !is_admin(&a,&r){return Err(ApiError::Forbidden)}
    let admin=a.owner;a.read(move|c,o|transfer_preview(c,o,admin,id,p.target_id)).await
}
async fn apply_transfer(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(id):Path<i64>,h:HeaderMap,Json(p):Json<TransferConfirmation>)->Result<Json<Value>,ApiError>{
    if !is_admin(&a,&r){return Err(ApiError::Forbidden)}
    if !a.login_limit.lock().map_err(|_|ApiError::Internal)?.allow(){return Err(ApiError::RateLimited)}
    let admin=a.owner;let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,o|transfer(c,o,admin,id,p,&agent)).await?))
}
fn recovery_rows(c:&Connection)->ApiResult{
    let mut q=c.prepare(r#"SELECT json_object('id',u.id,'name',u.name,'email',u.email,'deleted_at',CAST(u.deleted_at AS TEXT),'warehouses',(SELECT count(*) FROM warehouse WHERE user_id=u.id AND deleted_at IS NULL),'stores',(SELECT count(*) FROM store WHERE user_id=u.id AND deleted_at IS NULL),'items',(SELECT count(*) FROM item WHERE user_id=u.id AND deleted_at IS NULL)) FROM "user" u WHERE u.deleted_at IS NOT NULL ORDER BY u.id LIMIT 501"#)?;
    let rows=q.query_map([],|r|r.get::<_,String>(0))?.map(|r|parse_json(r?)).collect::<Result<Vec<_>,ApiError>>()?;
    let truncated=rows.len()>500;
    Ok(json!({"data":rows.into_iter().take(500).collect::<Vec<_>>(),"truncated":truncated}))
}
fn recover(c:&Connection,actor:i64,admin:i64,id:i64,agent:&str,confirmation:RecoveryConfirmation)->ApiResult{
    if actor!=admin||id==admin{return Err(ApiError::Forbidden)}
    let reason=recovery_reason(&confirmation.reason)?;
    require_password(&confirmation.password,root_password(c,actor)?.as_deref())?;
    // Restore ownership and shares without reactivating old credentials.
    if c.execute("UPDATE \"user\" SET deleted_at=NULL,blocked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND deleted_at IS NOT NULL",[id])?!=1{return Err(ApiError::Missing)}
    c.execute("UPDATE user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE user_id=?1 AND revoked_at IS NULL",[id])?;
    audit(c,actor,id,"restored",json!({"blocked":true,"reason":reason,"reauthenticated":true}),agent)?;
    Ok(json!({"data":profile(c,id)?}))
}
async fn recovery_list(Scoped(a):Scoped,r:Option<Extension<Runtime>>)->Result<Json<Value>,ApiError>{
    if !is_admin(&a,&r){return Err(ApiError::Forbidden)}
    a.read(|c,_|recovery_rows(c)).await
}
async fn recovery_apply(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(id):Path<i64>,h:HeaderMap,Json(confirmation):Json<RecoveryConfirmation>)->Result<Json<Value>,ApiError>{
    if !is_admin(&a,&r){return Err(ApiError::Forbidden)}
    let admin=a.owner;let agent=auth::agent(&h);
    if !a.login_limit.lock().map_err(|_|ApiError::Internal)?.allow(){return Err(ApiError::RateLimited)}
    Ok(Json(writes::run(a,move|c,o|recover(c,o,admin,id,&agent,confirmation)).await?))
}
fn is_admin(a:&App,r:&Option<Extension<Runtime>>)->bool{r.as_ref().is_some_and(|r|r.0.is_admin(a.owner))}
#[derive(Deserialize)]struct Page{page:Option<u32>}
async fn list(Scoped(a):Scoped,Query(p):Query<Page>)->Result<Json<Value>,ApiError>{a.read(move|c,_|listing(c,Some(p.page.unwrap_or(1)))).await}
async fn all(Scoped(a):Scoped)->Result<Json<Value>,ApiError>{a.read(|c,_|listing(c,None)).await}
async fn detail(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,_|Ok(json!({"data":profile(c,id)?}))).await}
async fn save_body(a:App,r:Option<Extension<Runtime>>,id:Option<i64>,h:HeaderMap,p:Patch)->Result<Json<Value>,ApiError>{
    let admin=is_admin(&a,&r);
    if id.is_none()&&!admin||id.is_some_and(|id|id!=a.owner&&!admin){return Err(ApiError::Forbidden)}
    if admin&&id==Some(a.owner)&&p.password.as_ref().is_some_and(|s|!s.is_empty())&& !a.login_limit.lock().map_err(|_|ApiError::Internal)?.allow(){return Err(ApiError::RateLimited)}
    let password=p.password.as_ref().filter(|s|!s.is_empty()).cloned();
    let encoded=tokio::task::spawn_blocking(move||password.as_deref().map(hash).transpose()).await.map_err(|_|ApiError::Internal)??;
    let token=a.request_token.clone();let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,o|save(c,o,id,p,encoded,admin,token.as_deref(),&agent)).await?))
}
async fn create(Scoped(a):Scoped,r:Option<Extension<Runtime>>,h:HeaderMap,Json(p):Json<Patch>)->Result<(StatusCode,Json<Value>),ApiError>{Ok((StatusCode::CREATED,save_body(a,r,None,h,p).await?))}
async fn update(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(id):Path<i64>,h:HeaderMap,Json(p):Json<Patch>)->Result<Json<Value>,ApiError>{save_body(a,r,Some(id),h,p).await}
async fn delete(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(id):Path<i64>,h:HeaderMap)->Result<StatusCode,ApiError>{
    if !is_admin(&a,&r){return Err(ApiError::Forbidden)}
    let agent=auth::agent(&h);let admin=a.owner;
    writes::run(a,move|c,o|remove(c,o,id,admin,&agent)).await?;Ok(StatusCode::NO_CONTENT)
}
async fn avatar(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(id):Path<i64>,h:HeaderMap,mut m:Multipart)->Result<Json<Value>,ApiError>{
    if id!=a.owner&&!is_admin(&a,&r){return Err(ApiError::Forbidden)}
    let storage=crate::media::ImageStore::resolve(&a,r.as_ref().map(|r|&r.0)).ok_or_else(||bad("file","Хранилище изображений не настроено"))?;
    let mut file=None;
    while let Some(field)=m.next_field().await.map_err(|_|bad("file","Ошибка загрузки"))?{
        if field.name()==Some("file"){
            if file.is_some(){return Err(bad("file","Требуется один файл"))}
            let name=field.file_name().unwrap_or("avatar").to_owned();
            file=Some((name,field.bytes().await.map_err(|_|bad("file","Ошибка загрузки"))?));
        }
    }
    let(name,bytes)=file.ok_or_else(||bad("file","Файл не выбран"))?;
    let meta=tokio::task::spawn_blocking({let b=bytes.clone();move||image_write::inspect(&b)}).await.map_err(|_|ApiError::Internal)??;
    let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,o|{
        let before=profile(c,id)?;let img=image_write::persist_in(c,o,&storage,&name,&bytes,meta)?;
        let iid=img["id"].as_i64().ok_or(ApiError::Internal)?;
        c.execute("UPDATE \"user\" SET avatar_id=?1,updated_at=CURRENT_TIMESTAMP WHERE id=?2",params![iid,id])?;
        let after=profile(c,id)?;audit(c,o,id,"updated",json!({"changes":writes::changes(&before,&after),"avatar_changed":true}),&agent)?;
        Ok(json!({"data":after}))
    }).await?))
}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/user",get(list).post(create)).route("/user/all",get(all))
        .route("/user/{id}",get(detail).put(update).delete(delete))
        .route("/user/recovery",get(recovery_list))
        .route("/user/{id}/ownership-preview",get(preview_ownership))
        .route("/user/{id}/transfer-preview",post(preview_transfer))
        .route("/user/{id}/transfer",post(apply_transfer))
        .route("/user/{id}/recover",post(recovery_apply))
        .route("/user/{id}/blocked",axum::routing::put(block))
        .route("/user/{id}/avatar",post(avatar).layer(DefaultBodyLimit::max(21*1024*1024)))
}
#[cfg(test)]
#[path="tests/users.rs"]
mod tests;
