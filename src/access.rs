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
      AND (g.parent_grant_id IS NULL OR EXISTS(SELECT 1 FROM access_grant p JOIN "user" d ON d.id=p.user_id AND d.deleted_at IS NULL AND d.blocked_at IS NULL WHERE p.id=g.parent_grant_id AND p.parent_grant_id IS NULL AND p.owner_id=g.owner_id AND p.entity_id=g.entity_id AND p.entity_type=g.entity_type AND p.user_id<>g.user_id AND p.user_id<>g.owner_id AND EXISTS(SELECT 1 FROM json_each(p.rights) WHERE value='manage_access') AND EXISTS(SELECT 1 FROM json_each(p.rights) WHERE value='view') AND NOT EXISTS(SELECT 1 FROM json_each(g.rights) q WHERE q.value='manage_access' OR NOT EXISTS(SELECT 1 FROM json_each(p.rights) pr WHERE pr.value=q.value))))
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
pub(crate) const STOCK_RIGHTS:[&str;4]=["replenish","writeoff","correct","return"];
pub(crate) fn stock_flags(v:&mut Value,flags:[bool;4]){
    for (right,allowed) in STOCK_RIGHTS.into_iter().zip(flags){
        v[format!("can_{right}")]=json!(allowed);
    }
    // Compatibility flag: some stock operation is permitted, not all.
    v["can_stock"]=json!(flags.into_iter().any(|b|b));
}
pub(crate) fn authorize(c:&Connection,actor:i64,kind:&str,id:i64,right:&str)->Result<i64,ApiError>{
    let actual=owner(c,actor,kind,id)?;
    if actual==actor||right=="view"{return Ok(actual)}
    if !matches!(right,"create"|"delete"|"modify"|"catalog"|"move")&&!STOCK_RIGHTS.contains(&right){return Err(ApiError::Forbidden)}
    let tree=TREE.replace("AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='view')",
        "AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='view') AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value=?3 OR (value='edit' AND ?3 IN ('replenish','writeoff','correct','return')))");
    let q=format!("{tree} SELECT EXISTS(SELECT 1 FROM {kind} e WHERE e.id=?2 AND {})",predicate(kind,"e"));
    if c.query_row(&q,params![actor,id,right],|r|r.get::<_,bool>(0))?{Ok(actual)}else{Err(ApiError::Forbidden)}
}
pub(crate) fn readonly(v:&mut Value){
    v["rights"]=json!(["view"]);v["is_owner"]=json!(false);v["can_create"]=json!(false);v["can_edit"]=json!(false);v["can_delete"]=json!(false);v["can_catalog"]=json!(false);v["can_move"]=json!(false);
    stock_flags(v,[false;4]);
}
pub(crate) fn capabilities(c:&Connection,actor:i64,kind:&str,id:i64,v:&mut Value){
    readonly(v);
    if authorize(c,actor,kind,id,"delete").is_ok(){v["rights"]=json!(["view","delete"]);v["can_delete"]=json!(true);}
    if authorize(c,actor,kind,id,"modify").is_ok(){
        v["can_edit"]=json!(true);v["rights"].as_array_mut().unwrap().push(json!("modify"));
    }
    if authorize(c,actor,kind,id,"catalog").is_ok(){v["can_catalog"]=json!(true);v["rights"].as_array_mut().unwrap().push(json!("catalog"));}
    else{v["can_catalog"]=json!(false);}
    if authorize(c,actor,kind,id,"move").is_ok(){v["can_move"]=json!(true);v["rights"].as_array_mut().unwrap().push(json!("move"));}
    let flags=STOCK_RIGHTS.map(|right|authorize(c,actor,kind,id,right).is_ok());
    stock_flags(v,flags);
    for (right,allowed) in STOCK_RIGHTS.into_iter().zip(flags){
        if allowed{v["rights"].as_array_mut().unwrap().push(json!(right));}
    }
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
pub(crate) fn movement_only(kind:&str,body:&Value)->bool{
    let keys=match kind{"item"=>&["store_id"][..],"store"=>&["parent_id","warehouse_id"][..],_=>return false};
    body.as_object().is_some_and(|m|!m.is_empty()&&m.keys().all(|k|keys.contains(&k.as_str())))
}
pub(crate) fn rename(c:&Connection,actor:i64,kind:&str,id:i64,body:&Value,agent:&str)->ApiResult{
    let o=authorize(c,actor,kind,id,if movement_only(kind,body){"move"}else{"modify"})?;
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
        if parent!=before["parent_id"].as_i64()||warehouse!=before["warehouse_id"].as_i64(){
            authorize(c,actor,kind,id,"move")?;
            let(k,dest)=store_destination(parent,warehouse)?;
            if authorize(c,actor,k,dest,"move")?!=o{return Err(ApiError::Forbidden)}
            if !movement_only(kind,body){authorize(c,actor,k,dest,"modify")?;}
        }
        return crate::entities::save_owned(c,actor,o,"store",Some(id),body.clone(),agent);
    }
    let mut codes_changed=false;
    if kind=="warehouse"{
        if c.query_row("SELECT EXISTS(SELECT 1 FROM warehouse WHERE user_id=?1 AND title=?2 AND id<>?3 AND deleted_at IS NULL)",params![o,title,id],|r|r.get::<_,bool>(0))?{return Err(bad("title","Такое название уже существует"))}
        c.execute("UPDATE warehouse SET title=?1,updated_at=CURRENT_TIMESTAMP WHERE id=?2 AND user_id=?3 AND deleted_at IS NULL",params![title,id,o])?;
    }else if kind=="item"{
        let store=if let Some(v)=body.get("store_id"){
            let dest=crate::item_write::number(v,"store_id",1)?.ok_or(ApiError::Forbidden)?;
            if Some(dest)!=before["store_id"].as_i64(){
                authorize(c,actor,kind,id,"move")?;
                if authorize(c,actor,"store",dest,"move")?!=o{return Err(ApiError::Forbidden)}
                if !movement_only(kind,body){authorize(c,actor,"store",dest,"modify")?;}
                if before["release_code_on_writeoff"]==true&&(body.get("code").is_some()||body.get("codes").is_some()){authorize(c,actor,"store",dest,"correct")?;}
            }
            Some(dest)
        }else{before["store_id"].as_i64()};
        c.execute("UPDATE item SET title=?1,title_print=?2,store_id=?3,updated_at=CURRENT_TIMESTAMP WHERE id=?4 AND user_id=?5 AND deleted_at IS NULL",params![title,print,store,id,o])?;
        if body.get("codes").is_some()||body.get("code").is_some(){
            let coded=before["release_code_on_writeoff"]==true;
            if coded{authorize(c,actor,"item",id,"correct")?;}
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
// Catalog access is explicitly granted; existing view/create/modify grants
// do not silently acquire access to the owner's whole reference catalog.
pub(crate) fn catalog_update(body:&Value)->bool{
    ["category_id","vendor_id","properties","partial_properties","partial_norms","partial_actual","release_code_on_writeoff"].iter().any(|k|body.get(*k).is_some())
}
pub(crate) fn catalog_update_fields(body:&Value)->Result<(),ApiError>{
    let allowed=["title","title_print","store_id","category_id","vendor_id","codes","code","properties","partial_properties","partial_norms","partial_actual","release_code_on_writeoff","quantity","images"];
    if body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?.keys().any(|k|!allowed.contains(&k.as_str())){return Err(bad("payload","Недопустимое поле"))}
    Ok(())
}
pub(crate) fn needs_stock(body:&Value,before:&Value)->bool{
    body.get("quantity").is_some()||body.get("release_code_on_writeoff").is_some()||
    ["partial_properties","partial_norms","partial_actual"].iter().any(|k|body.get(*k).is_some())||
    (before["partial_writeoff"]==true&&body.get("properties").is_some())||
    (before["release_code_on_writeoff"]==true&&(body.get("codes").is_some()||body.get("code").is_some()))
}
pub(crate) fn catalog_update_owner(c:&Connection,actor:i64,id:i64,body:&Value)->Result<i64,ApiError>{
    catalog_update_fields(body)?;
    let o=authorize(c,actor,"item",id,"modify")?;
    authorize(c,actor,"item",id,"catalog")?;
    let before=crate::payload(c,o,"item",id)?;
    let dest=if let Some(v)=body.get("store_id"){
        let dest=crate::item_write::number(v,"store_id",1)?.ok_or(ApiError::Forbidden)?;
        if Some(dest)!=before["store_id"].as_i64(){
            authorize(c,actor,"item",id,"move")?;
            if authorize(c,actor,"store",dest,"move")?!=o{return Err(ApiError::Forbidden)}
            authorize(c,actor,"store",dest,"modify")?;
        }
        authorize(c,actor,"store",dest,"catalog")?;dest
    }else{before["store_id"].as_i64().ok_or(ApiError::Forbidden)?};
    if needs_stock(body,&before){authorize(c,actor,"item",id,"correct")?;authorize(c,actor,"store",dest,"correct")?;}
    Ok(o)
}
pub(crate) fn sanitize_catalog(kind:&str,mut rows:Vec<Value>)->Vec<Value>{
    // Definitions only: no inventory totals, descriptions of unrelated
    // goods, category images, vendor logos or usage counts.
    let allowed:&[&str]=match kind{
        "category"=>&["id","user_id","title","parent_id","parent","created_at","updated_at"],
        "vendor"=>&["id","user_id","title","created_at","updated_at"],
        "property"=>&["id","user_id","title","type","type_label","group_id","unit_id","dictionary_id","unit","group","dictionary","created_at","updated_at"],
        "dictionary"=>&["id","user_id","title","values","values_count","created_at","updated_at"],
        _=>&[]
    };
    for row in &mut rows{if let Some(m)=row.as_object_mut(){m.retain(|k,_|allowed.contains(&k.as_str()));}}
    rows
}
pub(crate) fn catalog_choices(c:&Connection,actor:i64,id:i64)->ApiResult{
    let o=authorize(c,actor,"store",id,"catalog")?;
    let mut result=json!({});
    for(kind,key)in [("category","categories"),("vendor","vendors"),("property","properties"),("dictionary","dictionaries")]{
        result[key]=json!(sanitize_catalog(kind,crate::catalog::records(c,o,kind)?));
    }
    Ok(json!({"data":result}))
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
const GRANTS:&str=r#"SELECT json_object('id',g.id,'parent_grant_id',g.parent_grant_id,'entity_type',g.entity_type,'entity_id',g.entity_id,'warehouse',json_object('id',w.id,'title',w.title),'user',json_object('id',u.id,'name',u.name,'email',u.email),'rights',json(g.rights),'created_at',CAST(g.created_at AS TEXT),'updated_at',CAST(g.updated_at AS TEXT)) FROM access_grant g JOIN warehouse w ON w.id=g.entity_id AND w.user_id=g.owner_id AND w.deleted_at IS NULL JOIN "user" u ON u.id=g.user_id AND u.deleted_at IS NULL WHERE g.owner_id=?1 AND g.entity_type='warehouse'"#;
fn grant(c:&Connection,o:i64,id:i64)->ApiResult{
    let v=c.query_row(&format!("{GRANTS} AND g.id=?2"),params![o,id],|r|r.get::<_,String>(0)).optional()?.map(parse_json).transpose()?.ok_or(ApiError::Missing)?;
    canonical_grant(v)
}
fn listing(c:&Connection,o:i64,wh:Option<i64>)->ApiResult{
    if let Some(id)=wh{crate::item_write::reference(c,o,"warehouse",Some(id))?;}
    let mut s=c.prepare(&format!("{GRANTS} AND (?2 IS NULL OR g.entity_id=?2) ORDER BY g.id"))?;
    let rows=s.query_map(params![o,wh],|r|r.get::<_,String>(0))?;
    Ok(json!({"data":rows.map(|r|canonical_grant(parse_json(r?)?)).collect::<Result<Vec<_>,ApiError>>()?}))
}
// Only effective incoming grants: same active warehouse/owner checks as TREE.
fn incoming(c:&Connection,actor:i64)->ApiResult{
    let mut stmt=c.prepare(r#"SELECT json_object('id',g.id,'parent_grant_id',g.parent_grant_id,'warehouse',json_object('id',w.id,'title',w.title),'owner',json_object('id',u.id,'name',u.name),'rights',json(g.rights),'created_at',CAST(g.created_at AS TEXT),'updated_at',CAST(g.updated_at AS TEXT)) FROM access_grant g JOIN warehouse w ON w.id=g.entity_id AND w.user_id=g.owner_id AND w.deleted_at IS NULL JOIN "user" u ON u.id=g.owner_id AND u.deleted_at IS NULL WHERE g.user_id=?1 AND g.owner_id<>?1 AND g.entity_type='warehouse' AND (g.parent_grant_id IS NULL OR EXISTS(SELECT 1 FROM access_grant p JOIN "user" d ON d.id=p.user_id AND d.deleted_at IS NULL AND d.blocked_at IS NULL WHERE p.id=g.parent_grant_id AND p.parent_grant_id IS NULL AND p.owner_id=g.owner_id AND p.entity_id=g.entity_id AND p.entity_type=g.entity_type AND p.user_id<>g.user_id AND p.user_id<>g.owner_id AND EXISTS(SELECT 1 FROM json_each(p.rights) WHERE value='manage_access') AND EXISTS(SELECT 1 FROM json_each(p.rights) WHERE value='view') AND NOT EXISTS(SELECT 1 FROM json_each(g.rights) q WHERE q.value='manage_access' OR NOT EXISTS(SELECT 1 FROM json_each(p.rights) pr WHERE pr.value=q.value)))) AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='view') ORDER BY w.title,g.id"#)?;
    let rows=stmt.query_map([actor],|r|r.get::<_,String>(0))?;
    Ok(json!({"data":rows.map(|r|canonical_grant(parse_json(r?)?)).collect::<Result<Vec<_>,ApiError>>()?}))
}
#[derive(serde::Deserialize)]
pub(crate) struct HistoryQuery{pub(crate) page:Option<u32>,pub(crate) per_page:Option<u32>}
pub(crate) fn history_row(mut v:Value)->ApiResult{
    if v["rights"].is_array(){v=canonical_grant(v)?;}
    Ok(v)
}
fn history(c:&Connection,actor:i64,page:u32,limit:u32)->ApiResult{
    let page=page.max(1);let limit=limit.clamp(1,100);
    // Only access-specific projected fields; never return arbitrary audit JSON.
    let scope=r#"a.action IN('access_grant.created','access_grant.updated','access_grant.deleted') AND (a.owner_id=?1 OR a.actor_id=?1 OR CAST(a.payload->>'$.snapshot.user.id' AS TEXT)=CAST(?1 AS TEXT))"#;
    let total:i64=c.query_row(&format!("SELECT count(*) FROM audit_log a WHERE {scope}"),[actor],|r|r.get(0))?;
    let sql=format!(r#"SELECT json_object('id',a.id,'action',a.action,'grant_id',COALESCE(a.payload->>'entity_id',a.access_grant_id),'owner',o.name,'actor',u.name,'warehouse',a.payload->>'$.snapshot.warehouse.title','recipient',a.payload->>'$.snapshot.user.name','rights',json(a.payload->'$.snapshot.rights'),'reason',a.payload->>'reason','created_at',CAST(a.created_at AS TEXT)) FROM audit_log a LEFT JOIN "user" o ON o.id=a.owner_id LEFT JOIN "user" u ON u.id=a.actor_id WHERE {scope} ORDER BY a.id DESC LIMIT {limit} OFFSET ?2"#);
    let mut stmt=c.prepare(&sql)?;
    let rows=stmt.query_map(params![actor,i64::from(page-1)*i64::from(limit)],|r|r.get::<_,String>(0))?;
    let data=rows.map(|r|history_row(parse_json(r?)?)).collect::<Result<Vec<_>,ApiError>>()?;
    Ok(crate::catalog::pagination(data,page,limit,total))
}
async fn history_list(Scoped(a):Scoped,axum::extract::Query(p):axum::extract::Query<HistoryQuery>)->Result<Json<Value>,ApiError>{a.read(move|c,o|history(c,o,p.page.unwrap_or(1),p.per_page.unwrap_or(10))).await}
async fn incoming_list(Scoped(a):Scoped)->Result<Json<Value>,ApiError>{a.read(|c,o|incoming(c,o)).await}
pub(crate) const RIGHTS:[&str;13]=["view","create","modify","move","catalog","replenish","writeoff","correct","return","delete","restore","labels","manage_access"];
// Stored pre-release grants/backups may contain edit (stock only). Normalize
// at the read boundary; the current API never emits or accepts that token.
pub(crate) fn canonical_grant(mut v:Value)->ApiResult{
    let a=v["rights"].as_array().ok_or(ApiError::Internal)?;
    let legacy=a.iter().any(|x|x.as_str()==Some("edit"));
    v["rights"]=json!(RIGHTS.into_iter().filter(|r|a.iter().any(|x|x.as_str()==Some(*r))||(legacy&&STOCK_RIGHTS.contains(r))).collect::<Vec<_>>());
    Ok(v)
}
pub(crate) fn rights(v:&Value)->Result<String,ApiError>{
    let a=v.as_array().filter(|a|!a.is_empty()&&a.len()<=RIGHTS.len()).ok_or_else(||bad("rights","Выберите права доступа"))?;
    if !a.iter().any(|x|x.as_str()==Some("view"))||a.iter().any(|x|!x.as_str().is_some_and(|s|RIGHTS.contains(&s))){return Err(bad("rights","Неизвестное право доступа или отсутствует просмотр"))}
    Ok(json!(RIGHTS.into_iter().filter(|r|a.iter().any(|x|x.as_str()==Some(*r))).collect::<Vec<_>>()).to_string())
}
// One-level delegation; no second-level delegation and no editing direct grants.
pub(crate) fn delegation_rights(request:&Value,parent:&Value)->Result<String,ApiError>{
    let s=rights(request)?;
    let granted=parent.as_array().ok_or(ApiError::Forbidden)?;
    if !granted.iter().any(|v|v=="manage_access")||!granted.iter().any(|v|v=="view"){return Err(ApiError::Forbidden)}
    if request.as_array().ok_or(ApiError::Forbidden)?.iter().any(|v|v=="manage_access"||!granted.contains(v)){return Err(ApiError::Forbidden)}
    Ok(s)
}
fn delegate(c:&Connection,actor:i64,parent:i64,v:Value,agent:&str)->ApiResult{
    let (o,warehouse,raw):(i64,i64,String)=c.query_row("SELECT g.owner_id,g.entity_id,g.rights FROM access_grant g JOIN warehouse w ON w.id=g.entity_id AND w.user_id=g.owner_id AND w.deleted_at IS NULL JOIN \"user\" u ON u.id=g.owner_id AND u.deleted_at IS NULL WHERE g.id=?1 AND g.user_id=?2 AND g.parent_grant_id IS NULL AND g.entity_type='warehouse'",params![parent,actor],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(ApiError::Forbidden)?;
    auth::active(c,actor)?;
    let user=crate::item_write::number(&v["user_id"],"user_id",1)?.filter(|u|*u!=o&&*u!=actor).ok_or(ApiError::Forbidden)?;
    auth::active(c,user)?;
    let rights=delegation_rights(&v["rights"],&parse_json(raw)?)?;
    if c.query_row("SELECT EXISTS(SELECT 1 FROM access_grant WHERE owner_id=?1 AND entity_type='warehouse' AND entity_id=?2 AND user_id=?3)",params![o,warehouse,user],|r|r.get::<_,bool>(0))?{return Err(bad("user_id","Доступ уже выдан"))}
    c.execute("INSERT INTO access_grant(owner_id,user_id,entity_type,entity_id,rights,parent_grant_id,created_at,updated_at) VALUES(?1,?2,'warehouse',?3,?4,?5,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,user,warehouse,rights,parent])?;
    let id=c.last_insert_rowid();let after=grant(c,o,id)?;
    writes::audit_as(c,"access_grant",actor,o,id,"created",json!({"snapshot":after}),agent)?;
    Ok(json!({"data":after}))
}
fn revoke_delegate(c:&Connection,actor:i64,id:i64,agent:&str)->ApiResult{
    let o:i64=c.query_row("SELECT g.owner_id FROM access_grant g JOIN access_grant p ON p.id=g.parent_grant_id WHERE g.id=?1 AND p.user_id=?2 AND p.parent_grant_id IS NULL",params![id,actor],|r|r.get(0)).optional()?.ok_or(ApiError::Forbidden)?;
    let v=grant(c,o,id)?;
    c.execute("INSERT INTO audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?2,'access_grant.deleted',?3,'127.0.0.1',?4,CURRENT_TIMESTAMP)",params![actor,o,json!({"entity_type":"access_grant","entity_id":id,"snapshot":v}).to_string(),agent])?;
    c.execute("DELETE FROM access_grant WHERE id=?1 AND owner_id=?2",params![id,o])?;
    Ok(Value::Null)
}
fn delegated(c:&Connection,actor:i64)->ApiResult{
    let sql=GRANTS.replace("WHERE g.owner_id=?1","WHERE EXISTS(SELECT 1 FROM access_grant p WHERE p.id=g.parent_grant_id AND p.user_id=?1 AND p.parent_grant_id IS NULL)");
    let mut stmt=c.prepare(&format!("{sql} ORDER BY g.id"))?;
    let rows=stmt.query_map([actor],|r|r.get::<_,String>(0))?;
    Ok(json!({"data":rows.map(|r|canonical_grant(parse_json(r?)?)).collect::<Result<Vec<_>,ApiError>>()?}))
}
async fn delegate_apply(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap,Json(v):Json<Value>)->Result<(StatusCode,Json<Value>),ApiError>{let agent=auth::agent(&h);Ok((StatusCode::CREATED,Json(writes::run(a,move|c,o|delegate(c,o,id,v,&agent)).await?)))}
async fn delegate_revoke(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap)->Result<StatusCode,ApiError>{let agent=auth::agent(&h);writes::run(a,move|c,o|revoke_delegate(c,o,id,&agent)).await?;Ok(StatusCode::NO_CONTENT)}
async fn delegated_list(Scoped(a):Scoped)->Result<Json<Value>,ApiError>{a.read(|c,o|delegated(c,o)).await}
// Preserve a minimal immutable snapshot for dependent revocations, including
// recipients who were subsequently deleted. Do not copy email or credentials.
fn revoke_children(c:&Connection,o:i64,parent:i64,next:Option<&str>,agent:&str)->ApiResult{
    let mut stmt=c.prepare(r#"SELECT json_object('id',g.id,'parent_grant_id',g.parent_grant_id,'warehouse',json_object('id',g.entity_id,'title',w.title),'user',json_object('id',g.user_id,'name',u.name),'rights',json(g.rights)) FROM access_grant g LEFT JOIN warehouse w ON w.id=g.entity_id LEFT JOIN "user" u ON u.id=g.user_id WHERE g.owner_id=?1 AND g.parent_grant_id=?2 AND (?3 IS NULL OR NOT EXISTS(SELECT 1 FROM json_each(?3) WHERE value='manage_access') OR EXISTS(SELECT 1 FROM json_each(g.rights) q WHERE NOT EXISTS(SELECT 1 FROM json_each(?3) p WHERE p.value=q.value)))"#)?;
    let rows=stmt.query_map(params![o,parent,next],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    for raw in rows{
        let v=parse_json(raw)?;let id=v["id"].as_i64().ok_or(ApiError::Internal)?;
        let payload=json!({"entity_type":"access_grant","entity_id":id,"snapshot":v,"reason":"parent_revoked"});
        c.execute("INSERT INTO audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?1,'access_grant.deleted',?2,'127.0.0.1',?3,CURRENT_TIMESTAMP)",params![o,payload.to_string(),agent])?;
        c.execute("DELETE FROM access_grant WHERE id=?1 AND owner_id=?2",params![id,o])?;
    }
    Ok(Value::Null)
}
fn save(c:&Connection,o:i64,id:Option<i64>,v:Value,agent:&str)->ApiResult{
    let rights=rights(&v["rights"])?;
    let before=if let Some(id)=id{grant(c,o,id)?}else{Value::Null};
    let id=if let Some(id)=id{
        if !before["parent_grant_id"].is_null(){return Err(bad("rights","Отзовите делегированное разрешение и выдайте прямое"))}
        c.execute("UPDATE access_grant SET rights=?1,updated_at=CURRENT_TIMESTAMP WHERE owner_id=?2 AND id=?3",params![rights,o,id])?;
        // Never allow a revoked capability to reappear via later expansion.
        revoke_children(c,o,id,Some(&rights),agent)?;id
    }else{
        let warehouse=crate::item_write::number(&v["warehouse_id"],"warehouse_id",1)?.ok_or_else(||bad("warehouse_id","Выберите склад"))?;
        let user=crate::item_write::number(&v["user_id"],"user_id",1)?.filter(|u|*u!=o).ok_or_else(||bad("user_id","Выберите другого пользователя"))?;
        crate::item_write::reference(c,o,"warehouse",Some(warehouse))?;auth::active(c,user)?;
        if c.query_row("SELECT EXISTS(SELECT 1 FROM access_grant WHERE owner_id=?1 AND entity_type='warehouse' AND entity_id=?2 AND user_id=?3)",params![o,warehouse,user],|r|r.get::<_,bool>(0))?{return Err(bad("user_id","Доступ уже выдан"))}
        c.execute("INSERT INTO access_grant(owner_id,user_id,entity_type,entity_id,rights,created_at,updated_at) VALUES(?1,?2,'warehouse',?3,?4,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,user,warehouse,rights])?;c.last_insert_rowid()
    };
    let after=grant(c,o,id)?;
    writes::audit(c,"access_grant",o,id,if before.is_null(){"created"}else{"updated"},if before.is_null(){json!({"snapshot":after})}else{json!({"changes":writes::changes(&before,&after),"snapshot":after})},agent)?;
    Ok(json!({"data":after}))
}
fn remove(c:&Connection,o:i64,id:i64,agent:&str)->ApiResult{
    let v=grant(c,o,id)?;
    // No FK to a deleted grant in the audit row.
    c.execute("INSERT INTO audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?1,'access_grant.deleted',?2,'127.0.0.1',?3,CURRENT_TIMESTAMP)",params![o,json!({"entity_type":"access_grant","entity_id":id,"snapshot":v}).to_string(),agent])?;
    revoke_children(c,o,id,None,agent)?;
    c.execute("DELETE FROM access_grant WHERE id=?1 AND owner_id=?2",params![id,o])?;Ok(Value::Null)
}
async fn choices(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,o|catalog_choices(c,o,id)).await}
async fn list(Scoped(a):Scoped)->Result<Json<Value>,ApiError>{a.read(|c,o|listing(c,o,None)).await}
async fn warehouse(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,o|listing(c,o,Some(id))).await}
async fn create(Scoped(a):Scoped,h:HeaderMap,Json(v):Json<Value>)->Result<(StatusCode,Json<Value>),ApiError>{let agent=auth::agent(&h);Ok((StatusCode::CREATED,Json(writes::run(a,move|c,o|save(c,o,None,v,&agent)).await?)))}
async fn update(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>,ApiError>{let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|save(c,o,Some(id),v,&agent)).await?))}
async fn delete(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap)->Result<StatusCode,ApiError>{let agent=auth::agent(&h);writes::run(a,move|c,o|remove(c,o,id,&agent)).await?;Ok(StatusCode::NO_CONTENT)}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/access",get(list).post(create)).route("/access/incoming",get(incoming_list)).route("/access/delegated",get(delegated_list)).route("/access/history",get(history_list)).route("/access/delegate/{id}",axum::routing::post(delegate_apply).delete(delegate_revoke)).route("/access/warehouse/{id}",get(warehouse)).route("/access/catalog/{id}",get(choices)).route("/access/{id}",put(update).delete(delete))
}
#[cfg(test)]
#[path="tests/access.rs"]
mod tests;
