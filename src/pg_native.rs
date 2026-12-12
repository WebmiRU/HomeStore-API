//! Native PostgreSQL 19 repository primitives. Not exposed as HTTP routes
//! until the remaining authorization, partial/coded stock and resource
//! contracts are ported. All identifiers here are static and values bound.
use super::{require_version,bad,Result};
use crate::{ApiError,operations};
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet,HashMap};
use rust_decimal::Decimal;
use operations::{Setting,dec,real,total,add,sub,calculate,ordinary_after};
use tokio_postgres::{Client,GenericClient,Transaction};

fn db_error(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL repository SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));
    ApiError::Internal
}

// The same direct and unique recursive counts as the SQLite catalog.
pub(super) async fn category_counts(c:&impl GenericClient,owner:i64)->Result<Vec<Value>>{
    let rows=c.query(r#"
        WITH RECURSIVE tree(root_id,id) AS (
            SELECT id,id FROM public.category WHERE user_id=$1 AND deleted_at IS NULL
            UNION
            SELECT t.root_id,x.id FROM tree t JOIN public.category x ON x.parent_id=t.id
            WHERE x.user_id=$1 AND x.deleted_at IS NULL
        ), direct AS (
            SELECT category_id,count(*) AS n FROM public.item
            WHERE user_id=$1 AND deleted_at IS NULL GROUP BY category_id
        ), totals AS (
            SELECT t.root_id,count(DISTINCT i.id) AS n FROM tree t
            JOIN public.item i ON i.category_id=t.id
            WHERE i.user_id=$1 AND i.deleted_at IS NULL GROUP BY t.root_id
        )
        SELECT c.id,c.title,COALESCE(d.n,0),COALESCE(t.n,0)
        FROM public.category c LEFT JOIN direct d ON d.category_id=c.id
        LEFT JOIN totals t ON t.root_id=c.id
        WHERE c.user_id=$1 AND c.deleted_at IS NULL ORDER BY c.id
    "#,&[&owner]).await.map_err(db_error)?;
    Ok(rows.iter().map(|r|json!({"id":r.get::<_,i64>(0),"title":r.get::<_,String>(1),"items_count":r.get::<_,i64>(2),"items_total":r.get::<_,i64>(3)})).collect())
}

// PostgreSQL 19 returns the existing content-addressed image in the same
// statement; no UPDATE of metadata and no race between INSERT and SELECT.
// Caller must validate file content and finish storage/authorization in its
// transaction before granting visibility or attaching the image.
pub(super) async fn image_record(tx:&Transaction<'_>,path:&str,hash:&str,mime:&str,width:Option<i64>,height:Option<i64>,name:&str,size:i64)->Result<i64>{
    if hash.len()!=64||!hash.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))||
        !path.strip_prefix("images/src/").is_some_and(|s|s.starts_with(hash)&&crate::media::valid_filename(s))||size<=0||size>20*1024*1024{
        return Err(bad("Некорректное изображение"))
    }
    let row=tx.query_one("INSERT INTO public.image(path,sha256,mime,width,height,original_name,size,created_at,updated_at)
        VALUES($1,$2,$3,$4,$5,$6,$7,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)
        ON CONFLICT(sha256) DO SELECT FOR KEY SHARE RETURNING id,path,mime,size",
        &[&path,&hash,&mime,&width,&height,&name,&size]).await.map_err(db_error)?;
    if row.get::<_,Option<String>>(1).as_deref()!=Some(path)||row.get::<_,Option<String>>(2).as_deref()!=Some(mime)||row.get::<_,Option<i64>>(3)!=Some(size){
        return Err(bad("Метаданные существующего изображения не совпадают"))
    }
    Ok(row.get(0))
}


