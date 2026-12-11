//! Owner-scoped code maintenance. Attached codes are never deleted here.
use super::{App,ApiError,ApiResult,auth::Scoped,catalog,item_write,writes};
use axum::{extract::Query,routing::get,Json,Router};
use rusqlite::{Connection,params};
use serde::Deserialize;
use serde_json::{json,Value};
const ORPHANS:&str="user_id=?1 AND item_id IS NULL AND store_id IS NULL AND label_list_id IS NULL";
const CONFLICTS:&str="FROM code c JOIN item i ON i.id=c.item_id WHERE i.deleted_at IS NULL AND i.user_id=?1";
#[derive(Deserialize)]struct Page{page:Option<u32>,per_page:Option<u32>}
#[derive(Deserialize)]struct Age{older_than_days:Option<i64>}
fn conflicts(c:&Connection,o:i64,page:u32,limit:u32)->ApiResult{
    let grouped=format!("SELECT c.code {CONFLICTS} GROUP BY c.code HAVING count(DISTINCT c.item_id)>1");
    let total=c.query_row(&format!("SELECT count(*) FROM ({grouped})"),[o],|r|r.get::<_,i64>(0))?;
    let mut stmt=c.prepare(&format!("{grouped} ORDER BY c.code LIMIT ?2 OFFSET ?3"))?;
    let codes=stmt.query_map(params![o,limit,i64::from(page-1)*i64::from(limit)],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out=Vec::new();
    let mut s=c.prepare(&format!("SELECT i.id,i.title {CONFLICTS} AND c.code=?2 GROUP BY i.id,i.title ORDER BY min(c.id)"))?;
    for code in codes{
        let items=s.query_map(params![o,code],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        out.push(json!({"code":code,"items":items}));
    }
    Ok(catalog::pagination(out,page,limit,total))
}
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
    Router::new().route("/code/conflicts",get(list)).route("/code/orphans",get(orphans).delete(delete_orphans))
        .route("/code",get(uuid)).route("/code/uuid",get(uuid)).route("/font/all",get(fonts)).route("/font",get(fonts))
}
#[cfg(test)]
#[path="tests/codes.rs"]
mod tests;
