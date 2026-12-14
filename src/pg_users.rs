//! PostgreSQL account CRUD. No password hashes in responses or audit snapshots.
use super::{Result,session,media_pg};
use crate::{ApiError,users::{Patch,text,email,hash},writes,catalog,media::ImageStore};
use serde_json::{json,Value};
use tokio_postgres::{Client,GenericClient,Transaction};

fn err(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL user SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));ApiError::Internal
}
fn bad(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
pub(super) async fn listing(c:&impl GenericClient,page:Option<u32>,limit:u32)->Result<Value>{
    let limit=limit.clamp(1,100);
    let sql=format!("{} ORDER BY u.id",session::PROFILE);
    let rows=if let Some(p)=page{c.query(&format!("{sql} LIMIT {limit} OFFSET $1"),&[&(i64::from(p.max(1)-1)*i64::from(limit))]).await.map_err(err)?}else{c.query(&sql,&[]).await.map_err(err)?};
    let data=rows.into_iter().map(|r|crate::parse_json(r.get(0))).collect::<Result<Vec<_>>>()?;
    if let Some(p)=page{
        let total=c.query_one("SELECT count(*) FROM public.\"user\" WHERE deleted_at IS NULL",&[]).await.map_err(err)?.get::<_,i64>(0);
        Ok(catalog::pagination(data,p.max(1),limit,total))
    }else{Ok(json!({"data":data}))}
}
pub(super) async fn encoded(p:&Patch)->Result<Option<String>>{
    let password=p.password.as_ref().filter(|s|!s.is_empty()).cloned();
    tokio::task::spawn_blocking(move||password.as_deref().map(hash).transpose()).await.map_err(|_|ApiError::Internal)?
}
pub(super) async fn begin<'a>(c:&'a mut Client,actor:i64,token:Option<&str>)->Result<Transaction<'a>>{
    let tx=c.transaction().await.map_err(err)?;
    // Serialize account edits (including uniqueness checks and admin resets)
    // before acquiring user/token row locks. Login and stock use user->token.
    tx.query_one("SELECT pg_advisory_xact_lock(72019, -1)",&[]).await.map_err(err)?;
    session::check_actor(&tx,actor,token).await?;
    Ok(tx)
}
async fn audit(c:&impl GenericClient,actor:i64,target:i64,action:&str,mut v:Value,agent:&str)->Result<()>{
    v["entity_type"]=json!("user");v["entity_id"]=json!(target);
    let payload=v.to_string();let action=format!("user.{action}");
    for owner in if actor==target{vec![actor]}else{vec![actor,target]}{
        c.execute("INSERT INTO public.audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) VALUES($1,$2,$3,$4,$5::text::jsonb,'127.0.0.1',$6,CURRENT_TIMESTAMP)",&[&actor,&owner,&target,&action,&payload,&agent]).await.map_err(err)?;
    }
    Ok(())
}
pub(super) fn allowed(actor:i64,admin:i64,id:Option<i64>)->Result<()>{
    if actor!=admin&&id!=Some(actor){Err(ApiError::Forbidden)}else{Ok(())}
}
async fn root_password(c:&impl GenericClient,id:i64)->Result<Option<String>>{
    Ok(c.query_one("SELECT password FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL AND blocked_at IS NULL",&[&id]).await.map_err(err)?.get(0))
}
async fn verify_root(c:&impl GenericClient,id:i64,password:String,first_local:bool)->Result<()>{
    let old=root_password(c,id).await?;
    if first_local&&old.as_deref().is_none_or(str::is_empty){return Ok(())}
    tokio::task::spawn_blocking(move||crate::users::require_password(&password,old.as_deref())).await.map_err(|_|ApiError::Internal)?
}
pub(super) async fn save(c:&Transaction<'_>,actor:i64,admin:i64,id:Option<i64>,p:Patch,encoded:Option<String>,token:Option<&str>,agent:&str)->Result<Value>{
    allowed(actor,admin,id)?;
    if actor==admin&&id==Some(actor)&&encoded.is_some(){
        verify_root(c,actor,p.current_password.clone().unwrap_or_default(),token.is_none()).await?;
    }
    let before=if let Some(id)=id{session::profile(c,id).await?}else{Value::Null};
    let name=if let Some(s)=p.name{text(&s,"name")?}else{before["name"].as_str().ok_or_else(||bad("name","Укажите имя"))?.to_owned()};
    let email=if let Some(s)=p.email{email(&s)?}else{before["email"].as_str().ok_or_else(||bad("email","Укажите e-mail"))?.to_owned()};
    if c.query_one("SELECT EXISTS(SELECT 1 FROM public.\"user\" WHERE lower(email)=lower($1) AND id<>$2)",&[&email,&id.unwrap_or(0)]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("email","Этот e-mail уже используется"))}
    let id=if let Some(id)=id{
        if c.execute("UPDATE public.\"user\" SET name=$1,email=$2,updated_at=CURRENT_TIMESTAMP WHERE id=$3 AND deleted_at IS NULL",&[&name,&email,&id]).await.map_err(err)?!=1{return Err(ApiError::Missing)}
        if let Some(h)=encoded.as_ref(){
            c.execute("UPDATE public.\"user\" SET password=$1 WHERE id=$2",&[&h,&id]).await.map_err(err)?;
            let keep=if id==actor{token.map(str::to_ascii_lowercase)}else{None};
            c.execute("UPDATE public.user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE user_id=$1 AND revoked_at IS NULL AND ($2::text IS NULL OR token<>$2)",&[&id,&keep]).await.map_err(err)?;
        }id
    }else{
        let h=encoded.as_ref().ok_or_else(||bad("password","Укажите пароль"))?;
        c.query_one("INSERT INTO public.\"user\"(name,email,password,created_at,updated_at) VALUES($1,$2,$3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&name,&email,&h]).await.map_err(err)?.get(0)
    };
    let after=session::profile(c,id).await?;
    let mut data=if before.is_null(){json!({"snapshot":after})}else{json!({"changes":writes::changes(&before,&after)})};
    if encoded.is_some(){data["password_changed"]=json!(true);}
    audit(c,actor,id,if before.is_null(){"created"}else{"updated"},data,agent).await?;
    Ok(json!({"data":after}))
}
pub(super) async fn remove(c:&Transaction<'_>,actor:i64,admin:i64,id:i64,agent:&str)->Result<()>{
    if actor!=admin||id==admin{return Err(ApiError::Forbidden)}
    let before=session::profile(c,id).await?;
    c.execute("UPDATE public.\"user\" SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=$1",&[&id]).await.map_err(err)?;
    c.execute("UPDATE public.user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE user_id=$1 AND revoked_at IS NULL",&[&id]).await.map_err(err)?;
    audit(c,actor,id,"deleted",json!({"snapshot":before}),agent).await
}
pub(super) async fn avatar(c:&Transaction<'_>,actor:i64,admin:i64,id:i64,storage:ImageStore,name:String,bytes:Vec<u8>,agent:&str)->Result<Value>{
    allowed(actor,admin,Some(id))?;
    let before=session::profile(c,id).await?;
    let img=media_pg::persist(c,actor,storage,name,bytes).await?;
    let iid=img["id"].as_i64().ok_or(ApiError::Internal)?;
    if c.execute("UPDATE public.\"user\" SET avatar_id=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2 AND deleted_at IS NULL",&[&iid,&id]).await.map_err(err)?!=1{return Err(ApiError::Missing)}
    let after=session::profile(c,id).await?;
    audit(c,actor,id,"updated",json!({"changes":writes::changes(&before,&after),"avatar_changed":true}),agent).await?;
    Ok(json!({"data":after}))
}

