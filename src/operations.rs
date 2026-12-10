//! Atomic scan operations, including partial stock and coded writeoff.
use super::{ApiError,ApiResult,auth::{self,Scoped},writes,payload,candidates};
use axum::{http::HeaderMap,Json};
use rusqlite::{params,Connection};
use rust_decimal::{Decimal,prelude::ToPrimitive};
use serde_json::{json,Value};
use std::collections::{BTreeMap,HashMap};
fn invalid(s:&str)->ApiError{ApiError::Validation("payload".into(),s.into())}
fn arithmetic()->ApiError{invalid("Число выходит за допустимые пределы")}
fn dec(s:&str)->Result<Decimal,ApiError>{
    let s=s.replace([' ','\u{a0}'],"").replace(',',".");
    let digits=s.strip_prefix(['+','-']).unwrap_or(&s);
    let mut parts=digits.split('.');
    if !parts.next().is_some_and(|p|!p.is_empty()&&p.bytes().all(|b|b.is_ascii_digit())) ||
        parts.next().is_some_and(|p|p.is_empty()||!p.bytes().all(|b|b.is_ascii_digit()))||parts.next().is_some(){return Err(arithmetic())}
    Decimal::from_str_exact(&s).map_err(|_|arithmetic())
}
fn decimal(v:&Value)->Result<Decimal,ApiError>{
    if let Some(s)=v.as_str(){dec(s)}else if v.is_number(){dec(&v.to_string())}else{Err(arithmetic())}
}
fn add(a:Decimal,b:Decimal)->Result<Decimal,ApiError>{a.checked_add(b).ok_or_else(arithmetic)}
fn sub(a:Decimal,b:Decimal)->Result<Decimal,ApiError>{a.checked_sub(b).ok_or_else(arithmetic)}
fn mul(a:Decimal,b:i64)->Result<Decimal,ApiError>{a.checked_mul(Decimal::from(b)).ok_or_else(arithmetic)}
fn real(a:Decimal)->Result<f64,ApiError>{
    let n=a.to_f64().filter(|n|n.is_finite()).ok_or_else(arithmetic)?;
    // SQLite's existing REAL schema cannot store arbitrary precision. Reject a
    // value if persistence would lose any decimal digits, rather than silently drift.
    let restored=dec(&n.to_string())?;
    if restored!=a{return Err(arithmetic())}
    Ok(n)
}
fn resolve(c:&Connection,o:i64,code:&str,chosen:Option<i64>)->Result<(i64,i64),ApiError>{
    let (a,b,d)=candidates(code);
    let mut s=c.prepare("SELECT c.id,c.item_id,c.store_id FROM code c LEFT JOIN item i ON i.id=c.item_id LEFT JOIN store s ON s.id=c.store_id WHERE c.code IN(?2,?3,?4) AND ((i.user_id=?1 AND i.deleted_at IS NULL) OR (s.user_id=?1 AND s.deleted_at IS NULL)) ORDER BY CASE WHEN c.user_id=?1 THEN 0 ELSE 1 END,c.sort,c.id DESC")?;
    let rows=s.query_map(params![o,a,b,d],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<i64>>(1)?,r.get::<_,Option<i64>>(2)?)))?;
    let mut hits=BTreeMap::new();
    for row in rows{let (cid,item,store)=row?;if store.is_some(){return Err(invalid("Хранилище нельзя списать или пополнить"))}if let Some(id)=item{hits.entry(id).or_insert(cid);}}
    if let Some(id)=chosen{return hits.get(&id).map(|cid|(*cid,id)).ok_or_else(||invalid("Код не принадлежит выбранному предмету"))}
    if hits.len()!=1{return Err(invalid(if hits.is_empty(){"Код не найден"}else{"Код неоднозначен — выберите предмет"}))}
    let (id,cid)=hits.into_iter().next().unwrap();Ok((cid,id))
}
#[derive(Clone)]
struct Setting{pid:i64,title:String,norm:Decimal,remaining:Decimal,full:bool}
fn settings(c:&Connection,o:i64,id:i64)->Result<Vec<Setting>,ApiError>{
    let mut s=c.prepare("SELECT sp.property_id,p.title,p.type,sp.is_full_reason,(SELECT ip.value FROM item_property ip WHERE ip.item_id=sp.item_id AND ip.property_id=sp.property_id ORDER BY ip.sort,ip.id LIMIT 1),r.remaining FROM item_partial_property sp LEFT JOIN property p ON p.id=sp.property_id AND p.user_id=?1 AND p.deleted_at IS NULL LEFT JOIN item_partial_remaining r ON r.item_id=sp.item_id AND r.property_id=sp.property_id WHERE sp.item_id=?2 ORDER BY sp.sort,sp.property_id")?;
    let rows=s.query_map(params![o,id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,bool>(3)?,r.get::<_,Option<String>>(4)?,r.get::<_,Option<f64>>(5)?)))?;
    let mut out=Vec::new();
    for row in rows{
        let(pid,title,kind,full,raw,rem)=row?;
        if !matches!(kind.as_deref(),Some("int"|"float")){return Err(invalid("Некорректное расходуемое свойство"))}
        let norm=dec(raw.as_deref().ok_or_else(||invalid("Не задана норма"))?)?;
        let remaining=if let Some(r)=rem{dec(&r.to_string())?}else{norm};
        if norm<=Decimal::ZERO||remaining<Decimal::ZERO||remaining>norm{return Err(invalid("Некорректная норма или остаток"))}
        out.push(Setting{pid,title:title.ok_or_else(||invalid("Свойство не найдено"))?,norm,remaining,full});
    }Ok(out)
}
fn total(q:i64,s:&Setting)->Result<Decimal,ApiError>{if q<=0{Ok(Decimal::ZERO)}else{add(mul(s.norm,q-1)?,s.remaining)}}
fn calculate(q:i64,settings:&[Setting],amounts:&HashMap<i64,Decimal>)->Result<(i64,HashMap<i64,Decimal>),ApiError>{
    if q<0||amounts.is_empty(){return Err(invalid("Некорректный остаток или расход"))}
    let mut balances=HashMap::new();
    for s in settings{if balances.insert(s.pid,total(q,s)?).is_some(){return Err(invalid("Дублирование свойства"))}}
    for (pid,amount) in amounts{
        let b=balances.get_mut(pid).ok_or_else(||invalid("Неизвестное расходуемое свойство"))?;
        *b=add(*b,*amount)?;if *b<Decimal::ZERO{return Err(invalid("Недостаточно остатка"))}
    }
    let mut next=0;let mut reasons=false;
    for s in settings.iter().filter(|s|s.full){
        reasons=true;
        // Exact ceiling via remainder, not floating division.
        let balance=balances[&s.pid];
        let rem=balance.checked_rem(s.norm).ok_or_else(arithmetic)?;
        let whole=sub(balance,rem)?.checked_div(s.norm).ok_or_else(arithmetic)?;
        let n=whole.to_i64().ok_or_else(arithmetic)?.checked_add(i64::from(rem>Decimal::ZERO)).ok_or_else(arithmetic)?;
        next=next.max(n);
    }
    if !reasons{next=q}
    let mut remaining=HashMap::new();
    for s in settings{
        let b=balances[&s.pid];
        let r=if next==0{if b!=Decimal::ZERO{return Err(invalid("Несогласованные остатки свойств"))}Decimal::ZERO}else{sub(b,mul(s.norm,next-1)?)?};
        if r<Decimal::ZERO||r>s.norm{return Err(invalid("Несогласованные остатки свойств"))}
        remaining.insert(s.pid,r);
    }Ok((next,remaining))
}
fn update(c:&Connection,o:i64,id:i64,qty:i64)->Result<(),ApiError>{
    if c.execute("UPDATE item SET quantity=?1,updated_at=CURRENT_TIMESTAMP WHERE id=?2 AND user_id=?3 AND deleted_at IS NULL",params![qty,id,o])?!=1{return Err(ApiError::Missing)}Ok(())
}
#[derive(Clone)]
struct Row{code:String,id:i64,title:String,before:i64,after:i64,quantity:i64,released:Option<i64>,part:Option<(i64,String,f64,f64,f64)>}
impl Row{
    fn result(&self,o:i64,writeoff:bool)->Value{
        let mut v=json!({"code":self.code,"item_id":self.id,"title":self.title,"owner_id":o,"before":self.before,"after":self.after,"delta":self.quantity,"released_code_id":self.released});
        if let Some((id,title,amount,b,a))=&self.part{
            v["delta"]=json!(self.after-self.before);v["property_id"]=json!(id);v["property_title"]=json!(title);v["amount"]=json!(amount);v["property_before"]=json!(b);v["property_after"]=json!(a);v["is_writeoff"]=json!(writeoff);
        }v
    }
}
fn apply_body(c:&Connection,o:i64,body:Value,agent:&str)->ApiResult{
    let direction=match body["type"].as_str(){Some("operation.replenish")=>"replenish",Some("operation.writeoff")=>"writeoff",_=>return Err(ApiError::Validation("type".into(),"Invalid operation".into()))};
    let writeoff=direction=="writeoff";
    let comment=if body["comment"].is_null(){None}else{
        let s=body["comment"].as_str().filter(|s|s.chars().count()<=1000).ok_or_else(||invalid("Invalid comment"))?.trim();
        if s.is_empty(){None}else{Some(s)}
    };
    let input=body["payload"].as_array().filter(|a|!a.is_empty()&&a.len()<=1000).ok_or_else(||invalid("Invalid payload"))?;
    let mut journal=Vec::new();
    for r in input{
        let code=r["code"].as_str().map(str::trim).filter(|s|(8..=256).contains(&s.len())).ok_or_else(||invalid("Invalid code"))?;
        let chosen=crate::item_write::number(&r["item_id"],"item_id",1)?;
        let(cid,id)=resolve(c,o,code,chosen)?;
        let item=payload(c,o,"item",id)?;
        let before=item["quantity"].as_i64().unwrap_or(1);
        if before<0{return Err(invalid("Некорректное количество"))}
        let title=item["title"].as_str().ok_or(ApiError::Internal)?.to_owned();
        let cfg=settings(c,o,id)?;
        let coded=item["release_code_on_writeoff"]==true;
        if item["partial_writeoff"]==true && cfg.is_empty() || coded&&!cfg.is_empty(){return Err(invalid("Некорректные настройки списания"))}
        if cfg.is_empty(){
            if r.get("parts").is_some(){return Err(invalid("Предмет не расходуется частями"))}
            let quantity=if coded&&writeoff{1}else{crate::item_write::number(&r["quantity"],"quantity",1)?.ok_or_else(||invalid("Quantity required"))?};
            if coded&&!writeoff{return Err(invalid("Пополнение предмета с индивидуальными кодами выполняется через карточку"))}
            let after=if writeoff{before.checked_sub(quantity).filter(|n|*n>=0).ok_or_else(||invalid("Недостаточно количества"))?}else{before.checked_add(quantity).ok_or_else(arithmetic)?};
            let released=if coded{
                if c.execute("UPDATE code SET item_id=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND item_id=?2",params![cid,id])?!=1{return Err(invalid("Код уже списан"))}
                let count:i64=c.query_row("SELECT count(*) FROM code WHERE item_id=?1",[id],|r|r.get(0))?;
                if count!=after{return Err(invalid("Количество не совпадает с числом кодов"))}Some(cid)
            }else{None};
            update(c,o,id,after)?;
            journal.push(Row{code:code.into(),id,title,before,after,quantity,released,part:None});
        }else{
            let parts=r["parts"].as_array().filter(|a|!a.is_empty()&&a.len()<=20).ok_or_else(||invalid("Укажите расход по свойствам"))?;
            let mut amounts=HashMap::new();let mut ordered=Vec::new();
            for p in parts{
                let pid=p["property_id"].as_i64().filter(|n|*n>0).ok_or_else(||invalid("Invalid property id"))?;
                let amount=decimal(&p["amount"])?;if amount<=Decimal::ZERO{return Err(invalid("Расход должен быть больше нуля"))}
                if amounts.insert(pid,if writeoff{-amount}else{amount}).is_some(){return Err(invalid("Свойство указано дважды"))}
                ordered.push((pid,amount));
            }
            let(after,remaining)=calculate(before,&cfg,&amounts)?;
            for s in &cfg{
                let rem=real(remaining[&s.pid])?;
                c.execute("INSERT INTO item_partial_remaining(item_id,property_id,remaining,created_at,updated_at) VALUES(?1,?2,?3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) ON CONFLICT(item_id,property_id) DO UPDATE SET remaining=excluded.remaining,updated_at=CURRENT_TIMESTAMP",params![id,s.pid,rem])?;
            }
            update(c,o,id,after)?;
            for (i,(pid,amount)) in ordered.iter().enumerate(){
                let s=cfg.iter().find(|s|s.pid==*pid).ok_or(ApiError::Internal)?;
                let b=total(before,s)?;let a=add(b,amounts[pid])?;
                journal.push(Row{code:code.into(),id,title:title.clone(),before,after,quantity:if i+1==ordered.len(){after.abs_diff(before) as i64}else{0},released:None,part:Some((*pid,s.title.clone(),real(*amount)?,real(b)?,real(a)?))});
            }
        }
    }
    c.execute("INSERT INTO stock_operation(user_id,direction,comment,created_at,updated_at) VALUES(?1,?2,?3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,direction,comment])?;
    let op=c.last_insert_rowid();let mut results=Vec::new();
    for row in journal{
        let (pid,pt,amount,pb,pa)=match &row.part{Some((id,title,a,b,c))=>(Some(*id),Some(title.as_str()),Some(*a),Some(*b),Some(*c)),None=>(None,None,None,None,None)};
        c.execute("INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after,released_code_id,property_id,property_title,amount,property_before,property_after,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![op,row.id,o,row.title,row.quantity,row.before,row.after,row.released,pid,pt,amount,pb,pa])?;
        let mut audit=row.result(o,writeoff);audit["delta"]=json!(row.after-row.before);audit["operation_id"]=json!(op);audit["comment"]=json!(comment);audit["entity_type"]=json!("item");audit["entity_id"]=json!(row.id);
        c.execute("INSERT INTO audit_log(actor_id,owner_id,item_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?1,?2,?3,?4,'127.0.0.1',?5,CURRENT_TIMESTAMP)",params![o,row.id,format!("operation.{direction}"),audit.to_string(),agent])?;
        results.push(row.result(o,writeoff));
    }
    Ok(json!({"type":body["type"],"comment":comment,"operation":{"id":op,"direction":direction,"comment":comment},"payload":input,"rows":results}))
}
pub(crate) async fn apply(Scoped(a):Scoped,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>,ApiError>{
    let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|apply_body(c,o,body,&agent)).await?))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn ordinary_and_partial(){
        let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
        let v=apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"duplicate","item_id":2,"quantity":2}]}),"test").unwrap();
        assert_eq!(v["rows"][0]["after"],3);
        let v=apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"0123456789012","parts":[{"property_id":1,"amount":"3.1"}]}]}),"test").unwrap();
        assert_eq!(v["rows"][0]["after"],11);assert_eq!(v["rows"][0]["property_after"],109.9);
        let v=apply_body(&tx,1,json!({"type":"operation.replenish","payload":[{"code":"0123456789012","parts":[{"property_id":1,"amount":"0.1"}]}]}),"test").unwrap();
        assert_eq!(v["rows"][0]["property_after"],110.0);
        tx.commit().unwrap();
    }
    #[test]fn rollback_and_isolation(){
        let mut c=crate::tests::fixture();
        {let tx=c.transaction().unwrap();assert!(apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"duplicate","item_id":2,"quantity":1},{"code":"private00","quantity":1}]}),"test").is_err());}
        assert_eq!(payload(&c,1,"item",2).unwrap()["quantity"],5);
        assert!(apply_body(&c,1,json!({"type":"operation.writeoff","payload":[{"code":"duplicate","quantity":1}]}),"test").is_err());
    }
    #[test]fn code_release(){
        let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
        tx.execute("UPDATE item SET quantity=1,release_code_on_writeoff=1 WHERE id=2",[]).unwrap();
        let v=apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"duplicate","item_id":2,"quantity":1}]}),"test").unwrap();
        assert_eq!(v["rows"][0]["after"],0);
        assert_eq!(tx.query_row("SELECT item_id FROM code WHERE id=4",[],|r|r.get::<_,Option<i64>>(0)).unwrap(),None);
        tx.commit().unwrap();
    }
}
