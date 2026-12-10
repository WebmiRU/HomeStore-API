//! Exact norm transition planner, based on the Go stock.PlanNormChange rules.
use super::{ApiError,operations::{self,Setting,decimal,add,sub,mul,real,total}};
use rusqlite::{Connection,params};
use rust_decimal::{Decimal,prelude::ToPrimitive};
use serde_json::{json,Value};
use std::collections::{HashMap,HashSet};

fn invalid(s:&str)->ApiError{ApiError::Validation("partial_properties".into(),s.into())}
fn pieces(b:Decimal,n:Decimal)->Result<i64,ApiError>{
    if b<Decimal::ZERO||n<=Decimal::ZERO{return Err(invalid("Некорректная норма или остаток"))}
    let r=b.checked_rem(n).ok_or_else(||invalid("Invalid remainder"))?;
    sub(b,r)?.checked_div(n).and_then(|v|v.to_i64()).and_then(|v|v.checked_add(i64::from(!r.is_zero()))).ok_or_else(||invalid("Слишком большое количество"))
}
pub(crate) fn replace(c:&Connection,id:i64,input:&Value)->Result<(),ApiError>{
    let rows=input.as_array().filter(|v|v.len()<=100).ok_or_else(||invalid("Некорректные настройки списания"))?;
    let mut seen=HashSet::new();
    c.execute("DELETE FROM item_partial_property WHERE item_id=?1",[id])?;
    for (i,p) in rows.iter().enumerate(){
        let pid=p["property_id"].as_i64().filter(|v|*v>0).ok_or_else(||invalid("Некорректное свойство"))?;
        if !seen.insert(pid){return Err(invalid("Свойство указано дважды"))}
        let step=if p["step"].is_null(){Decimal::ONE}else{decimal(&p["step"])?};
        if step<=Decimal::ZERO{return Err(invalid("Шаг должен быть положительным"))}
        let full=if p["is_full_reason"].is_null(){true}else{p["is_full_reason"].as_bool().ok_or_else(||invalid("Некорректный признак опустошения"))?};
        let sort=if p["sort"].is_null(){i as i64}else{p["sort"].as_i64().ok_or_else(||invalid("Некорректный порядок"))?};
        c.execute("INSERT INTO item_partial_property(item_id,property_id,step,is_full_reason,sort,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![id,pid,real(step)?,full,sort])?;
    }
    c.execute("DELETE FROM item_partial_remaining WHERE item_id=?1 AND NOT EXISTS(SELECT 1 FROM item_partial_property s WHERE s.item_id=?1 AND s.property_id=item_partial_remaining.property_id)",[id])?;
    Ok(())
}
type Decisions=HashMap<i64,String>;
type Totals=HashMap<i64,Decimal>;
fn plan(q:i64,old:&[Setting],new:&[Setting],decisions:&Decisions,actual_q:Option<i64>,actual:&Totals)->Result<(i64,Totals,Totals),ApiError>{
    if q<0{return Err(invalid("Отрицательное количество"))}
    let prev=old.iter().map(|s|(s.pid,s)).collect::<HashMap<_,_>>();
    let custom=decisions.values().any(|s|s=="custom");
    let keep=decisions.values().any(|s|s=="keep");
    let recalc=decisions.values().any(|s|s=="recalculate");
    let mut next=q;
    if custom{
        next=actual_q.filter(|n|*n>=0).ok_or_else(||invalid("Укажите фактическое количество"))?;
        if actual.is_empty()||actual.keys().any(|pid|!new.iter().any(|s|s.pid==*pid)){return Err(invalid("Некорректные фактические остатки"))}
    }else if recalc{
        let mut held=None;
        for x in new.iter().filter(|s|s.full){
            if let Some(p)=prev.get(&x.pid){
                let b=if decisions.get(&x.pid).is_some_and(|s|s=="keep"){
                    if q==0{Decimal::ZERO}else{add(mul(x.norm,q-1)?,p.remaining.min(x.norm))?}
                }else{total(q,p)?};
                let n=pieces(b,x.norm)?;
                held=Some(held.unwrap_or(0_i64).max(n));
            }
        }
        if let Some(n)=held{next=n;}
        if keep&&next!=q{return Err(invalid("Несогласованное количество"))}
    }
    let mut rem=HashMap::new();let mut totals=HashMap::new();let mut held=None;
    for x in new{
        let mut b=mul(x.norm,next)?;
        if let Some(p)=prev.get(&x.pid){
            b=if decisions.get(&x.pid).is_some_and(|s|s=="keep"){
                if q==0{Decimal::ZERO}else{add(mul(x.norm,q-1)?,p.remaining.min(x.norm))?}
            }else{total(q,p)?};
        }
        if custom{
            if let Some(v)=actual.get(&x.pid){b=*v}else if decisions.get(&x.pid).is_some_and(|s|s=="custom"){return Err(invalid("Укажите фактический остаток"))}
        }
        if b<Decimal::ZERO{return Err(invalid("Отрицательный остаток"))}
        let r=if next==0{if !b.is_zero(){return Err(invalid("Остаток не помещается"))}Decimal::ZERO}else{sub(b,mul(x.norm,next-1)?)?};
        if r<Decimal::ZERO||r>x.norm{return Err(invalid("Остаток не помещается"))}
        rem.insert(x.pid,r);totals.insert(x.pid,b);
        if x.full{held=Some(held.unwrap_or(0_i64).max(pieces(b,x.norm)?))}
    }
    if custom&&held.is_some_and(|n|n!=next){return Err(invalid("Несогласованные остатки"))}
    Ok((next,rem,totals))
}
pub(crate) fn transition(q:i64,old:&[Setting],new:&[Setting],body:&Value)->Result<(i64,Totals),ApiError>{
    let mut decisions=Decisions::new();
    if let Some(raw)=body.get("partial_norms"){
        for(k,v)in raw.as_object().ok_or_else(||invalid("Некорректные решения"))?{
            let pid=k.parse::<i64>().map_err(|_|invalid("Некорректное свойство"))?;
            let mode=v.as_str().filter(|s|matches!(*s,"keep"|"recalculate"|"custom")).ok_or_else(||invalid("Некорректное решение"))?;
            if !old.iter().any(|s|s.pid==pid)||!new.iter().any(|s|s.pid==pid){return Err(invalid("Свойство не участвует в изменении нормы"))}
            decisions.insert(pid,mode.into());
        }
    }
    let mut actual=Totals::new();let mut actual_q=None;
    if let Some(v)=body.get("partial_actual"){
        actual_q=Some(v["quantity"].as_i64().filter(|n|*n>=0).ok_or_else(||invalid("Некорректное фактическое количество"))?);
        for(k,v)in v["properties"].as_object().ok_or_else(||invalid("Некорректные остатки"))?{
            let id=k.parse::<i64>().map_err(|_|invalid("Некорректное свойство"))?;let n=decimal(v)?;
            if n<Decimal::ZERO{return Err(invalid("Отрицательный остаток"))}actual.insert(id,n);
        }
        if !decisions.values().any(|s|s=="custom"){return Err(invalid("Укажите решение по норме"))}
    }
    let needed=new.iter().filter(|x|q>0&&!decisions.contains_key(&x.pid)&&old.iter().any(|p|p.pid==x.pid&&p.norm!=x.norm)).collect::<Vec<_>>();
    if !needed.is_empty(){
        let mut previews=HashMap::new();
        for mode in ["keep","recalculate"]{
            let mut d=decisions.clone();for x in &needed{d.insert(x.pid,mode.into());}
            previews.insert(mode,plan(q,old,new,&d,actual_q,&actual));
        }
        let mut rows=Vec::new();
        for x in needed{
            let p=old.iter().find(|p|p.pid==x.pid).ok_or(ApiError::Internal)?;
            let mut outcomes=json!({});
            for mode in ["keep","recalculate"]{
                outcomes[mode]=match &previews[mode]{Ok((q,r,t))=>json!({"quantity":q,"stock":real(t[&x.pid])?,"remaining":real(r[&x.pid])?,"fits":true}),Err(_)=>json!({"quantity":0,"stock":0,"remaining":0,"fits":false})};
            }
            rows.push(json!({"property_id":x.pid,"from":real(p.norm)?,"to":real(x.norm)?,"current":real(total(q,p)?)?,"outcomes":outcomes}));
        }
        return Err(ApiError::NormPrompt(json!(rows)))
    }
    let (n,r,_)=plan(q,old,new,&decisions,actual_q,&actual)?;
    Ok((n,r))
}
pub(crate) fn apply(c:&Connection,o:i64,id:i64,q:i64,old:&[Setting],body:&Value)->Result<(i64,Vec<Setting>),ApiError>{
    if let Some(v)=body.get("partial_properties"){if !v.is_null(){replace(c,id,v)?;}}
    let mut next=operations::load_settings(c,o,id,false)?;
    if next.is_empty(){
        if body.get("partial_norms").is_some()||body.get("partial_actual").is_some(){return Err(invalid("Расход частями не настроен"))}
        return Ok((q,next))
    }
    let(n,r)=transition(q,old,&next,body)?;
    for s in &mut next{s.remaining=r[&s.pid];}
    operations::persist_partial(c,o,id,n,r)?;
    Ok((n,next))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn norm_decision_and_exact_totals(){
        let old=vec![Setting{pid:1,title:"ml".into(),norm:Decimal::from(10),remaining:Decimal::from(3),full:true}];
        let new=vec![Setting{norm:Decimal::from(5),..old[0].clone()}];
        assert!(matches!(transition(12,&old,&new,&json!({})),Err(ApiError::NormPrompt(_))));
        let(q,r)=transition(12,&old,&new,&json!({"partial_norms":{"1":"recalculate"}})).unwrap();
        assert_eq!(q,23);assert_eq!(r[&1],Decimal::from(3));
        let(q,r)=transition(12,&old,&new,&json!({"partial_norms":{"1":"keep"}})).unwrap();
        assert_eq!(q,12);assert_eq!(r[&1],Decimal::from(3));
        let(q,r)=transition(12,&old,&new,&json!({"partial_norms":{"1":"custom"},"partial_actual":{"quantity":2,"properties":{"1":8}}})).unwrap();
        assert_eq!(q,2);assert_eq!(r[&1],Decimal::from(3));
    }
}
