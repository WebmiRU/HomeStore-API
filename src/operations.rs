//! Atomic scan operations, including partial stock and coded writeoff.
use super::{ApiError,ApiResult,auth::{self,Scoped},writes,payload,candidates,access};
use axum::{extract::Path,http::{HeaderMap,StatusCode},Json};
use rusqlite::{params,Connection,OptionalExtension};
use rust_decimal::{Decimal,prelude::ToPrimitive};
use serde_json::{json,Value};
use std::collections::{BTreeMap,HashMap};
fn invalid(s:&str)->ApiError{ApiError::Validation("payload".into(),s.into())}
fn arithmetic()->ApiError{invalid("Число выходит за допустимые пределы")}
pub(crate) fn ordinary_after(before:i64,quantity:i64,writeoff:bool)->Result<i64,ApiError>{
    if before<0||quantity<=0{return Err(invalid("Некорректное количество"))}
    if writeoff{before.checked_sub(quantity).filter(|n|*n>=0).ok_or_else(||invalid("Недостаточно количества"))}
    else{before.checked_add(quantity).ok_or_else(arithmetic)}
}
pub(crate) fn dec(s:&str)->Result<Decimal,ApiError>{
    let s=s.replace([' ','\u{a0}'],"").replace(',',".");
    let digits=s.strip_prefix(['+','-']).unwrap_or(&s);
    let mut parts=digits.split('.');
    if !parts.next().is_some_and(|p|!p.is_empty()&&p.bytes().all(|b|b.is_ascii_digit())) ||
        parts.next().is_some_and(|p|p.is_empty()||!p.bytes().all(|b|b.is_ascii_digit()))||parts.next().is_some(){return Err(arithmetic())}
    Decimal::from_str_exact(&s).map_err(|_|arithmetic())
}
pub(crate) fn decimal(v:&Value)->Result<Decimal,ApiError>{
    if let Some(s)=v.as_str(){return dec(s)}
    if v.is_number(){
        let text=v.to_string();
        // JSON serializers can emit small fractional amounts in exponent
        // notation. f64 Display returns ordinary decimal notation, matching
        // the representation already used for SQLite REAL values.
        if text.contains(['e','E']){
            return dec(&v.as_f64().filter(|n|n.is_finite()).ok_or_else(arithmetic)?.to_string());
        }
        return dec(&text)
    }
    Err(arithmetic())
}
pub(crate) fn add(a:Decimal,b:Decimal)->Result<Decimal,ApiError>{a.checked_add(b).ok_or_else(arithmetic)}
pub(crate) fn sub(a:Decimal,b:Decimal)->Result<Decimal,ApiError>{a.checked_sub(b).ok_or_else(arithmetic)}
pub(crate) fn mul(a:Decimal,b:i64)->Result<Decimal,ApiError>{a.checked_mul(Decimal::from(b)).ok_or_else(arithmetic)}
pub(crate) fn real(a:Decimal)->Result<f64,ApiError>{
    let n=a.to_f64().filter(|n|n.is_finite()).ok_or_else(arithmetic)?;
    // SQLite's existing REAL schema cannot store arbitrary precision. Reject a
    // value if persistence would lose any decimal digits, rather than silently drift.
    let restored=dec(&n.to_string())?;
    if restored!=a{return Err(arithmetic())}
    Ok(n)
}
fn resolve(c:&Connection,o:i64,code:&str,chosen:Option<i64>)->Result<(i64,i64),ApiError>{
    let (a,b,d)=candidates(code);
    let shared=access::has_shares(c,o)?;
    let tree=if shared{access::TREE}else{""};
    let mut s=c.prepare(&format!("{tree} SELECT c.id,c.item_id,c.store_id FROM code c LEFT JOIN item i ON i.id=c.item_id LEFT JOIN store s ON s.id=c.store_id WHERE c.code IN(?2,?3,?4) AND (({}) OR ({})) ORDER BY CASE WHEN c.user_id=?1 THEN 0 ELSE 1 END,c.sort,c.id DESC",access::scope(shared,"item","i"),access::scope(shared,"store","s")))?;
    let rows=s.query_map(params![o,a,b,d],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<i64>>(1)?,r.get::<_,Option<i64>>(2)?)))?;
    let mut hits=BTreeMap::new();
    for row in rows{let (cid,item,store)=row?;if store.is_some(){return Err(invalid("Хранилище нельзя списать или пополнить"))}if let Some(id)=item{hits.entry(id).or_insert(cid);}}
    if let Some(id)=chosen{return hits.get(&id).map(|cid|(*cid,id)).ok_or_else(||invalid("Код не принадлежит выбранному предмету"))}
    if hits.len()!=1{return Err(invalid(if hits.is_empty(){"Код не найден"}else{"Код неоднозначен — выберите предмет"}))}
    let (id,cid)=hits.into_iter().next().unwrap();Ok((cid,id))
}
#[derive(Clone)]
pub(crate) struct Setting{pub pid:i64,pub title:String,pub norm:Decimal,pub remaining:Decimal,pub full:bool}
pub(crate) fn settings(c:&Connection,o:i64,id:i64)->Result<Vec<Setting>,ApiError>{
    load_settings(c,o,id,true)
}
pub(crate) fn load_settings(c:&Connection,o:i64,id:i64,with_remaining:bool)->Result<Vec<Setting>,ApiError>{
    let mut s=c.prepare("SELECT sp.property_id,p.title,p.type,sp.is_full_reason,(SELECT ip.value FROM item_property ip WHERE ip.item_id=sp.item_id AND ip.property_id=sp.property_id ORDER BY ip.sort,ip.id LIMIT 1),r.remaining,(SELECT count(*) FROM item_property ip WHERE ip.item_id=sp.item_id AND ip.property_id=sp.property_id) FROM item_partial_property sp LEFT JOIN property p ON p.id=sp.property_id AND p.user_id=?1 AND p.deleted_at IS NULL LEFT JOIN item_partial_remaining r ON r.item_id=sp.item_id AND r.property_id=sp.property_id WHERE sp.item_id=?2 ORDER BY sp.sort,sp.property_id")?;
    let rows=s.query_map(params![o,id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,bool>(3)?,r.get::<_,Option<String>>(4)?,r.get::<_,Option<f64>>(5)?,r.get::<_,i64>(6)?)))?;
    let mut out=Vec::new();
    for row in rows{
        let(pid,title,kind,full,raw,rem,count)=row?;
        if count!=1||!matches!(kind.as_deref(),Some("int"|"float")){return Err(invalid("Некорректное расходуемое свойство"))}
        let norm=dec(raw.as_deref().ok_or_else(||invalid("Не задана норма"))?)?;
        let remaining=if let Some(r)=rem.filter(|_|with_remaining){dec(&r.to_string())?}else{norm};
        if norm<=Decimal::ZERO||remaining<Decimal::ZERO||remaining>norm{return Err(invalid("Некорректная норма или остаток"))}
        out.push(Setting{pid,title:title.ok_or_else(||invalid("Свойство не найдено"))?,norm,remaining,full});
    }Ok(out)
}
pub(crate) fn total(q:i64,s:&Setting)->Result<Decimal,ApiError>{if q<=0{Ok(Decimal::ZERO)}else{add(mul(s.norm,q-1)?,s.remaining)}}
pub(crate) fn calculate(q:i64,settings:&[Setting],amounts:&HashMap<i64,Decimal>)->Result<(i64,HashMap<i64,Decimal>),ApiError>{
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
// A batch may affect several warehouses of the same owner. Reject mixed
// owners explicitly so the existing journal contract remains unambiguous.
fn batch_owner(common:&mut Option<i64>,owner:i64)->Result<(),ApiError>{
    if common.is_some_and(|o|o!=owner){return Err(invalid("Разделите операции по владельцам складов"))}
    *common=Some(owner);Ok(())
}
fn apply_body(c:&Connection,actor:i64,body:Value,agent:&str)->ApiResult{
    let direction=match body["type"].as_str(){Some("operation.replenish")=>"replenish",Some("operation.writeoff")=>"writeoff",_=>return Err(ApiError::Validation("type".into(),"Invalid operation".into()))};
    let writeoff=direction=="writeoff";
    let comment=if body["comment"].is_null(){None}else{
        let s=body["comment"].as_str().filter(|s|s.chars().count()<=1000).ok_or_else(||invalid("Invalid comment"))?.trim();
        if s.is_empty(){None}else{Some(s)}
    };
    let input=body["payload"].as_array().filter(|a|!a.is_empty()&&a.len()<=1000).ok_or_else(||invalid("Invalid payload"))?;
    let mut journal=Vec::new();let mut common=None;
    for r in input{
        let code=r["code"].as_str().map(str::trim).filter(|s|(8..=256).contains(&s.len())).ok_or_else(||invalid("Invalid code"))?;
        let chosen=crate::item_write::number(&r["item_id"],"item_id",1)?;
        let(cid,id)=resolve(c,actor,code,chosen)?;
        let o=access::authorize(c,actor,"item",id,direction)?;batch_owner(&mut common,o)?;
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
            let after=ordinary_after(before,quantity,writeoff)?;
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
    let o=common.ok_or(ApiError::Internal)?;
    let results=journal.iter().map(|r|r.result(o,writeoff)).collect::<Vec<_>>();
    let op=record_as(c,actor,o,direction,comment,None,journal.into_iter().map(|r|(r,None)).collect(),agent)?;
    Ok(json!({"type":body["type"],"comment":comment,"operation":crate::journal::detail(c,o,op)?,"payload":input,"rows":results}))
}
fn record(c:&Connection,o:i64,direction:&str,comment:Option<&str>,source:Option<i64>,journal:Vec<(Row,Option<i64>)>,agent:&str)->Result<i64,ApiError>{record_as(c,o,o,direction,comment,source,journal,agent)}
fn record_as(c:&Connection,actor:i64,o:i64,direction:&str,comment:Option<&str>,source:Option<i64>,journal:Vec<(Row,Option<i64>)>,agent:&str)->Result<i64,ApiError>{
    if journal.is_empty(){return Err(invalid("Нет изменений остатка"))}
    c.execute("INSERT INTO stock_operation(user_id,direction,comment,reversed_operation_id,created_at,updated_at) VALUES(?1,?2,?3,?4,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![actor,direction,comment,source])?;
    let op=c.last_insert_rowid();
    for (row,source_row) in journal{
        let(pid,pt,amount,pb,pa)=match &row.part{Some((id,title,a,b,c))=>(Some(*id),Some(title.as_str()),Some(*a),Some(*b),Some(*c)),None=>(None,None,None,None,None)};
        c.execute("INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after,released_code_id,property_id,property_title,amount,property_before,property_after,source_row_id,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![op,row.id,o,row.title,row.quantity,row.before,row.after,row.released,pid,pt,amount,pb,pa,source_row])?;
        let writeoff=if let (Some(b),Some(a))=(pb,pa){a<b}else{row.after<row.before};
        let mut audit=row.result(o,writeoff);audit["delta"]=json!(row.after-row.before);audit["operation_id"]=json!(op);audit["comment"]=json!(comment);audit["entity_type"]=json!("item");audit["entity_id"]=json!(row.id);
        c.execute("INSERT INTO audit_log(actor_id,owner_id,item_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?2,?3,?4,?5,'127.0.0.1',?6,CURRENT_TIMESTAMP)",params![actor,o,row.id,if writeoff{"operation.writeoff"}else{"operation.replenish"},audit.to_string(),agent])?;
    }Ok(op)
}
fn comment(v:&Value)->Result<Option<&str>,ApiError>{
    if v.is_null(){return Ok(None)}
    let s=v.as_str().filter(|s|s.chars().count()<=1000).ok_or_else(||invalid("Invalid comment"))?.trim();
    Ok(if s.is_empty(){None}else{Some(s)})
}
pub(crate) fn persist_partial(c:&Connection,o:i64,id:i64,after:i64,remaining:HashMap<i64,Decimal>)->Result<(),ApiError>{
    for(pid,r)in remaining{c.execute("INSERT INTO item_partial_remaining(item_id,property_id,remaining,created_at,updated_at) VALUES(?1,?2,?3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) ON CONFLICT(item_id,property_id) DO UPDATE SET remaining=excluded.remaining,updated_at=CURRENT_TIMESTAMP",params![id,pid,real(r)?])?;}
    update(c,o,id,after)
}
#[allow(dead_code)]
pub(crate) fn norm_journal(c:&Connection,o:i64,id:i64,title:&str,old_q:i64,new_q:i64,old:&[Setting],next:&[Setting],initial:bool,agent:&str)->Result<(),ApiError>{
    norm_journal_as(c,o,o,id,title,old_q,new_q,old,next,initial,agent)
}
pub(crate) fn norm_journal_as(c:&Connection,actor:i64,o:i64,id:i64,title:&str,old_q:i64,new_q:i64,old:&[Setting],next:&[Setting],initial:bool,agent:&str)->Result<(),ApiError>{
    let mut replenish=Vec::new();let mut writeoff=Vec::new();
    for x in next{
        let b=if initial{Decimal::ZERO}else if let Some(p)=old.iter().find(|p|p.pid==x.pid){total(old_q,p)?}else{continue};
        let a=total(new_q,x)?;
        if a==b{continue}
        let row=(Row{code:String::new(),id,title:title.into(),before:old_q,after:new_q,quantity:0,released:None,part:Some((x.pid,x.title.clone(),real(sub(a,b)?.abs())?,real(b)?,real(a)?))},None);
        if a>b{replenish.push(row)}else{writeoff.push(row)}
    }
    let comment=if initial{"Заведение карточки"}else{"Изменение нормы"};
    for (direction,rows) in [("replenish",replenish),("writeoff",writeoff)]{if !rows.is_empty(){record_as(c,actor,o,direction,Some(comment),None,rows,agent)?;}}
    Ok(())
}
fn direction_weight(rows:&[(Row,Option<i64>)])->Result<&'static str,ApiError>{
    let mut net=Decimal::ZERO;
    for(r,_)in rows{
        let d=if let Some((_,_,_,b,a))=r.part{sub(dec(&a.to_string())?,dec(&b.to_string())?)?}else{Decimal::from(r.after-r.before)};
        net=add(net,d)?;
    }Ok(if net<Decimal::ZERO{"writeoff"}else{"replenish"})
}
fn correct_body(c:&Connection,actor:i64,body:Value,agent:&str)->ApiResult{
    let list=body["payload"].as_array().filter(|v|!v.is_empty()&&v.len()<=50).ok_or_else(||invalid("Invalid correction payload"))?;
    let mut journal=Vec::new();let mut seen=std::collections::HashSet::new();let mut common=None;
    for r in list{
        let id=crate::item_write::number(&r["item_id"],"item_id",1)?.ok_or_else(||invalid("Invalid item id"))?;
        if !seen.insert(id){return Err(invalid("Предмет указан дважды"))}
        let o=access::authorize(c,actor,"item",id,"correct")?;batch_owner(&mut common,o)?;
        let item=payload(c,o,"item",id)?;
        let before=item["quantity"].as_i64().unwrap_or(1);
        if before<0||item["release_code_on_writeoff"]==true{return Err(invalid("Некорректный остаток или индивидуальные коды"))}
        let title=item["title"].as_str().ok_or(ApiError::Internal)?.to_owned();
        let cfg=settings(c,o,id)?;
        let empty=Vec::new();
        let parts=if r["properties"].is_null(){&empty}else{r["properties"].as_array().filter(|v|v.len()<=100).ok_or_else(||invalid("Invalid properties"))?};
        if cfg.is_empty(){
            if !parts.is_empty()||item["partial_writeoff"]==true{return Err(invalid("Не настроено частичное списание"))}
            let Some(after)=crate::item_write::number(&r["quantity"],"quantity",0)? else{continue};
            if after==before{continue}
            update(c,o,id,after)?;
            journal.push((Row{code:String::new(),id,title,before,after,quantity:after.abs_diff(before) as i64,released:None,part:None},None));
        }else{
            let mut amounts=HashMap::new();let mut order=Vec::new();let mut seen=std::collections::HashSet::new();
            for p in parts{
                let pid=p["property_id"].as_i64().ok_or_else(||invalid("Invalid property id"))?;
                if !seen.insert(pid){return Err(invalid("Свойство указано дважды"))}
                let s=cfg.iter().find(|s|s.pid==pid).ok_or_else(||invalid("Неизвестное свойство"))?;
                let actual=decimal(&p["actual"])?;if actual<Decimal::ZERO{return Err(invalid("Отрицательный остаток"))}
                let delta=sub(actual,total(before,s)?)?;
                if !delta.is_zero(){amounts.insert(pid,delta);order.push(pid);}
            }
            if amounts.is_empty(){continue}
            let(after,rem)=calculate(before,&cfg,&amounts)?;
            persist_partial(c,o,id,after,rem)?;
            for(i,pid)in order.iter().enumerate(){
                let s=cfg.iter().find(|s|s.pid==*pid).ok_or(ApiError::Internal)?;
                let b=total(before,s)?;let d=amounts[pid];let a=add(b,d)?;
                journal.push((Row{code:String::new(),id,title:title.clone(),before,after,quantity:if i+1==order.len(){after.abs_diff(before) as i64}else{0},released:None,part:Some((*pid,s.title.clone(),real(d.abs())?,real(b)?,real(a)?))},None));
            }
        }
    }
    let direction=direction_weight(&journal)?;
    let label=match comment(&body["comment"])?{Some(s)=>format!("Корректировка: {s}"),None=>"Корректировка".into()};
    let o=common.ok_or_else(||invalid("Нет изменений остатка"))?;
    let op=record_as(c,actor,o,direction,Some(&label),None,journal,agent)?;
    Ok(json!({"data":crate::journal::detail(c,o,op)?}))
}
#[derive(Clone)]
struct Selection{rid:i64,id:i64,title:String,quantity:i64,amount:Option<Decimal>,pid:Option<i64>,released:Option<i64>,writeoff:bool,done:Decimal}
fn reverse_body(c:&Connection,actor:i64,op:i64,body:Value,agent:&str)->ApiResult{
    let list=body["rows"].as_array().filter(|v|!v.is_empty()&&v.len()<=1000).ok_or_else(||invalid("Invalid rows"))?;
    let mut common=None;
    // Authorize every selected row, not just the operation header. Old
    // operations may contain items that have since been moved to private stores.
    use rusqlite::OptionalExtension;
    for v in list{
        let rid=v["row_id"].as_i64().ok_or_else(||invalid("Invalid row id"))?;
        let (id,owner)=c.query_row("SELECT item_id,owner_id FROM stock_operation_item WHERE id=?1 AND operation_id=?2",params![rid,op],|r|Ok((r.get::<_,Option<i64>>(0)?,r.get::<_,Option<i64>>(1)?))).optional()?.ok_or(ApiError::Missing)?;
        let actual=access::authorize(c,actor,"item",id.ok_or(ApiError::Missing)?,"return")?;
        if owner!=Some(actual){return Err(ApiError::Forbidden)}
        batch_owner(&mut common,actual)?;
    }
    let o=common.ok_or(ApiError::Missing)?;
    let original=crate::journal::detail(c,o,op)?;
    if original["is_reversal"]==true{return Err(invalid("Возврат нельзя отменить"))}
    let mut selections=Vec::new();let mut seen=std::collections::HashSet::new();
    for v in list{
        let rid=v["row_id"].as_i64().ok_or_else(||invalid("Invalid row id"))?;
        if !seen.insert(rid){return Err(invalid("Строка указана дважды"))}
        let r=original["rows"].as_array().and_then(|a|a.iter().find(|r|r["id"].as_i64()==Some(rid))).ok_or_else(||invalid("Строка не принадлежит операции"))?;
        let id=r["item_id"].as_i64().ok_or_else(||invalid("Предмет удалён"))?;
        let title=r["item_title"].as_str().ok_or(ApiError::Internal)?.to_owned();
        let quantity=crate::item_write::number(&v["quantity"],"quantity",1)?.ok_or_else(||invalid("Invalid quantity"))?;
        let (amount,done,writeoff)=if r["amount"].is_number(){
            let amount=if v["amount"].is_null(){Decimal::from(quantity)}else{decimal(&v["amount"])?};
            let done=decimal(&r["reversed_amount"])?;
            if amount<=Decimal::ZERO||amount>sub(decimal(&r["amount"])?,done)?{return Err(invalid("Превышен остаток возврата"))}
            let writeoff=match(r["property_before"].as_f64(),r["property_after"].as_f64()){(Some(b),Some(a))if b!=a=>a>b,_=>original["direction"]=="replenish"};
            (Some(amount),done,writeoff)
        }else{
            if quantity>r["quantity"].as_i64().ok_or(ApiError::Internal)?-r["reversed_quantity"].as_i64().ok_or(ApiError::Internal)?{return Err(invalid("Превышен остаток возврата"))}
            let writeoff=match(r["before"].as_i64(),r["after"].as_i64()){(Some(b),Some(a))if b!=a=>a>b,_=>original["direction"]=="replenish"};
            (None,Decimal::ZERO,writeoff)
        };
        selections.push(Selection{rid,id,title,quantity,amount,pid:r["property_id"].as_i64(),released:r["released_code_id"].as_i64(),writeoff,done});
    }
    let mut journal=Vec::new();let mut processed=std::collections::HashSet::new();
    for r in &selections{
        if !processed.insert(r.rid){continue}
        let item=payload(c,o,"item",r.id)?;
        let before=item["quantity"].as_i64().unwrap_or(1);
        if before<0{return Err(invalid("Некорректный остаток"))}
        let cfg=settings(c,o,r.id)?;
        if r.amount.is_some(){
            if cfg.is_empty()||item["release_code_on_writeoff"]==true{return Err(invalid("Режим учёта изменён"))}
            let group=selections.iter().filter(|x|x.id==r.id&&x.amount.is_some()).collect::<Vec<_>>();
            let mut amounts=HashMap::new();
            for g in &group{
                processed.insert(g.rid);
                let pid=g.pid.ok_or_else(||invalid("Свойство удалено"))?;
                let amount=g.amount.ok_or(ApiError::Internal)?;
                let signed=if g.writeoff{-amount}else{amount};
                let old=amounts.get(&pid).copied().unwrap_or(Decimal::ZERO);
                amounts.insert(pid,add(old,signed)?);
            }
            let(after,rem)=calculate(before,&cfg,&amounts)?;
            persist_partial(c,o,r.id,after,rem)?;
            let mut progress=HashMap::new();
            let count=group.len();
            for(i,g) in group.into_iter().enumerate(){
                let pid=g.pid.ok_or(ApiError::Internal)?;let amount=g.amount.ok_or(ApiError::Internal)?;
                let s=cfg.iter().find(|s|s.pid==pid).ok_or_else(||invalid("Свойство удалено"))?;
                let b=progress.get(&pid).copied().unwrap_or(total(before,s)?);
                let a=add(b,if g.writeoff{-amount}else{amount})?;progress.insert(pid,a);
                journal.push((Row{code:String::new(),id:r.id,title:g.title.clone(),before,after,quantity:if i+1==count{after.abs_diff(before) as i64}else{0},released:None,part:Some((pid,s.title.clone(),real(amount)?,real(b)?,real(a)?))},Some(g.rid)));
                c.execute("UPDATE stock_operation_item SET reversed_amount=?1,updated_at=CURRENT_TIMESTAMP WHERE id=?2 AND owner_id=?3",params![real(add(g.done,amount)?)?,g.rid,o])?;
            }
        }else{
            if !cfg.is_empty()||item["partial_writeoff"]==true{return Err(invalid("Режим учёта изменён"))}
            let after=if r.writeoff{before.checked_sub(r.quantity).filter(|n|*n>=0)}else{before.checked_add(r.quantity)}.ok_or_else(||invalid("Недостаточный или слишком большой остаток"))?;
            let coded=item["release_code_on_writeoff"]==true;
            if coded&&r.writeoff{return Err(invalid("Необходимо выбрать конкретные коды"))}
            if coded||r.released.is_some(){
                let cid=r.released.filter(|_|r.quantity==1&&!r.writeoff).ok_or_else(||invalid("Нужен свободный исходный код"))?;
                if c.execute("UPDATE code SET item_id=?1,sort=(SELECT COALESCE(max(sort),0)+1 FROM code WHERE item_id=?1),updated_at=CURRENT_TIMESTAMP WHERE id=?2 AND user_id=?3 AND item_id IS NULL AND store_id IS NULL",params![r.id,cid,o])?!=1{return Err(invalid("Исходный код уже занят или удалён"))}
                if coded{let n:i64=c.query_row("SELECT count(*) FROM code WHERE item_id=?1",[r.id],|r|r.get(0))?;if n!=after{return Err(invalid("Количество не совпадает с числом кодов"))}}
            }
            update(c,o,r.id,after)?;
            journal.push((Row{code:String::new(),id:r.id,title:r.title.clone(),before,after,quantity:r.quantity,released:None,part:None},Some(r.rid)));
            c.execute("UPDATE stock_operation_item SET reversed_quantity=reversed_quantity+?1,released_code_id=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=?2 AND owner_id=?3",params![r.quantity,r.rid,o])?;
        }
    }
    let direction=direction_weight(&journal)?;
    let fallback=format!("Возврат операции №{op}");let label=comment(&body["comment"])?.unwrap_or(&fallback);
    let id=record_as(c,actor,o,direction,Some(label),Some(op),journal,agent)?;
    c.execute("UPDATE stock_operation SET reversed_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1",[op])?;
    Ok(json!({"data":crate::journal::detail(c,o,id)?}))
}
// Optional client-generated request identity. Receipts are committed in the
// same transaction as the stock change, including the movement and audit.
// No cached resource data is returned after permissions may have changed.
pub(crate) fn request_id(body:&Value)->Result<Option<String>,ApiError>{
    match body.get("request_id"){
        None=>Ok(None),
        Some(v)=>v.as_str().filter(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f')))
            .map(|s|Some(s.to_owned())).ok_or_else(||ApiError::Validation("request_id".into(),"Некорректный идентификатор операции".into()))
    }
}
pub(crate) const REQUEST_ACTION:&str="stock.request_committed";
pub(crate) fn already_committed(id:i64)->ApiError{
    ApiError::Validation("request_id".into(),format!("Операция №{id} уже выполнена; повторное изменение остатка не произведено. Проверьте журнал движений."))
}
fn with_request(c:&Connection,actor:i64,key:Option<&str>,run:impl FnOnce()->ApiResult)->ApiResult{
    if let Some(key)=key{
        let found:Option<i64>=c.query_row("SELECT CAST(json_extract(payload,'$.operation_id') AS INTEGER) FROM audit_log WHERE owner_id=?1 AND actor_id=?1 AND action=?2 AND json_extract(payload,'$.request_id')=?3 ORDER BY id DESC LIMIT 1",params![actor,REQUEST_ACTION,key],|r|r.get(0)).optional()?;
        if let Some(id)=found{return Err(already_committed(id))}
    }
    let result=run()?;
    if let Some(key)=key{
        let id=result["operation"]["id"].as_i64().or_else(||result["data"]["id"].as_i64()).ok_or(ApiError::Internal)?;
        let payload=json!({"request_id":key,"operation_id":id}).to_string();
        c.execute("INSERT INTO audit_log(actor_id,owner_id,action,payload,created_at) VALUES(?1,?1,?2,?3,CURRENT_TIMESTAMP)",params![actor,REQUEST_ACTION,payload])?;
    }
    Ok(result)
}
pub(crate) async fn correct(Scoped(a):Scoped,h:HeaderMap,Json(body):Json<Value>)->Result<(StatusCode,Json<Value>),ApiError>{
    let key=request_id(&body)?;let agent=auth::agent(&h);Ok((StatusCode::CREATED,Json(writes::run(a,move|c,o|with_request(c,o,key.as_deref(),||correct_body(c,o,body,&agent))).await?)))
}
pub(crate) async fn reverse(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap,Json(body):Json<Value>)->Result<(StatusCode,Json<Value>),ApiError>{
    let key=request_id(&body)?;let agent=auth::agent(&h);Ok((StatusCode::CREATED,Json(writes::run(a,move|c,o|with_request(c,o,key.as_deref(),||reverse_body(c,o,id,body,&agent))).await?)))
}

pub(crate) async fn apply(Scoped(a):Scoped,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>,ApiError>{
    let key=request_id(&body)?;let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|with_request(c,o,key.as_deref(),||apply_body(c,o,body,&agent))).await?))
}
#[cfg(test)]
#[path = "tests/operations.rs"]
mod tests;