pub(super) async fn set_blocked(c:&Transaction<'_>,actor:i64,admin:i64,id:i64,blocked:bool,agent:&str)->Result<Value>{
    if actor!=admin||id==admin{return Err(ApiError::Forbidden)}
    // User row lock serializes with login, token validation and protected writes.
    if c.query_opt("SELECT id FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL FOR UPDATE",&[&id]).await.map_err(err)?.is_none(){return Err(ApiError::Missing)}
    let before=session::profile(c,id).await?;
    if before["blocked_at"].is_null()==blocked{
        c.execute("UPDATE public.\"user\" SET blocked_at=CASE WHEN $1 THEN CURRENT_TIMESTAMP ELSE NULL END,updated_at=CURRENT_TIMESTAMP WHERE id=$2",&[&blocked,&id]).await.map_err(err)?;
        c.execute("UPDATE public.user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE user_id=$1 AND revoked_at IS NULL",&[&id]).await.map_err(err)?;
        audit(c,actor,id,if blocked{"blocked"}else{"unblocked"},json!({"blocked":blocked}),agent).await?;
    }
    Ok(json!({"data":session::profile(c,id).await?}))
}

pub(super) async fn ownership_preview(c:&impl GenericClient,actor:i64,admin:i64,id:i64)->Result<Value>{
    if actor!=admin||id==admin{return Err(ApiError::Forbidden)}
    if !c.query_one("SELECT EXISTS(SELECT 1 FROM public.\"user\" WHERE id=$1)",&[&id]).await.map_err(err)?.get::<_,bool>(0){return Err(ApiError::Missing)}
    let mut counts=serde_json::Map::new();
    let mut trash=0i64;
    for &table in crate::users::OWNED_TABLES{
        let row=c.query_one(&format!("SELECT count(*)-count(deleted_at),count(deleted_at) FROM public.{table} WHERE user_id=$1"),&[&id]).await.map_err(err)?;
        counts.insert(table.into(),json!(row.get::<_,i64>(0)));trash+=row.get::<_,i64>(1);
    }
    counts.insert("trash".into(),json!(trash));
    for &(key,table,column) in crate::users::DEPENDENCY_COUNTS{
        let n=c.query_one(&format!("SELECT count(*) FROM public.{table} WHERE {column}=$1"),&[&id]).await.map_err(err)?.get::<_,i64>(0);
        counts.insert(key.into(),json!(n));
    }
    Ok(json!({"data":counts}))
}
pub(super) async fn transfer_preview(c:&impl GenericClient,actor:i64,admin:i64,source:i64,target:i64)->Result<Value>{
    use crate::users::{OWNED_TABLES,validate_transfer,transfer_plan,transfer_checks,transfer_conflicts};
    validate_transfer(actor,admin,source,target)?;
    let source_deleted=c.query_one("SELECT EXISTS(SELECT 1 FROM public.\"user\" WHERE id=$1 AND deleted_at IS NOT NULL)",&[&source]).await.map_err(err)?.get::<_,bool>(0);
    let target_active=c.query_one("SELECT EXISTS(SELECT 1 FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL AND blocked_at IS NULL)",&[&target]).await.map_err(err)?.get::<_,bool>(0);
    let mut blockers=Vec::new();
    if !source_deleted{blockers.push("source_not_deleted".into())}
    if !target_active{blockers.push("target_not_active".into())}
    let mut counts=serde_json::Map::new();let mut target_counts=serde_json::Map::new();
    for (key,table,column) in OWNED_TABLES.iter().map(|&t|(t,t,"user_id")).chain([
        ("codes","code","user_id"),("movement_rows","stock_operation_item","owner_id"),
        ("upload_access","image_upload","user_id"),("outgoing_grants","access_grant","owner_id")
    ]){
        let sql=format!("SELECT count(*) FROM public.{table} WHERE {column}=$1");
        counts.insert(key.into(),json!(c.query_one(&sql,&[&source]).await.map_err(err)?.get::<_,i64>(0)));
        target_counts.insert(key.into(),json!(c.query_one(&sql,&[&target]).await.map_err(err)?.get::<_,i64>(0)));
    }
    counts.insert("incoming_grants".into(),json!(c.query_one("SELECT count(*) FROM public.access_grant WHERE user_id=$1",&[&source]).await.map_err(err)?.get::<_,i64>(0)));
    target_counts.insert("incoming_grants".into(),json!(c.query_one("SELECT count(*) FROM public.access_grant WHERE user_id=$1",&[&target]).await.map_err(err)?.get::<_,i64>(0)));
    if counts.values().all(|n|n.as_i64()==Some(0)){blockers.push("source_empty".into())}
    for (key,sql) in transfer_conflicts("$1","$2"){
        if c.query_one(&sql,&[&source,&target]).await.map_err(err)?.get::<_,bool>(0){blockers.push(format!("conflict:{key}"))}
    }
    // Production connections have search_path=pg_catalog,public.
    for (key,sql) in transfer_checks("$1"){
        if c.query_one(&sql,&[&source]).await.map_err(err)?.get::<_,bool>(0){blockers.push(format!("cross_owner:{key}"))}
    }
    Ok(transfer_plan(source,target,Value::Object(counts),Value::Object(target_counts),blockers))
}
pub(super) async fn transfer(c:&Transaction<'_>,actor:i64,admin:i64,source:i64,p:crate::users::TransferConfirmation,agent:&str)->Result<Value>{
    use crate::users::{OWNED_TABLES,validate_transfer,transfer_error};
    validate_transfer(actor,admin,source,p.target_id)?;
    let reason=crate::users::recovery_reason(&p.reason)?;
    verify_root(c,actor,p.password,false).await?;
    if !p.confirm_revoke{return Err(transfer_error("Подтвердите отзыв прежних разрешений"))}
    // Account mutations are already serialized by begin(). Acquire owner
    // locks before table locks, as in scoped transfer, to prevent stale writes.
    for o in [source.min(p.target_id),source.max(p.target_id)]{super::write_pg::catalog_lock(c,o,true).await?}
    // Serialize all relevant data writes, including legacy cross-owner links.
    c.batch_execute("LOCK TABLE public.access_grant,public.category,public.code,public.dictionary,public.dictionary_value,public.item,public.item_partial_property,public.item_partial_remaining,public.item_property,public.label_list,public.label_list_m2m_item,public.label_list_m2m_store,public.label_preset,public.property,public.property_group,public.image_upload,public.stock_operation_item,public.store,public.unit,public.vendor,public.warehouse IN SHARE ROW EXCLUSIVE MODE").await.map_err(err)?;
    let plan=transfer_preview(c,actor,admin,source,p.target_id).await?;
    if plan!=p.expected||plan["allowed"]!=true{return Err(transfer_error("План изменился или перенос невозможен; обновите предпросмотр"))}
    for &table in OWNED_TABLES{
        c.execute(&format!("UPDATE public.{table} SET user_id=$2,updated_at=CURRENT_TIMESTAMP WHERE user_id=$1"),&[&source,&p.target_id]).await.map_err(err)?;
    }
    c.execute("UPDATE public.code SET user_id=$2,updated_at=CURRENT_TIMESTAMP WHERE user_id=$1",&[&source,&p.target_id]).await.map_err(err)?;
    c.execute("UPDATE public.stock_operation_item SET owner_id=$2 WHERE owner_id=$1",&[&source,&p.target_id]).await.map_err(err)?;
    c.execute("DELETE FROM public.access_grant WHERE owner_id=$1 OR user_id=$1",&[&source]).await.map_err(err)?;
    c.execute("DELETE FROM public.image_upload WHERE user_id=$1",&[&source]).await.map_err(err)?;
    c.execute("UPDATE public.user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE user_id=$1 AND revoked_at IS NULL",&[&source]).await.map_err(err)?;
    let data=json!({"source_id":source,"target_id":p.target_id,"reason":reason,"counts":plan["counts"],"old_grants_revoked":true});
    audit(c,actor,source,"ownership_transferred",data.clone(),agent).await?;
    audit(c,actor,p.target_id,"ownership_received",data,agent).await?;
    Ok(json!({"data":plan}))
}
pub(super) async fn object_list(c:&impl GenericClient,actor:i64,admin:i64,source:i64,p:&crate::users::ObjectListQuery)->Result<Value>{
    if actor!=admin{return Err(ApiError::Forbidden)}
    let (page,q,table,extra)=crate::users::object_list_params(p)?;
    let limit=p.per_page.unwrap_or(10).clamp(1,100);
    let filter=format!("user_id=$1 AND deleted_at IS NULL{extra} AND ($2::text='' OR strpos(lower(title),lower($2))>0)");
    let total=c.query_one(&format!("SELECT count(*) FROM public.{table} WHERE {filter}"),&[&source,&q]).await.map_err(err)?.get::<_,i64>(0);
    let data=c.query(&format!("SELECT id,title FROM public.{table} WHERE {filter} ORDER BY id LIMIT {limit} OFFSET $3"),&[&source,&q,&(i64::from(page-1)*i64::from(limit))]).await.map_err(err)?.into_iter().map(|r|json!({"id":r.get::<_,i64>(0),"title":r.get::<_,String>(1)})).collect();
    Ok(catalog::pagination(data,page,limit,total))
}
pub(super) async fn object_preview(c:&impl GenericClient,actor:i64,admin:i64,source:i64,p:&crate::users::ObjectTarget)->Result<Value>{
    use crate::users::{validate_object,object_cte,object_checks,object_plan,OBJECT_TABLES,OBJECT_LIMIT};
    validate_object(actor,admin,source,p)?;
    let cte=object_cte(&p.kind,["$1","$2","$3"]);
    let args:&[&(dyn tokio_postgres::types::ToSql+Sync)]=&[&source,&p.target_id,&p.entity_id];
    let mut blockers=Vec::new();let mut ids=serde_json::Map::new();
    for (key,sql) in object_checks(&p.kind){
        if c.query_one(&format!("{cte}{sql}"),args).await.map_err(err)?.get::<_,bool>(0){blockers.push(key.into())}
    }
    for &(table,sel,_) in OBJECT_TABLES{
        let rows=c.query(&format!("{cte}SELECT id FROM {sel} ORDER BY id LIMIT {}",OBJECT_LIMIT+1),args).await.map_err(err)?.into_iter().map(|r|r.get::<_,i64>(0)).collect::<Vec<_>>();
        if rows.len()>OBJECT_LIMIT{blockers.push("scope_too_large".into())}
        ids.insert(table.into(),json!(rows));
    }
    Ok(object_plan(source,p,ids,blockers))
}
pub(super) async fn object_apply(c:&Transaction<'_>,actor:i64,admin:i64,source:i64,p:crate::users::ObjectConfirmation,agent:&str)->Result<Value>{
    use crate::users::{validate_object,object_cte,object_count,transfer_error,OBJECT_TABLES};
    let selection=p.selection();validate_object(actor,admin,source,&selection)?;
    let reason=crate::users::recovery_reason(&p.reason)?;
    verify_root(c,actor,p.password,false).await?;
    if !p.confirm_revoke{return Err(transfer_error("Подтвердите отзыв разрешений на передаваемый склад"))}
    // Prevent in-flight owner-scoped mutations from using stale authorization.
    for o in [source.min(p.target_id),source.max(p.target_id)]{super::write_pg::catalog_lock(c,o,true).await?}
    c.batch_execute("LOCK TABLE public.access_grant,public.category,public.code,public.dictionary,public.dictionary_value,public.item,public.item_partial_property,public.item_partial_remaining,public.item_property,public.label_list,public.label_list_m2m_item,public.label_list_m2m_store,public.label_preset,public.property,public.property_group,public.stock_operation,public.stock_operation_item,public.store,public.unit,public.vendor,public.warehouse IN SHARE ROW EXCLUSIVE MODE").await.map_err(err)?;
    let plan=object_preview(c,actor,admin,source,&selection).await?;
    if plan!=p.expected||plan["allowed"]!=true{return Err(transfer_error("План изменился или перенос невозможен; обновите предпросмотр"))}
    let cte=object_cte(&p.kind,["$1","$2","$3"]);
    let args:&[&(dyn tokio_postgres::types::ToSql+Sync)]=&[&source,&p.target_id,&p.entity_id];
    for &(table,sel,col) in OBJECT_TABLES{
        let sql=if table=="access_grant"{format!("{cte}DELETE FROM public.{table} WHERE id IN(SELECT id FROM {sel})")}
            else{format!("{cte}UPDATE public.{table} SET {col}=$2{} WHERE id IN(SELECT id FROM {sel}) AND {col}=$1",if table=="stock_operation_item"{""}else{",updated_at=CURRENT_TIMESTAMP"})};
        let affected=c.execute(&sql,args).await.map_err(err)?;
        if table=="access_grant"{if c.query_one(&format!("{cte}SELECT count(*) FROM g"),args).await.map_err(err)?.get::<_,i64>(0)!=0{return Err(ApiError::Internal)}}else if affected!=object_count(&plan,table)?{return Err(ApiError::Internal)}
    }
    for table in ["warehouse","store","item"]{
        for entity in plan["ids"][table].as_array().ok_or(ApiError::Internal)?{
            let id=entity.as_i64().ok_or(ApiError::Internal)?;
            let payload=json!({"entity_type":table,"entity_id":id,"source_id":source,"target_id":p.target_id,"reason":reason}).to_string();
            c.execute(&format!("INSERT INTO public.audit_log(actor_id,owner_id,{table}_id,action,payload,client_ip,user_agent,created_at) VALUES($1,$2,$3,'ownership.entity_received',$4::text::jsonb,'127.0.0.1',$5,CURRENT_TIMESTAMP)"),&[&actor,&p.target_id,&id,&payload,&agent]).await.map_err(err)?;
        }
    }
    let summary=json!({"source_id":source,"target_id":p.target_id,"kind":p.kind,"object_id":p.entity_id,"reason":reason,"counts":plan["counts"]});
    audit(c,actor,source,"object_transferred",summary.clone(),agent).await?;
    audit(c,actor,p.target_id,"object_received",summary,agent).await?;
    Ok(json!({"data":plan}))
}
pub(super) async fn recovery_rows(c:&impl GenericClient)->Result<Value>{
    let rows=c.query(r#"SELECT jsonb_build_object('id',u.id,'name',u.name,'email',u.email,'deleted_at',u.deleted_at::text,'warehouses',(SELECT count(*) FROM public.warehouse WHERE user_id=u.id AND deleted_at IS NULL),'stores',(SELECT count(*) FROM public.store WHERE user_id=u.id AND deleted_at IS NULL),'items',(SELECT count(*) FROM public.item WHERE user_id=u.id AND deleted_at IS NULL))::text FROM public."user" u WHERE u.deleted_at IS NOT NULL ORDER BY u.id LIMIT 501"#,&[]).await.map_err(err)?;
    let truncated=rows.len()>500;
    let data=rows.into_iter().take(500).map(|r|crate::parse_json(r.get(0))).collect::<Result<Vec<_>>>()?;
    Ok(json!({"data":data,"truncated":truncated}))
}
pub(super) async fn recover(c:&Transaction<'_>,actor:i64,admin:i64,id:i64,agent:&str,confirmation:crate::users::RecoveryConfirmation)->Result<Value>{
    if actor!=admin||id==admin{return Err(ApiError::Forbidden)}
    let reason=crate::users::recovery_reason(&confirmation.reason)?;
    verify_root(c,actor,confirmation.password,false).await?;
    if c.execute("UPDATE public.\"user\" SET deleted_at=NULL,blocked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND deleted_at IS NOT NULL",&[&id]).await.map_err(err)?!=1{return Err(ApiError::Missing)}
    c.execute("UPDATE public.user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE user_id=$1 AND revoked_at IS NULL",&[&id]).await.map_err(err)?;
    audit(c,actor,id,"restored",json!({"blocked":true,"reason":reason,"reauthenticated":true}),agent).await?;
    Ok(json!({"data":session::profile(c,id).await?}))
}
