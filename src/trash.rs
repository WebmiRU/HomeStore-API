//! Trash lifecycle. Purge is explicitly requested, owner-scoped and atomic.
//! Avoid cascading through live descendants or another owner's references.
use super::{App,ApiError,ApiResult,auth::{self,Scoped},catalog,system::Runtime,writes};
use axum::{Extension,Json,Router,extract::{Path,Query},http::HeaderMap,routing::{get,post}};
use rusqlite::{Connection,OptionalExtension,params};
use serde::Deserialize;
use serde_json::{json,Value,Map};
use std::collections::BTreeSet;
pub(crate) const SECTIONS:&[(&str,&str)]=&[("warehouse","warehouse"),("store","store"),("item","item"),("inventory","inventory"),("category","category"),("vendor","vendor"),("unit","unit"),("property","property"),("property-group","property_group"),("dictionary","dictionary"),("dictionary-value","dictionary_value"),("label-preset","label_preset"),("label-list","label_list"),("user","\"user\"")];
fn bad(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
pub(crate) fn table(k:&str)->Result<&'static str,ApiError>{SECTIONS.iter().find(|(s,_)|*s==k).map(|(_,t)|*t).ok_or(ApiError::Missing)}
fn condition(k:&str,admin:bool)->&'static str{
    match k{
        "user" if admin=>"x.id<>?1",
        "user"=>"x.id=?1",
        "dictionary-value"=>"x.dictionary_id IN(SELECT id FROM dictionary WHERE user_id=?1)",
        "label-preset"=>"x.user_id=?1 AND NOT x.is_system",
        _=>"x.user_id=?1"
    }
}
pub(crate) fn title(k:&str)->&'static str{match k{"unit"=>"x.title_short||' — '||x.title_full","user"=>"x.name||' (#'||x.id||')'",_=>"COALESCE(x.title,'#'||x.id)"}}
fn selection(k:&str,admin:bool)->Result<String,ApiError>{Ok(format!("FROM {} x WHERE x.deleted_at IS NOT NULL AND {}",table(k)?,condition(k,admin)))}
// Shared trash deliberately exposes only a deleted item/store whose immediate
// parent is still reachable through the active, restore-authorized warehouse tree.
// Deleted warehouses and disconnected descendants remain owner-only.
pub(crate) fn shared_kind(k:&str)->Option<&'static str>{match k{"shared-item"=>Some("item"),"shared-store"=>Some("store"),_=>None}}
pub(crate) fn shared_predicate(k:&str)->&'static str{
    if k=="item"{"EXISTS(SELECT 1 FROM shared_store s WHERE s.id=x.store_id AND s.owner_id=x.user_id)"}
    else{"((x.parent_id IS NOT NULL AND EXISTS(SELECT 1 FROM shared_store s WHERE s.id=x.parent_id AND s.owner_id=x.user_id)) OR (x.parent_id IS NULL AND EXISTS(SELECT 1 FROM granted g WHERE g.warehouse_id=x.warehouse_id AND g.owner_id=x.user_id)))"}
}
fn shared_sql(k:&str)->(String,String){
    let tree=crate::access::TREE.replace("AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='view')","AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='view') AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='restore')");
    let from=format!("FROM {k} x WHERE x.user_id<>?1 AND x.deleted_at IS NOT NULL AND {}",shared_predicate(k));
    (tree,from)
}
fn shared_count(c:&Connection,o:i64,k:&str)->Result<i64,ApiError>{
    let(tree,from)=shared_sql(k);
    Ok(c.query_row(&format!("{tree} SELECT count(*) {from}"),[o],|r|r.get(0))?)
}
fn shared_listing(c:&Connection,o:i64,k:&str,page:u32,limit:u32)->ApiResult{
    let(tree,from)=shared_sql(k);
    let total=shared_count(c,o,k)?;
    let mut stmt=c.prepare(&format!("{tree} SELECT x.id,{},CAST(x.deleted_at AS TEXT),strftime('%d.%m.%Y %H:%M',x.deleted_at),x.user_id,(SELECT name FROM \"user\" WHERE id=x.user_id) {from} ORDER BY x.deleted_at DESC,x.id DESC LIMIT {limit} OFFSET ?2",title(k)))?;
    let data=stmt.query_map(params![o,i64::from(page-1)*i64::from(limit)],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,"deleted_at":r.get::<_,String>(2)?,"deleted_date":r.get::<_,Option<String>>(3)?,"owner_id":r.get::<_,i64>(4)?,"owner_name":r.get::<_,Option<String>>(5)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut v=catalog::pagination(data,page,limit,total);v["can_purge"]=json!(false);Ok(v)
}
fn shared_owner(c:&Connection,actor:i64,k:&str,id:i64)->Result<i64,ApiError>{
    let(tree,from)=shared_sql(k);
    c.query_row(&format!("{tree} SELECT x.user_id {from} AND x.id=?2"),params![actor,id],|r|r.get(0)).optional()?.ok_or(ApiError::Forbidden)
}
fn shared_restore(c:&Connection,actor:i64,k:&str,ids:Vec<i64>,agent:&str)->ApiResult{
    let owners=ids.iter().map(|id|shared_owner(c,actor,k,*id)).collect::<Result<Vec<_>,_>>()?;
    let mut restored=0i64;let mut failed=Map::new();
    for(id,owner)in ids.into_iter().zip(owners){
        if shared_owner(c,actor,k,id)?!=owner{return Err(ApiError::Forbidden)}
        let result=restore_as(c,actor,owner,false,k,vec![id],agent)?;
        restored+=result["restored"].as_i64().unwrap_or(0);
        if let Some(errors)=result["failed"].as_object(){failed.extend(errors.clone());}
    }
    Ok(json!({"restored":restored,"failed":failed}))
}
fn counts(c:&Connection,o:i64,admin:bool)->ApiResult{
    let sql=SECTIONS.iter().map(|(k,_)|Ok(format!("SELECT '{k}',count(*) {}",selection(k,admin)?))).collect::<Result<Vec<_>,ApiError>>()?.join(" UNION ALL ");
    let mut s=c.prepare(&sql)?;let mut result=Map::new();
    for row in s.query_map([o],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?{let(k,n)=row?;result.insert(k,json!(n));}
    for(k,table)in [("shared-item","item"),("shared-store","store")]{result.insert(k.into(),json!(shared_count(c,o,table)?));}
    Ok(json!({"counts":result}))
}
fn listing(c:&Connection,o:i64,admin:bool,k:&str,page:u32,limit:u32)->ApiResult{
    let page=page.max(1);let limit=limit.clamp(1,100);
    if let Some(k)=shared_kind(k){return shared_listing(c,o,k,page,limit)}
    let from=selection(k,admin)?;
    let total=c.query_row(&format!("SELECT count(*) {from}"),[o],|r|r.get::<_,i64>(0))?;
    let sql=format!("SELECT x.id,{},CAST(x.deleted_at AS TEXT),strftime('%d.%m.%Y %H:%M',x.deleted_at) {from} ORDER BY x.deleted_at DESC,x.id DESC LIMIT {limit} OFFSET ?2",title(k));
    let mut s=c.prepare(&sql)?;
    let rows=s.query_map(params![o,i64::from(page-1)*i64::from(limit)],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,"deleted_at":r.get::<_,String>(2)?,"deleted_date":r.get::<_,Option<String>>(3)?})))?;
    let mut v=catalog::pagination(rows.collect::<rusqlite::Result<Vec<_>>>()?,page,limit,total);v["can_purge"]=json!(!matches!(k,"user"|"inventory"));Ok(v)
}
pub(crate) fn ids(v:&Value)->Result<Vec<i64>,ApiError>{
    let a=v["ids"].as_array().filter(|a|(1..=200).contains(&a.len())).ok_or_else(||bad("ids","Выберите от 1 до 200 записей"))?;
    let mut seen=BTreeSet::new();let mut out=Vec::new();
    for v in a{let n=v.as_i64().or_else(||v.as_str().and_then(|s|s.parse().ok())).filter(|n|*n>0).ok_or_else(||bad("ids","Некорректный ID"))?;if seen.insert(n){out.push(n)}}
    Ok(out)
}
fn entry(c:&Connection,o:i64,admin:bool,k:&str,id:i64)->Result<Option<String>,ApiError>{
    Ok(c.query_row(&format!("SELECT {} {} AND x.id=?2",title(k),selection(k,admin)?),params![o,id],|r|r.get(0)).optional()?)
}
fn exists(c:&Connection,q:&str,o:i64,id:i64)->Result<bool,ApiError>{Ok(c.query_row(q,params![o,id],|r|r.get(0))?)}
fn restore_guard(c:&Connection,o:i64,k:&str,id:i64)->Result<Option<&'static str>,ApiError>{
    // Restoring a deleted location must not shadow a live scanner target.
    if matches!(k,"store"|"item"){
        let field=if k=="store"{"store_id"}else{"item_id"};
        let mut stmt=c.prepare(&format!("SELECT code FROM code WHERE {field}=?1"))?;
        let codes=stmt.query_map([id],|r|r.get::<_,String>(0))?;
        for code in codes{
            let(a,b,d)=crate::candidates(&code?);
            let collision:bool=if k=="store"{
                c.query_row("SELECT EXISTS(SELECT 1 FROM code c JOIN item i ON i.id=c.item_id WHERE i.user_id=?1 AND i.deleted_at IS NULL AND c.code IN(?2,?3,?4)) OR EXISTS(SELECT 1 FROM code c JOIN store s ON s.id=c.store_id WHERE s.user_id=?1 AND s.deleted_at IS NULL AND c.code IN(?2,?3,?4))",params![o,a,b,d],|r|r.get(0))?
            }else{
                c.query_row("SELECT EXISTS(SELECT 1 FROM code c JOIN store s ON s.id=c.store_id WHERE s.user_id=?1 AND s.deleted_at IS NULL AND c.code IN(?2,?3,?4))",params![o,a,b,d],|r|r.get(0))?
            };
            if collision{return Ok(Some("Код уже используется действующим предметом или хранилищем"))}
        }
    }
    // Require active ancestors before restoring a child. Do not silently detach it.
    let q=match k{
        "store"=>"SELECT EXISTS(SELECT 1 FROM store x WHERE x.id=?2 AND (x.parent_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM store p WHERE p.id=x.parent_id AND p.user_id=?1 AND p.deleted_at IS NULL) OR x.warehouse_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM warehouse w WHERE w.id=x.warehouse_id AND w.user_id=?1 AND w.deleted_at IS NULL)))",
        "category"=>"SELECT EXISTS(SELECT 1 FROM category x WHERE x.id=?2 AND x.parent_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM category p WHERE p.id=x.parent_id AND p.user_id=?1 AND p.deleted_at IS NULL))",
        "dictionary-value"=>"SELECT EXISTS(SELECT 1 FROM dictionary_value x WHERE x.id=?2 AND NOT EXISTS(SELECT 1 FROM dictionary d WHERE d.id=x.dictionary_id AND d.user_id=?1 AND d.deleted_at IS NULL))",
        "item"=>"SELECT EXISTS(SELECT 1 FROM item x WHERE x.id=?2 AND x.store_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM store s WHERE s.id=x.store_id AND s.user_id=?1 AND s.deleted_at IS NULL))",
        _=>return Ok(None)
    };
    Ok(if exists(c,q,o,id)?{Some("Сначала восстановите родительскую запись")}else{None})
}
pub(crate) fn audit(c:&Connection,actor:i64,o:i64,k:&str,id:i64,title:&str,action:&str,agent:&str)->Result<(),ApiError>{
    let kind=k.replace('-',"_");
    c.execute("INSERT INTO audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?2,?3,?4,'127.0.0.1',?5,CURRENT_TIMESTAMP)",params![actor,o,format!("{kind}.{action}"),json!({"entity_type":kind,"entity_id":id,"snapshot":{"id":id,"title":title}}).to_string(),agent])?;Ok(())
}
fn restore(c:&Connection,o:i64,admin:bool,k:&str,ids:Vec<i64>,agent:&str)->ApiResult{
    if let Some(k)=shared_kind(k){return shared_restore(c,o,k,ids,agent)}
    restore_as(c,o,o,admin,k,ids,agent)
}
fn restore_as(c:&Connection,actor:i64,o:i64,admin:bool,k:&str,ids:Vec<i64>,agent:&str)->ApiResult{
    // Accounts must use the dedicated password-confirmed recovery endpoint.
    if k=="user"{return Err(ApiError::Forbidden)}
    let t=table(k)?;let scope=condition(k,admin);let mut restored=0;let mut failed=Map::new();
    // Restore selected ancestors before descendants even when the UI
    // returns their IDs in reverse order.
    let mut pending=ids;
    loop{
        let mut blocked=Vec::new();let mut progress=false;
        for id in pending{
            let Some(name)=entry(c,o,admin,k,id)?else{continue};
            if let Some(reason)=restore_guard(c,o,k,id)?{blocked.push((id,name,reason));continue}
            c.execute_batch("SAVEPOINT trash_row")?;
            match c.execute(&format!("UPDATE {t} AS x SET deleted_at=NULL,updated_at=CURRENT_TIMESTAMP WHERE x.id=?2 AND x.deleted_at IS NOT NULL AND {scope}"),params![o,id]){
                Ok(n)=>{if n>0{audit(c,actor,o,k,id,&name,"restored",agent)?;restored+=1;progress=true;}c.execute_batch("RELEASE trash_row")?;},
                Err(rusqlite::Error::SqliteFailure(e,_)) if e.code==rusqlite::ErrorCode::ConstraintViolation=>{
                    c.execute_batch("ROLLBACK TO trash_row; RELEASE trash_row")?;
                    failed.insert(name,json!("Название уже занято или нарушены связи"));
                }
                Err(e)=>return Err(e.into())
            }
        }
        if blocked.is_empty(){break}
        if !progress{
            for(_,name,reason) in blocked{failed.insert(name,json!(reason));}
            break
        }
        pending=blocked.into_iter().map(|(id,_,_)|id).collect();
    }
    Ok(json!({"restored":restored,"failed":failed}))
}
fn purge_guard(c:&Connection,o:i64,k:&str,id:i64)->Result<(),ApiError>{
    let reject=||bad("ids","Запись связана с действующими или чужими данными; сначала удалите связи");
    if matches!(k,"store"|"category"){
        let t=table(k)?;
        let q=format!("WITH RECURSIVE tree(id) AS (SELECT ?2 UNION SELECT s.id FROM {t} s JOIN tree t ON s.parent_id=t.id) SELECT EXISTS(SELECT 1 FROM {t} s JOIN tree t ON t.id=s.id WHERE s.user_id IS NOT ?1 OR s.deleted_at IS NULL)");
        if exists(c,&q,o,id)?{return Err(reject())}
        // Store/category descendants are explicitly checked before any cascade.
        let field=if k=="store"{"store_id"}else{"category_id"};
        let q=format!("WITH RECURSIVE tree(id) AS (SELECT ?2 UNION SELECT s.id FROM {t} s JOIN tree t ON s.parent_id=t.id) SELECT EXISTS(SELECT 1 FROM item i JOIN tree t ON t.id=i.{field} WHERE i.user_id IS NOT ?1 OR (?1=i.user_id AND '{k}'='store'))");
        if exists(c,&q,o,id)?{return Err(reject())}
    }
    let checks:&[&str]=match k{
        "warehouse"=>&["SELECT EXISTS(SELECT 1 FROM store WHERE (warehouse_id=?2 OR warehouse_root_id=?2) AND ?1>0)"],
        "vendor"=>&["SELECT EXISTS(SELECT 1 FROM item WHERE vendor_id=?2 AND user_id IS NOT ?1)"],
        "unit"=>&["SELECT EXISTS(SELECT 1 FROM property WHERE unit_id=?2 AND user_id IS NOT ?1)"],
        "property-group"=>&["SELECT EXISTS(SELECT 1 FROM property WHERE group_id=?2 AND user_id IS NOT ?1)"],
        "property"=>&[
            "SELECT EXISTS(SELECT 1 FROM item_property ip JOIN item i ON i.id=ip.item_id WHERE ip.property_id=?2 AND i.user_id IS NOT ?1)",
            "SELECT EXISTS(SELECT 1 FROM item_partial_property WHERE property_id=?2 AND ?1>0)",
            "SELECT EXISTS(SELECT 1 FROM item_partial_remaining WHERE property_id=?2 AND ?1>0)"],
        "dictionary"=>&[
            "SELECT EXISTS(SELECT 1 FROM property WHERE dictionary_id=?2 AND (user_id IS NOT ?1 OR deleted_at IS NULL))",
            "SELECT EXISTS(SELECT 1 FROM dictionary_value WHERE dictionary_id=?2 AND deleted_at IS NULL AND ?1>0)",
            "SELECT EXISTS(SELECT 1 FROM item_property ip JOIN item i ON i.id=ip.item_id JOIN dictionary_value dv ON dv.id=ip.dictionary_value_id WHERE dv.dictionary_id=?2 AND i.user_id IS NOT ?1)"],
        "dictionary-value"=>&["SELECT EXISTS(SELECT 1 FROM item_property ip JOIN item i ON i.id=ip.item_id WHERE ip.dictionary_value_id=?2 AND i.user_id IS NOT ?1)"],
        "label-preset"=>&["SELECT EXISTS(SELECT 1 FROM label_list WHERE label_preset_id=?2 AND user_id IS NOT ?1)"],
        "label-list"=>&["SELECT EXISTS(SELECT 1 FROM code WHERE label_list_id=?2 AND user_id IS NOT ?1)"],
        "item"=>&["SELECT EXISTS(SELECT 1 FROM code WHERE item_id=?2 AND user_id IS NOT ?1)",
            "SELECT EXISTS(SELECT 1 FROM stock_operation_item WHERE item_id=?2 AND owner_id IS NOT ?1)",
            "SELECT EXISTS(SELECT 1 FROM label_list_m2m_item m JOIN label_list l ON l.id=m.label_list_id WHERE m.item_id=?2 AND l.user_id IS NOT ?1)"],
        _=>&[]
    };
    for q in checks{if exists(c,q,o,id)?{return Err(reject())}}
    if k=="store"{
        for q in [
            "WITH RECURSIVE tree(id) AS(SELECT ?2 UNION SELECT s.id FROM store s JOIN tree t ON s.parent_id=t.id) SELECT EXISTS(SELECT 1 FROM code c JOIN tree t ON t.id=c.store_id WHERE c.user_id IS NOT ?1)",
            "WITH RECURSIVE tree(id) AS(SELECT ?2 UNION SELECT s.id FROM store s JOIN tree t ON s.parent_id=t.id) SELECT EXISTS(SELECT 1 FROM label_list_m2m_store m JOIN tree t ON t.id=m.store_id JOIN label_list l ON l.id=m.label_list_id WHERE l.user_id IS NOT ?1)"
        ]{if exists(c,q,o,id)?{return Err(reject())}}
    }
    Ok(())
}
fn purge(c:&Connection,o:i64,k:&str,ids:Vec<i64>,agent:&str)->ApiResult{
    if shared_kind(k).is_some(){return Err(ApiError::Forbidden)}
    let t=table(k)?;if matches!(k,"user"|"inventory"){return Err(ApiError::Forbidden)}
    // Never rely on cascades when an imported schema has disabled FK checks.
    if !c.query_row("PRAGMA foreign_keys",[],|r|r.get::<_,bool>(0))?{return Err(bad("ids","Окончательное удаление требует проверки внешних ключей"))}
    let mut titles=Vec::new();
    for id in ids{
        let Some(name)=entry(c,o,false,k,id)?else{continue};purge_guard(c,o,k,id)?;
        match k{
            "warehouse"=>{c.execute("UPDATE store SET warehouse_root_id=NULL WHERE warehouse_root_id=?1",[id])?;c.execute("DELETE FROM access_grant WHERE entity_type='warehouse' AND entity_id=?1",[id])?;},
            "label-list"=>{c.execute("UPDATE code SET label_list_id=NULL WHERE label_list_id=?1",[id])?;},
            "item"=>{c.execute("UPDATE code SET item_id=NULL WHERE item_id=?1 AND label_list_id IS NOT NULL",[id])?;},
            "store"=>{c.execute("WITH RECURSIVE tree(id) AS(SELECT ?1 UNION SELECT s.id FROM store s JOIN tree t ON s.parent_id=t.id) UPDATE code SET store_id=NULL WHERE label_list_id IS NOT NULL AND store_id IN(SELECT id FROM tree)",[id])?;},
            _=>{}
        }
        let n=c.execute(&format!("DELETE FROM {t} AS x WHERE x.id=?2 AND x.deleted_at IS NOT NULL AND {}",condition(k,false)),params![o,id])?;
        if n>0{audit(c,o,o,k,id,&name,"purged",agent)?;titles.push(name)}
    }
    Ok(json!({"purged":titles.len(),"titles":titles}))
}
fn admin(a:&App,r:&Option<Extension<Runtime>>)->bool{r.as_ref().is_some_and(|r|r.0.is_admin(a.owner))}
#[derive(Deserialize)]struct Page{page:Option<u32>,per_page:Option<u32>}
async fn get_counts(Scoped(a):Scoped,r:Option<Extension<Runtime>>)->Result<Json<Value>,ApiError>{let admin=admin(&a,&r);a.read(move|c,o|counts(c,o,admin)).await}
async fn list(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(k):Path<String>,Query(p):Query<Page>)->Result<Json<Value>,ApiError>{let admin=admin(&a,&r);a.read(move|c,o|listing(c,o,admin,&k,p.page.unwrap_or(1),p.per_page.unwrap_or(10))).await}
async fn restore_api(Scoped(a):Scoped,r:Option<Extension<Runtime>>,Path(k):Path<String>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>,ApiError>{
    let admin=admin(&a,&r);let ids=ids(&v)?;let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|restore(c,o,admin,&k,ids,&agent)).await?))
}
async fn purge_api(Scoped(a):Scoped,Path(k):Path<String>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>,ApiError>{
    let ids=ids(&v)?;let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|purge(c,o,&k,ids,&agent)).await?))
}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/trash/counts",get(get_counts)).route("/trash/{section}",get(list)).route("/trash/{section}/restore",post(restore_api)).route("/trash/{section}/purge",post(purge_api))
}
#[cfg(test)]
#[path="tests/trash.rs"]
mod tests;