pub(super) struct OrdinaryLine{pub id:i64,pub code:String,pub quantity:i64}
pub(super) enum Change{Units(i64),Parts(Vec<(i64,Decimal)>)}
pub(super) struct ScanLine{pub id:i64,pub code:String,pub change:Change}
struct Stock{title:String,quantity:i64,coded:bool,partial:bool}
async fn begin<'a>(c:&'a mut Client,owner:i64,token:Option<&str>)->Result<Transaction<'a>>{
    require_version(c).await?;
    if owner<=0{return Err(ApiError::Forbidden)}
    let tx=c.transaction().await.map_err(db_error)?;
    tx.batch_execute("SET LOCAL lock_timeout='5s'; SET LOCAL statement_timeout='30s'").await.map_err(db_error)?;
    super::session::check_actor(&tx,owner,token).await?;
    Ok(tx)
}
// Serialize only requests carrying the same identity. A receipt is written
// in the stock transaction, so neither a failed write nor a lost response
// can cause a second successful mutation when the client reuses its key.
async fn check_request(tx:&Transaction<'_>,actor:i64,key:Option<&str>)->Result<()>{
    if let Some(key)=key{
        tx.query_one("SELECT pg_advisory_xact_lock(70461218,hashtext($1))",&[&key]).await.map_err(db_error)?;
        if let Some(row)=tx.query_opt("SELECT (payload->>'operation_id')::bigint FROM public.audit_log WHERE owner_id=$1 AND actor_id=$1 AND action=$2 AND payload->>'request_id'=$3 ORDER BY id DESC LIMIT 1",&[&actor,&crate::operations::REQUEST_ACTION,&key]).await.map_err(db_error)?{
            return Err(crate::operations::already_committed(row.get(0)))
        }
    }
    Ok(())
}
async fn finish_request(tx:&Transaction<'_>,actor:i64,key:Option<&str>,result:&Value)->Result<()>{
    if let Some(key)=key{
        let id=result["id"].as_i64().ok_or(ApiError::Internal)?;
        let payload=json!({"request_id":key,"operation_id":id}).to_string();
        tx.execute("INSERT INTO public.audit_log(actor_id,owner_id,action,payload,created_at) VALUES($1,$1,$2,$3::text::jsonb,CURRENT_TIMESTAMP)",&[&actor,&crate::operations::REQUEST_ACTION,&payload]).await.map_err(db_error)?;
    }
    Ok(())
}
async fn lock_stock(tx:&Transaction<'_>,owner:i64,ids:Vec<i64>)->Result<BTreeMap<i64,Stock>>{
    let ids=ids.into_iter().collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>();
    let rows=tx.query("SELECT id,title,COALESCE(quantity,1),release_code_on_writeoff,partial_writeoff
        FROM public.item WHERE user_id=$1 AND deleted_at IS NULL AND id=ANY($2) ORDER BY id FOR UPDATE",&[&owner,&ids]).await.map_err(db_error)?;
    if rows.len()!=ids.len(){return Err(ApiError::Missing)}
    Ok(rows.into_iter().map(|r|(r.get(0),Stock{title:r.get(1),quantity:r.get(2),coded:r.get(3),partial:r.get(4)})).collect())
}
pub(super) async fn settings(tx:&Transaction<'_>,owner:i64,id:i64)->Result<Vec<Setting>>{
    load_settings(tx,owner,id,true).await
}
pub(super) async fn load_settings(tx:&Transaction<'_>,owner:i64,id:i64,with_remaining:bool)->Result<Vec<Setting>>{
    let rows=tx.query("SELECT sp.property_id,p.title,p.type,sp.is_full_reason,
        (SELECT ip.value FROM public.item_property ip WHERE ip.item_id=sp.item_id AND ip.property_id=sp.property_id ORDER BY ip.sort,ip.id LIMIT 1),
        r.remaining,(SELECT count(*) FROM public.item_property ip WHERE ip.item_id=sp.item_id AND ip.property_id=sp.property_id)
        FROM public.item_partial_property sp LEFT JOIN public.property p ON p.id=sp.property_id AND p.user_id=$1 AND p.deleted_at IS NULL
        LEFT JOIN public.item_partial_remaining r ON r.item_id=sp.item_id AND r.property_id=sp.property_id WHERE sp.item_id=$2 ORDER BY sp.sort,sp.property_id",&[&owner,&id]).await.map_err(db_error)?;
    let mut out=Vec::new();
    for r in rows{
        let kind:Option<String>=r.get(2);let raw:Option<String>=r.get(4);
        if r.get::<_,i64>(6)!=1||!matches!(kind.as_deref(),Some("int"|"float")){return Err(bad("Некорректное расходуемое свойство"))}
        let norm=dec(raw.as_deref().ok_or_else(||bad("Не задана норма"))?)?;
        let rem:Option<f64>=r.get(5);
        let remaining=if let Some(v)=rem.filter(|_|with_remaining){dec(&v.to_string())?}else{norm};
        if norm<=Decimal::ZERO||remaining<Decimal::ZERO||remaining>norm{return Err(bad("Некорректная норма или остаток"))}
        out.push(Setting{pid:r.get(0),title:r.get::<_,Option<String>>(1).ok_or(ApiError::Missing)?,norm,remaining,full:r.get(3)});
    }
    Ok(out)
}
async fn update(tx:&Transaction<'_>,owner:i64,id:i64,after:i64)->Result<()>{
    if tx.execute("UPDATE public.item SET quantity=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2 AND user_id=$3 AND deleted_at IS NULL",&[&after,&id,&owner]).await.map_err(db_error)?!=1{return Err(ApiError::Missing)}
    Ok(())
}
pub(super) async fn persist_parts(tx:&Transaction<'_>,owner:i64,id:i64,after:i64,remaining:HashMap<i64,Decimal>)->Result<()>{
    for(pid,r)in remaining{
        let rem=real(r)?;
        tx.execute("INSERT INTO public.item_partial_remaining(item_id,property_id,remaining,created_at,updated_at) VALUES($1,$2,$3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)
            ON CONFLICT(item_id,property_id) DO UPDATE SET remaining=excluded.remaining,updated_at=CURRENT_TIMESTAMP",&[&id,&pid,&rem]).await.map_err(db_error)?;
    }
    update(tx,owner,id,after).await
}
pub(super) struct Entry{ pub id:i64,pub title:String,pub code:String,pub before:i64,pub after:i64,pub quantity:i64,pub released:Option<i64>,pub part:Option<(i64,String,f64,f64,f64)>,pub source:Option<i64> }
pub(super) async fn record(tx:&Transaction<'_>,owner:i64,direction:&str,comment:Option<&str>,source:Option<i64>,entries:Vec<Entry>,agent:&str)->Result<Value>{
    record_as(tx,owner,owner,direction,comment,source,entries,agent).await
}
pub(super) async fn record_as(tx:&Transaction<'_>,actor:i64,owner:i64,direction:&str,comment:Option<&str>,source:Option<i64>,entries:Vec<Entry>,agent:&str)->Result<Value>{
    if entries.is_empty(){return Err(bad("Нет изменений остатка"))}
    let op:i64=tx.query_one("INSERT INTO public.stock_operation(user_id,direction,comment,reversed_operation_id,created_at,updated_at)
        VALUES($1,$2,$3,$4,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&actor,&direction,&comment,&source]).await.map_err(db_error)?.get(0);
    for e in entries{
        let(pid,pt,amount,pb,pa)=match &e.part{Some((id,title,a,b,c))=>(Some(*id),Some(title.as_str()),Some(*a),Some(*b),Some(*c)),None=>(None,None,None,None,None)};
        let _row_id:i64=tx.query_one("INSERT INTO public.stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after,released_code_id,property_id,property_title,amount,property_before,property_after,source_row_id,created_at,updated_at)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",
            &[&op,&e.id,&owner,&e.title,&e.quantity,&e.before,&e.after,&e.released,&pid,&pt,&amount,&pb,&pa,&e.source]).await.map_err(db_error)?.get(0);
        let writeoff=match(pb,pa){(Some(b),Some(a))=>a<b,_=>e.after<e.before};
        let action=if writeoff{"operation.writeoff"}else{"operation.replenish"};
        let mut audit=json!({"code":e.code,"item_id":e.id,"title":e.title,"owner_id":owner,"before":e.before,"after":e.after,"delta":e.after-e.before,"released_code_id":e.released,"operation_id":op,"comment":comment,"entity_type":"item","entity_id":e.id});
        if let Some(pid)=pid{audit["property_id"]=json!(pid);audit["property_title"]=json!(pt);audit["amount"]=json!(amount);audit["property_before"]=json!(pb);audit["property_after"]=json!(pa);audit["is_writeoff"]=json!(writeoff);}
        tx.execute("INSERT INTO public.audit_log(actor_id,owner_id,item_id,action,payload,client_ip,user_agent,created_at)
            VALUES($1,$2,$3,$4,$5::text::jsonb,'127.0.0.1',$6,CURRENT_TIMESTAMP)",&[&actor,&owner,&e.id,&action,&audit.to_string(),&agent]).await.map_err(db_error)?;
    }
    super::journal::visible_detail(tx,actor,op).await
}
fn validate_lines(lines:&[ScanLine],comment:Option<&str>)->Result<()>{
    if lines.is_empty()||lines.len()>1000||comment.is_some_and(|s|s.chars().count()>1000)||
        lines.iter().any(|l|l.id<0||!(8..=256).contains(&l.code.trim().len())){return Err(bad("Некорректная операция"))}
    Ok(())
}
pub(super) async fn ordinary_batch(c:&mut Client,owner:i64,lines:&[OrdinaryLine],writeoff:bool,comment:Option<&str>,agent:&str)->Result<Value>{
    let lines=lines.iter().map(|l|ScanLine{id:l.id,code:l.code.clone(),change:Change::Units(l.quantity)}).collect::<Vec<_>>();
    scan_batch(c,owner,&lines,writeoff,comment,agent).await
}
pub(super) async fn scan_batch(c:&mut Client,owner:i64,lines:&[ScanLine],writeoff:bool,comment:Option<&str>,agent:&str)->Result<Value>{
    scan_batch_as(c,owner,None,lines,writeoff,comment,agent,None).await
}
pub(super) async fn scan_batch_as(c:&mut Client,owner:i64,token:Option<&str>,lines:&[ScanLine],writeoff:bool,comment:Option<&str>,agent:&str,request:Option<&str>)->Result<Value>{
    validate_lines(lines,comment)?;
    let actor=owner;
    let tx=begin(c,actor,token).await?;
    check_request(&tx,actor,request).await?;
    let mut resolved=Vec::new();
    for l in lines{
        let(a,b,d)=crate::candidates(&l.code);
        // Existing scanner contract: no implicit choice when a barcode is
        // attached to multiple cards, and no stock operations on a store code.
        let store_sql=format!("{} SELECT EXISTS(SELECT 1 FROM public.code c JOIN public.store s ON s.id=c.store_id WHERE {} AND c.code IN($2,$3,$4))",super::access_pg::TREE,super::access_pg::predicate("store","s"));
        if tx.query_one(&store_sql,&[&actor,&a,&b,&d]).await.map_err(db_error)?.get::<_,bool>(0){
            return Err(bad("Хранилище нельзя списать или пополнить"))
        }
        let item_sql=format!("{} SELECT DISTINCT i.id FROM public.code c JOIN public.item i ON i.id=c.item_id WHERE {} AND c.code IN($2,$3,$4) AND c.user_id=i.user_id",super::access_pg::TREE,super::access_pg::predicate("item","i"));
        let rows=tx.query(&item_sql,&[&actor,&a,&b,&d]).await.map_err(db_error)?;
        let ids=rows.iter().map(|r|r.get::<_,i64>(0)).collect::<Vec<_>>();
        let id=if l.id>0{if !ids.contains(&l.id){return Err(bad("Код не принадлежит выбранному предмету"))}l.id}
            else if ids.len()==1{ids[0]}else{return Err(bad("Код не найден или неоднозначен — выберите предмет"))};
        resolved.push(id);
    }
    let owner=super::access_pg::stock_owner(&tx,actor,&resolved,if writeoff{"writeoff"}else{"replenish"}).await?;
    let mut stock=lock_stock(&tx,owner,resolved.clone()).await?;
    let mut entries=Vec::new();
    for (l,id) in lines.iter().zip(resolved){
        let(a,b,d)=crate::candidates(&l.code);
        // Lock the code row itself: changing its assignment must serialize.
        let cid:i64=tx.query_opt("SELECT id FROM public.code WHERE item_id=$1 AND user_id=$2 AND code IN($3,$4,$5) ORDER BY sort,id DESC LIMIT 1 FOR UPDATE",&[&id,&owner,&a,&b,&d]).await.map_err(db_error)?.ok_or_else(||bad("Код не принадлежит выбранному предмету"))?.get(0);
        let item=stock.get_mut(&id).ok_or(ApiError::Internal)?;
        let before=item.quantity;let cfg=settings(&tx,owner,id).await?;
        if (item.partial&&cfg.is_empty())||(item.coded&&!cfg.is_empty()){return Err(bad("Некорректные настройки списания"))}
        let after;
        match &l.change{
            Change::Units(q)=>{
                if !cfg.is_empty()||(!item.coded&&*q<=0)||item.coded&&!writeoff{return Err(bad("Некорректный режим списания"))}
                let quantity=if item.coded{1}else{*q};
                after=ordinary_after(before,quantity,writeoff)?;
                let released=if item.coded{
                    if tx.execute("UPDATE public.code SET item_id=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND item_id=$2",&[&cid,&id]).await.map_err(db_error)?!=1{return Err(bad("Код уже списан"))}
                    let n:i64=tx.query_one("SELECT count(*) FROM public.code WHERE item_id=$1",&[&id]).await.map_err(db_error)?.get(0);
                    if n!=after{return Err(bad("Количество не совпадает с числом кодов"))}Some(cid)
                }else{None};
                update(&tx,owner,id,after).await?;
                entries.push(Entry{id:id,title:item.title.clone(),code:l.code.clone(),before,after,quantity,released,part:None,source:None});
            }
            Change::Parts(parts)=>{
                if cfg.is_empty()||item.coded||parts.is_empty()||parts.len()>20{return Err(bad("Укажите расход по свойствам"))}
                let mut amounts=HashMap::new();
                for(pid,amount)in parts{
                    if *pid<=0||*amount<=Decimal::ZERO||amounts.insert(*pid,if writeoff{-*amount}else{*amount}).is_some(){return Err(bad("Некорректное или повторное свойство"))}
                }
                let(next,rem)=calculate(before,&cfg,&amounts)?;after=next;
                persist_parts(&tx,owner,id,after,rem).await?;
                for(i,(pid,amount))in parts.iter().enumerate(){
                    let s=cfg.iter().find(|s|s.pid==*pid).ok_or(ApiError::Internal)?;
                    let b=total(before,s)?;let a=add(b,amounts[pid])?;
                    entries.push(Entry{id:id,title:item.title.clone(),code:l.code.clone(),before,after,quantity:if i+1==parts.len(){after.abs_diff(before) as i64}else{0},released:None,part:Some((*pid,s.title.clone(),real(*amount)?,real(b)?,real(a)?)),source:None});
                }
            }
        }
        item.quantity=after;
    }
    let scan_rows=entries.iter().map(|e|{
        let mut v=json!({"code":e.code,"item_id":e.id,"title":e.title,"owner_id":owner,"before":e.before,"after":e.after,"delta":e.quantity,"released_code_id":e.released});
        if let Some((id,title,amount,b,a))=&e.part{
            v["delta"]=json!(e.after-e.before);v["property_id"]=json!(id);v["property_title"]=json!(title);
            v["amount"]=json!(amount);v["property_before"]=json!(b);v["property_after"]=json!(a);v["is_writeoff"]=json!(writeoff);
        }v
    }).collect::<Vec<_>>();
    let mut result=record_as(&tx,actor,owner,if writeoff{"writeoff"}else{"replenish"},comment,None,entries,agent).await?;
    result["scan_rows"]=json!(scan_rows);
    finish_request(&tx,actor,request,&result).await?;
    tx.commit().await.map_err(db_error)?;Ok(result)
}

fn direction(entries:&[Entry])->Result<&'static str>{
    let mut net=Decimal::ZERO;
    for e in entries{
        let delta=if let Some((_,_,_,b,a))=e.part{sub(dec(&a.to_string())?,dec(&b.to_string())?)?}else{Decimal::from(e.after-e.before)};
        net=add(net,delta)?;
    }
    Ok(if net<Decimal::ZERO{"writeoff"}else{"replenish"})
}
pub(super) struct Correction{pub id:i64,pub quantity:Option<i64>,pub actual:Vec<(i64,Decimal)>}
pub(super) async fn correct(c:&mut Client,owner:i64,lines:&[Correction],comment:Option<&str>,agent:&str)->Result<Value>{
    correct_as(c,owner,None,lines,comment,agent,None).await
}
pub(super) async fn correct_as(c:&mut Client,owner:i64,token:Option<&str>,lines:&[Correction],comment:Option<&str>,agent:&str,request:Option<&str>)->Result<Value>{
    if lines.is_empty()||lines.len()>50||comment.is_some_and(|s|s.chars().count()>1000)||lines.iter().any(|l|l.id<=0||l.actual.len()>100){
        return Err(bad("Некорректная корректировка"))
    }
    let ids=lines.iter().map(|l|l.id).collect::<BTreeSet<_>>();
    if ids.len()!=lines.len(){return Err(bad("Предмет указан дважды"))}
    let actor=owner;
    let tx=begin(c,actor,token).await?;
    check_request(&tx,actor,request).await?;
    let ids=ids.into_iter().collect::<Vec<_>>();
    let owner=super::access_pg::stock_owner(&tx,actor,&ids,"correct").await?;
    let stock=lock_stock(&tx,owner,ids).await?;
    let mut entries=Vec::new();
    for l in lines{
        let item=&stock[&l.id];let before=item.quantity;
        if before<0||item.coded{return Err(bad("Некорректный остаток или индивидуальные коды"))}
        let cfg=settings(&tx,owner,l.id).await?;
        if cfg.is_empty(){
            if item.partial||!l.actual.is_empty(){return Err(bad("Не настроено частичное списание"))}
            let Some(after)=l.quantity else{continue};
            if after<0{return Err(bad("Отрицательный остаток"))}
            if before==after{continue}
            update(&tx,owner,l.id,after).await?;
            entries.push(Entry{id:l.id,title:item.title.clone(),code:String::new(),before,after,quantity:after.abs_diff(before) as i64,released:None,part:None,source:None});
        }else{
            let mut amounts=HashMap::new();let mut order=Vec::new();let mut seen=BTreeSet::new();
            for(pid,actual)in &l.actual{
                if *actual<Decimal::ZERO||!seen.insert(*pid){return Err(bad("Некорректное или повторное свойство"))}
                let s=cfg.iter().find(|s|s.pid==*pid).ok_or_else(||bad("Неизвестное свойство"))?;
                let delta=sub(*actual,total(before,s)?)?;
                if !delta.is_zero(){amounts.insert(*pid,delta);order.push(*pid);}
            }
            if amounts.is_empty(){continue}
            let(after,rem)=calculate(before,&cfg,&amounts)?;
            persist_parts(&tx,owner,l.id,after,rem).await?;
            for(i,pid)in order.iter().enumerate(){
                let s=cfg.iter().find(|s|s.pid==*pid).ok_or(ApiError::Internal)?;
                let b=total(before,s)?;let delta=amounts[pid];let a=add(b,delta)?;
                entries.push(Entry{id:l.id,title:item.title.clone(),code:String::new(),before,after,quantity:if i+1==order.len(){after.abs_diff(before) as i64}else{0},released:None,part:Some((*pid,s.title.clone(),real(delta.abs())?,real(b)?,real(a)?)),source:None});
            }
        }
    }
    let dir=direction(&entries)?;
    let label=match comment.map(str::trim).filter(|s|!s.is_empty()){Some(s)=>format!("Корректировка: {s}"),None=>"Корректировка".into()};
    let result=record_as(&tx,actor,owner,dir,Some(&label),None,entries,agent).await?;
    finish_request(&tx,actor,request,&result).await?;
    tx.commit().await.map_err(db_error)?;Ok(result)
}

pub(super) struct ReturnLine{pub row_id:i64,pub quantity:i64,pub amount:Option<Decimal>}
struct Selected{rid:i64,id:i64,title:String,quantity:i64,amount:Option<Decimal>,pid:Option<i64>,released:Option<i64>,writeoff:bool,done:Decimal}
pub(super) async fn reverse(c:&mut Client,owner:i64,op:i64,lines:&[ReturnLine],comment:Option<&str>,agent:&str)->Result<Value>{
    reverse_as(c,owner,None,op,lines,comment,agent,None).await
}
pub(super) async fn reverse_as(c:&mut Client,owner:i64,token:Option<&str>,op:i64,lines:&[ReturnLine],comment:Option<&str>,agent:&str,request:Option<&str>)->Result<Value>{
    if op<=0||lines.is_empty()||lines.len()>1000||comment.is_some_and(|s|s.chars().count()>1000)||
        lines.iter().any(|l|l.row_id<=0||l.quantity<=0){return Err(bad("Некорректный возврат"))}
    let ids=lines.iter().map(|l|l.row_id).collect::<BTreeSet<_>>();
    if ids.len()!=lines.len(){return Err(bad("Строка указана дважды"))}
    let actor=owner;
    let tx=begin(c,actor,token).await?;
    check_request(&tx,actor,request).await?;
    let ids=ids.into_iter().collect::<Vec<_>>();
    let rows=tx.query("SELECT item_id,owner_id FROM public.stock_operation_item WHERE operation_id=$1 AND id=ANY($2)",&[&op,&ids]).await.map_err(db_error)?;
    if rows.len()!=ids.len(){return Err(ApiError::Missing)}
    let item_ids=rows.iter().map(|r|r.get::<_,Option<i64>>(0).ok_or(ApiError::Missing)).collect::<Result<Vec<_>>>()?;
    let owner=super::access_pg::stock_owner(&tx,actor,&item_ids,"return").await?;
    if rows.iter().any(|r|r.get::<_,Option<i64>>(1)!=Some(owner)){return Err(ApiError::Forbidden)}
    // Serialize all returns of the same original, before reading its row limits.
    let header=tx.query_opt("SELECT direction,reversed_operation_id FROM public.stock_operation o WHERE id=$1
        AND EXISTS(SELECT 1 FROM public.stock_operation_item r WHERE r.operation_id=o.id AND r.owner_id=$2) FOR UPDATE",&[&op,&owner]).await.map_err(db_error)?.ok_or(ApiError::Missing)?;
    if header.get::<_,Option<i64>>(1).is_some(){return Err(bad("Возврат нельзя отменить"))}
    let original:String=header.get(0);
    let rows=tx.query("SELECT id,item_id,item_title,quantity,reversed_quantity,amount,reversed_amount,property_id,released_code_id,before,after,property_before,property_after
        FROM public.stock_operation_item WHERE operation_id=$1 AND owner_id=$2 AND id=ANY($3) ORDER BY id FOR UPDATE",&[&op,&owner,&ids]).await.map_err(db_error)?;
    if rows.len()!=ids.len(){return Err(ApiError::Missing)}
    let mut by_id=rows.into_iter().map(|r|(r.get::<_,i64>(0),r)).collect::<BTreeMap<_,_>>();
    let mut selected=Vec::new();
    for l in lines{
        let r=by_id.remove(&l.row_id).ok_or(ApiError::Missing)?;
        let id=r.get::<_,Option<i64>>(1).ok_or(ApiError::Missing)?;
        let (amount,done,writeoff)=if let Some(raw)=r.get::<_,Option<f64>>(5){
            let amount=l.amount.unwrap_or(Decimal::from(l.quantity));
            let done=dec(&r.get::<_,f64>(6).to_string())?;
            if amount<=Decimal::ZERO||amount>sub(dec(&raw.to_string())?,done)?{return Err(bad("Превышен остаток возврата"))}
            let writeoff=match(r.get::<_,Option<f64>>(11),r.get::<_,Option<f64>>(12)){(Some(b),Some(a))if b!=a=>a>b,_=>original=="replenish"};
            (Some(amount),done,writeoff)
        }else{
            if l.amount.is_some()||l.quantity>r.get::<_,i64>(3)-r.get::<_,i64>(4){return Err(bad("Превышен остаток возврата"))}
            let writeoff=match(r.get::<_,Option<i64>>(9),r.get::<_,Option<i64>>(10)){(Some(b),Some(a))if b!=a=>a>b,_=>original=="replenish"};
            (None,Decimal::ZERO,writeoff)
        };
        selected.push(Selected{rid:l.row_id,id,title:r.get(2),quantity:l.quantity,amount,pid:r.get(7),released:r.get(8),writeoff,done});
    }
    let mut stock=lock_stock(&tx,owner,selected.iter().map(|r|r.id).collect()).await?;
    let mut entries=Vec::new();let mut processed=BTreeSet::new();
    for r in &selected{
        if !processed.insert(r.rid){continue}
        let item=stock.get_mut(&r.id).ok_or(ApiError::Internal)?;
        let before=item.quantity;let cfg=settings(&tx,owner,r.id).await?;
        if before<0{return Err(bad("Некорректный остаток"))}
        let after;
        if r.amount.is_some(){
            if cfg.is_empty()||item.coded{return Err(bad("Режим учёта изменён"))}
            let group=selected.iter().filter(|x|x.id==r.id&&x.amount.is_some()).collect::<Vec<_>>();
            let mut amounts=HashMap::new();
            for g in &group{
                processed.insert(g.rid);
                let pid=g.pid.ok_or_else(||bad("Свойство удалено"))?;let amount=g.amount.ok_or(ApiError::Internal)?;
                let old=amounts.get(&pid).copied().unwrap_or(Decimal::ZERO);
                amounts.insert(pid,add(old,if g.writeoff{-amount}else{amount})?);
            }
            let(next,rem)=calculate(before,&cfg,&amounts)?;after=next;
            persist_parts(&tx,owner,r.id,after,rem).await?;
            let mut progress=HashMap::new();let count=group.len();
            for(i,g)in group.into_iter().enumerate(){
                let pid=g.pid.ok_or(ApiError::Internal)?;let amount=g.amount.ok_or(ApiError::Internal)?;
                let s=cfg.iter().find(|s|s.pid==pid).ok_or_else(||bad("Свойство удалено"))?;
                let b=progress.get(&pid).copied().unwrap_or(total(before,s)?);
                let a=add(b,if g.writeoff{-amount}else{amount})?;progress.insert(pid,a);
                entries.push(Entry{id:r.id,title:g.title.clone(),code:String::new(),before,after,quantity:if i+1==count{after.abs_diff(before) as i64}else{0},released:None,part:Some((pid,s.title.clone(),real(amount)?,real(b)?,real(a)?)),source:Some(g.rid)});
                let done=real(add(g.done,amount)?)?;
                tx.execute("UPDATE public.stock_operation_item SET reversed_amount=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2 AND owner_id=$3",&[&done,&g.rid,&owner]).await.map_err(db_error)?;
            }
        }else{
            if !cfg.is_empty()||item.partial{return Err(bad("Режим учёта изменён"))}
            after=ordinary_after(before,r.quantity,r.writeoff)?;
            if item.coded&&r.writeoff{return Err(bad("Необходимо выбрать конкретные коды"))}
            if item.coded||r.released.is_some(){
                let cid=r.released.filter(|_|r.quantity==1&&!r.writeoff).ok_or_else(||bad("Нужен свободный исходный код"))?;
                if tx.execute("UPDATE public.code SET item_id=$1,sort=(SELECT COALESCE(max(sort),0)+1 FROM public.code WHERE item_id=$1),updated_at=CURRENT_TIMESTAMP
                    WHERE id=$2 AND user_id=$3 AND item_id IS NULL AND store_id IS NULL",&[&r.id,&cid,&owner]).await.map_err(db_error)?!=1{return Err(bad("Исходный код уже занят или удалён"))}
                if item.coded{
                    let n:i64=tx.query_one("SELECT count(*) FROM public.code WHERE item_id=$1",&[&r.id]).await.map_err(db_error)?.get(0);
                    if n!=after{return Err(bad("Количество не совпадает с числом кодов"))}
                }
            }
            update(&tx,owner,r.id,after).await?;
            entries.push(Entry{id:r.id,title:r.title.clone(),code:String::new(),before,after,quantity:r.quantity,released:None,part:None,source:Some(r.rid)});
            tx.execute("UPDATE public.stock_operation_item SET reversed_quantity=reversed_quantity+$1,released_code_id=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=$2 AND owner_id=$3",&[&r.quantity,&r.rid,&owner]).await.map_err(db_error)?;
        }
        item.quantity=after;
    }
    let dir=direction(&entries)?;let fallback=format!("Возврат операции №{op}");
    let label=comment.map(str::trim).filter(|s|!s.is_empty()).unwrap_or(&fallback);
    let result=record_as(&tx,actor,owner,dir,Some(label),Some(op),entries,agent).await?;
    tx.execute("UPDATE public.stock_operation SET reversed_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=$1",&[&op]).await.map_err(db_error)?;
    finish_request(&tx,actor,request,&result).await?;
    tx.commit().await.map_err(db_error)?;Ok(result)
}
