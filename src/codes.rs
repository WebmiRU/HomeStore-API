//! Owner-scoped code maintenance. Regeneration preserves attached code rows and stock.
use super::{App,ApiError,ApiResult,auth::Scoped,catalog,item_write,writes};
use axum::{extract::Query,http::HeaderMap,routing::get,Json,Router};
use rusqlite::{Connection,params};
use serde::Deserialize;
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet,HashSet};
const ORPHANS:&str="user_id=?1 AND item_id IS NULL AND store_id IS NULL AND label_list_id IS NULL";
#[derive(Deserialize)]struct Page{page:Option<u32>,per_page:Option<u32>}
#[derive(Deserialize)]struct Age{older_than_days:Option<i64>}
// UUID spelling aliases must count as the same label, without normalizing
// ordinary EAN/Code128 values or arbitrary strings.
pub(crate) fn canonical_sql(column:&str,pg:bool)->String{
    let bare=format!("replace({column},'-','')");
    let hex=if pg{format!("{bare} ~ '^[0-9A-Fa-f]{{32}}$'")}else{format!("length({bare})=32 AND {bare} NOT GLOB '*[^0-9A-Fa-f]*'")};
    format!("CASE WHEN (length({column})=32 OR (length({column})=36 AND substr({column},9,1)='-' AND substr({column},14,1)='-' AND substr({column},19,1)='-' AND substr({column},24,1)='-')) AND {hex} THEN lower({bare}) ELSE {column} END")
}
pub(crate) fn group_sql(pg:bool)->String{
    let ns=if pg{"public."}else{""};let owner=if pg{"$1"}else{"?1"};let key=canonical_sql("c.code",pg);
    format!("SELECT {key} AS code_key FROM {ns}code c JOIN {ns}item i ON i.id=c.item_id WHERE i.deleted_at IS NULL AND i.user_id={owner} GROUP BY {key} HAVING count(DISTINCT i.id)>1")
}
pub(crate) fn rows_sql(pg:bool)->String{
    let ns=if pg{"public."}else{""};let owner=if pg{"$1"}else{"?1"};let key=canonical_sql("c.code",pg);let groups=group_sql(pg);
    format!("WITH groups AS ({groups}) SELECT c.id,c.code,i.id,i.title FROM {ns}code c JOIN {ns}item i ON i.id=c.item_id JOIN groups g ON g.code_key={key} WHERE i.deleted_at IS NULL AND i.user_id={owner} ORDER BY c.id")
}
pub(crate) type ConflictRow=(i64,String,i64,String);
pub(crate) fn page_rows(rows:&[ConflictRow],page:u32,limit:u32)->Value{
    let mut groups=BTreeMap::<String,BTreeMap<i64,String>>::new();
    for(_,code,id,title)in rows{groups.entry(crate::candidates(code).2).or_default().insert(*id,title.clone());}
    let total=groups.len() as i64;let page=page.max(1);let limit=limit.clamp(1,100);
    let offset=(u64::from(page-1)*u64::from(limit)).min(usize::MAX as u64) as usize;
    let data=groups.into_iter().skip(offset).take(limit as usize).map(|(code,items)|json!({"code":code,"items":items.into_iter().map(|(id,title)|json!({"id":id,"title":title})).collect::<Vec<_>>()})).collect();
    catalog::pagination(data,page,limit,total)
}
fn conflict_rows(c:&Connection,o:i64)->Result<Vec<ConflictRow>,ApiError>{
    let mut stmt=c.prepare(&rows_sql(false))?;
    let rows=stmt.query_map([o],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
fn conflicts(c:&Connection,o:i64,page:u32,limit:u32)->ApiResult{Ok(page_rows(&conflict_rows(c,o)?,page,limit))}
#[derive(Deserialize)]#[serde(deny_unknown_fields)]
pub(crate) struct Regenerate{pub confirm:bool,pub code:Option<String>}
pub(crate) fn selected_rows(mut rows:Vec<ConflictRow>,r:Regenerate)->Result<Vec<ConflictRow>,ApiError>{
    if !r.confirm{return Err(ApiError::Bad("Explicit code regeneration confirmation required"))}
    if let Some(code)=r.code{
        if code.is_empty()||code.len()>256{return Err(ApiError::Bad("Invalid code"))}
        let key=crate::candidates(&code).2;
        rows.retain(|(_,c,_,_)|crate::candidates(c).2==key);
    }
    Ok(rows)
}
pub(crate) fn unique_code(used:&mut HashSet<String>)->Result<String,ApiError>{
    for _ in 0..32{let code=item_write::fresh_code()?;if used.insert(crate::candidates(&code).2){return Ok(code)}}
    Err(ApiError::Internal)
}
fn regenerate(c:&Connection,o:i64,r:Regenerate,agent:&str)->ApiResult{
    let rows=selected_rows(conflict_rows(c,o)?,r)?;
    let mut used=HashSet::new();let mut s=c.prepare("SELECT code FROM code WHERE user_id=?1")?;
    for code in s.query_map([o],|r|r.get::<_,String>(0))?{used.insert(crate::candidates(&code?).2);}
    let mut changed=BTreeMap::<i64,Vec<Value>>::new();
    let groups=rows.iter().map(|(_,code,_,_)|crate::candidates(code).2).collect::<BTreeSet<_>>().len();
    for(id,old,item,_)in rows{
        let new=unique_code(&mut used)?;
        if c.execute("UPDATE code SET code=?1,updated_at=CURRENT_TIMESTAMP WHERE id=?2 AND item_id=?3",params![new,id,item])?!=1{return Err(ApiError::Internal)}
        changed.entry(item).or_default().push(json!({"old":old,"new":new}));
    }
    let count=changed.values().map(Vec::len).sum::<usize>();
    for(item,changes)in &changed{
        c.execute("UPDATE item SET updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND user_id=?2",params![item,o])?;
        writes::audit(c,"item",o,*item,"updated",json!({"code_regeneration":changes}),agent)?;
    }
    Ok(json!({"regenerated":count,"items":changed.len(),"groups":groups}))
}
async fn regenerate_action(Scoped(a):Scoped,h:HeaderMap,Json(r):Json<Regenerate>)->Result<Json<Value>,ApiError>{
    let agent=crate::auth::agent(&h);Ok(Json(writes::run(a,move|c,o|regenerate(c,o,r,&agent)).await?))
}
// Only codes which this set actually prints, including generated/assigned
// blank labels, must block a print job. This checks against every active item
// of the owner, not merely the other members of the set.
pub(crate) fn label_conflict_sql(pg:bool)->String{
    let ns=if pg{"public."}else{""};let o=if pg{"$1"}else{"?1"};let id=if pg{"$2"}else{"?2"};
    let groups=group_sql(pg);let key=canonical_sql("c.code",pg);
    format!("WITH groups AS ({groups}) SELECT EXISTS(SELECT 1 FROM {ns}code c JOIN groups g ON g.code_key={key} WHERE (c.item_id IN (SELECT i.id FROM {ns}item i JOIN {ns}label_list_m2m_item t ON t.item_id=i.id WHERE t.label_list_id={id} AND i.user_id={o} AND i.deleted_at IS NULL) AND ((SELECT print_all_codes FROM {ns}label_list WHERE id={id}) OR c.id=(SELECT x.id FROM {ns}code x WHERE x.item_id=c.item_id ORDER BY x.sort,x.id LIMIT 1))) OR (c.label_list_id={id} AND c.user_id={o}) OR (c.store_id IN (SELECT s.id FROM {ns}store s JOIN {ns}label_list_m2m_store t ON t.store_id=s.id WHERE t.label_list_id={id} AND s.user_id={o} AND s.deleted_at IS NULL) AND c.id=(SELECT x.id FROM {ns}code x WHERE x.store_id=c.store_id ORDER BY x.sort,x.id LIMIT 1)))")
}
pub(crate) fn label_conflicts(c:&Connection,o:i64,id:i64)->Result<bool,ApiError>{Ok(c.query_row(&label_conflict_sql(false),params![o,id],|r|r.get(0))?)}
pub(crate) fn age(days:Option<i64>)->Result<i64,ApiError>{
    let d=days.unwrap_or(0);
    if !(0..=36500).contains(&d){return Err(ApiError::Validation("older_than_days".into(),"Укажите число дней от 0 до 36500".into()))}Ok(d)
}
fn summary(c:&Connection,o:i64)->ApiResult{
    let(total,old,new):(i64,Option<String>,Option<String>)=c.query_row(&format!("SELECT count(*),CAST(min(created_at) AS TEXT),CAST(max(created_at) AS TEXT) FROM code WHERE {ORPHANS}"),[o],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
    let mut buckets=Vec::new();
    for d in [7,30,90,365]{
        let n=c.query_row(&format!("SELECT count(*) FROM code WHERE {ORPHANS} AND julianday(created_at)<julianday('now',?2)"),params![o,format!("-{d} days")],|r|r.get::<_,i64>(0))?;
        buckets.push(json!({"days":d,"count":n,"label":format!("старше {d} дн.")}));
    }
    buckets.push(json!({"days":0,"count":total,"label":"все, независимо от возраста"}));
    Ok(json!({"total":total,"oldest":old,"newest":new,"buckets":buckets}))
}
fn remove(c:&Connection,o:i64,d:i64)->ApiResult{
    let n=if d==0{c.execute(&format!("DELETE FROM code WHERE {ORPHANS}"),[o])?}
        else{c.execute(&format!("DELETE FROM code WHERE {ORPHANS} AND julianday(created_at)<julianday('now',?2)"),params![o,format!("-{d} days")])?};
    Ok(json!({"deleted":n}))
}
async fn list(Scoped(a):Scoped,Query(p):Query<Page>)->Result<Json<Value>,ApiError>{
    a.read(move|c,o|conflicts(c,o,p.page.unwrap_or(1).max(1),p.per_page.unwrap_or(25).clamp(1,100))).await
}
async fn orphans(Scoped(a):Scoped)->Result<Json<Value>,ApiError>{a.read(summary).await}
async fn delete_orphans(Scoped(a):Scoped,Query(p):Query<Age>)->Result<Json<Value>,ApiError>{let d=age(p.older_than_days)?;Ok(Json(writes::run(a,move|c,o|remove(c,o,d)).await?))}
async fn uuid(Scoped(_):Scoped)->Result<String,ApiError>{item_write::fresh_code()}
async fn fonts(Scoped(a):Scoped)->Result<Json<Value>,ApiError>{a.read(|c,_|{
    let mut s=c.prepare("SELECT id,name,key FROM font ORDER BY name,id")?;
    let rows=s.query_map([],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,"key":r.get::<_,String>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"data":rows}))
}).await}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/code/conflicts",get(list)).route("/code/conflicts/regenerate",axum::routing::post(regenerate_action)).route("/code/orphans",get(orphans).delete(delete_orphans))
        .route("/code",get(uuid)).route("/code/uuid",get(uuid)).route("/font/all",get(fonts)).route("/font",get(fonts))
}
#[cfg(test)]
#[path="tests/codes.rs"]
mod tests;
