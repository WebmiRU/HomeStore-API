//! PostgreSQL audit resources and stock analytics. Same filters and
//! decimal accumulation as SQLite; imported credential snapshots are scrubbed.
use super::Result;
use crate::{ApiError,catalog,audit::{Filter,TYPES,col,scrub,AmountTotal,historical_scope}};
use serde_json::{json,Value};
use std::collections::BTreeMap;
use tokio_postgres::{GenericClient,types::ToSql};
fn err(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL audit SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));ApiError::Internal
}
fn bad(k:&str)->ApiError{ApiError::Validation(k.into(),"Некорректный фильтр журнала".into())}
struct Bound{sql:String,args:Vec<Box<dyn ToSql+Sync+Send>>}
impl Bound{
    fn push(&mut self,v:impl ToSql+Sync+Send+'static)->usize{self.args.push(Box::new(v));self.args.len()}
    fn params(&self)->Vec<&(dyn ToSql+Sync)>{self.args.iter().map(|x|x.as_ref() as &(dyn ToSql+Sync)).collect()}
}
fn date(s:&str)->Option<chrono::NaiveDateTime>{
    if s.len()>64{return None}
    if let Ok(d)=chrono::DateTime::parse_from_rfc3339(s){return Some(d.naive_utc())}
    for fmt in ["%Y-%m-%d %H:%M:%S%.f","%Y-%m-%dT%H:%M:%S%.f","%Y-%m-%d %H:%M","%Y-%m-%dT%H:%M"]{
        if let Ok(d)=chrono::NaiveDateTime::parse_from_str(s,fmt){return Some(d)}
    }
    chrono::NaiveDate::parse_from_str(s,"%Y-%m-%d").ok()?.and_hms_opt(0,0,0)
}
fn dates(b:&mut Bound,f:&Filter,column:&str)->Result<()>{
    let mut bounds=[None,None];
    for(i,(key,raw,op))in [("date_from",&f.date_from,">="),("date_to",&f.date_to,"<=")].into_iter().enumerate(){
        if let Some(s)=raw.as_ref().filter(|s|!s.is_empty()){
            let d=date(s).ok_or_else(||bad(key))?;bounds[i]=Some(d);
            let n=b.push(d.format("%Y-%m-%d %H:%M:%S%.f").to_string());
            b.sql.push_str(&format!(" AND {column}{op}${n}::text::timestamp"));
        }
    }
    if let [Some(a),Some(z)]=bounds{if a>z{return Err(bad("date_to"))}}
    Ok(())
}
fn expressions()->(String,String){
    let kinds=TYPES.iter().map(|k|format!("WHEN {} IS NOT NULL THEN '{k}'",col(k))).collect::<Vec<_>>().join(" ");
    let ids=TYPES.iter().map(|k|format!("WHEN {} IS NOT NULL THEN {}",col(k),col(k))).collect::<Vec<_>>().join(" ");
    (format!("COALESCE(a.payload->>'entity_type',CASE {kinds} ELSE NULL END)"),
     format!("COALESCE(a.payload->'entity_id',to_jsonb(CASE {ids} ELSE NULL END))"))
}
fn filters(o:i64,f:&Filter)->Result<Bound>{
    let mut b=Bound{sql:"a.owner_id=$1".into(),args:vec![Box::new(o)]};
    if let Some(s)=f.action.as_ref().filter(|s|!s.is_empty()){
        let n=b.push(s.clone());b.sql.push_str(&format!(" AND a.action=${n}"));
    }
    if let Some(id)=f.user_id{
        if id<=0{return Err(bad("user_id"))}
        let n=b.push(id);b.sql.push_str(&format!(" AND a.actor_id=${n}"));
    }
    if f.entity_id.is_some_and(|id|id<=0){return Err(bad("entity_id"))}
    if let Some(k)=f.entity_type.as_deref().filter(|s|!s.is_empty()){
        if !TYPES.contains(&k){return Err(bad("entity_type"))}
        let column=col(k);let key=b.push(k.to_owned());
        if let Some(id)=f.entity_id{
            let n=b.push(id);
            if let Some(scope)=historical_scope(k,"$1",&format!("${n}"),true){b.sql.replace_range(.. "a.owner_id=$1".len(),&scope);}
            b.sql.push_str(&format!(" AND ({column}=${n} OR (a.payload->>'entity_type'=${key} AND a.payload->>'entity_id'=${n}::bigint::text))"));
        }else{b.sql.push_str(&format!(" AND ({column} IS NOT NULL OR a.payload->>'entity_type'=${key})"))}
    }
    dates(&mut b,f,"a.created_at")?;Ok(b)
}
pub(super) async fn listing(c:&impl GenericClient,o:i64,f:&Filter)->Result<Value>{
    let mut b=filters(o,f)?;let(t,id)=expressions();
    let total=c.query_one(&format!("SELECT count(*) FROM public.audit_log a WHERE {}",b.sql),&b.params()).await.map_err(err)?.get::<_,i64>(0);
    let page=f.page.unwrap_or(1).max(1);let limit=f.per_page.unwrap_or(25).clamp(1,200);
    let p=b.push(i64::from(limit));let q=b.push(i64::from(page-1)*i64::from(limit));
    let sql=format!(r#"SELECT jsonb_build_object('id',a.id,'action',a.action,'entity_type',{t},'entity_id',{id},'owner_id',a.owner_id,
        'actor',CASE WHEN u.id IS NOT NULL THEN jsonb_build_object('id',u.id,'name',u.name,'email',u.email) END,
        'payload',COALESCE(a.payload,'{{}}'::jsonb),'created_at',to_char(a.created_at,'YYYY-MM-DD"T"HH24:MI:SS"Z"'))::text
        FROM public.audit_log a LEFT JOIN public."user" u ON u.id=a.actor_id AND u.deleted_at IS NULL
        WHERE {} ORDER BY a.id DESC LIMIT ${p} OFFSET ${q}"#,b.sql);
    let mut out=Vec::new();for row in c.query(&sql,&b.params()).await.map_err(err)?{
        let mut v=crate::parse_json(row.get(0))?;scrub(&mut v["payload"]);out.push(v)
    }
    Ok(catalog::pagination(out,page,limit,total))
}
pub(super) async fn stats(c:&impl GenericClient,o:i64,f:&Filter)->Result<Value>{
    let mut b=filters(o,f)?;let(t,_)=expressions();
    let groups=f.group_by.as_deref().unwrap_or("action").split(',').map(str::trim).collect::<Vec<_>>();
    if groups.iter().any(|g|!matches!(*g,"action"|"entity"|"day"))||groups.contains(&"action")&&groups.contains(&"entity"){return Err(bad("group_by"))}
    let gran=f.granularity.as_deref().unwrap_or("day");
    if !matches!(gran,"hour"|"day"){return Err(bad("granularity"))}
    let tz=f.tz_offset.unwrap_or(0);if !(-840..=840).contains(&tz){return Err(bad("tz_offset"))}
    let bucket=if groups.contains(&"day"){
        let n=b.push(tz);
        format!("to_char(a.created_at+(${n}::bigint*interval '1 minute'),'{}')",if gran=="hour"{"YYYY-MM-DD HH24:00"}else{"YYYY-MM-DD"})
    }else{"NULL::text".into()};
    let key=if groups.contains(&"action"){"a.action".into()}else if groups.contains(&"entity"){format!("COALESCE({t},'none')")}else{"NULL::text".into()};
    let sql=format!("SELECT {bucket} AS bucket,{key} AS key,count(*) AS n FROM public.audit_log a WHERE {} GROUP BY 1,2 ORDER BY 1,3 DESC,2",b.sql);
    let rows=c.query(&sql,&b.params()).await.map_err(err)?.into_iter().map(|r|json!({"bucket":r.get::<_,Option<String>>(0),"key":r.get::<_,Option<String>>(1),"count":r.get::<_,i64>(2)})).collect::<Vec<_>>();
    Ok(json!({"data":rows}))
}
fn item_rows(o:i64,f:&Filter)->Result<Bound>{
    if f.entity_type.as_deref()!=Some("item"){return Err(bad("entity_type"))}
    let id=f.entity_id.filter(|n|*n>0).ok_or_else(||bad("entity_id"))?;
    let mut b=Bound{sql:"r.owner_id=$1 AND r.item_id=$2".into(),args:vec![Box::new(o),Box::new(id)]};
    dates(&mut b,f,"o.created_at")?;Ok(b)
}
#[derive(Default)]
struct PartialTotal{title:Option<String>,short:Option<String>,long:Option<String>,writeoff:AmountTotal,replenish:AmountTotal}
pub(super) async fn partial(c:&impl GenericClient,o:i64,f:&Filter)->Result<Value>{
    let b=item_rows(o,f)?;
    let sql=format!("SELECT r.property_id,COALESCE(p.title,r.property_title),u.title_short,u.title_full,r.amount,
        CASE WHEN r.property_after<r.property_before THEN 'writeoff' WHEN r.property_after>r.property_before THEN 'replenish' ELSE o.direction END
        FROM public.stock_operation_item r JOIN public.stock_operation o ON o.id=r.operation_id
        LEFT JOIN public.property p ON p.id=r.property_id AND p.user_id=$1 AND p.deleted_at IS NULL
        LEFT JOIN public.unit u ON u.id=p.unit_id AND u.user_id=$1 AND u.deleted_at IS NULL
        WHERE {} AND r.property_id IS NOT NULL AND r.amount IS NOT NULL ORDER BY r.property_id,r.id DESC",b.sql);
    let mut totals=BTreeMap::<i64,PartialTotal>::new();
    for r in c.query(&sql,&b.params()).await.map_err(err)?{
        let p=totals.entry(r.get(0)).or_default();
        if p.title.is_none(){p.title=r.get(1)}if p.short.is_none(){p.short=r.get(2)}if p.long.is_none(){p.long=r.get(3)}
        let amount=r.get(4);let dir:String=r.get(5);
        if dir=="writeoff"{p.writeoff.push(amount)}else if dir=="replenish"{p.replenish.push(amount)}
    }
    Ok(json!({"data":totals.into_iter().map(|(pid,p)|json!({"property_id":pid,"property_title":p.title,"unit_short":p.short,"unit_full":p.long,"writeoff":p.writeoff.value(),"replenish":p.replenish.value()})).collect::<Vec<_>>()}))
}
pub(super) async fn balance(c:&impl GenericClient,o:i64,f:&Filter)->Result<Value>{
    let b=item_rows(o,f)?;
    let sql=format!(r#"SELECT o.id,to_char(o.created_at,'YYYY-MM-DD"T"HH24:MI:SS"Z"'),r.before,r.after,r.property_id,r.property_title,r.property_after
        FROM public.stock_operation_item r JOIN public.stock_operation o ON o.id=r.operation_id WHERE {} ORDER BY o.created_at,o.id,r.id"#,b.sql);
    let mut points=Vec::new();let mut series:BTreeMap<i64,(String,Vec<Value>)>=BTreeMap::new();let mut group:Option<(i64,String,Option<i64>,Option<i64>)>=None;
    let flush=|g:Option<(i64,String,Option<i64>,Option<i64>)>,points:&mut Vec<Value>|{if let Some((_,at,b,Some(a)))=g{if b!=Some(a){points.push(json!({"at":at,"qty":a}));}}};
    for r in c.query(&sql,&b.params()).await.map_err(err)?{
        let id:i64=r.get(0);let Some(at)=r.get::<_,Option<String>>(1)else{continue};
        let b:Option<i64>=r.get(2);let a:Option<i64>=r.get(3);
        if group.as_ref().is_none_or(|x|x.0!=id){flush(group.take(),&mut points);group=Some((id,at.clone(),b,a))}
        else if let Some(g)=group.as_mut(){if a.is_some(){g.3=a}}
        if let(Some(pid),Some(qty))=(r.get::<_,Option<i64>>(4),r.get::<_,Option<f64>>(6)){
            let entry=series.entry(pid).or_insert_with(||(r.get::<_,Option<String>>(5).unwrap_or_else(||format!("#{pid}")),Vec::new()));entry.1.push(json!({"at":at,"qty":qty}));
        }
    }
    flush(group,&mut points);
    let series=series.into_iter().map(|(property_id,(title,points))|json!({"property_id":property_id,"title":title,"points":points})).collect::<Vec<_>>();
    Ok(json!({"data":points,"series":series}))
}
