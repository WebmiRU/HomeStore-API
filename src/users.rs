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
fn listing(c:&Connection,page:Option<u32>,limit:u32)->ApiResult{
    let limit=limit.clamp(1,100);
    let total:i64=c.query_row("SELECT count(*) FROM \"user\" WHERE deleted_at IS NULL",[],|r|r.get(0))?;
    let sql=if page.is_some(){format!("{SELECT} ORDER BY u.id LIMIT {limit} OFFSET ?1")}else{format!("{SELECT} ORDER BY u.id")};
    let mut s=c.prepare(&sql)?;
    let args=page.map(|p|vec![i64::from(p.max(1)-1)*i64::from(limit)]).unwrap_or_default();
    let rows=s.query_map(rusqlite::params_from_iter(args),|r|r.get::<_,String>(0))?;
    let data=rows.map(|r|parse_json(r?)).collect::<Result<Vec<_>,ApiError>>()?;
    Ok(if let Some(p)=page{catalog::pagination(data,p.max(1),limit,total)}else{json!({"data":data})})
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
        ("upload_access","image_upload","user_id"),("outgoing_grants","access_grant","owner_id")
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
    c.execute("DELETE FROM image_upload WHERE user_id=?1",[source])?;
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
// Root-only scoped transfer. Includes soft-deleted descendants, never
// copies a catalog or silently detaches an object from its original storage.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ObjectTarget{pub(crate) kind:String,pub(crate) entity_id:i64,pub(crate) target_id:i64}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ObjectConfirmation{
    pub(crate) kind:String,pub(crate) entity_id:i64,pub(crate) target_id:i64,
    pub(crate) expected:Value,pub(crate) password:String,pub(crate) reason:String,pub(crate) confirm_revoke:bool,
}
impl ObjectConfirmation{
    pub(crate) fn selection(&self)->ObjectTarget{ObjectTarget{kind:self.kind.clone(),entity_id:self.entity_id,target_id:self.target_id}}
}
pub(crate) fn validate_object(actor:i64,admin:i64,source:i64,p:&ObjectTarget)->Result<(),ApiError>{
    if actor!=admin{return Err(ApiError::Forbidden)}
    if source<=0||p.target_id<=0||source==p.target_id||p.entity_id<=0||!matches!(p.kind.as_str(),"warehouse"|"item"){
        return Err(transfer_error("Некорректный объект или получатель"))
    }Ok(())
}
// All SQL identifiers below are fixed by the implementation.
pub(crate) fn object_cte(kind:&str,bind:[&str;3])->String{
    let [a,b,id]=bind;
    let (w,s,i)=if kind=="warehouse"{
        ("SELECT root_id FROM p",
         "SELECT x.id FROM store x,p WHERE x.warehouse_id=p.root_id OR x.warehouse_root_id=p.root_id UNION SELECT x.id FROM store x JOIN s ON x.parent_id=s.id",
         "SELECT x.id FROM item x JOIN s ON x.store_id=s.id")
    }else{
        ("SELECT id FROM warehouse WHERE 1=0","SELECT id FROM store WHERE 1=0","SELECT root_id FROM p")
    };
    format!("WITH RECURSIVE p(source_id,target_id,root_id) AS (SELECT CAST({a} AS BIGINT),CAST({b} AS BIGINT),CAST({id} AS BIGINT)), w(id) AS ({w}), s(id) AS ({s}), i(id) AS ({i}), c(id) AS (SELECT id FROM code WHERE item_id IN(SELECT id FROM i) OR store_id IN(SELECT id FROM s)), m(id) AS (SELECT id FROM stock_operation_item WHERE item_id IN(SELECT id FROM i)), g(id) AS (SELECT id FROM access_grant WHERE entity_type='warehouse' AND entity_id IN(SELECT id FROM w)) ")
}
pub(crate) const OBJECT_TABLES:&[(&str,&str,&str)]=&[
    ("warehouse","w","user_id"),("store","s","user_id"),("item","i","user_id"),
    ("code","c","user_id"),("stock_operation_item","m","owner_id"),("access_grant","g","owner_id"),
];
pub(crate) fn object_checks(kind:&str)->Vec<(&'static str,String)>{
    let mut q=Vec::new();
    q.push(("source_missing","SELECT NOT EXISTS(SELECT 1 FROM \"user\" u,p WHERE u.id=p.source_id)".into()));
    q.push(("target_not_active","SELECT NOT EXISTS(SELECT 1 FROM \"user\" u,p WHERE u.id=p.target_id AND u.deleted_at IS NULL AND u.blocked_at IS NULL)".into()));
    q.push(("object_missing",format!("SELECT NOT EXISTS(SELECT 1 FROM {kind} x,p WHERE x.id=p.root_id AND x.user_id=p.source_id AND x.deleted_at IS NULL)")));
    for &(table,sel,col) in OBJECT_TABLES{
        q.push(("foreign_object",format!("SELECT EXISTS(SELECT 1 FROM {table} x,p WHERE x.id IN(SELECT id FROM {sel}) AND COALESCE(x.{col},0)<>p.source_id)")));
    }
    q.push(("external_store","SELECT EXISTS(SELECT 1 FROM store x WHERE x.id IN(SELECT id FROM s) AND ((x.parent_id IS NOT NULL AND x.parent_id NOT IN(SELECT id FROM s)) OR (x.warehouse_id IS NOT NULL AND x.warehouse_id NOT IN(SELECT id FROM w)) OR (x.warehouse_root_id IS NOT NULL AND x.warehouse_root_id NOT IN(SELECT id FROM w))))".into()));
    q.push(("external_store","SELECT EXISTS(SELECT 1 FROM item x WHERE x.id IN(SELECT id FROM i) AND x.store_id IS NOT NULL AND x.store_id NOT IN(SELECT id FROM s))".into()));
    q.push(("catalog_links","SELECT EXISTS(SELECT 1 FROM item x WHERE x.id IN(SELECT id FROM i) AND (x.category_id IS NOT NULL OR x.vendor_id IS NOT NULL))".into()));
    for table in ["item_property","item_partial_property","item_partial_remaining"]{
        q.push(("catalog_links",format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE item_id IN(SELECT id FROM i))")));
    }
    q.push(("label_links","SELECT EXISTS(SELECT 1 FROM code WHERE id IN(SELECT id FROM c) AND label_list_id IS NOT NULL)".into()));
    q.push(("label_links","SELECT EXISTS(SELECT 1 FROM label_list_m2m_item WHERE item_id IN(SELECT id FROM i))".into()));
    q.push(("label_links","SELECT EXISTS(SELECT 1 FROM label_list_m2m_store WHERE store_id IN(SELECT id FROM s))".into()));
    q.push(("mixed_history","SELECT EXISTS(SELECT 1 FROM stock_operation_item a JOIN stock_operation_item b ON b.operation_id=a.operation_id WHERE a.id IN(SELECT id FROM m) AND b.id NOT IN(SELECT id FROM m))".into()));
    q.push(("mixed_history","SELECT EXISTS(SELECT 1 FROM stock_operation_item a WHERE a.id IN(SELECT id FROM m) AND (a.property_id IS NOT NULL OR (a.released_code_id IS NOT NULL AND a.released_code_id NOT IN(SELECT id FROM c)) OR (a.source_row_id IS NOT NULL AND a.source_row_id NOT IN(SELECT id FROM m))))".into()));
    q.push(("mixed_history","SELECT EXISTS(SELECT 1 FROM stock_operation_item a WHERE a.id NOT IN(SELECT id FROM m) AND (a.source_row_id IN(SELECT id FROM m) OR a.released_code_id IN(SELECT id FROM c)))".into()));
    q.push(("mixed_history","SELECT EXISTS(SELECT 1 FROM stock_operation a JOIN stock_operation b ON a.reversed_operation_id=b.id WHERE (a.id IN(SELECT operation_id FROM stock_operation_item WHERE id IN(SELECT id FROM m)))<>(b.id IN(SELECT operation_id FROM stock_operation_item WHERE id IN(SELECT id FROM m))))".into()));
    q.push(("warehouse_conflict","SELECT EXISTS(SELECT 1 FROM warehouse a JOIN warehouse b ON a.title=b.title CROSS JOIN p WHERE a.id IN(SELECT id FROM w) AND b.user_id=p.target_id)".into()));
    q.push(("code_conflict","SELECT EXISTS(SELECT 1 FROM code a JOIN code b ON (CASE WHEN length(replace(a.code,'-',''))=32 THEN lower(replace(a.code,'-','')) ELSE a.code END)=(CASE WHEN length(replace(b.code,'-',''))=32 THEN lower(replace(b.code,'-','')) ELSE b.code END) CROSS JOIN p WHERE a.id IN(SELECT id FROM c) AND b.user_id=p.target_id)".into()));
    q
}
pub(crate) fn object_plan(source:i64,p:&ObjectTarget,ids:serde_json::Map<String,Value>,mut blockers:Vec<String>)->Value{
    blockers.sort();blockers.dedup();
    let counts=ids.iter().map(|(k,v)|(k.clone(),json!(v.as_array().map_or(0,Vec::len)))).collect::<serde_json::Map<String,Value>>();
    json!({"source_id":source,"target_id":p.target_id,"kind":p.kind,"entity_id":p.entity_id,"ids":ids,"counts":counts,"allowed":blockers.is_empty(),"blockers":blockers})
}
pub(crate) const OBJECT_LIMIT:usize=10000;
pub(crate) fn object_count(plan:&Value,table:&str)->Result<u64,ApiError>{
    plan["counts"][table].as_u64().ok_or(ApiError::Internal)
}
fn object_preview(c:&Connection,actor:i64,admin:i64,source:i64,p:&ObjectTarget)->ApiResult{
    validate_object(actor,admin,source,p)?;
    let cte=object_cte(&p.kind,["?1","?2","?3"]);
    let args=params![source,p.target_id,p.entity_id];
    let mut blockers=Vec::new();let mut ids=serde_json::Map::new();
    for (key,sql) in object_checks(&p.kind){
        if c.query_row(&format!("{cte}{sql}"),args,|r|r.get::<_,bool>(0))?{blockers.push(key.into())}
    }
    for &(table,sel,_) in OBJECT_TABLES{
        let mut stmt=c.prepare(&format!("{cte}SELECT id FROM {sel} ORDER BY id LIMIT {}",OBJECT_LIMIT+1))?;
        let rows=stmt.query_map(args,|r|r.get::<_,i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.len()>OBJECT_LIMIT{blockers.push("scope_too_large".into())}
        ids.insert(table.into(),json!(rows));
    }
    Ok(object_plan(source,p,ids,blockers))
}
fn object_apply(c:&Connection,actor:i64,admin:i64,source:i64,p:ObjectConfirmation,agent:&str)->ApiResult{
    let selection=p.selection();validate_object(actor,admin,source,&selection)?;
    let reason=recovery_reason(&p.reason)?;
    require_password(&p.password,root_password(c,actor)?.as_deref())?;
    if !p.confirm_revoke{return Err(transfer_error("Подтвердите отзыв разрешений на передаваемый склад"))}
    let plan=object_preview(c,actor,admin,source,&selection)?;
    if plan!=p.expected||plan["allowed"]!=true{return Err(transfer_error("План изменился или перенос невозможен; обновите предпросмотр"))}
    let cte=object_cte(&p.kind,["?1","?2","?3"]);
    let args=params![source,p.target_id,p.entity_id];
    for &(table,sel,col) in OBJECT_TABLES{
        let sql=if table=="access_grant"{format!("{cte}DELETE FROM {table} WHERE id IN(SELECT id FROM {sel})")}
            else{format!("{cte}UPDATE {table} SET {col}=?2{} WHERE id IN(SELECT id FROM {sel}) AND {col}=?1",if table=="stock_operation_item"{""}else{",updated_at=CURRENT_TIMESTAMP"})};
        let affected=c.execute(&sql,args)? as u64;
        if table=="access_grant"{if c.query_row(&format!("{cte}SELECT count(*) FROM g"),args,|r|r.get::<_,i64>(0))?!=0{return Err(ApiError::Internal)}}else if affected!=object_count(&plan,table)?{return Err(ApiError::Internal)}
    }
    // Real FK links per moved entity: do not grant history of unrelated data.
    for table in ["warehouse","store","item"]{
        for entity in plan["ids"][table].as_array().ok_or(ApiError::Internal)?{
            let id=entity.as_i64().ok_or(ApiError::Internal)?;
            let payload=json!({"entity_type":table,"entity_id":id,"source_id":source,"target_id":p.target_id,"reason":reason});
            c.execute(&format!("INSERT INTO audit_log(actor_id,owner_id,{table}_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?2,?3,'ownership.entity_received',?4,'127.0.0.1',?5,CURRENT_TIMESTAMP)"),params![actor,p.target_id,id,payload.to_string(),agent])?;
        }
    }
    let summary=json!({"source_id":source,"target_id":p.target_id,"kind":p.kind,"object_id":p.entity_id,"reason":reason,"counts":plan["counts"]});
    audit(c,actor,source,"object_transferred",summary.clone(),agent)?;
    audit(c,actor,p.target_id,"object_received",summary,agent)?;
    Ok(json!({"data":plan}))
}
#[derive(Deserialize)]
pub(crate) struct ObjectListQuery{pub(crate) kind:String,pub(crate) page:Option<u32>,pub(crate) q:Option<String>,pub(crate) per_page:Option<u32>}
pub(crate) fn object_list_params(p:&ObjectListQuery)->Result<(u32,String,&'static str,&'static str),ApiError>{
    let (table,extra)=match p.kind.as_str(){"warehouse"=>("warehouse",""),"item"=>("item"," AND store_id IS NULL"),_=>return Err(transfer_error("Неизвестный тип объекта"))};
    let q=p.q.as_deref().unwrap_or("").trim();
    if q.chars().count()>255{return Err(transfer_error("Слишком длинная строка поиска"))}
    // instr/strpos are literal substring search, not wildcard patterns.
    Ok((p.page.unwrap_or(1).max(1),q.to_owned(),table,extra))
}
fn object_list(c:&Connection,actor:i64,admin:i64,source:i64,p:&ObjectListQuery)->ApiResult{
    if actor!=admin{return Err(ApiError::Forbidden)}
    let (page,q,table,extra)=object_list_params(p)?;
    let limit=p.per_page.unwrap_or(10).clamp(1,100);
    let filter=format!("user_id=?1 AND deleted_at IS NULL{extra} AND instr(lower(title),lower(?2))>0");
    let total=c.query_row(&format!("SELECT count(*) FROM {table} WHERE {filter}"),params![source,q],|r|r.get::<_,i64>(0))?;
    let mut stmt=c.prepare(&format!("SELECT id,title FROM {table} WHERE {filter} ORDER BY id LIMIT {limit} OFFSET ?3"))?;
    let data=stmt.query_map(params![source,q,i64::from(page-1)*i64::from(limit)],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(catalog::pagination(data,page,limit,total))
}
async fn list_objects(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(id):Path<i64>,Query(p):Query<ObjectListQuery>)->Result<Json<Value>,ApiError>{
    if !is_admin(&a,&r){return Err(ApiError::Forbidden)}
    let admin=a.owner;a.read(move|c,o|object_list(c,o,admin,id,&p)).await
}
async fn preview_object(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(id):Path<i64>,Json(p):Json<ObjectTarget>)->Result<Json<Value>,ApiError>{
    if !is_admin(&a,&r){return Err(ApiError::Forbidden)}
    let admin=a.owner;a.read(move|c,o|object_preview(c,o,admin,id,&p)).await
}
async fn apply_object(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(id):Path<i64>,h:HeaderMap,Json(p):Json<ObjectConfirmation>)->Result<Json<Value>,ApiError>{
    if !is_admin(&a,&r){return Err(ApiError::Forbidden)}
    if !a.login_limit.lock().map_err(|_|ApiError::Internal)?.allow(){return Err(ApiError::RateLimited)}
    let admin=a.owner;let agent=auth::agent(&h);
    Ok(Json(writes::run(a,move|c,o|object_apply(c,o,admin,id,p,&agent)).await?))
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
#[derive(Deserialize)]struct Page{page:Option<u32>,per_page:Option<u32>}
async fn list(Scoped(a):Scoped,Query(p):Query<Page>)->Result<Json<Value>,ApiError>{a.read(move|c,_|listing(c,Some(p.page.unwrap_or(1)),p.per_page.unwrap_or(10))).await}
async fn all(Scoped(a):Scoped)->Result<Json<Value>,ApiError>{a.read(|c,_|listing(c,None,10)).await}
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
        .route("/user/{id}/transfer-objects",get(list_objects))
        .route("/user/{id}/object-transfer-preview",post(preview_object))
        .route("/user/{id}/object-transfer",post(apply_object))
        .route("/user/{id}/recover",post(recovery_apply))
        .route("/user/{id}/blocked",axum::routing::put(block))
        .route("/user/{id}/avatar",post(avatar).layer(DefaultBodyLimit::max(21*1024*1024)))
}
#[cfg(test)]
#[path="tests/users.rs"]
mod tests;
