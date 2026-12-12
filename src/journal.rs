//! Journal endpoints, scoped by row owner, including filters and summaries.
use super::{App,ApiError,ApiResult,auth::Scoped,catalog,parse_json};
use axum::{extract::{Path,Query},routing::get,Json,Router};
use rusqlite::{Connection,OptionalExtension,params,types::Value as Sql};
use serde::Deserialize;
use serde_json::{json,Value};

const HEADER:&str=r#"SELECT json_object('id',o.id,'direction',o.direction,'direction_label',CASE o.direction WHEN 'replenish' THEN 'Пополнение' ELSE 'Списание' END,'comment',o.comment,'user_id',o.user_id,'author',CASE WHEN u.id IS NOT NULL THEN json_object('id',u.id,'name',u.name) END,'reversed_operation_id',o.reversed_operation_id,'reversed_at',strftime('%Y-%m-%dT%H:%M:%SZ',o.reversed_at),'is_reversal',json(CASE WHEN o.reversed_operation_id IS NULL THEN 'false' ELSE 'true' END),'is_reversed',json(CASE WHEN o.reversed_at IS NULL THEN 'false' ELSE 'true' END),'created_at',strftime('%Y-%m-%dT%H:%M:%SZ',o.created_at)) FROM stock_operation o LEFT JOIN "user" u ON u.id=o.user_id WHERE "#;
const OWN:&str="EXISTS(SELECT 1 FROM stock_operation_item r WHERE r.operation_id=o.id AND r.owner_id=?1)";
// The header direction is a legacy net direction. Mixed corrections can have
// both incoming and outgoing rows, including different properties of one item.
const ROW_DIR:&str="CASE WHEN r.amount IS NOT NULL AND r.property_after>r.property_before THEN 'replenish' WHEN r.amount IS NOT NULL AND r.property_after<r.property_before THEN 'writeoff' WHEN r.amount IS NULL AND r.after>r.before THEN 'replenish' WHEN r.amount IS NULL AND r.after<r.before THEN 'writeoff' ELSE o.direction END";
const UNIT_DIR:&str="CASE WHEN r.after>r.before THEN 'replenish' WHEN r.after<r.before THEN 'writeoff' ELSE o.direction END";
pub(crate) fn detail(c:&Connection,o:i64,id:i64)->ApiResult{
    let sql=format!("{HEADER}{OWN} AND o.id=?2");
    let mut v=c.query_row(&sql,params![o,id],|r|r.get::<_,String>(0)).optional()?.map(parse_json).transpose()?.ok_or(ApiError::Missing)?;
    hydrate(c,o,&mut v)?;Ok(v)
}
fn hydrate(c:&Connection,o:i64,v:&mut Value)->Result<(),ApiError>{
    let id=v["id"].as_i64().ok_or(ApiError::Internal)?;
    let mut stmt=c.prepare(r#"SELECT json_object('id',r.id,'item_id',r.item_id,'item_title',r.item_title,'can_return',json(CASE WHEN EXISTS(SELECT 1 FROM item i WHERE i.id=r.item_id AND i.user_id=r.owner_id AND i.deleted_at IS NULL) THEN 'true' ELSE 'false' END),'source_row_id',r.source_row_id,'quantity',r.quantity,'reversed_quantity',r.reversed_quantity,'remaining',CASE WHEN r.amount IS NULL THEN max(0,r.quantity-r.reversed_quantity) ELSE max(0,r.amount-r.reversed_amount) END,'before',r.before,'after',r.after,'is_returned',json(CASE WHEN r.reversed_quantity>0 OR r.reversed_amount>0 THEN 'true' ELSE 'false' END),'is_partial',json(CASE WHEN r.amount IS NULL THEN 'false' ELSE 'true' END),'property_id',r.property_id,'property_title',r.property_title,'amount',r.amount,'property_before',r.property_before,'property_after',r.property_after,'reversed_amount',r.reversed_amount,'released_code_id',r.released_code_id,'released_code',c.code) FROM stock_operation_item r LEFT JOIN code c ON c.id=r.released_code_id AND c.user_id=?1 WHERE r.owner_id=?1 AND r.operation_id=?2 ORDER BY r.id"#)?;
    let rows=stmt.query_map(params![o,id],|r|r.get::<_,String>(0))?;
    let mut rows=rows.map(|r|parse_json(r?)).collect::<Result<Vec<_>,ApiError>>()?;
    // SQLite REAL subtraction can produce 0.19999999999999998 for 0.3 - 0.1.
    // Use the same decimal arithmetic as reverse_body, so the exact remaining
    // amount shown to a user can be returned without a spurious rejection.
    for row in &mut rows{exact_remaining(row);}
    v["rows"]=json!(rows);
    Ok(())
}
pub(crate) fn exact_remaining(row:&mut Value){
        if row["amount"].is_number(){
            use crate::operations::{decimal,sub,real};
            let remaining=decimal(&row["amount"]).and_then(|a|decimal(&row["reversed_amount"]).and_then(|b|sub(a,b))).and_then(|r|real(r.max(rust_decimal::Decimal::ZERO)));
            // Keep historical rows readable even if imported data exceeds the
            // supported decimal precision.
            if let Ok(n)=remaining{row["remaining"]=json!(n);}
        }
}
#[derive(Default,Deserialize)]
pub(crate) struct Filters{
    pub page:Option<u32>,pub per_page:Option<u32>,pub direction:Option<String>,pub comment:Option<String>,pub item_id:Option<i64>,
    pub period:Option<String>,pub date_from:Option<String>,pub date_to:Option<String>,pub only_reversals:Option<String>,pub only_reversed:Option<String>,pub only_active:Option<String>,
}
pub(crate) fn truth(v:Option<&str>)->bool{v.is_some_and(|s|matches!(s.to_ascii_lowercase().as_str(),"true"|"1"|"yes"|"on"))}
fn condition(f:&Filters,o:i64)->(String,Vec<Sql>){
    let mut sql=OWN.to_owned();let mut args=vec![Sql::Integer(o)];
    if let Some(id)=f.item_id{
        args.push(Sql::Integer(id));
        sql.push_str(" AND EXISTS(SELECT 1 FROM stock_operation_item x WHERE x.operation_id=o.id AND x.owner_id=?1 AND x.item_id=?2)");
    }
    if let Some(d)=f.direction.as_deref().filter(|s|!s.is_empty()){
        args.push(Sql::Text(d.into()));
        let item=if f.item_id.is_some(){" AND r.item_id=?2"}else{""};
        sql.push_str(&format!(" AND EXISTS(SELECT 1 FROM stock_operation_item r WHERE r.operation_id=o.id AND r.owner_id=?1{item} AND ({ROW_DIR})=?{})",args.len()));
    }
    let mut push=|prefix:&str,v:Sql,suffix:&str|{args.push(v);sql.push_str(&format!(" AND {prefix}?{}{suffix}",args.len()));};
    if let Some(s)=f.comment.as_deref().map(str::trim).filter(|s|!s.is_empty()){push("o.comment LIKE ",Sql::Text(format!("%{s}%")),"");}
    if f.period.as_deref()==Some("custom"){
        if let Some(d)=f.date_from.as_ref(){push("date(o.created_at)>=date(",Sql::Text(d.clone()),")");}
        if let Some(d)=f.date_to.as_ref(){push("date(o.created_at)<=date(",Sql::Text(d.clone()),")");}
    }
    match f.period.as_deref(){
        Some("today")=>sql.push_str(" AND date(o.created_at)=date('now')"),
        Some("week")=>sql.push_str(" AND date(o.created_at)>=date('now','weekday 0','-6 days') AND date(o.created_at)<date('now','weekday 0','+1 day')"),
        Some("month")=>sql.push_str(" AND date(o.created_at,'start of month')=date('now','start of month')"),
        _=>{}
    }
    if truth(f.only_reversals.as_deref()){sql.push_str(" AND o.reversed_operation_id IS NOT NULL")}
    if truth(f.only_reversed.as_deref()){sql.push_str(" AND o.reversed_at IS NOT NULL")}
    if truth(f.only_active.as_deref()){sql.push_str(" AND o.reversed_at IS NULL")}
    (sql,args)
}
fn listing(c:&Connection,o:i64,f:Filters)->ApiResult{
    let page=f.page.unwrap_or(1).max(1);let limit=f.per_page.unwrap_or(50).clamp(10,200);
    let (sql,mut args)=condition(&f,o);
    let count:i64=c.query_row(&format!("SELECT count(*) FROM stock_operation o WHERE {sql}"),rusqlite::params_from_iter(args.iter()),|r|r.get(0))?;
    let n=args.len();args.push(Sql::Integer(i64::from(limit)));args.push(Sql::Integer(i64::from(page-1)*i64::from(limit)));
    let mut stmt=c.prepare(&format!("{HEADER}{sql} ORDER BY o.created_at DESC,o.id DESC LIMIT ?{} OFFSET ?{}",n+1,n+2))?;
    let rows=stmt.query_map(rusqlite::params_from_iter(args.iter()),|r|r.get::<_,String>(0))?;
    let mut out=rows.map(|r|parse_json(r?)).collect::<Result<Vec<_>,ApiError>>()?;
    for v in &mut out{hydrate(c,o,v)?;if let Some(id)=f.item_id{if let Some(rows)=v["rows"].as_array_mut(){rows.retain(|r|r["item_id"].as_i64()==Some(id))}}}
    Ok(catalog::pagination(out,page,limit,count))
}
fn summarize(c:&Connection,o:i64,f:Filters)->ApiResult{
    let(sql,args)=condition(&f,o);
    let mut out=json!({});
    for direction in ["writeoff","replenish"]{
        if f.direction.as_deref().is_some_and(|s|!s.is_empty()&&s!=direction){
            out[direction]=json!({"operations":0,"units":0});continue
        }
        let mut bound=args.clone();bound.push(Sql::Text(direction.into()));
        let n=bound.len();
        let mut q=format!("SELECT count(DISTINCT CASE WHEN ({ROW_DIR})=?{n} OR (r.quantity>0 AND ({UNIT_DIR})=?{n}) THEN o.id END),COALESCE(sum(CASE WHEN ({UNIT_DIR})=?{n} THEN r.quantity ELSE 0 END),0) FROM stock_operation o JOIN stock_operation_item r ON r.operation_id=o.id AND r.owner_id=?1 WHERE {sql}");
        // A filtered item summary must not count other items in the same batch.
        if let Some(id)=f.item_id{bound.push(Sql::Integer(id));q.push_str(&format!(" AND r.item_id=?{}",bound.len()));}
        let (ops,units):(i64,i64)=c.query_row(&q,rusqlite::params_from_iter(bound.iter()),|r|Ok((r.get(0)?,r.get(1)?)))?;
        out[direction]=json!({"operations":ops,"units":units});
    }
    let (reversed,reversals):(i64,i64)=c.query_row(&format!("SELECT count(CASE WHEN o.reversed_at IS NOT NULL THEN 1 END),count(CASE WHEN o.reversed_operation_id IS NOT NULL THEN 1 END) FROM stock_operation o WHERE {sql}"),rusqlite::params_from_iter(args.iter()),|r|Ok((r.get(0)?,r.get(1)?)))?;
    out["reversed"]=json!(reversed);out["reversals"]=json!(reversals);Ok(out)
}
async fn list(Scoped(a):Scoped,Query(f):Query<Filters>)->Result<Json<Value>,ApiError>{a.read(move|c,o|listing(c,o,f)).await}
fn visible_detail(c:&Connection,actor:i64,id:i64)->ApiResult{
    if let Ok(v)=detail(c,actor,id){return Ok(v)}
    let mut s=c.prepare("SELECT DISTINCT owner_id,item_id FROM stock_operation_item WHERE operation_id=?1 AND owner_id IS NOT NULL AND item_id IS NOT NULL")?;
    let rows=s.query_map([id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut visible=std::collections::BTreeMap::<i64,std::collections::BTreeSet<i64>>::new();
    for (owner,item) in rows{if crate::access::owner(c,actor,"item",item).ok()==Some(owner){visible.entry(owner).or_default().insert(item);}}
    let mut out:Option<Value>=None;
    for (owner,items) in visible{
        let mut v=detail(c,owner,id)?;
        if let Some(rows)=v["rows"].as_array_mut(){rows.retain(|r|r["item_id"].as_i64().is_some_and(|id|items.contains(&id)))}
        if let Some(base)=out.as_mut(){base["rows"].as_array_mut().ok_or(ApiError::Internal)?.extend(v["rows"].as_array().ok_or(ApiError::Internal)?.iter().cloned())}
        else{v["comment"]=Value::Null;out=Some(v)}
    }
    let mut v=out.ok_or(ApiError::Missing)?;
    if let Some(rows)=v["rows"].as_array_mut(){for row in rows{
        row["can_return"]=json!(row["item_id"].as_i64().is_some_and(|id|crate::access::authorize(c,actor,"item",id,"return").is_ok()));
    }}
    Ok(v)
}
async fn get_one(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,o|Ok(json!({"data":visible_detail(c,o,id)?}))).await}
async fn summary(Scoped(a):Scoped,Query(f):Query<Filters>)->Result<Json<Value>,ApiError>{a.read(move|c,o|summarize(c,o,f)).await}
fn item_history(c:&Connection,o:i64,id:i64,mut f:Filters)->ApiResult{
    let actual=crate::access::owner(c,o,"item",id)?;
    f.item_id=Some(id);
    // Shared history must not allow probing hidden comments through filters.
    if actual!=o{f.comment=None;}
    let mut v=listing(c,actual,f)?;
    if actual!=o{
        let can_return=crate::access::authorize(c,o,"item",id,"return").is_ok();
        if let Some(rows)=v["data"].as_array_mut(){for op in rows{
            op["comment"]=Value::Null;
            if let Some(items)=op["rows"].as_array_mut(){for row in items{row["can_return"]=json!(can_return);}}
        }}
    }
    // Totals describe the entire item history, not the current page.
    v["summary"]=summarize(c,actual,Filters{item_id:Some(id),..Default::default()})?;
    v["partial_summary"]=crate::audit::item_partial_summary(c,actual,id)?;
    Ok(v)
}
async fn item(Scoped(a):Scoped,Path(id):Path<i64>,Query(f):Query<Filters>)->Result<Json<Value>,ApiError>{
    a.read(move|c,o|item_history(c,o,id,f)).await
}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/stock-operation",get(list)).route("/stock-operation/summary",get(summary))
      .route("/stock-operation/{id}",get(get_one)).route("/item/{id}/movements",get(item))
}
#[cfg(test)]
#[path = "tests/journal.rs"]
mod tests;
