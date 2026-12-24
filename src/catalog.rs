//! API for the original Nuxt client. Every query is owner-scoped.
use super::{App, ApiError, ApiResult, parse_json, media, properties, auth, writes};
use axum::{extract::{Path, Query, State}, routing::get, Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn one(c: &Connection, sql: &str, owner: i64, id: i64) -> Result<Option<Value>, ApiError> {
    c.query_row(sql, params![owner,id], |r| r.get::<_,String>(0))
        .optional()?.map(parse_json).transpose()
}
fn many(c: &Connection, sql: &str, owner: i64) -> Result<Vec<Value>, ApiError> {
    let mut s=c.prepare(sql)?;
    let rows=s.query_map([owner], |r| r.get::<_,String>(0))?;
    rows.map(|r| parse_json(r?)).collect()
}
pub(crate) fn user(c:&Connection,owner:i64)->ApiResult{crate::users::profile(c,owner)}

async fn session(State(a):State<App>,runtime:Option<axum::Extension<crate::system::Runtime>>) -> Result<Json<Value>,ApiError> {
    if a.owner==0 {return Ok(Json(json!({"single_user_mode":false,"read_only":false,"catalog_write":true,"stock_write":true,"admin_available":false,"thumbnails_available":true,"thumbnail_prefix":"/files/images/src/thumb"})))}
    let admin_available=runtime.is_some_and(|r|r.0.is_admin(a.owner));
    a.read(move|c,o| Ok(json!({"single_user_mode":true,"user":user(c,o)?,"read_only":false,"catalog_write":true,"stock_write":true,"admin_available":admin_available,"thumbnails_available":true,"thumbnail_prefix":"/files/images/src/thumb"}))).await
}

const STORES: &str = "SELECT json_object('id',id,'user_id',user_id,'title',title,'title_print',title_print,'parent_id',parent_id,'warehouse_id',warehouse_id,'warehouse_root_id',warehouse_root_id,'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT),'deleted_at',CAST(deleted_at AS TEXT)) FROM store WHERE user_id=?1 ORDER BY id";
const WAREHOUSES: &str = "SELECT json_object('id',id,'user_id',user_id,'title',title,'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT),'deleted_at',CAST(deleted_at AS TEXT)) FROM warehouse WHERE user_id=?1 ORDER BY id";
// UNION deduplicates ancestor/category pairs, including cycles in imported data.
const CATEGORIES: &str = "WITH RECURSIVE tree(root_id,id) AS (
    SELECT id,id FROM category WHERE user_id=?1 AND deleted_at IS NULL
    UNION
    SELECT t.root_id,x.id FROM tree t JOIN category x ON x.parent_id=t.id WHERE x.user_id=?1 AND x.deleted_at IS NULL
), totals AS (
    SELECT t.root_id,count(DISTINCT i.id) AS n FROM tree t JOIN item i ON i.category_id=t.id WHERE i.user_id=?1 AND i.deleted_at IS NULL GROUP BY t.root_id
) SELECT json_object('id',x.id,'user_id',x.user_id,'title',x.title,'parent_id',x.parent_id,'created_at',CAST(x.created_at AS TEXT),'updated_at',CAST(x.updated_at AS TEXT),'items_count',(SELECT count(*) FROM item i WHERE i.user_id=x.user_id AND i.category_id=x.id AND i.deleted_at IS NULL),'items_total',COALESCE((SELECT n FROM totals WHERE root_id=x.id),0),'parent',(SELECT json_object('id',p.id,'title',p.title,'deleted',json(CASE WHEN p.deleted_at IS NULL THEN 'false' ELSE 'true' END)) FROM category p WHERE p.id=x.parent_id AND p.user_id=x.user_id),'images',json('[]')) FROM category x WHERE x.user_id=?1 AND x.deleted_at IS NULL ORDER BY x.id";
const VENDORS: &str = "SELECT json_object('id',v.id,'user_id',v.user_id,'title',v.title,'description',v.description,'logo_id',v.logo_id,'logo_url','/files/'||i.path,'logo_sha',i.sha256,'logo_width',i.width,'logo_height',i.height,'logo_thumbs',CASE WHEN i.mime IN('image/png','image/jpeg','image/webp','image/gif') AND i.width>0 AND i.height>0 THEN json_object('cover',min(i.width,i.height),'contain',max(i.width,i.height)) ELSE NULL END,'created_at',CAST(v.created_at AS TEXT),'updated_at',CAST(v.updated_at AS TEXT)) FROM vendor v LEFT JOIN image i ON i.id=v.logo_id WHERE v.user_id=?1 AND v.deleted_at IS NULL ORDER BY v.id";
const UNITS: &str = "SELECT json_object('id',id,'user_id',user_id,'title_short',title_short,'title_full',title_full,'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT)) FROM unit WHERE user_id=?1 AND deleted_at IS NULL ORDER BY id";
const GROUPS: &str = "SELECT json_object('id',id,'user_id',user_id,'title',title,'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT),'properties_count',(SELECT count(*) FROM property p WHERE p.group_id=g.id AND p.user_id=g.user_id AND p.deleted_at IS NULL)) FROM property_group g WHERE user_id=?1 AND deleted_at IS NULL ORDER BY id";
const DICTS: &str = "SELECT json_object('id',d.id,'user_id',d.user_id,'title',d.title,'created_at',CAST(d.created_at AS TEXT),'updated_at',CAST(d.updated_at AS TEXT),'values_count',(SELECT count(*) FROM dictionary_value v WHERE v.dictionary_id=d.id AND v.deleted_at IS NULL),'values',json((SELECT json_group_array(json_object('id',v.id,'dictionary_id',v.dictionary_id,'title',v.title,'created_at',CAST(v.created_at AS TEXT),'updated_at',CAST(v.updated_at AS TEXT))) FROM dictionary_value v WHERE v.dictionary_id=d.id AND v.deleted_at IS NULL))) FROM dictionary d WHERE d.user_id=?1 AND d.deleted_at IS NULL ORDER BY d.id";
const PROPERTIES: &str = "SELECT json_object('id',p.id,'user_id',p.user_id,'title',p.title,'type',p.type,'type_label',p.type,'group_id',p.group_id,'unit_id',p.unit_id,'dictionary_id',p.dictionary_id,'created_at',CAST(p.created_at AS TEXT),'updated_at',CAST(p.updated_at AS TEXT),'unit',(SELECT json_object('id',u.id,'title_short',u.title_short,'title_full',u.title_full) FROM unit u WHERE u.id=p.unit_id AND u.user_id=p.user_id AND u.deleted_at IS NULL),'group',(SELECT json_object('id',g.id,'title',g.title) FROM property_group g WHERE g.id=p.group_id AND g.user_id=p.user_id AND g.deleted_at IS NULL),'dictionary',(SELECT json_object('id',d.id,'title',d.title) FROM dictionary d WHERE d.id=p.dictionary_id AND d.user_id=p.user_id AND d.deleted_at IS NULL),'values_count',(SELECT count(*) FROM item_property ip JOIN item i ON i.id=ip.item_id WHERE ip.property_id=p.id AND i.user_id=p.user_id AND i.deleted_at IS NULL)) FROM property p WHERE p.user_id=?1 AND p.deleted_at IS NULL ORDER BY p.id";

