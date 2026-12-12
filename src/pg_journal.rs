//! Native owner-scoped journal with the existing HTTP resource shape.
use super::Result;
use crate::{ApiError,catalog,journal::{Filters,truth,exact_remaining},audit::AmountTotal};
use serde_json::{json,Value};
use std::collections::BTreeMap;
use tokio_postgres::{GenericClient,types::ToSql};
fn db_error(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL journal SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));
    ApiError::Internal
}
const HEADER:&str=r#"SELECT jsonb_build_object('id',o.id,'direction',o.direction,
    'direction_label',CASE o.direction WHEN 'replenish' THEN 'Пополнение' ELSE 'Списание' END,
    'comment',o.comment,'user_id',o.user_id,'author',CASE WHEN u.id IS NOT NULL THEN jsonb_build_object('id',u.id,'name',u.name) END,
    'reversed_operation_id',o.reversed_operation_id,'reversed_at',to_char(o.reversed_at,'YYYY-MM-DD"T"HH24:MI:SS"Z"'),
    'is_reversal',o.reversed_operation_id IS NOT NULL,'is_reversed',o.reversed_at IS NOT NULL,
    'created_at',to_char(o.created_at,'YYYY-MM-DD"T"HH24:MI:SS"Z"'))::text
    FROM public.stock_operation o LEFT JOIN public."user" u ON u.id=o.user_id WHERE "#;
const OWN:&str="EXISTS(SELECT 1 FROM public.stock_operation_item r WHERE r.operation_id=o.id AND r.owner_id=$1)";
const ROW_DIR:&str="CASE WHEN r.amount IS NOT NULL AND r.property_after>r.property_before THEN 'replenish' WHEN r.amount IS NOT NULL AND r.property_after<r.property_before THEN 'writeoff' WHEN r.amount IS NULL AND r.after>r.before THEN 'replenish' WHEN r.amount IS NULL AND r.after<r.before THEN 'writeoff' ELSE o.direction END";
const UNIT_DIR:&str="CASE WHEN r.after>r.before THEN 'replenish' WHEN r.after<r.before THEN 'writeoff' ELSE o.direction END";

