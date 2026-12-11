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
async fn begin(c:&mut Client,owner:i64)->Result<Transaction<'_>>{
    require_version(c).await?;
    if owner<=0{return Err(ApiError::Forbidden)}
    let tx=c.transaction().await.map_err(db_error)?;
    tx.batch_execute("SET LOCAL lock_timeout='5s'; SET LOCAL statement_timeout='30s'").await.map_err(db_error)?;
    if tx.query_opt("SELECT id FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL FOR SHARE",&[&owner]).await.map_err(db_error)?.is_none(){return Err(ApiError::Forbidden)}
    Ok(tx)
}
async fn lock_stock(tx:&Transaction<'_>,owner:i64,ids:Vec<i64>)->Result<BTreeMap<i64,Stock>>{
    let ids=ids.into_iter().collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>();
    let rows=tx.query("SELECT id,title,COALESCE(quantity,1),release_code_on_writeoff,partial_writeoff
        FROM public.item WHERE user_id=$1 AND deleted_at IS NULL AND id=ANY($2) ORDER BY id FOR UPDATE",&[&owner,&ids]).await.map_err(db_error)?;
    if rows.len()!=ids.len(){return Err(ApiError::Missing)}
    Ok(rows.into_iter().map(|r|(r.get(0),Stock{title:r.get(1),quantity:r.get(2),coded:r.get(3),partial:r.get(4)})).collect())
}
async fn settings(tx:&Transaction<'_>,owner:i64,id:i64)->Result<Vec<Setting>>{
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
        let remaining=if let Some(v)=rem{dec(&v.to_string())?}else{norm};
        if norm<=Decimal::ZERO||remaining<Decimal::ZERO||remaining>norm{return Err(bad("Некорректная норма или остаток"))}
        out.push(Setting{pid:r.get(0),title:r.get::<_,Option<String>>(1).ok_or(ApiError::Missing)?,norm,remaining,full:r.get(3)});
    }
    Ok(out)
}
async fn update(tx:&Transaction<'_>,owner:i64,id:i64,after:i64)->Result<()>{
    if tx.execute("UPDATE public.item SET quantity=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2 AND user_id=$3 AND deleted_at IS NULL",&[&after,&id,&owner]).await.map_err(db_error)?!=1{return Err(ApiError::Missing)}
    Ok(())
}
async fn persist_parts(tx:&Transaction<'_>,owner:i64,id:i64,after:i64,remaining:HashMap<i64,Decimal>)->Result<()>{
    for(pid,r)in remaining{
        let rem=real(r)?;
        tx.execute("INSERT INTO public.item_partial_remaining(item_id,property_id,remaining,created_at,updated_at) VALUES($1,$2,$3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)
            ON CONFLICT(item_id,property_id) DO UPDATE SET remaining=excluded.remaining,updated_at=CURRENT_TIMESTAMP",&[&id,&pid,&rem]).await.map_err(db_error)?;
    }
    update(tx,owner,id,after).await
}
struct Entry{ id:i64,title:String,code:String,before:i64,after:i64,quantity:i64,released:Option<i64>,part:Option<(i64,String,f64,f64,f64)>,source:Option<i64> }
async fn record(tx:&Transaction<'_>,owner:i64,direction:&str,comment:Option<&str>,source:Option<i64>,entries:Vec<Entry>,agent:&str)->Result<Value>{
    if entries.is_empty(){return Err(bad("Нет изменений остатка"))}
    let op:i64=tx.query_one("INSERT INTO public.stock_operation(user_id,direction,comment,reversed_operation_id,created_at,updated_at)
        VALUES($1,$2,$3,$4,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&owner,&direction,&comment,&source]).await.map_err(db_error)?.get(0);
    let mut result=Vec::new();
    for e in entries{
        let(pid,pt,amount,pb,pa)=match &e.part{Some((id,title,a,b,c))=>(Some(*id),Some(title.as_str()),Some(*a),Some(*b),Some(*c)),None=>(None,None,None,None,None)};
        let row_id:i64=tx.query_one("INSERT INTO public.stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after,released_code_id,property_id,property_title,amount,property_before,property_after,source_row_id,created_at,updated_at)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",
            &[&op,&e.id,&owner,&e.title,&e.quantity,&e.before,&e.after,&e.released,&pid,&pt,&amount,&pb,&pa,&e.source]).await.map_err(db_error)?.get(0);
        let writeoff=match(pb,pa){(Some(b),Some(a))=>a<b,_=>e.after<e.before};
        let action=if writeoff{"operation.writeoff"}else{"operation.replenish"};
        let mut audit=json!({"code":e.code,"item_id":e.id,"title":e.title,"owner_id":owner,"before":e.before,"after":e.after,"delta":e.after-e.before,"released_code_id":e.released,"operation_id":op,"comment":comment,"entity_type":"item","entity_id":e.id});
        if let Some(pid)=pid{audit["property_id"]=json!(pid);audit["property_title"]=json!(pt);audit["amount"]=json!(amount);audit["property_before"]=json!(pb);audit["property_after"]=json!(pa);audit["is_writeoff"]=json!(writeoff);}
        tx.execute("INSERT INTO public.audit_log(actor_id,owner_id,item_id,action,payload,client_ip,user_agent,created_at)
            VALUES($1,$1,$2,$3,$4::text::jsonb,'127.0.0.1',$5,CURRENT_TIMESTAMP)",&[&owner,&e.id,&action,&audit.to_string(),&agent]).await.map_err(db_error)?;
        result.push(json!({"id":row_id,"item_id":e.id,"before":e.before,"after":e.after,"quantity":e.quantity,"released_code_id":e.released,"property_id":pid,"amount":amount,"source_row_id":e.source}));
    }
    Ok(json!({"id":op,"direction":direction,"rows":result}))
}
fn validate_lines(lines:&[ScanLine],comment:Option<&str>)->Result<()>{
    if lines.is_empty()||lines.len()>1000||comment.is_some_and(|s|s.chars().count()>1000)||
        lines.iter().any(|l|l.id<=0||!(8..=256).contains(&l.code.trim().len())){return Err(bad("Некорректная операция"))}
    Ok(())
}
pub(super) async fn ordinary_batch(c:&mut Client,owner:i64,lines:&[OrdinaryLine],writeoff:bool,comment:Option<&str>,agent:&str)->Result<Value>{
    let lines=lines.iter().map(|l|ScanLine{id:l.id,code:l.code.clone(),change:Change::Units(l.quantity)}).collect::<Vec<_>>();
    scan_batch(c,owner,&lines,writeoff,comment,agent).await
}
pub(super) async fn scan_batch(c:&mut Client,owner:i64,lines:&[ScanLine],writeoff:bool,comment:Option<&str>,agent:&str)->Result<Value>{
    validate_lines(lines,comment)?;
    let tx=begin(c,owner).await?;
    let mut stock=lock_stock(&tx,owner,lines.iter().map(|l|l.id).collect()).await?;
    let mut entries=Vec::new();
    for l in lines{
        let(a,b,d)=crate::candidates(&l.code);
        // Lock the code row itself: changing its assignment must serialize.
        let cid:i64=tx.query_opt("SELECT id FROM public.code WHERE item_id=$1 AND user_id=$2 AND code IN($3,$4,$5) ORDER BY sort,id DESC LIMIT 1 FOR UPDATE",&[&l.id,&owner,&a,&b,&d]).await.map_err(db_error)?.ok_or_else(||bad("Код не принадлежит выбранному предмету"))?.get(0);
        let item=stock.get_mut(&l.id).ok_or(ApiError::Internal)?;
        let before=item.quantity;let cfg=settings(&tx,owner,l.id).await?;
        if (item.partial&&cfg.is_empty())||(item.coded&&!cfg.is_empty()){return Err(bad("Некорректные настройки списания"))}
        let after;
        match &l.change{
            Change::Units(q)=>{
                if !cfg.is_empty()||*q<=0||item.coded&&!writeoff{return Err(bad("Некорректный режим списания"))}
                let quantity=if item.coded{1}else{*q};
                after=ordinary_after(before,quantity,writeoff)?;
                let released=if item.coded{
                    if tx.execute("UPDATE public.code SET item_id=NULL,updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND item_id=$2",&[&cid,&l.id]).await.map_err(db_error)?!=1{return Err(bad("Код уже списан"))}
                    let n:i64=tx.query_one("SELECT count(*) FROM public.code WHERE item_id=$1",&[&l.id]).await.map_err(db_error)?.get(0);
                    if n!=after{return Err(bad("Количество не совпадает с числом кодов"))}Some(cid)
                }else{None};
                update(&tx,owner,l.id,after).await?;
                entries.push(Entry{id:l.id,title:item.title.clone(),code:l.code.clone(),before,after,quantity,released,part:None,source:None});
            }
            Change::Parts(parts)=>{
                if cfg.is_empty()||item.coded||parts.is_empty()||parts.len()>20{return Err(bad("Укажите расход по свойствам"))}
                let mut amounts=HashMap::new();
                for(pid,amount)in parts{
                    if *pid<=0||*amount<=Decimal::ZERO||amounts.insert(*pid,if writeoff{-*amount}else{*amount}).is_some(){return Err(bad("Некорректное или повторное свойство"))}
                }
                let(next,rem)=calculate(before,&cfg,&amounts)?;after=next;
                persist_parts(&tx,owner,l.id,after,rem).await?;
                for(i,(pid,amount))in parts.iter().enumerate(){
                    let s=cfg.iter().find(|s|s.pid==*pid).ok_or(ApiError::Internal)?;
                    let b=total(before,s)?;let a=add(b,amounts[pid])?;
                    entries.push(Entry{id:l.id,title:item.title.clone(),code:l.code.clone(),before,after,quantity:if i+1==parts.len(){after.abs_diff(before) as i64}else{0},released:None,part:Some((*pid,s.title.clone(),real(*amount)?,real(b)?,real(a)?)),source:None});
                }
            }
        }
        item.quantity=after;
    }
    let result=record(&tx,owner,if writeoff{"writeoff"}else{"replenish"},comment,None,entries,agent).await?;
    tx.commit().await.map_err(db_error)?;Ok(result)
}