pub(crate) fn entity_rights(v:&mut Value,kind:&str){
    if matches!(kind,"store"|"warehouse"){v["rights"]=json!(["view","create","modify","move","catalog","replenish","writeoff","correct","return","delete"]);v["can_create"]=json!(true);v["can_edit"]=json!(true);v["can_move"]=json!(true);v["can_delete"]=json!(true);}
}
fn readonly(v:&mut Value) {
    v["rights"]=json!(["view"]);v["is_owner"]=json!(true);
    v["can_create"]=json!(false);v["can_edit"]=json!(false);v["can_delete"]=json!(false);
}
fn related(c:&Connection, owner:i64, table:&str,id:Option<i64>) -> Result<Option<Value>,ApiError> {
    let Some(id)=id else {return Ok(None)};
    let sql=format!("SELECT json_object('id',id,'title',title,'deleted',json(CASE WHEN deleted_at IS NULL THEN 'false' ELSE 'true' END)) FROM {table} WHERE user_id=?1 AND id=?2");
    one(c,&sql,owner,id)
}
fn store_chain(map:&HashMap<i64,Value>,start:Option<i64>)->Vec<Value>{
    let mut id=start;
    let mut seen=HashSet::new();
    let mut out=Vec::new();
    while let Some(n)=id {
        if !seen.insert(n){break}
        let Some(v)=map.get(&n) else{break};
        out.push(v.clone());
        id=v["parent_id"].as_i64();
    }
    out
}
fn stores(c:&Connection,o:i64)->Result<Vec<Value>,ApiError>{
    let raw=many(c,STORES,o)?;
    let map:HashMap<i64,Value>=raw.iter().filter_map(|v|Some((v["id"].as_i64()?,v.clone()))).collect();
    let wh:HashMap<i64,Value>=many(c,WAREHOUSES,o)?.into_iter().filter_map(|v|Some((v["id"].as_i64()?,v))).collect();
    let mut out=Vec::new();
    for mut v in raw.into_iter().filter(|v|v["deleted_at"].is_null()){
        let parents=store_chain(&map,v["parent_id"].as_i64());
        let root=v["warehouse_root_id"].as_i64().or(v["warehouse_id"].as_i64());
        v["warehouse"]=root.and_then(|id|wh.get(&id).cloned()).unwrap_or(Value::Null);
        v["parents"]=json!(parents);
        v["code"]=json!(c.query_row("SELECT code FROM code WHERE store_id=?1 ORDER BY sort,id LIMIT 1",[v["id"].as_i64()],|r|r.get::<_,String>(0)).optional()?);
        v["images"]=json!(media::images(c,o,"store",v["id"].as_i64().ok_or(ApiError::Internal)?)?);readonly(&mut v);out.push(v);
    }
    Ok(out)
}