async fn hydrate(c:&impl GenericClient,owner:i64,v:&mut Value,item:Option<i64>)->Result<()>{
    let id=v["id"].as_i64().ok_or(ApiError::Internal)?;
    let rows=c.query(r#"SELECT jsonb_build_object('id',r.id,'item_id',r.item_id,'item_title',r.item_title,
        'source_row_id',r.source_row_id,'quantity',r.quantity,'reversed_quantity',r.reversed_quantity,
        'can_return',EXISTS(SELECT 1 FROM public.item i WHERE i.id=r.item_id AND i.user_id=r.owner_id AND i.deleted_at IS NULL),
        'remaining',CASE WHEN r.amount IS NULL THEN greatest(0,r.quantity-r.reversed_quantity)::numeric ELSE greatest(0,r.amount-r.reversed_amount)::numeric END,
        'before',r.before,'after',r.after,'is_returned',r.reversed_quantity>0 OR r.reversed_amount>0,'is_partial',r.amount IS NOT NULL,
        'property_id',r.property_id,'property_title',r.property_title,'amount',r.amount,'property_before',r.property_before,
        'property_after',r.property_after,'reversed_amount',r.reversed_amount,'released_code_id',r.released_code_id,'released_code',code.code)::text
        FROM public.stock_operation_item r LEFT JOIN public.code code ON code.id=r.released_code_id AND code.user_id=$1
        WHERE r.owner_id=$1 AND r.operation_id=$2 AND ($3::bigint IS NULL OR r.item_id=$3) ORDER BY r.id"#,&[&owner,&id,&item]).await.map_err(db_error)?;
    let mut result=Vec::new();
    for row in rows{let mut v=crate::parse_json(row.get(0))?;exact_remaining(&mut v);result.push(v);}
    v["rows"]=json!(result);Ok(())
}
pub(super) async fn detail(c:&impl GenericClient,owner:i64,id:i64)->Result<Value>{
    let row=c.query_opt(&format!("{HEADER}{OWN} AND o.id=$2"),&[&owner,&id]).await.map_err(db_error)?.ok_or(ApiError::Missing)?;
    let mut v=crate::parse_json(row.get(0))?;hydrate(c,owner,&mut v,None).await?;Ok(v)
}
// A shared user sees only rows whose items are still visible. Never
// return an owner's full operation just because one row is shared.
pub(super) async fn visible_detail(c:&impl GenericClient,actor:i64,id:i64)->Result<Value>{
    match detail(c,actor,id).await{
        Ok(v)=>return Ok(v),
        Err(ApiError::Missing)=>{},
        Err(e)=>return Err(e),
    }
    let sql=format!("{} SELECT DISTINCT i.user_id,i.id FROM public.stock_operation_item r JOIN public.item i ON i.id=r.item_id AND i.user_id=r.owner_id WHERE r.operation_id=$2 AND {}",super::access_pg::TREE,super::access_pg::predicate("item","i"));
    let rows=c.query(&sql,&[&actor,&id]).await.map_err(db_error)?;
    let mut allowed=BTreeMap::<i64,std::collections::BTreeSet<i64>>::new();
    for row in rows{allowed.entry(row.get(0)).or_default().insert(row.get(1));}
    let mut header=None;let mut result=Vec::new();
    for(o,ids)in allowed{
        let mut v=detail(c,o,id).await?;
        if let Some(rows)=v["rows"].as_array_mut(){
            result.extend(rows.drain(..).filter(|r|r["item_id"].as_i64().is_some_and(|n|ids.contains(&n))));
        }
        if header.is_none(){header=Some(v);}
    }
    let mut v=header.ok_or(ApiError::Missing)?;
    for row in &mut result{
        let allowed=if let Some(id)=row["item_id"].as_i64(){match super::access_pg::authorize(c,actor,"item",id,"return").await{Ok(_)=>true,Err(ApiError::Forbidden|ApiError::Missing)=>false,Err(e)=>return Err(e)}}else{false};
        row["can_return"]=json!(allowed);
    }
    v["comment"]=Value::Null;
    result.sort_by_key(|r|r["id"].as_i64().unwrap_or_default());v["rows"]=json!(result);Ok(v)
}
// Every filter is bound with an explicit type, including optional values.
// Dates are validated before SQL instead of letting a failed cast abort a query.
struct Bound{sql:String,args:Vec<Box<dyn ToSql+Sync+Send>>}
impl Bound{
    fn push(&mut self,v:impl ToSql+Sync+Send+'static)->usize{self.args.push(Box::new(v));self.args.len()}
    fn params(&self)->Vec<&(dyn ToSql+Sync)>{self.args.iter().map(|x|x.as_ref() as &(dyn ToSql+Sync)).collect()}
}
fn condition(owner:i64,f:&Filters)->Result<Bound>{
    let mut b=Bound{sql:OWN.into(),args:vec![Box::new(owner)]};
    let mut item=None;
    if let Some(id)=f.item_id{
        let n=b.push(id);item=Some(n);
        b.sql.push_str(&format!(" AND EXISTS(SELECT 1 FROM public.stock_operation_item x WHERE x.operation_id=o.id AND x.owner_id=$1 AND x.item_id=${n})"));
    }
    if let Some(dir)=f.direction.as_deref().filter(|s|!s.is_empty()){
        let n=b.push(dir.to_owned());let item=item.map(|i|format!(" AND r.item_id=${i}")).unwrap_or_default();
        b.sql.push_str(&format!(" AND EXISTS(SELECT 1 FROM public.stock_operation_item r WHERE r.operation_id=o.id AND r.owner_id=$1{item} AND ({ROW_DIR})=${n})"));
    }
    if let Some(s)=f.comment.as_deref().map(str::trim).filter(|s|!s.is_empty()){
        let n=b.push(format!("%{s}%"));b.sql.push_str(&format!(" AND o.comment ILIKE ${n}"));
    }
    if f.period.as_deref()==Some("custom"){
        for(date,op)in [(f.date_from.as_ref(),">="),(f.date_to.as_ref(),"<=")]{
            if let Some(date)=date{
                if chrono::NaiveDate::parse_from_str(date,"%Y-%m-%d").is_err(){return Err(ApiError::Validation("date".into(),"Некорректная дата".into()))}
                let n=b.push(date.clone());b.sql.push_str(&format!(" AND o.created_at::date{op}${n}::text::date"));
            }
        }
    }
    match f.period.as_deref(){
        Some("today")=>b.sql.push_str(" AND o.created_at::date=(CURRENT_TIMESTAMP AT TIME ZONE 'UTC')::date"),
        Some("week")=>b.sql.push_str(" AND o.created_at>=date_trunc('week',CURRENT_TIMESTAMP AT TIME ZONE 'UTC') AND o.created_at<date_trunc('week',CURRENT_TIMESTAMP AT TIME ZONE 'UTC')+interval '7 days'"),
        Some("month")=>b.sql.push_str(" AND date_trunc('month',o.created_at)=date_trunc('month',CURRENT_TIMESTAMP AT TIME ZONE 'UTC')"),
        _=>{}
    }
    if truth(f.only_reversals.as_deref()){b.sql.push_str(" AND o.reversed_operation_id IS NOT NULL")}
    if truth(f.only_reversed.as_deref()){b.sql.push_str(" AND o.reversed_at IS NOT NULL")}
    if truth(f.only_active.as_deref()){b.sql.push_str(" AND o.reversed_at IS NULL")}
    Ok(b)
}
pub(super) async fn listing(c:&impl GenericClient,owner:i64,f:&Filters)->Result<Value>{
    let page=f.page.unwrap_or(1).max(1);let limit=f.per_page.unwrap_or(50).clamp(10,200);
    let mut b=condition(owner,f)?;
    let count:i64=c.query_one(&format!("SELECT count(*) FROM public.stock_operation o WHERE {}",b.sql),&b.params()).await.map_err(db_error)?.get(0);
    let n=b.push(i64::from(limit));let m=b.push(i64::from(page-1)*i64::from(limit));
    let rows=c.query(&format!("{HEADER}{} ORDER BY o.created_at DESC NULLS LAST,o.id DESC LIMIT ${n} OFFSET ${m}",b.sql),&b.params()).await.map_err(db_error)?;
    let mut out=Vec::new();
    for r in rows{let mut v=crate::parse_json(r.get(0))?;hydrate(c,owner,&mut v,f.item_id).await?;out.push(v);}
    Ok(catalog::pagination(out,page,limit,count))
}
pub(super) async fn summarize(c:&impl GenericClient,owner:i64,f:&Filters)->Result<Value>{
    let mut out=json!({});
    for direction in ["writeoff","replenish"]{
        if f.direction.as_deref().is_some_and(|s|!s.is_empty()&&s!=direction){out[direction]=json!({"operations":0,"units":0});continue}
        let mut b=condition(owner,f)?;let n=b.push(direction.to_owned());
        let item=if let Some(id)=f.item_id{let k=b.push(id);format!(" AND r.item_id=${k}")}else{String::new()};
        let sql=format!("SELECT count(DISTINCT o.id) FILTER(WHERE ({ROW_DIR})=${n} OR (r.quantity>0 AND ({UNIT_DIR})=${n})),COALESCE(sum(r.quantity) FILTER(WHERE ({UNIT_DIR})=${n}),0)::bigint FROM public.stock_operation o JOIN public.stock_operation_item r ON r.operation_id=o.id AND r.owner_id=$1 WHERE {}{item}",b.sql);
        let row=c.query_one(&sql,&b.params()).await.map_err(db_error)?;
        out[direction]=json!({"operations":row.get::<_,i64>(0),"units":row.get::<_,i64>(1)});
    }
    let b=condition(owner,f)?;
    let row=c.query_one(&format!("SELECT count(*) FILTER(WHERE o.reversed_at IS NOT NULL),count(*) FILTER(WHERE o.reversed_operation_id IS NOT NULL) FROM public.stock_operation o WHERE {}",b.sql),&b.params()).await.map_err(db_error)?;
    out["reversed"]=json!(row.get::<_,i64>(0));out["reversals"]=json!(row.get::<_,i64>(1));Ok(out)
}
#[derive(Default)]
struct PartialTotal{title:Option<String>,short:Option<String>,long:Option<String>,writeoff:AmountTotal,replenish:AmountTotal}
async fn partial_summary(c:&impl GenericClient,owner:i64,id:i64)->Result<Value>{
    let rows=c.query("SELECT r.property_id,COALESCE(p.title,r.property_title),u.title_short,u.title_full,r.amount,
        CASE WHEN r.property_after<r.property_before THEN 'writeoff' WHEN r.property_after>r.property_before THEN 'replenish' ELSE o.direction END
        FROM public.stock_operation_item r JOIN public.stock_operation o ON o.id=r.operation_id
        LEFT JOIN public.property p ON p.id=r.property_id AND p.user_id=$1 AND p.deleted_at IS NULL
        LEFT JOIN public.unit u ON u.id=p.unit_id AND u.user_id=$1 AND u.deleted_at IS NULL
        WHERE r.owner_id=$1 AND r.item_id=$2 AND r.property_id IS NOT NULL AND r.amount IS NOT NULL ORDER BY r.property_id,r.id DESC",&[&owner,&id]).await.map_err(db_error)?;
    let mut totals=BTreeMap::<i64,PartialTotal>::new();
    for r in rows{
        let p=totals.entry(r.get(0)).or_default();
        if p.title.is_none(){p.title=r.get(1)}if p.short.is_none(){p.short=r.get(2)}if p.long.is_none(){p.long=r.get(3)}
        let amount=r.get(4);let dir:String=r.get(5);
        if dir=="writeoff"{p.writeoff.push(amount)}else if dir=="replenish"{p.replenish.push(amount)}
    }
    Ok(json!(totals.into_iter().map(|(pid,p)|json!({"property_id":pid,"property_title":p.title,"unit_short":p.short,"unit_full":p.long,"writeoff":p.writeoff.value(),"replenish":p.replenish.value()})).collect::<Vec<_>>()))
}
pub(super) async fn item_history(c:&impl GenericClient,owner:i64,id:i64,mut f:Filters)->Result<Value>{
    let actor=owner;
    let owner=super::access_pg::owner(c,actor,"item",id).await?;
    f.item_id=Some(id);if actor!=owner{f.comment=None;}
    let mut v=listing(c,owner,&f).await?;
    if actor!=owner{
        let can_return=match super::access_pg::authorize(c,actor,"item",id,"return").await{Ok(_)=>true,Err(ApiError::Forbidden|ApiError::Missing)=>false,Err(e)=>return Err(e)};
        if let Some(rows)=v["data"].as_array_mut(){for op in rows{
            op["comment"]=Value::Null;
            if let Some(items)=op["rows"].as_array_mut(){for row in items{row["can_return"]=json!(can_return);}}
        }}
    }
    v["summary"]=summarize(c,owner,&Filters{item_id:Some(id),..Default::default()}).await?;
    v["partial_summary"]=partial_summary(c,owner,id).await?;Ok(v)
}
