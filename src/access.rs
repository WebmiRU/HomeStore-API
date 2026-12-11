//! Warehouse sharing, initially view-only. Keep mutation owner checks intact.
//! Derive membership from the active tree, not stale warehouse_root_id values.
use super::{App,ApiError,ApiResult,auth::{self,Scoped},parse_json,writes};
use axum::{Json,Router,extract::Path,http::{HeaderMap,StatusCode},routing::{get,put}};
use rusqlite::{Connection,OptionalExtension,params};
use serde_json::{json,Value};
pub(crate) const TREE:&str=r#"WITH RECURSIVE granted(owner_id,warehouse_id) AS (
    SELECT g.owner_id,g.entity_id FROM access_grant g
    JOIN warehouse w ON w.id=g.entity_id AND w.user_id=g.owner_id AND w.deleted_at IS NULL
    JOIN "user" u ON u.id=g.owner_id AND u.deleted_at IS NULL
    WHERE g.user_id=?1 AND g.entity_type='warehouse' AND g.owner_id<>?1
      AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='view')
), shared_store(owner_id,id) AS (
    SELECT s.user_id,s.id FROM store s JOIN granted g ON g.owner_id=s.user_id AND g.warehouse_id=s.warehouse_id
       WHERE s.parent_id IS NULL AND s.deleted_at IS NULL
    UNION
    SELECT s.user_id,s.id FROM store s JOIN shared_store t ON t.id=s.parent_id AND t.owner_id=s.user_id WHERE s.deleted_at IS NULL
) "#;
fn bad(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
pub(crate) fn has_shares(c:&Connection,actor:i64)->Result<bool,ApiError>{
    // Existing Go index begins with user_id,entity_type. Skip recursive
    // queries entirely for private installations.
    Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM access_grant WHERE user_id=?1 AND entity_type='warehouse' AND owner_id<>?1 AND EXISTS(SELECT 1 FROM json_each(rights) WHERE value='view'))",[actor],|r|r.get(0))?)
}
pub(crate) fn scope(shared:bool,kind:&str,alias:&str)->String{
    if shared{predicate(kind,alias)}else{format!("{alias}.user_id=?1 AND {alias}.deleted_at IS NULL")}
}
pub(crate) fn predicate(kind:&str,alias:&str)->String{
    let shared=match kind{
        "item"=>format!("EXISTS(SELECT 1 FROM shared_store ss WHERE ss.id={alias}.store_id AND ss.owner_id={alias}.user_id)"),
        "store"=>format!("EXISTS(SELECT 1 FROM shared_store ss WHERE ss.id={alias}.id AND ss.owner_id={alias}.user_id)"),
        "warehouse"=>format!("EXISTS(SELECT 1 FROM granted ss WHERE ss.warehouse_id={alias}.id AND ss.owner_id={alias}.user_id)"),
        _=>"0".into(),
    };
    format!("({alias}.user_id=?1 OR {shared}) AND {alias}.deleted_at IS NULL")
}
pub(crate) fn owner(c:&Connection,actor:i64,kind:&str,id:i64)->Result<i64,ApiError>{
    if !matches!(kind,"item"|"store"|"warehouse"){return Err(ApiError::Missing)}
    // Fast path for the overwhelmingly common private warehouse case.
    let actual=c.query_row(&format!("SELECT user_id FROM {kind} WHERE id=?1 AND deleted_at IS NULL"),[id],|r|r.get::<_,Option<i64>>(0)).optional()?.flatten().ok_or(ApiError::Missing)?;
    if actual==actor{return Ok(actual)}
    c.query_row(&format!("{TREE} SELECT e.user_id FROM {kind} e WHERE e.id=?2 AND {}",predicate(kind,"e")),params![actor,id],|r|r.get(0)).optional()?.ok_or(ApiError::Missing)
}
// Check the specific right against the current warehouse tree, inside the
// same transaction as the mutation. Do not trust a cached frontend flag.
pub(crate) fn authorize(c:&Connection,actor:i64,kind:&str,id:i64,right:&str)->Result<i64,ApiError>{
    let actual=owner(c,actor,kind,id)?;
    if actual==actor||right=="view"{return Ok(actual)}
    if !matches!(right,"create"|"edit"|"delete"|"modify"){return Err(ApiError::Forbidden)}
    let tree=TREE.replace("AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='view')",
        "AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='view') AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value=?3)");
    let q=format!("{tree} SELECT EXISTS(SELECT 1 FROM {kind} e WHERE e.id=?2 AND {})",predicate(kind,"e"));
    if c.query_row(&q,params![actor,id,right],|r|r.get::<_,bool>(0))?{Ok(actual)}else{Err(ApiError::Forbidden)}
}
pub(crate) fn readonly(v:&mut Value){
    v["rights"]=json!(["view"]);v["is_owner"]=json!(false);v["can_create"]=json!(false);v["can_edit"]=json!(false);v["can_delete"]=json!(false);
}
pub(crate) fn capabilities(c:&Connection,actor:i64,kind:&str,id:i64,v:&mut Value){
    readonly(v);
    if authorize(c,actor,kind,id,"delete").is_ok(){v["rights"]=json!(["view","delete"]);v["can_delete"]=json!(true);}
    if authorize(c,actor,kind,id,"modify").is_ok(){
        v["can_edit"]=json!(true);v["rights"].as_array_mut().unwrap().push(json!("edit"));
    }
    if kind=="item"{v["can_stock"]=json!(authorize(c,actor,kind,id,"edit").is_ok());}
    if matches!(kind,"store"|"warehouse")&&authorize(c,actor,kind,id,"create").is_ok(){
        v["can_create"]=json!(true);v["rights"].as_array_mut().unwrap().push(json!("create"));
    }
}
// A shared item must be placed in an explicitly authorized store.
// Modify is a new grant. Legacy edit continues to mean stock only, so
// upgrading never silently widens an existing user's privileges.
pub(crate) fn metadata_fields(kind:&str,body:&Value,before:&Value)->Result<(String,Option<String>),ApiError>{
    let map=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    let allowed:&[&str]=match kind{
        "item"=>&["title","title_print","store_id","code","codes"],
        "store"=>&["title","title_print","parent_id","warehouse_id","code"],
        "warehouse"=>&["title"],_=>return Err(ApiError::Missing),
    };
    if map.keys().any(|k|!allowed.contains(&k.as_str())){
        return Err(bad("payload","Поле пока недоступно для совместного редактирования"))
    }
    let field=|k:&str|map.get(k).unwrap_or(&before[k]);
    let title=crate::item_write::text(field("title"),"title",true)?.ok_or(ApiError::Internal)?;
    let print=if kind=="warehouse"{None}else{crate::item_write::text(field("title_print"),"title_print",false)?};
    Ok((title,print))
}
pub(crate) fn rename(c:&Connection,actor:i64,kind:&str,id:i64,body:&Value,agent:&str)->ApiResult{
    let o=authorize(c,actor,kind,id,"modify")?;
    let snapshot=||->ApiResult{
        if kind=="warehouse"{
            let raw:String=c.query_row("SELECT json_object('id',id,'title',title,'user_id',user_id) FROM warehouse WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL",params![id,o],|r|r.get(0))?;
            parse_json(raw)
        }else{crate::payload(c,o,kind,id)}
    };
    let before=snapshot()?;
    let (title,print)=metadata_fields(kind,body,&before)?;
    if kind=="store"{
        let parent=crate::item_write::number(body.get("parent_id").unwrap_or(&before["parent_id"]),"parent_id",1)?;
        let warehouse=crate::item_write::number(body.get("warehouse_id").unwrap_or(&before["warehouse_id"]),"warehouse_id",1)?;
        let(k,dest)=store_destination(parent,warehouse)?;
        if authorize(c,actor,k,dest,"modify")?!=o{return Err(ApiError::Forbidden)}
        return crate::entities::save_owned(c,actor,o,"store",Some(id),body.clone(),agent);
    }
    let mut codes_changed=false;
    if kind=="warehouse"{
        if c.query_row("SELECT EXISTS(SELECT 1 FROM warehouse WHERE user_id=?1 AND title=?2 AND id<>?3 AND deleted_at IS NULL)",params![o,title,id],|r|r.get::<_,bool>(0))?{return Err(bad("title","Такое название уже существует"))}
        c.execute("UPDATE warehouse SET title=?1,updated_at=CURRENT_TIMESTAMP WHERE id=?2 AND user_id=?3 AND deleted_at IS NULL",params![title,id,o])?;
    }else if kind=="item"{
        let store=if let Some(v)=body.get("store_id"){
            let dest=crate::item_write::number(v,"store_id",1)?.ok_or(ApiError::Forbidden)?;
            if authorize(c,actor,"store",dest,"modify")?!=o{return Err(ApiError::Forbidden)}
            Some(dest)
        }else{before["store_id"].as_i64()};
        c.execute("UPDATE item SET title=?1,title_print=?2,store_id=?3,updated_at=CURRENT_TIMESTAMP WHERE id=?4 AND user_id=?5 AND deleted_at IS NULL",params![title,print,store,id,o])?;
        if body.get("codes").is_some()||body.get("code").is_some(){
            let coded=before["release_code_on_writeoff"]==true;
            if coded{authorize(c,actor,"item",id,"edit")?;}
            let single=json!([body["code"]]);
            crate::item_write::codes(c,o,id,body.get("codes").unwrap_or(&single),coded)?;
            if coded{
                let qty:i64=c.query_row("SELECT count(*) FROM code WHERE item_id=?1",[id],|r|r.get(0))?;
                c.execute("UPDATE item SET quantity=?1 WHERE id=?2 AND user_id=?3",params![qty,id,o])?;
                crate::item_write::movement(c,actor,o,id,&title,before["quantity"].as_i64().unwrap_or(1),qty,"Изменение индивидуальных кодов")?;
            }
            codes_changed=true;
        }
    }else{
        c.execute(&format!("UPDATE {kind} SET title=?1,title_print=?2,updated_at=CURRENT_TIMESTAMP WHERE id=?3 AND user_id=?4 AND deleted_at IS NULL"),params![title,print,id,o])?;
    }
    let after=snapshot()?;
    let mut changes=writes::changes(&before,&after);
    if codes_changed{changes["codes_changed"]=json!(true);}
    writes::audit_as(c,kind,actor,o,id,"updated",json!({"changes":changes}),agent)?;
    if kind=="item"{let mut v=crate::item_detail(c,o,id)?;capabilities(c,actor,kind,id,&mut v["data"]);Ok(v)}
    else{let mut v=crate::catalog::records(c,o,kind)?.into_iter().find(|r|r["id"].as_i64()==Some(id)).ok_or(ApiError::Internal)?;capabilities(c,actor,kind,id,&mut v);Ok(json!({"data":v}))}
}
pub(crate) fn store_destination(parent:Option<i64>,warehouse:Option<i64>)->Result<(&'static str,i64),ApiError>{
    match (parent,warehouse){(Some(p),None)=>Ok(("store",p)),(None,Some(w))=>Ok(("warehouse",w)),(None,None)=>Err(ApiError::Forbidden),_=>Err(bad("parent_id","Выберите склад или родительское хранилище"))}
}
pub(crate) fn new_item_owner(c:&Connection,actor:i64,body:&Value)->Result<i64,ApiError>{
    let Some(id)=crate::item_write::number(&body["store_id"],"store_id",1)? else{return Ok(actor)};
    // Preserve the usual validation error for invalid private references.
    if let Ok(o)=owner(c,actor,"store",id){
        return if o==actor{Ok(o)}else{authorize(c,actor,"store",id,"create")};
    }
    Ok(actor)
}
pub(crate) fn new_store_owner(c:&Connection,actor:i64,body:&Value)->Result<i64,ApiError>{
    let parent=crate::item_write::number(&body["parent_id"],"parent_id",1)?;
    let warehouse=crate::item_write::number(&body["warehouse_id"],"warehouse_id",1)?;
    if parent.is_some()&&warehouse.is_some(){return Err(bad("parent_id","Выберите склад или родительское хранилище"))}
    if let Some((kind,id))=parent.map(|p|("store",p)).or_else(||warehouse.map(|w|("warehouse",w))){
        if let Ok(o)=owner(c,actor,kind,id){return if o==actor{Ok(o)}else{authorize(c,actor,kind,id,"create")};}
    }
    Ok(actor)
}
// Until owner-scoped catalog choices are exposed, do not allow guessed IDs
// to reveal the owner's private categories, vendors or property definitions.
pub(crate) fn shared_item_fields(body:&Value)->Result<(),ApiError>{
    if ["category_id","vendor_id"].iter().any(|k|!body[*k].is_null())||
        ["properties","partial_properties","partial_norms","partial_actual"].iter().any(|k|{
            let v=&body[*k];!v.is_null()&&!v.as_array().is_some_and(|a|a.is_empty())&&!v.as_object().is_some_and(|a|a.is_empty())
        }){return Err(bad("payload","При создании общей карточки пока доступны основные поля, коды и фото; справочники владельца настраивает владелец"))}
    Ok(())
}
pub(crate) fn shared(c:&Connection,actor:i64,kind:&str)->Result<Vec<(i64,i64)>,ApiError>{
    if !has_shares(c,actor)?{return Ok(Vec::new())}
    let sql=match kind{"warehouse"=>format!("{TREE} SELECT owner_id,warehouse_id FROM granted ORDER BY owner_id,warehouse_id"),"store"=>format!("{TREE} SELECT owner_id,id FROM shared_store ORDER BY owner_id,id"),_=>return Ok(Vec::new())};
    let mut s=c.prepare(&sql)?;
    let rows=s.query_map([actor],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;Ok(rows)
}
pub(crate) fn image_read(c:&Connection,actor:i64,id:i64)->Result<bool,ApiError>{
    if !has_shares(c,actor)?{return Ok(false)}
    for kind in ["item","store","warehouse"]{
        let q=format!("{TREE} SELECT EXISTS(SELECT 1 FROM image_m2m_{kind} p JOIN {kind} e ON e.id=p.{kind}_id WHERE p.image_id=?2 AND {})",predicate(kind,"e"));
        if c.query_row(&q,params![actor,id],|r|r.get::<_,bool>(0))?{return Ok(true)}
    }Ok(false)
}
const GRANTS:&str=r#"SELECT json_object('id',g.id,'entity_type',g.entity_type,'entity_id',g.entity_id,'warehouse',json_object('id',w.id,'title',w.title),'user',json_object('id',u.id,'name',u.name,'email',u.email),'rights',json(g.rights),'created_at',CAST(g.created_at AS TEXT),'updated_at',CAST(g.updated_at AS TEXT)) FROM access_grant g JOIN warehouse w ON w.id=g.entity_id AND w.user_id=g.owner_id AND w.deleted_at IS NULL JOIN "user" u ON u.id=g.user_id AND u.deleted_at IS NULL WHERE g.owner_id=?1 AND g.entity_type='warehouse'"#;
fn grant(c:&Connection,o:i64,id:i64)->ApiResult{
    c.query_row(&format!("{GRANTS} AND g.id=?2"),params![o,id],|r|r.get::<_,String>(0)).optional()?.map(parse_json).transpose()?.ok_or(ApiError::Missing)
}
fn listing(c:&Connection,o:i64,wh:Option<i64>)->ApiResult{
    if let Some(id)=wh{crate::item_write::reference(c,o,"warehouse",Some(id))?;}
    let mut s=c.prepare(&format!("{GRANTS} AND (?2 IS NULL OR g.entity_id=?2) ORDER BY g.id"))?;
    let rows=s.query_map(params![o,wh],|r|r.get::<_,String>(0))?;
    Ok(json!({"data":rows.map(|r|parse_json(r?)).collect::<Result<Vec<_>,ApiError>>()?}))
}
pub(crate) fn rights(v:&Value)->Result<String,ApiError>{
    let a=v.as_array().filter(|a|!a.is_empty()&&a.len()<=5).ok_or_else(||bad("rights","Выберите права доступа"))?;
    if !a.iter().any(|x|x.as_str()==Some("view"))||a.iter().any(|x|!matches!(x.as_str(),Some("view"|"edit"|"delete"|"create"|"modify"))){return Err(bad("rights","Доступны просмотр, складские операции, создание, редактирование и удаление"))}
    Ok(json!(["view","edit","delete","create","modify"].into_iter().filter(|r|a.iter().any(|x|x.as_str()==Some(*r))).collect::<Vec<_>>()).to_string())
}
fn save(c:&Connection,o:i64,id:Option<i64>,v:Value,agent:&str)->ApiResult{
    let rights=rights(&v["rights"])?;
    let before=if let Some(id)=id{grant(c,o,id)?}else{Value::Null};
    let id=if let Some(id)=id{
        c.execute("UPDATE access_grant SET rights=?1,updated_at=CURRENT_TIMESTAMP WHERE owner_id=?2 AND id=?3",params![rights,o,id])?;id
    }else{
        let warehouse=crate::item_write::number(&v["warehouse_id"],"warehouse_id",1)?.ok_or_else(||bad("warehouse_id","Выберите склад"))?;
        let user=crate::item_write::number(&v["user_id"],"user_id",1)?.filter(|u|*u!=o).ok_or_else(||bad("user_id","Выберите другого пользователя"))?;
        crate::item_write::reference(c,o,"warehouse",Some(warehouse))?;auth::active(c,user)?;
        if c.query_row("SELECT EXISTS(SELECT 1 FROM access_grant WHERE owner_id=?1 AND entity_type='warehouse' AND entity_id=?2 AND user_id=?3)",params![o,warehouse,user],|r|r.get::<_,bool>(0))?{return Err(bad("user_id","Доступ уже выдан"))}
        c.execute("INSERT INTO access_grant(owner_id,user_id,entity_type,entity_id,rights,created_at,updated_at) VALUES(?1,?2,'warehouse',?3,?4,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,user,warehouse,rights])?;c.last_insert_rowid()
    };
    let after=grant(c,o,id)?;
    writes::audit(c,"access_grant",o,id,if before.is_null(){"created"}else{"updated"},if before.is_null(){json!({"snapshot":after})}else{json!({"changes":writes::changes(&before,&after)})},agent)?;
    Ok(json!({"data":after}))
}
fn remove(c:&Connection,o:i64,id:i64,agent:&str)->ApiResult{
    let v=grant(c,o,id)?;
    // No FK to a deleted grant in the audit row.
    c.execute("INSERT INTO audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?1,'access_grant.deleted',?2,'127.0.0.1',?3,CURRENT_TIMESTAMP)",params![o,json!({"entity_type":"access_grant","entity_id":id,"snapshot":v}).to_string(),agent])?;
    c.execute("DELETE FROM access_grant WHERE id=?1 AND owner_id=?2",params![id,o])?;Ok(Value::Null)
}
async fn list(Scoped(a):Scoped)->Result<Json<Value>,ApiError>{a.read(|c,o|listing(c,o,None)).await}
async fn warehouse(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,o|listing(c,o,Some(id))).await}
async fn create(Scoped(a):Scoped,h:HeaderMap,Json(v):Json<Value>)->Result<(StatusCode,Json<Value>),ApiError>{let agent=auth::agent(&h);Ok((StatusCode::CREATED,Json(writes::run(a,move|c,o|save(c,o,None,v,&agent)).await?)))}
async fn update(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>,ApiError>{let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|save(c,o,Some(id),v,&agent)).await?))}
async fn delete(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap)->Result<StatusCode,ApiError>{let agent=auth::agent(&h);writes::run(a,move|c,o|remove(c,o,id,&agent)).await?;Ok(StatusCode::NO_CONTENT)}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/access",get(list).post(create)).route("/access/warehouse/{id}",get(warehouse)).route("/access/{id}",put(update).delete(delete))
}
#[cfg(test)]
#[path="tests/access.rs"]
mod tests;
