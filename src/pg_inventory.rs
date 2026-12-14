//! PostgreSQL implementation of the same inventory contract as SQLite.
use crate::{ApiError,ApiResult,inventory::{self as inv,Action,Entry,Event,Location,Snapshot,Result}};
use serde_json::{json,Value};
use tokio_postgres::{Row,Transaction};
fn err(e:tokio_postgres::Error)->ApiError{eprintln!("PostgreSQL inventory: {}",e.code().map(|c|c.code()).unwrap_or("unknown"));ApiError::Internal}
const ENTRY_COLS:&str="entry_key,item_id,store_id,title,expected,actual,method,kind,codes";
fn entry(r:Row)->Result<Entry>{
    Ok(Entry{entry_key:r.get(0),item_id:r.get(1),store_id:r.get(2),title:r.get(3),expected:r.get(4),actual:r.get(5),method:r.get(6),kind:r.get(7),codes:inv::decode(r.get(8))?})
}
pub(super) async fn snapshot(c:&Transaction<'_>,o:i64,k:&str,id:i64)->Result<Snapshot>{
    inv::valid_root(k,id)?;
    let title=c.query_opt(&format!("SELECT title FROM public.{k} WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL"),&[&id,&o]).await.map_err(err)?.ok_or(ApiError::Missing)?.get(0);
    let tree=inv::tree_sql(k,"$1","$2","public.");
    let locations=c.query(&format!("{tree} SELECT s.id,s.parent_id,s.title FROM public.store s JOIN tree t ON t.id=s.id ORDER BY s.id LIMIT 100001"),&[&o,&id]).await.map_err(err)?.into_iter().map(|r|Location{id:r.get(0),parent_id:r.get(1),title:r.get(2)}).collect::<Vec<_>>();
    let rows=c.query(&format!("{tree} SELECT i.id,i.store_id,i.title,i.quantity,COALESCE((SELECT json_agg(c.code) FROM public.code c WHERE c.item_id=i.id AND c.user_id=i.user_id)::text,'[]') FROM public.item i JOIN tree t ON i.store_id=t.id WHERE i.user_id=$1 AND i.deleted_at IS NULL ORDER BY i.id LIMIT 100001"),&[&o,&id]).await.map_err(err)?;
    let entries=rows.into_iter().map(|r|Ok(inv::expected(r.get(0),r.get(1),r.get(2),r.get(3),inv::decode(r.get(4))?))).collect::<Result<Vec<_>>>()?;
    if entries.len()>inv::MAX_ROWS||locations.len()>inv::MAX_ROWS{return Err(inv::bad("Слишком большая инвентаризация"))}
    Ok(Snapshot{root_kind:k.into(),root_id:id,title,locations,entries})
}
async fn save_entry(c:&Transaction<'_>,id:i64,e:&Entry)->Result<()>{
    let codes=inv::encode(&e.codes)?;
    c.execute("INSERT INTO public.inventory_entry(inventory_id,entry_key,item_id,store_id,title,expected,actual,method,kind,codes) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT(inventory_id,entry_key) DO UPDATE SET actual=excluded.actual,method=excluded.method",&[&id,&e.entry_key,&e.item_id,&e.store_id,&e.title,&e.expected,&e.actual,&e.method,&e.kind,&codes]).await.map_err(err)?;
    Ok(())
}
async fn initial_entries(c:&Transaction<'_>,id:i64,entries:&[Entry])->Result<()>{
    // One query per chunk, not one network round trip per product.
    for chunk in entries.chunks(512){
        let data=inv::encode(&chunk.iter().map(|e|json!({
            "entry_key":e.entry_key,"item_id":e.item_id,"store_id":e.store_id,"title":e.title,
            "expected":e.expected,"actual":e.actual,"method":e.method,"kind":e.kind,"codes":inv::encode(&e.codes).unwrap_or_else(|_|"[]".into())
        })).collect::<Vec<_>>())?;
        c.execute("INSERT INTO public.inventory_entry(inventory_id,entry_key,item_id,store_id,title,expected,actual,method,kind,codes) SELECT $1,x.* FROM jsonb_to_recordset($2::text::jsonb) AS x(entry_key text,item_id bigint,store_id bigint,title text,expected bigint,actual bigint,method text,kind text,codes text)",&[&id,&data]).await.map_err(err)?;
    }
    Ok(())
}
async fn header(c:&Transaction<'_>,o:i64,id:i64)->ApiResult{
    let r=c.query_opt("SELECT session_key,root_kind,root_id,title,locations,mode,created_at::text,updated_at::text,finished_at::text FROM public.inventory WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL",&[&id,&o]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    let locations:Value=inv::decode(r.get(4))?;
    Ok(json!({"id":id,"session_key":r.get::<_,String>(0),"root_kind":r.get::<_,String>(1),"root_id":r.get::<_,i64>(2),"title":r.get::<_,String>(3),"locations":locations,"mode":r.get::<_,String>(5),"created_at":r.get::<_,String>(6),"updated_at":r.get::<_,String>(7),"finished_at":r.get::<_,Option<String>>(8)}))
}
async fn resolutions(c:&Transaction<'_>,id:i64)->Result<Vec<inv::Resolution>>{
    c.query("SELECT payload FROM public.inventory_event WHERE inventory_id=$1 AND request_key LIKE 'resolve-%' ORDER BY id",&[&id]).await.map_err(err)?.into_iter().map(|r|inv::decode(r.get::<_,String>(0))).collect()
}
pub(super) async fn resolve(c:&Transaction<'_>,o:i64,id:i64,r:inv::Resolution,agent:&str)->ApiResult{
    inv::validate_resolution(&r)?;
    // Exclusive catalog lock keeps competing stock and catalog writes out.
    super::super::write_pg::catalog_lock(c,o,true).await?;
    let row=c.query_opt("SELECT finished_at IS NOT NULL FROM public.inventory WHERE user_id=$1 AND id=$2 AND deleted_at IS NULL FOR UPDATE",&[&o,&id]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    if !row.get::<_,bool>(0){return Err(inv::bad("Сначала завершите инвентаризацию"))}
    let request_key=format!("resolve-{}",r.request_key);
    if let Some(row)=c.query_opt("SELECT payload FROM public.inventory_event WHERE inventory_id=$1 AND request_key=$2",&[&id,&request_key]).await.map_err(err)?{
        if inv::decode::<inv::Resolution>(row.get(0))?!=r{return Err(inv::bad("Идентификатор действия уже использован"))}
        return detail(c,o,id).await
    }
    let processed=resolutions(c,id).await?.into_iter().flat_map(|x|x.entry_keys).collect::<std::collections::BTreeSet<_>>();
    for key in &r.entry_keys{
        if processed.contains(key){return Err(inv::bad("Позиция уже обработана"))}
        let e=by_key(c,id,key).await?.ok_or(ApiError::Missing)?;
        let item=e.item_id.ok_or_else(||inv::bad("Неизвестный товар"))?;
        let row=c.query_opt("SELECT store_id,title,quantity,release_code_on_writeoff,partial_writeoff FROM public.item WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL FOR UPDATE",&[&item,&o]).await.map_err(err)?.ok_or(ApiError::Missing)?;
        let codes=c.query("SELECT code FROM public.code WHERE item_id=$1 AND user_id=$2 ORDER BY sort,id",&[&item,&o]).await.map_err(err)?.into_iter().map(|x|x.get::<_,String>(0)).collect::<Vec<_>>();
        let title:String=row.get(1);
        let body=inv::resolution_payload(&e,&r,row.get(0),&title,row.get(2),&codes,row.get(3),row.get(4))?;
        if r.action=="delete"{super::super::item_pg::delete(c,o,item,agent).await?;}else{super::super::item_pg::save(c,o,Some(item),body,agent).await?;}
    }
    let payload=inv::encode(&r)?;
    c.execute("INSERT INTO public.inventory_event(inventory_id,request_key,payload) VALUES($1,$2,$3)",&[&id,&request_key,&payload]).await.map_err(err)?;
    detail(c,o,id).await
}
pub(super) async fn detail(c:&Transaction<'_>,o:i64,id:i64)->ApiResult{
    let mut v=header(c,o,id).await?;
    let rows=c.query(&format!("SELECT {ENTRY_COLS} FROM public.inventory_entry WHERE inventory_id=$1 ORDER BY id"),&[&id]).await.map_err(err)?.into_iter().map(entry).collect::<Result<Vec<_>>>()?;
    v["summary"]=inv::summary(&rows);v["entries"]=json!(rows);v["resolved"]=json!(resolutions(c,id).await?.into_iter().flat_map(|r|r.entry_keys).collect::<Vec<_>>());Ok(v)
}
pub(super) async fn session_detail(c:&Transaction<'_>,o:i64,key:&str)->ApiResult{
    let row=c.query_opt("SELECT id,deleted_at IS NOT NULL FROM public.inventory WHERE user_id=$1 AND session_key=$2",&[&o,&key]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    if row.get::<_,bool>(1){return Err(inv::bad("Инвентаризация находится в корзине"))}
    detail(c,o,row.get::<_,i64>(0)).await
}
pub(super) async fn history(c:&Transaction<'_>,o:i64)->ApiResult{
    let rows=c.query("SELECT i.id,i.title,i.root_kind,i.root_id,i.mode,i.created_at::text,i.updated_at::text,i.finished_at::text,COALESCE(sum(CASE WHEN e.kind='expected' AND (e.method='unchecked' OR e.actual<COALESCE(e.expected,1)) THEN 1 ELSE 0 END),0)::bigint,COALESCE(sum(CASE WHEN e.kind<>'expected' OR e.actual>COALESCE(e.expected,1) THEN 1 ELSE 0 END),0)::bigint FROM public.inventory i LEFT JOIN public.inventory_entry e ON e.inventory_id=i.id WHERE i.user_id=$1 AND i.deleted_at IS NULL GROUP BY i.id ORDER BY i.id DESC LIMIT 500",&[&o]).await.map_err(err)?;
    let data=rows.into_iter().map(|r|json!({"id":r.get::<_,i64>(0),"title":r.get::<_,String>(1),"root_kind":r.get::<_,String>(2),"root_id":r.get::<_,i64>(3),"mode":r.get::<_,String>(4),"created_at":r.get::<_,String>(5),"updated_at":r.get::<_,String>(6),"finished_at":r.get::<_,Option<String>>(7),"missing":r.get::<_,i64>(8),"extra":r.get::<_,i64>(9)})).collect::<Vec<_>>();
    Ok(json!({"data":data}))
}
async fn by_key(c:&Transaction<'_>,id:i64,key:&str)->Result<Option<Entry>>{
    c.query_opt(&format!("SELECT {ENTRY_COLS} FROM public.inventory_entry WHERE inventory_id=$1 AND entry_key=$2"),&[&id,&key]).await.map_err(err)?.map(entry).transpose()
}
async fn match_code(c:&Transaction<'_>,o:i64,id:i64,code:&str)->Result<(Option<Entry>,Entry,Option<i64>)>{
    let(a,b,d)=crate::candidates(code);
    let matches=c.query(&format!("SELECT {ENTRY_COLS} FROM public.inventory_entry e WHERE inventory_id=$1 AND EXISTS(SELECT 1 FROM jsonb_array_elements_text(e.codes::jsonb) AS x(value) WHERE value IN ($2,$3,$4)) LIMIT 2"),&[&id,&a,&b,&d]).await.map_err(err)?;
    if matches.len()>1{return Err(inv::bad("Штрихкод относится к нескольким товарам"))}
    if let Some(row)=matches.into_iter().next(){let e=entry(row)?;return Ok((Some(e.clone()),e,None))}
    let matches=c.query("SELECT DISTINCT i.id,i.store_id,i.title,i.quantity FROM public.item i JOIN public.code c ON c.item_id=i.id AND c.user_id=i.user_id WHERE i.user_id=$1 AND i.deleted_at IS NULL AND c.code IN ($2,$3,$4) LIMIT 2",&[&o,&a,&b,&d]).await.map_err(err)?;
    if matches.len()>1{return Err(inv::bad("Штрихкод относится к нескольким товарам"))}
    if let Some(r)=matches.into_iter().next(){
        let item:i64=r.get(0);let qty:Option<i64>=r.get(3);
        if let Some(e)=by_key(c,id,&format!("item:{item}")).await?{return Ok((Some(e.clone()),e,qty))}
        let codes=c.query("SELECT code FROM public.code WHERE item_id=$1 AND user_id=$2 ORDER BY sort,id",&[&item,&o]).await.map_err(err)?.into_iter().map(|x|x.get::<_,String>(0)).collect::<Vec<_>>();
        let e=inv::extra(item,r.get(1),r.get(2),qty,codes);return Ok((None,e,qty))
    }
    let e=inv::unknown(code);let prior=by_key(c,id,&e.entry_key).await?;Ok((prior.clone(),prior.unwrap_or(e),None))
}
pub(super) async fn remove(c:&Transaction<'_>,o:i64,id:i64,agent:&str)->ApiResult{
    let row=c.query_opt("SELECT title FROM public.inventory WHERE id=$1 AND user_id=$2 FOR UPDATE",&[&id,&o]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    let title:String=row.get(0);
    if c.execute("UPDATE public.inventory SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL",&[&id,&o]).await.map_err(err)?!=0{
        super::super::trash_pg::audit(c,o,o,"inventory",id,&title,"deleted",agent).await?;
    }
    Ok(json!({"deleted":true}))
}
pub(super) async fn apply(c:&Transaction<'_>,o:i64,a:Action)->ApiResult{
    inv::validate(&a)?;
    // Serialize all events for a session, including concurrent first scans.
    c.query_one("SELECT pg_advisory_xact_lock(hashtextextended($1, 872019))",&[&a.session_key]).await.map_err(err)?;
    let existing=c.query_opt("SELECT id,root_kind,root_id,mode,finished_at IS NOT NULL,deleted_at IS NOT NULL FROM public.inventory WHERE user_id=$1 AND session_key=$2 FOR UPDATE",&[&o,&a.session_key]).await.map_err(err)?;
    let (id,prior_mode,finished)=if let Some(r)=existing{
        if r.get::<_,bool>(5){return Err(inv::bad("Инвентаризация находится в корзине"))}
        let k:String=r.get(1);let root:i64=r.get(2);
        if k!=a.root_kind||root!=a.root_id{return Err(inv::bad("Сессия относится к другому хранилищу"))}
        (r.get::<_,i64>(0),r.get::<_,String>(3),r.get::<_,bool>(4))
    }else{
        if !matches!(a.action.as_str(),"scan"|"manual"){return Err(ApiError::Missing)}
        let s=snapshot(c,o,&a.root_kind,a.root_id).await?;
        let locations=inv::encode(&s.locations)?;
        let id:i64=c.query_one("INSERT INTO public.inventory(user_id,session_key,root_id,root_kind,title,locations,mode) VALUES($1,$2,$3,$4,$5,$6,$7) RETURNING id",&[&o,&a.session_key,&a.root_id,&a.root_kind,&s.title,&locations,&a.mode]).await.map_err(err)?.get(0);
        initial_entries(c,id,&s.entries).await?;
        (id,a.mode.clone(),false)
    };
    if let Some(r)=c.query_opt("SELECT payload FROM public.inventory_event WHERE inventory_id=$1 AND request_key=$2",&[&id,&a.request_key]).await.map_err(err)?{
        let e:Event=inv::decode(r.get(0))?;
        if e.request!=a{return Err(inv::bad("Идентификатор действия уже использован"))}
        return detail(c,o,id).await
    }
    if finished{return Err(inv::bad("Инвентаризация уже завершена"))}
    let mut event=Event{request:a.clone(),before:None,after:None,undo_of:None};
    match a.action.as_str(){
        "scan"=>{let(before,e,qty)=match_code(c,o,id,a.code.as_deref().unwrap_or("").trim()).await?;let after=inv::scan(e,&a.mode,qty)?;save_entry(c,id,&after).await?;event.before=before;event.after=Some(after);}
        "manual"=>{let before=by_key(c,id,a.entry_key.as_deref().unwrap_or("")).await?.ok_or(ApiError::Missing)?;let after=inv::manual(before.clone(),a.quantity.unwrap_or(0));save_entry(c,id,&after).await?;event.before=Some(before);event.after=Some(after);}
        "undo"=>{
            let events=c.query("SELECT payload FROM public.inventory_event WHERE inventory_id=$1 ORDER BY id DESC",&[&id]).await.map_err(err)?.into_iter().map(|r|inv::decode(r.get(0))).collect::<Result<Vec<Event>>>()?;
            let prior=inv::last_undoable(events)?;
            let after=prior.after.ok_or(ApiError::Internal)?;
            if let Some(e)=prior.before.as_ref(){save_entry(c,id,e).await?;}else{c.execute("DELETE FROM public.inventory_entry WHERE inventory_id=$1 AND entry_key=$2",&[&id,&after.entry_key]).await.map_err(err)?;}
            event.before=Some(after);event.after=prior.before;event.undo_of=Some(prior.request.request_key);
        },
        "finish"=>{c.execute("UPDATE public.inventory SET finished_at=CURRENT_TIMESTAMP WHERE id=$1",&[&id]).await.map_err(err)?;},
        _=>return Err(ApiError::Internal)
    }
    let mode=if a.action=="scan"||a.action=="manual"{inv::mode_after(&prior_mode,if a.action=="manual"{"quantity"}else{&a.mode})}else{prior_mode};
    c.execute("UPDATE public.inventory SET mode=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2",&[&mode,&id]).await.map_err(err)?;
    let payload=inv::encode(&event)?;
    c.execute("INSERT INTO public.inventory_event(inventory_id,request_key,payload) VALUES($1,$2,$3)",&[&id,&a.request_key,&payload]).await.map_err(err)?;
    detail(c,o,id).await
}
