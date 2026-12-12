//! User-scoped audit log and stock statistics.
use super::{App,ApiError,ApiResult,auth::Scoped,catalog,parse_json};
use axum::{extract::Query,routing::get,Json,Router};
use rusqlite::{Connection,types::Value as Sql};
use serde::Deserialize;
use serde_json::{json,Value};
use std::collections::BTreeMap;
pub(crate) const TYPES:&[&str]=&["item","store","warehouse","label_preset","label_list","access_grant","user","category","property","property_group","dictionary","dictionary_value","unit","vendor"];
#[derive(Default,Deserialize)]
pub(crate) struct Filter{pub(crate) page:Option<u32>,pub(crate) per_page:Option<u32>,pub(crate) action:Option<String>,pub(crate) entity_type:Option<String>,pub(crate) entity_id:Option<i64>,pub(crate) user_id:Option<i64>,pub(crate) date_from:Option<String>,pub(crate) date_to:Option<String>,pub(crate) group_by:Option<String>,pub(crate) granularity:Option<String>,pub(crate) tz_offset:Option<i64>}
fn bad(k:&str)->ApiError{ApiError::Validation(k.into(),"Некорректный фильтр журнала".into())}
pub(crate) fn col(k:&str)->String{if k=="user"{"a.target_user_id".into()}else{format!("a.{k}_id")}}
fn expr()->(String,String){
    let kinds=TYPES.iter().map(|k|format!("WHEN {} IS NOT NULL THEN '{k}'",col(k))).collect::<Vec<_>>().join(" ");
    let ids=TYPES.iter().map(|k|format!("WHEN {} IS NOT NULL THEN {}",col(k),col(k))).collect::<Vec<_>>().join(" ");
    (format!("COALESCE(a.payload->>'entity_type',CASE {kinds} ELSE NULL END)"),format!("COALESCE(a.payload->>'entity_id',CASE {ids} ELSE NULL END)"))
}
fn bind(args:&mut Vec<Sql>,v:Sql)->String{args.push(v);format!("?{}",args.len())}
fn date_filters(c:&Connection,f:&Filter,sql:&mut String,args:&mut Vec<Sql>,column:&str)->Result<(),ApiError>{
    for (field,raw,op) in [("date_from",&f.date_from,">="),("date_to",&f.date_to,"<=")]{
        if let Some(s)=raw.as_ref().filter(|s|!s.is_empty()){
            if s.len()>64||!c.query_row("SELECT julianday(?1) IS NOT NULL",[s],|r|r.get::<_,bool>(0))?{return Err(bad(field))}
            let p=bind(args,Sql::Text(s.clone()));
            sql.push_str(&format!(" AND julianday({column}){op}julianday({p})"));
        }
    }
    if let (Some(a),Some(b))=(&f.date_from,&f.date_to){if !a.is_empty()&&!b.is_empty()&&c.query_row("SELECT julianday(?1)>julianday(?2)",rusqlite::params![a,b],|r|r.get::<_,bool>(0))?{return Err(bad("date_to"))}}
    Ok(())
}
// A recipient may read historical logs for a specific currently owned entity,
// never the former owner's general account audit. The original owner/actor IDs
// are immutable. Only real foreign-key links and root transfer events count;
// payload-only entity hints cannot grant access. Cutoffs follow transfer order.
pub(crate) fn historical_scope(kind:&str,owner:&str,entity:&str,pg:bool)->Option<String>{
    let schema=if pg{"public."}else{""};
    let owned=if crate::users::OWNED_TABLES.contains(&kind){
        format!("SELECT 1 FROM {schema}{kind} x WHERE x.id={entity} AND x.user_id={owner}")
    }else if kind=="dictionary_value"{
        format!("SELECT 1 FROM {schema}dictionary_value x JOIN {schema}dictionary d ON d.id=x.dictionary_id WHERE x.id={entity} AND d.user_id={owner}")
    }else{return None};
    // Text IDs avoid overflow/cast errors in imported historical JSON. Only
    // canonical decimal IDs from numeric payloads can match a real owner ID.
    let numeric=if pg{"jsonb_typeof(tr.payload->'source_id')='number'"}else{"json_type(tr.payload,'$.source_id')='integer'"};
    let source="CAST(tr.payload->>'source_id' AS TEXT)";
    let fk=col(kind).replace("a.","tr.");
    Some(format!("(a.owner_id={owner} OR ({}={entity} AND EXISTS({owned}) AND EXISTS(WITH RECURSIVE predecessors(owner_text,cutoff) AS (SELECT CAST({owner} AS TEXT),CAST(9223372036854775807 AS BIGINT) UNION SELECT {source},tr.id FROM {schema}audit_log tr JOIN predecessors p ON CAST(tr.owner_id AS TEXT)=p.owner_text WHERE ((tr.action='user.ownership_received' AND tr.target_user_id=tr.owner_id) OR (tr.action='ownership.entity_received' AND {fk}={entity})) AND tr.id<p.cutoff AND {numeric}) SELECT 1 FROM predecessors p WHERE p.owner_text=CAST(a.owner_id AS TEXT) AND a.id<p.cutoff)))",col(kind)))
}
fn filters(c:&Connection,o:i64,f:&Filter)->Result<(String,Vec<Sql>),ApiError>{
    let mut sql=String::from("a.owner_id=?1");let mut args=vec![Sql::Integer(o)];
    if let Some(s)=f.action.as_ref().filter(|s|!s.is_empty()){sql.push_str(&format!(" AND a.action={}",bind(&mut args,Sql::Text(s.clone()))));}
    if let Some(id)=f.user_id{if id<=0{return Err(bad("user_id"))}sql.push_str(&format!(" AND a.actor_id={}",bind(&mut args,Sql::Integer(id))));}
    if f.entity_id.is_some_and(|id|id<=0){return Err(bad("entity_id"))}
    if let Some(k)=f.entity_type.as_deref().filter(|s|!s.is_empty()){
        if !TYPES.contains(&k){return Err(bad("entity_type"))}
        let column=col(k);let key=bind(&mut args,Sql::Text(k.to_owned()));
        if let Some(id)=f.entity_id{
            let p=bind(&mut args,Sql::Integer(id));
            if let Some(scope)=historical_scope(k,"?1",&p,false){sql.replace_range(.. "a.owner_id=?1".len(),&scope);}
            sql.push_str(&format!(" AND ({column}={p} OR (a.payload->>'entity_type'={key} AND CAST(a.payload->>'entity_id' AS TEXT)=CAST({p} AS TEXT)))"));
        }else{sql.push_str(&format!(" AND ({column} IS NOT NULL OR a.payload->>'entity_type'={key})"))}
    }
    date_filters(c,f,&mut sql,&mut args,"a.created_at")?;Ok((sql,args))
}
// Old imported audit payloads can contain credentials. Remove these recursively,
// including values inside change snapshots, before returning them to a client.
pub(crate) fn scrub(v:&mut Value){
    match v{
        Value::Object(m)=>{
            m.retain(|k,_|!matches!(k.to_ascii_lowercase().as_str(),"password"|"password_hash"|"remember_token"|"token"|"access_token"|"secret_key"|"access_key"|"secret"));
            for x in m.values_mut(){scrub(x)}
        },Value::Array(a)=>for x in a{scrub(x)},_=>{}
    }
}
fn listing(c:&Connection,o:i64,f:&Filter)->ApiResult{
    let (sql,mut args)=filters(c,o,f)?;let(t,id)=expr();
    let total=c.query_row(&format!("SELECT count(*) FROM audit_log a WHERE {sql}"),rusqlite::params_from_iter(args.iter()),|r|r.get::<_,i64>(0))?;
    let page=f.page.unwrap_or(1).max(1);let limit=f.per_page.unwrap_or(25).clamp(1,200);
    let p=bind(&mut args,Sql::Integer(i64::from(limit)));let q=bind(&mut args,Sql::Integer(i64::from(page-1)*i64::from(limit)));
    let mut s=c.prepare(&format!("SELECT json_object('id',a.id,'action',a.action,'entity_type',{t},'entity_id',{id},'owner_id',a.owner_id,'actor',CASE WHEN u.id IS NOT NULL THEN json_object('id',u.id,'name',u.name,'email',u.email) END,'payload',json(COALESCE(a.payload,'{{}}')),'created_at',strftime('%Y-%m-%dT%H:%M:%SZ',a.created_at)) FROM audit_log a LEFT JOIN \"user\" u ON u.id=a.actor_id AND u.deleted_at IS NULL WHERE {sql} ORDER BY a.id DESC LIMIT {p} OFFSET {q}"))?;
    let rows=s.query_map(rusqlite::params_from_iter(args),|r|r.get::<_,String>(0))?;
    let mut out=Vec::new();for row in rows{let mut v=parse_json(row?)?;scrub(&mut v["payload"]);out.push(v)}
    Ok(catalog::pagination(out,page,limit,total))
}
fn stats(c:&Connection,o:i64,f:&Filter)->ApiResult{
    let (sql,mut args)=filters(c,o,f)?;let(t,_)=expr();
    let group=f.group_by.as_deref().unwrap_or("action");
    let groups=group.split(',').map(str::trim).collect::<Vec<_>>();
    if groups.iter().any(|g|!matches!(*g,"action"|"entity"|"day"))||groups.contains(&"action")&&groups.contains(&"entity"){return Err(bad("group_by"))}
    let gran=f.granularity.as_deref().unwrap_or("day");
    if !matches!(gran,"hour"|"day"){return Err(bad("granularity"))}
    let tz=f.tz_offset.unwrap_or(0);if !(-840..=840).contains(&tz){return Err(bad("tz_offset"))}
    let bucket=if groups.contains(&"day"){format!("strftime('{}',a.created_at,{})",if gran=="hour"{"%Y-%m-%d %H:00"}else{"%Y-%m-%d"},bind(&mut args,Sql::Text(format!("{tz} minutes"))))}else{"NULL".into()};
    let key=if groups.contains(&"action"){"a.action".into()}else if groups.contains(&"entity"){format!("COALESCE({t},'none')")}else{"NULL".into()};
    let query=format!("SELECT {bucket} AS bucket,{key} AS key,count(*) AS n FROM audit_log a WHERE {sql} GROUP BY 1,2 ORDER BY 1,3 DESC,2");
    let mut s=c.prepare(&query)?;
    let rows=s.query_map(rusqlite::params_from_iter(args),|r|Ok(json!({"bucket":r.get::<_,Option<String>>(0)?,"key":r.get::<_,Option<String>>(1)?,"count":r.get::<_,i64>(2)?})))?;
    Ok(json!({"data":rows.collect::<rusqlite::Result<Vec<_>>>()?}))
}
fn item_rows(c:&Connection,o:i64,f:&Filter)->Result<(String,Vec<Sql>),ApiError>{
    if f.entity_type.as_deref()!=Some("item"){return Err(bad("entity_type"))}
    let id=f.entity_id.filter(|n|*n>0).ok_or_else(||bad("entity_id"))?;
    let mut sql="r.owner_id=?1 AND r.item_id=?2".to_owned();let mut args=vec![Sql::Integer(o),Sql::Integer(id)];
    date_filters(c,f,&mut sql,&mut args,"o.created_at")?;Ok((sql,args))
}
// Accumulate each property independently using the same decimal math as stock
// mutations. Imported values beyond the supported precision remain readable.
pub(crate) struct AmountTotal{exact:Option<rust_decimal::Decimal>,approx:f64}
impl Default for AmountTotal{
    fn default()->Self{Self{exact:Some(rust_decimal::Decimal::ZERO),approx:0.0}}
}
impl AmountTotal{
    pub(crate) fn push(&mut self,n:f64){
        self.approx+=n;
        self.exact=self.exact.and_then(|total|crate::operations::dec(&n.to_string()).ok().and_then(|v|total.checked_add(v)));
    }
    pub(crate) fn value(&self)->f64{
        use rust_decimal::prelude::ToPrimitive;
        self.exact.and_then(|v|v.to_f64()).unwrap_or(self.approx)
    }
}
#[derive(Default)]
struct PartialTotal{title:Option<String>,short:Option<String>,long:Option<String>,writeoff:AmountTotal,replenish:AmountTotal}
fn partial(c:&Connection,o:i64,f:&Filter)->ApiResult{
    let (sql,args)=item_rows(c,o,f)?;
    let query=format!("SELECT r.property_id,COALESCE(p.title,r.property_title),u.title_short,u.title_full,r.amount,CASE WHEN r.property_after<r.property_before THEN 'writeoff' WHEN r.property_after>r.property_before THEN 'replenish' ELSE o.direction END FROM stock_operation_item r JOIN stock_operation o ON o.id=r.operation_id LEFT JOIN property p ON p.id=r.property_id AND p.user_id=?1 AND p.deleted_at IS NULL LEFT JOIN unit u ON u.id=p.unit_id AND u.user_id=?1 AND u.deleted_at IS NULL WHERE {sql} AND r.property_id IS NOT NULL AND r.amount IS NOT NULL ORDER BY r.property_id,r.id DESC");
    let mut s=c.prepare(&query)?;
    let rows=s.query_map(rusqlite::params_from_iter(args),|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,Option<String>>(3)?,r.get::<_,f64>(4)?,r.get::<_,String>(5)?)))?;
    let mut totals=BTreeMap::<i64,PartialTotal>::new();
    for row in rows{
        let(pid,title,short,long,amount,direction)=row?;
        let p=totals.entry(pid).or_default();
        if p.title.is_none(){p.title=title;}
        if p.short.is_none(){p.short=short;}
        if p.long.is_none(){p.long=long;}
        if direction=="writeoff"{p.writeoff.push(amount);}
        else if direction=="replenish"{p.replenish.push(amount);}
    }
    Ok(json!({"data":totals.into_iter().map(|(pid,p)|json!({"property_id":pid,"property_title":p.title,"unit_short":p.short,"unit_full":p.long,"writeoff":p.writeoff.value(),"replenish":p.replenish.value()})).collect::<Vec<_>>()}))
}
pub(crate) fn item_partial_summary(c:&Connection,o:i64,id:i64)->ApiResult{
    Ok(partial(c,o,&Filter{entity_type:Some("item".into()),entity_id:Some(id),..Default::default()})?["data"].clone())
}
fn balance(c:&Connection,o:i64,f:&Filter)->ApiResult{
    let (sql,args)=item_rows(c,o,f)?;
    let query=format!("SELECT o.id,strftime('%Y-%m-%dT%H:%M:%SZ',o.created_at),r.before,r.after,r.property_id,r.property_title,r.property_after FROM stock_operation_item r JOIN stock_operation o ON o.id=r.operation_id WHERE {sql} ORDER BY o.created_at,o.id,r.id");
    let mut s=c.prepare(&query)?;
    let rows=s.query_map(rusqlite::params_from_iter(args),|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,Option<i64>>(2)?,r.get::<_,Option<i64>>(3)?,r.get::<_,Option<i64>>(4)?,r.get::<_,Option<String>>(5)?,r.get::<_,Option<f64>>(6)?)))?;
    let mut points=Vec::new();let mut series:BTreeMap<i64,(String,Vec<Value>)>=BTreeMap::new();let mut group:Option<(i64,String,Option<i64>,Option<i64>)>=None;
    let flush=|g:Option<(i64,String,Option<i64>,Option<i64>)>,points:&mut Vec<Value>|{if let Some((_,at,b,Some(a)))=g{if b!=Some(a){points.push(json!({"at":at,"qty":a}));}}};
    for row in rows{
        let(id,at,b,a,p,title,remaining)=row?;let Some(at)=at else{continue};
        if group.as_ref().is_none_or(|x|x.0!=id){flush(group.take(),&mut points);group=Some((id,at.clone(),b,a))}
        else if let Some(g)=group.as_mut(){if a.is_some(){g.3=a}}
        if let (Some(pid),Some(qty))=(p,remaining){let entry=series.entry(pid).or_insert_with(||(title.unwrap_or_else(||format!("#{pid}")),Vec::new()));entry.1.push(json!({"at":at,"qty":qty}));}
    }
    flush(group,&mut points);
    let series=series.into_iter().map(|(property_id,(title,points))|json!({"property_id":property_id,"title":title,"points":points})).collect::<Vec<_>>();
    Ok(json!({"data":points,"series":series}))
}
async fn list(Scoped(a):Scoped,Query(f):Query<Filter>)->Result<Json<Value>,ApiError>{a.read(move|c,o|listing(c,o,&f)).await}
async fn statistics(Scoped(a):Scoped,Query(f):Query<Filter>)->Result<Json<Value>,ApiError>{a.read(move|c,o|stats(c,o,&f)).await}
async fn summary(Scoped(a):Scoped,Query(f):Query<Filter>)->Result<Json<Value>,ApiError>{a.read(move|c,o|partial(c,o,&f)).await}
async fn balances(Scoped(a):Scoped,Query(f):Query<Filter>)->Result<Json<Value>,ApiError>{a.read(move|c,o|balance(c,o,&f)).await}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/audit-log",get(list)).route("/audit-log/stats",get(statistics)).route("/audit-log/partial-summary",get(summary)).route("/audit-log/balance",get(balances))
}
#[cfg(test)]
#[path="tests/audit.rs"]
mod tests;