pub(crate) fn item_resource(c:&Connection,o:i64,item:Value)->ApiResult{
    let id=item["id"].as_i64().ok_or(ApiError::Internal)?;
    let code=c.query_row("SELECT code FROM code WHERE item_id=?1 ORDER BY sort,id LIMIT 1",[id],|r|r.get::<_,String>(0)).optional()?;
    let chain = if let Some(start)=item["store_id"].as_i64() {
        let mut stmt=c.prepare("WITH RECURSIVE tree(id) AS (SELECT id FROM store WHERE id=?2 AND user_id=?1 UNION SELECT s.parent_id FROM store s JOIN tree t ON t.id=s.id WHERE s.user_id=?1 AND s.parent_id IS NOT NULL) SELECT json_object('id',s.id,'title',s.title,'title_print',s.title_print,'user_id',s.user_id,'parent_id',s.parent_id,'warehouse_id',s.warehouse_id,'warehouse_root_id',s.warehouse_root_id,'created_at',CAST(s.created_at AS TEXT),'updated_at',CAST(s.updated_at AS TEXT),'deleted_at',CAST(s.deleted_at AS TEXT),'deleted',json(CASE WHEN s.deleted_at IS NULL THEN 'false' ELSE 'true' END)) FROM store s JOIN tree t ON t.id=s.id WHERE s.user_id=?1")?;
        let rows=stmt.query_map(params![o,start],|r|r.get::<_,String>(0))?;
        let mut map=HashMap::new();
        for row in rows{let v=parse_json(row?)?;if let Some(id)=v["id"].as_i64(){map.insert(id,v);}}
        store_chain(&map,Some(start))
    }else{Vec::new()};
    let cat=related(c,o,"category",item["category_id"].as_i64())?;
    let vendor=related(c,o,"vendor",item["vendor_id"].as_i64())?;
    let images=media::images(c,o,"item",id)?;
    let partial=properties::partial(c,o,id,item["quantity"].as_i64().unwrap_or(1))?;
    let mut result=json!({"type":"item","payload":item,"code":code,"store":if chain.is_empty(){Value::Null}else{json!(chain)},"category":cat,"vendor":vendor,"images":images,"partial":partial});
    readonly(&mut result);
    Ok(result)
}
pub(crate) fn pagination(out:Vec<Value>,page:u32,limit:u32,total:i64)->Value{
    let last=((total+i64::from(limit)-1)/i64::from(limit)).max(1);
    let from=if out.is_empty(){None}else{Some(i64::from(page-1)*i64::from(limit)+1)};
    let to=from.map(|f| f+out.len() as i64-1);
    json!({"data":out,"meta":{"current_page":page,"per_page":limit,"total":total,"last_page":last,"from":from,"to":to}})
}
pub(crate) fn records(c:&Connection,o:i64,kind:&str)->Result<Vec<Value>,ApiError>{
    if kind=="store"{return stores(c,o)}
    let sql=match kind{"category"=>CATEGORIES,"vendor"=>VENDORS,"warehouse"=>WAREHOUSES,"unit"=>UNITS,"property-group"=>GROUPS,"dictionary"=>DICTS,"property"=>PROPERTIES,_=>return Err(ApiError::NotImplemented)};
    let mut list=many(c,sql,o)?;
    if kind=="warehouse"{list.retain(|v|v["deleted_at"].is_null());for v in &mut list{readonly(v);}}
    if kind=="warehouse" || kind=="category" {
        for v in &mut list { v["images"]=json!(media::images(c,o,kind,v["id"].as_i64().ok_or(ApiError::Internal)?)?); }
    }
    if kind=="property"{for v in &mut list{v["type_label"]=json!(properties::label(v["type"].as_str().unwrap_or("")));}}
    Ok(list)
}
fn visible_records(c:&Connection,actor:i64,kind:&str)->Result<Vec<Value>,ApiError>{
    let mut result=records(c,actor,kind)?;
    for v in &mut result{entity_rights(v,kind)}
    if matches!(kind,"store"|"warehouse"){
        let mut owners:HashMap<i64,HashSet<i64>>=HashMap::new();
        for(o,id)in crate::access::shared(c,actor,kind)?{owners.entry(o).or_default().insert(id);}
        for(o,ids)in owners{
            for mut v in records(c,o,kind)?{
                if v["id"].as_i64().is_some_and(|id|ids.contains(&id)){
                    let id=v["id"].as_i64().ok_or(ApiError::Internal)?;crate::access::capabilities(c,actor,kind,id,&mut v);result.push(v)
                }
            }
        }
        result.sort_by_key(|v|v["id"].as_i64().unwrap_or(0));
    }
    Ok(result)
}
#[derive(Deserialize)]
struct Pages{page:Option<u32>,per_page:Option<u32>}
async fn all(auth::Scoped(a):auth::Scoped,Path(kind):Path<String>)->Result<Json<Value>,ApiError>{
    a.read(move|c,o|{let rows=visible_records(c,o,&kind)?;Ok(json!({"data":rows}))}).await
}
async fn list(auth::Scoped(a):auth::Scoped,Path(kind):Path<String>,Query(q):Query<Pages>)->Result<Json<Value>,ApiError>{
    a.read(move|c,o|{
        let rows=visible_records(c,o,&kind)?;
        let page=q.page.unwrap_or(1).max(1);let limit=q.per_page.unwrap_or(10).clamp(1,100);
        let total=rows.len() as i64;
        let out=rows.into_iter().skip(((u64::from(page)-1)*u64::from(limit)) as usize).take(limit as usize).collect();
        Ok(pagination(out,page,limit,total))
    }).await
}
async fn detail(auth::Scoped(a):auth::Scoped,Path((kind,id)):Path<(String,i64)>)->Result<Json<Value>,ApiError>{
    a.read(move|c,o|{
        let mut v=visible_records(c,o,&kind)?.into_iter().find(|v|v["id"].as_i64()==Some(id)).ok_or(ApiError::Missing)?;
        if kind=="property" && v["user_id"].as_i64()==Some(o) { v["usage"]=json!(crate::properties::usage(c,o,id)?); }
        Ok(json!({"data":v}))
    }).await
}
async fn category_properties(auth::Scoped(a):auth::Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{
    a.read(move|c,o|{
        payload_category(c,o,id)?;
        let mut stmt=c.prepare("WITH RECURSIVE tree(id) AS (SELECT id FROM category WHERE id=?2 AND user_id=?1 AND deleted_at IS NULL UNION SELECT x.id FROM category x JOIN tree t ON x.parent_id=t.id WHERE x.user_id=?1 AND x.deleted_at IS NULL) SELECT DISTINCT ip.property_id FROM item_property ip JOIN item i ON i.id=ip.item_id JOIN tree t ON i.category_id=t.id WHERE i.user_id=?1 AND i.deleted_at IS NULL")?;
        let ids=stmt.query_map(params![o,id],|r|r.get::<_,i64>(0))?.collect::<rusqlite::Result<HashSet<_>>>()?;
        let props=records(c,o,"property")?.into_iter().filter(|v|v["id"].as_i64().is_some_and(|id|ids.contains(&id))).collect::<Vec<_>>();
        Ok(json!({"data":props}))
    }).await
}
fn payload_category(c:&Connection,o:i64,id:i64)->ApiResult{
    related(c,o,"category",Some(id))?.filter(|v|v["deleted"]==false).ok_or(ApiError::Missing)
}
async fn values(auth::Scoped(a):auth::Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{
    a.read(move|c,o|{
        let d=records(c,o,"dictionary")?.into_iter().find(|v|v["id"].as_i64()==Some(id)).ok_or(ApiError::Missing)?;
        Ok(json!({"data":d["values"]}))
    }).await
}
pub(crate) fn routes()->Router<App>{
    Router::new()
        .route("/system/session",get(session))
        
        .route("/category/{id}/properties",get(category_properties))
        .route("/dictionary/{id}/values",get(values).post(crate::entities::create_value))
        .route("/dictionary/{id}/values/{value}",axum::routing::put(crate::entities::update_value).delete(crate::entities::remove_value))
        .route("/{kind}/all",get(all)).route("/{kind}/{id}",get(detail).put(writes::update).delete(writes::remove)).route("/{kind}",get(list).post(writes::create))
}

#[cfg(test)]
#[path = "tests/category_counts.rs"]
mod category_count_tests;
