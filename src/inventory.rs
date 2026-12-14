//! Physical inventory snapshots and idempotent scan events. No stock mutations.
use crate::{App,ApiError,ApiResult,auth::Scoped};
use axum::{Json,Router,extract::Path,http::HeaderMap,routing::{get,post}};
use rusqlite::{Connection,OptionalExtension,params};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::collections::BTreeSet;

pub(crate) type Result<T>=std::result::Result<T,ApiError>;
pub(crate) const MAX_ROWS:usize=100_000;
pub(crate) const MAX_COUNT:i64=1_000_000_000;
pub(crate) fn bad(s:&str)->ApiError{ApiError::Validation("inventory".into(),s.into())}
pub(crate) fn encode<T:Serialize>(v:&T)->Result<String>{serde_json::to_string(v).map_err(|_|ApiError::Internal)}
pub(crate) fn decode<T:serde::de::DeserializeOwned>(v:String)->Result<T>{serde_json::from_str(&v).map_err(|_|ApiError::Internal)}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
pub(crate) struct Entry{
    pub entry_key:String,pub item_id:Option<i64>,pub store_id:Option<i64>,pub title:String,
    pub expected:Option<i64>,pub actual:i64,pub method:String,pub kind:String,pub codes:Vec<String>,
}
#[derive(Clone,Debug,Serialize,Deserialize)]
pub(crate) struct Location{pub id:i64,pub parent_id:Option<i64>,pub title:String}
#[derive(Clone,Debug,Serialize,Deserialize)]
pub(crate) struct Snapshot{pub root_kind:String,pub root_id:i64,pub title:String,pub locations:Vec<Location>,pub entries:Vec<Entry>}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Action{
    pub session_key:String,pub request_key:String,pub root_kind:String,pub root_id:i64,
    pub action:String,pub mode:String,pub code:Option<String>,pub entry_key:Option<String>,pub quantity:Option<i64>,
}
#[derive(Clone,Debug,Serialize,Deserialize)]
pub(crate) struct Event{
    pub request:Action,pub before:Option<Entry>,pub after:Option<Entry>,pub undo_of:Option<String>,
}
pub(crate) fn valid_root(kind:&str,id:i64)->Result<()>{
    if !matches!(kind,"store"|"warehouse")||id<=0{return Err(bad("Некорректное хранилище"))}Ok(())
}
fn valid_key(key:&str)->bool{(16..=80).contains(&key.len())&&key.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'-'|b'_'))}
pub(crate) fn validate(a:&Action)->Result<()>{
    valid_root(&a.root_kind,a.root_id)?;
    if !valid_key(&a.session_key)||!valid_key(&a.request_key)||a.request_key.starts_with("resolve-")||!matches!(a.mode.as_str(),"presence"|"quantity"){
        return Err(bad("Некорректный запрос инвентаризации"))
    }
    match a.action.as_str(){
        "scan" if a.code.as_deref().is_some_and(|s|!s.trim().is_empty()&&s.len()<=256&&!s.chars().any(char::is_control))&&a.entry_key.is_none()&&a.quantity.is_none()=>Ok(()),
        "manual" if a.entry_key.as_ref().is_some_and(|s|s.len()<=300)&&a.quantity.is_some_and(|n|(0..=MAX_COUNT).contains(&n))&&a.code.is_none()=>Ok(()),
        "undo"|"finish" if a.code.is_none()&&a.entry_key.is_none()&&a.quantity.is_none()=>Ok(()),
        _=>Err(bad("Некорректное действие инвентаризации"))
    }
}
pub(crate) fn expected(id:i64,store:Option<i64>,title:String,quantity:Option<i64>,codes:Vec<String>)->Entry{
    Entry{entry_key:format!("item:{id}"),item_id:Some(id),store_id:store,title,expected:quantity.map(|n|n.max(0)),actual:0,method:"unchecked".into(),kind:"expected".into(),codes}
}
pub(crate) fn extra(id:i64,store:Option<i64>,title:String,qty:Option<i64>,codes:Vec<String>)->Entry{
    // Keep the source quantity for conflict checks; the expected quantity at the inspected location is zero.
    let mut e=expected(id,store,title,qty,codes);e.kind="misplaced".into();e
}
pub(crate) fn unknown(code:&str)->Entry{
    let (_,bare,_)=crate::candidates(code);
    Entry{entry_key:format!("code:{bare}"),item_id:None,store_id:None,title:code.into(),expected:Some(0),actual:0,method:"unchecked".into(),kind:"unknown".into(),codes:vec![code.into()]}
}
pub(crate) fn scan(mut e:Entry,mode:&str,nominal:Option<i64>)->Result<Entry>{
    if mode=="presence"{
        if matches!(e.method.as_str(),"presence"|"mixed"){return Ok(e)}
        let target=if e.kind=="expected"{e.expected.unwrap_or(1).max(0)}else{e.expected.or(nominal).unwrap_or(1).max(1)};
        if e.method=="quantity"{
            if e.actual>=target{return Ok(e)}
            e.method="mixed".into();
        }else{e.method="presence".into();}
        e.actual=e.actual.max(target);
    }else{
        // Presence is an assumption, not a counted quantity. Switching this
        // position to actual counting starts at one, never adds to an assumption.
        let prior=if matches!(e.method.as_str(),"presence"|"mixed"){0}else{e.actual};
        e.actual=prior.checked_add(1).filter(|n|*n<=MAX_COUNT).ok_or_else(||bad("Слишком большое количество"))?;
        e.method="quantity".into();
    }
    Ok(e)
}
pub(crate) fn manual(mut e:Entry,n:i64)->Entry{e.actual=n;e.method="quantity".into();e}
pub(crate) fn mode_after(prior:&str,next:&str)->String{
    if prior==next{prior.into()}else{"mixed".into()}
}
pub(crate) fn last_undoable(events:Vec<Event>)->Result<Event>{
    let mut undone=BTreeSet::new();
    for e in events{
        if let Some(key)=e.undo_of.as_ref(){undone.insert(key.clone());continue}
        if e.after.is_some()&&!undone.contains(&e.request.request_key){return Ok(e)}
    }
    Err(bad("Нет сканирований для отмены"))
}
pub(crate) fn summary(entries:&[Entry])->Value{
    let(mut missing,mut extra,mut found,mut missing_units,mut extra_units)=(0i64,0i64,0i64,0i64,0i64);
    for e in entries{
        let nominal=e.expected.unwrap_or(1);
        let short=if e.kind=="expected"{(nominal-e.actual).max(0)}else{0};
        let over=if e.kind=="expected"{(e.actual-nominal).max(0)}else{e.actual};
        if e.kind=="expected"&&(e.method=="unchecked"||short>0){missing+=1;missing_units=missing_units.saturating_add(short);}
        if e.kind=="expected"&&e.method!="unchecked"&&short==0{found+=1;}
        if over>0||e.kind!="expected"{extra+=1;extra_units=extra_units.saturating_add(over);}
    }
    json!({"missing":missing,"extra":extra,"found":found,"missing_units":missing_units,"extra_units":extra_units})
}
pub(crate) fn tree_sql(kind:&str,owner:&str,root:&str,prefix:&str)->String{
    let start=if kind=="store"{format!("id={root}")}else{format!("warehouse_id={root} AND parent_id IS NULL")};
    format!("WITH RECURSIVE tree(id) AS (SELECT id FROM {prefix}store WHERE {start} AND user_id={owner} AND deleted_at IS NULL UNION SELECT s.id FROM {prefix}store s JOIN tree t ON s.parent_id=t.id WHERE s.user_id={owner} AND s.deleted_at IS NULL) ")
}
const ENTRY_COLS:&str="entry_key,item_id,store_id,title,expected,actual,method,kind,codes";
fn from_row(r:&rusqlite::Row<'_>)->rusqlite::Result<(Entry,String)>{
    Ok((Entry{entry_key:r.get(0)?,item_id:r.get(1)?,store_id:r.get(2)?,title:r.get(3)?,expected:r.get(4)?,actual:r.get(5)?,method:r.get(6)?,kind:r.get(7)?,codes:Vec::new()},r.get(8)?))
}
fn entry_pair((mut e,codes):(Entry,String))->Result<Entry>{e.codes=decode(codes)?;Ok(e)}
fn snapshot(c:&Connection,o:i64,k:&str,id:i64)->Result<Snapshot>{
    valid_root(k,id)?;
    // First release: restrict to owned storage. Shared inventory needs an
    // explicit permission policy for historical snapshots after grant revocation.
    let title=c.query_row(&format!("SELECT title FROM {k} WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL"),params![id,o],|r|r.get(0)).optional()?.ok_or(ApiError::Missing)?;
    let tree=tree_sql(k,"?1","?2","");
    let mut q=c.prepare(&format!("{tree} SELECT s.id,s.parent_id,s.title FROM store s JOIN tree t ON t.id=s.id ORDER BY s.id LIMIT 100001"))?;
    let locations=q.query_map(params![o,id],|r|Ok(Location{id:r.get(0)?,parent_id:r.get(1)?,title:r.get(2)?}))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut q=c.prepare(&format!("{tree} SELECT i.id,i.store_id,i.title,i.quantity,(SELECT json_group_array(c.code) FROM code c WHERE c.item_id=i.id AND c.user_id=i.user_id) FROM item i JOIN tree t ON i.store_id=t.id WHERE i.user_id=?1 AND i.deleted_at IS NULL ORDER BY i.id LIMIT 100001"))?;
    let mut entries=Vec::new();
    let mut rows=q.query(params![o,id])?;
    while let Some(r)=rows.next()?{entries.push(expected(r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,decode(r.get(4)?)?));}
    if entries.len()>MAX_ROWS||locations.len()>MAX_ROWS{return Err(bad("Слишком большая инвентаризация"))}
    Ok(Snapshot{root_kind:k.into(),root_id:id,title,locations,entries})
}
fn save_entry(c:&Connection,id:i64,e:&Entry)->Result<()>{
    c.execute("INSERT INTO inventory_entry(inventory_id,entry_key,item_id,store_id,title,expected,actual,method,kind,codes) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) ON CONFLICT(inventory_id,entry_key) DO UPDATE SET actual=excluded.actual,method=excluded.method",
        params![id,e.entry_key,e.item_id,e.store_id,e.title,e.expected,e.actual,e.method,e.kind,encode(&e.codes)?])?;
    Ok(())
}
fn header(c:&Connection,o:i64,id:i64)->ApiResult{
    c.query_row("SELECT session_key,root_kind,root_id,title,locations,mode,CAST(created_at AS TEXT),CAST(updated_at AS TEXT),CAST(finished_at AS TEXT) FROM inventory WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL",params![id,o],|r|{
        Ok(json!({"id":id,"session_key":r.get::<_,String>(0)?,"root_kind":r.get::<_,String>(1)?,"root_id":r.get::<_,i64>(2)?,"title":r.get::<_,String>(3)?,"locations":r.get::<_,String>(4)?,"mode":r.get::<_,String>(5)?,"created_at":r.get::<_,String>(6)?,"updated_at":r.get::<_,String>(7)?,"finished_at":r.get::<_,Option<String>>(8)?}))
    }).optional()?.ok_or(ApiError::Missing).and_then(|mut v|{v["locations"]=decode(v["locations"].as_str().ok_or(ApiError::Internal)?.to_owned())?;Ok(v)})
}
fn entries(c:&Connection,id:i64)->Result<Vec<Entry>>{
    let mut q=c.prepare(&format!("SELECT {ENTRY_COLS} FROM inventory_entry WHERE inventory_id=?1 ORDER BY id"))?;
    let rows=q.query_map([id],from_row)?;
    rows.map(|r|entry_pair(r?)).collect()
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Resolution{pub request_key:String,pub action:String,pub entry_keys:Vec<String>,pub destination:Option<i64>,pub code:Option<String>}
pub(crate) fn validate_resolution(r:&Resolution)->Result<()>{
    if !valid_key(&r.request_key)||r.entry_keys.is_empty()||r.entry_keys.len()>500||r.entry_keys.iter().any(|k|k.len()>300)||r.entry_keys.iter().collect::<BTreeSet<_>>().len()!=r.entry_keys.len(){return Err(bad("Некорректный выбор товаров"))}
    match r.action.as_str(){
        "move" if r.destination.is_some_and(|x|x>0)&&r.code.is_none()=>Ok(()),
        "delete"|"detach"|"correct" if r.destination.is_none()&&r.code.is_none()=>Ok(()),
        "remove_code" if r.destination.is_none()&&r.entry_keys.len()==1&&r.code.as_ref().is_some_and(|x|!x.is_empty()&&x.len()<=256)=>Ok(()),
        _=>Err(bad("Некорректное действие с результатами"))
    }
}
pub(crate) fn resolution_payload(e:&Entry,r:&Resolution,store:Option<i64>,title:&str,qty:Option<i64>,codes:&[String],release:bool,partial:bool)->Result<Value>{
    if e.kind=="unknown"||e.store_id!=store||e.title!=title||e.expected!=qty||e.codes.iter().collect::<BTreeSet<_>>()!=codes.iter().collect::<BTreeSet<_>>(){return Err(bad("Товар изменился после начала инвентаризации; проверьте его карточку"))}
    match r.action.as_str(){
        "delete"=>Ok(Value::Null),
        "move"=>Ok(json!({"store_id":r.destination})),
        "detach"=>Ok(json!({"store_id":null})),
        "correct" if e.kind=="expected"&&e.method=="quantity"&&e.expected.is_some()&&!release&&!partial=>Ok(json!({"quantity":e.actual})),
        "remove_code" if !release=>{
            let code=r.code.as_ref().ok_or_else(||bad("Укажите код"))?;
            if !codes.contains(code)||codes.len()<2{return Err(bad("Нельзя удалить единственный код товара"))}
            Ok(json!({"codes":codes.iter().filter(|x|*x!=code).collect::<Vec<_>>()}))
        },
        _=>Err(bad("Это действие требует ручной проверки товара"))
    }
}
fn resolutions(c:&Connection,id:i64)->Result<Vec<Resolution>>{
    let mut q=c.prepare("SELECT payload FROM inventory_event WHERE inventory_id=?1 AND request_key LIKE 'resolve-%' ORDER BY id")?;
    let rows=q.query_map([id],|r|r.get::<_,String>(0))?;
    rows.map(|r|decode(r?)).collect()
}
fn resolve(c:&Connection,o:i64,id:i64,r:Resolution,agent:&str)->ApiResult{
    validate_resolution(&r)?;
    let h=header(c,o,id)?;
    if h["finished_at"].is_null(){return Err(bad("Сначала завершите инвентаризацию"))}
    let request_key=format!("resolve-{}",r.request_key);
    if let Some(raw)=c.query_row("SELECT payload FROM inventory_event WHERE inventory_id=?1 AND request_key=?2",params![id,request_key],|row|row.get::<_,String>(0)).optional()?{
        if decode::<Resolution>(raw)?!=r{return Err(bad("Идентификатор действия уже использован"))}
        return detail(c,o,id)
    }
    let processed=resolutions(c,id)?.into_iter().flat_map(|x|x.entry_keys).collect::<BTreeSet<_>>();
    for key in &r.entry_keys{
        if processed.contains(key){return Err(bad("Позиция уже обработана"))}
        let e=by_key(c,id,key)?.ok_or(ApiError::Missing)?;
        let item=e.item_id.ok_or_else(||bad("Неизвестный товар"))?;
        let (store,title,qty,release,partial)=c.query_row("SELECT store_id,title,quantity,release_code_on_writeoff,partial_writeoff FROM item WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL",params![item,o],|x|Ok((x.get::<_,Option<i64>>(0)?,x.get::<_,String>(1)?,x.get::<_,Option<i64>>(2)?,x.get::<_,bool>(3)?,x.get::<_,bool>(4)?))).optional()?.ok_or(ApiError::Missing)?;
        let mut q=c.prepare("SELECT code FROM code WHERE item_id=?1 AND user_id=?2 ORDER BY sort,id")?;
        let codes=q.query_map(params![item,o],|x|x.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let body=resolution_payload(&e,&r,store,&title,qty,&codes,release,partial)?;
        if r.action=="delete"{crate::item_write::delete(c,o,item,agent)?;}else{crate::item_write::save(c,o,Some(item),body,agent)?;}
    }
    c.execute("INSERT INTO inventory_event(inventory_id,request_key,payload) VALUES(?1,?2,?3)",params![id,request_key,encode(&r)?])?;
    detail(c,o,id)
}
fn detail(c:&Connection,o:i64,id:i64)->ApiResult{
    let mut v=header(c,o,id)?;let rows=entries(c,id)?;
    v["summary"]=summary(&rows);v["entries"]=json!(rows);v["resolved"]=json!(resolutions(c,id)?.into_iter().flat_map(|r|r.entry_keys).collect::<Vec<_>>());Ok(v)
}
fn history(c:&Connection,o:i64)->ApiResult{
    let mut q=c.prepare("SELECT i.id,i.title,i.root_kind,i.root_id,i.mode,CAST(i.created_at AS TEXT),CAST(i.updated_at AS TEXT),CAST(i.finished_at AS TEXT),COALESCE(sum(CASE WHEN e.kind='expected' AND (e.method='unchecked' OR e.actual<COALESCE(e.expected,1)) THEN 1 ELSE 0 END),0),COALESCE(sum(CASE WHEN e.kind<>'expected' OR e.actual>COALESCE(e.expected,1) THEN 1 ELSE 0 END),0) FROM inventory i LEFT JOIN inventory_entry e ON e.inventory_id=i.id WHERE i.user_id=?1 AND i.deleted_at IS NULL GROUP BY i.id ORDER BY i.id DESC LIMIT 500")?;
    let v=q.query_map([o],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,"root_kind":r.get::<_,String>(2)?,"root_id":r.get::<_,i64>(3)?,"mode":r.get::<_,String>(4)?,"created_at":r.get::<_,String>(5)?,"updated_at":r.get::<_,String>(6)?,"finished_at":r.get::<_,Option<String>>(7)?,"missing":r.get::<_,i64>(8)?,"extra":r.get::<_,i64>(9)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"data":v}))
}
fn by_key(c:&Connection,id:i64,key:&str)->Result<Option<Entry>>{
    c.query_row(&format!("SELECT {ENTRY_COLS} FROM inventory_entry WHERE inventory_id=?1 AND entry_key=?2"),params![id,key],from_row).optional()?.map(entry_pair).transpose()
}
fn match_code(c:&Connection,o:i64,id:i64,code:&str)->Result<(Option<Entry>,Entry,Option<i64>)>{
    let(a,b,d)=crate::candidates(code);
    let mut q=c.prepare(&format!("SELECT {ENTRY_COLS} FROM inventory_entry e WHERE inventory_id=?1 AND EXISTS(SELECT 1 FROM json_each(e.codes) WHERE value IN (?2,?3,?4)) LIMIT 2"))?;
    let matches=q.query_map(params![id,a,b,d],from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    if matches.len()>1{return Err(bad("Штрихкод относится к нескольким товарам"))}
    if let Some(row)=matches.into_iter().next(){let e=entry_pair(row)?;return Ok((Some(e.clone()),e,None))}
    let mut q=c.prepare("SELECT DISTINCT i.id,i.store_id,i.title,i.quantity FROM item i JOIN code c ON c.item_id=i.id AND c.user_id=i.user_id WHERE i.user_id=?1 AND i.deleted_at IS NULL AND c.code IN (?2,?3,?4) LIMIT 2")?;
    let matches=q.query_map(params![o,a,b,d],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<i64>>(1)?,r.get::<_,String>(2)?,r.get::<_,Option<i64>>(3)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    if matches.len()>1{return Err(bad("Штрихкод относится к нескольким товарам"))}
    if let Some((item,store,title,qty))=matches.into_iter().next(){
        let key=format!("item:{item}");
        if let Some(e)=by_key(c,id,&key)?{return Ok((Some(e.clone()),e,qty))}
        let mut q=c.prepare("SELECT code FROM code WHERE item_id=?1 AND user_id=?2 ORDER BY sort,id")?;
        let codes=q.query_map(params![item,o],|x|x.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let e=extra(item,store,title,qty,codes);return Ok((None,e,qty))
    }
    let e=unknown(code);let prior=by_key(c,id,&e.entry_key)?;Ok((prior.clone(),prior.unwrap_or(e),None))
}
fn apply(c:&Connection,o:i64,a:Action)->ApiResult{
    validate(&a)?;
    let existing=c.query_row("SELECT id,root_kind,root_id,mode,finished_at IS NOT NULL,deleted_at IS NOT NULL FROM inventory WHERE user_id=?1 AND session_key=?2",params![o,a.session_key],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,String>(3)?,r.get::<_,bool>(4)?,r.get::<_,bool>(5)?))).optional()?;
    let (id,prior_mode,finished)=if let Some((id,k,root,mode,finished,deleted))=existing{
        if deleted{return Err(bad("Инвентаризация находится в корзине"))}
        if k!=a.root_kind||root!=a.root_id{return Err(bad("Сессия относится к другому хранилищу"))}(id,mode,finished)
    }else{
        if !matches!(a.action.as_str(),"scan"|"manual"){return Err(ApiError::Missing)}
        let s=snapshot(c,o,&a.root_kind,a.root_id)?;
        c.execute("INSERT INTO inventory(user_id,session_key,root_id,root_kind,title,locations,mode) VALUES(?1,?2,?3,?4,?5,?6,?7)",params![o,a.session_key,a.root_id,a.root_kind,s.title,encode(&s.locations)?,a.mode])?;
        let id=c.last_insert_rowid();
        for e in &s.entries{save_entry(c,id,e)?;}
        (id,a.mode.clone(),false)
    };
    if let Some(payload)=c.query_row("SELECT payload FROM inventory_event WHERE inventory_id=?1 AND request_key=?2",params![id,a.request_key],|r|r.get::<_,String>(0)).optional()?{
        let e:Event=decode(payload)?;
        if e.request!=a{return Err(bad("Идентификатор действия уже использован"))}
        return detail(c,o,id)
    }
    if finished{return Err(bad("Инвентаризация уже завершена"))}
    let mut event=Event{request:a.clone(),before:None,after:None,undo_of:None};
    match a.action.as_str(){
        "scan"=>{let(before,e,qty)=match_code(c,o,id,a.code.as_deref().unwrap_or("").trim())?;let after=scan(e,&a.mode,qty)?;save_entry(c,id,&after)?;event.before=before;event.after=Some(after);}
        "manual"=>{let before=by_key(c,id,a.entry_key.as_deref().unwrap_or(""))?.ok_or(ApiError::Missing)?;let after=manual(before.clone(),a.quantity.unwrap_or(0));save_entry(c,id,&after)?;event.before=Some(before);event.after=Some(after);}
        "undo"=>{
            let mut q=c.prepare("SELECT payload FROM inventory_event WHERE inventory_id=?1 ORDER BY id DESC")?;
            let events=q.query_map([id],|r|r.get::<_,String>(0))?.map(|r|decode(r?)).collect::<Result<Vec<Event>>>()?;
            let prior=last_undoable(events)?;
            let after=prior.after.ok_or(ApiError::Internal)?;
            if let Some(e)=prior.before.as_ref(){save_entry(c,id,e)?;}else{c.execute("DELETE FROM inventory_entry WHERE inventory_id=?1 AND entry_key=?2",params![id,after.entry_key])?;}
            event.before=Some(after);event.after=prior.before;event.undo_of=Some(prior.request.request_key);
        },
        "finish"=>{c.execute("UPDATE inventory SET finished_at=CURRENT_TIMESTAMP WHERE id=?1",[id])?;},
        _=>return Err(ApiError::Internal)
    }
    let mode=if a.action=="scan"||a.action=="manual"{mode_after(&prior_mode,if a.action=="manual"{"quantity"}else{&a.mode})}else{prior_mode};
    c.execute("UPDATE inventory SET mode=?1,updated_at=CURRENT_TIMESTAMP WHERE id=?2",params![mode,id])?;
    c.execute("INSERT INTO inventory_event(inventory_id,request_key,payload) VALUES(?1,?2,?3)",params![id,a.request_key,encode(&event)?])?;
    detail(c,o,id)
}
async fn preview(Scoped(a):Scoped,Path((kind,id)):Path<(String,i64)>)->Result<Json<Value>>{a.read(move|c,o|Ok(json!(snapshot(c,o,&kind,id)?))).await}
async fn list(Scoped(a):Scoped)->Result<Json<Value>>{a.read(history).await}
async fn get_one(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>>{a.read(move|c,o|detail(c,o,id)).await}
async fn get_session(Scoped(a):Scoped,Path(key):Path<String>)->Result<Json<Value>>{a.read(move|c,o|{let(id,deleted)=c.query_row("SELECT id,deleted_at IS NOT NULL FROM inventory WHERE user_id=?1 AND session_key=?2",params![o,key],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?))).optional()?.ok_or(ApiError::Missing)?;if deleted{return Err(bad("Инвентаризация находится в корзине"))}detail(c,o,id)}).await}
async fn action(Scoped(a):Scoped,Json(v):Json<Action>)->Result<Json<Value>>{Ok(Json(crate::writes::run(a,move|c,o|apply(c,o,v)).await?))}
async fn resolve_action(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap,Json(r):Json<Resolution>)->Result<Json<Value>>{let agent=crate::auth::agent(&h);Ok(Json(crate::writes::run(a,move|c,o|resolve(c,o,id,r,&agent)).await?))}
fn remove(c:&Connection,o:i64,id:i64,agent:&str)->ApiResult{
    let title=c.query_row("SELECT title FROM inventory WHERE id=?1 AND user_id=?2",params![id,o],|r|r.get::<_,String>(0)).optional()?.ok_or(ApiError::Missing)?;
    if c.execute("UPDATE inventory SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL",params![id,o])?!=0{
        crate::trash::audit(c,o,o,"inventory",id,&title,"deleted",agent)?;
    }
    Ok(json!({"deleted":true}))
}
async fn remove_action(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap)->Result<Json<Value>>{
    let agent=crate::auth::agent(&h);Ok(Json(crate::writes::run(a,move|c,o|remove(c,o,id,&agent)).await?))
}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/inventory",get(list).post(action)).route("/inventory/preview/{kind}/{id}",get(preview)).route("/inventory/session/{key}",get(get_session)).route("/inventory/{id}/resolve",post(resolve_action)).route("/inventory/{id}",get(get_one).delete(remove_action))
}

#[cfg(test)]
mod tests{
    use super::*;
    fn action_for(key:&str,action:&str,mode:&str,code:Option<&str>)->Action{
        Action{session_key:"test-session-0001".into(),request_key:format!("test-request-{key:0>8}"),root_kind:"store".into(),root_id:10,action:action.into(),mode:mode.into(),code:code.map(str::to_owned),entry_key:None,quantity:None}
    }
    #[test]fn snapshot_autosave_retry_undo_and_finish(){
        let mut c=Connection::open_in_memory().unwrap();c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        crate::migrations::apply(&mut c).unwrap();crate::migrations::seed_local(&mut c).unwrap();
        c.execute_batch("INSERT INTO store(id,user_id,title) VALUES(10,1,'Box'); INSERT INTO store(id,user_id,title,parent_id) VALUES(11,1,'Child',10); INSERT INTO item(id,user_id,title,store_id,quantity) VALUES(20,1,'Resistors',11,20),(21,1,'Other',10,3); INSERT INTO code(user_id,item_id,code) VALUES(1,20,'1234567890123'),(1,20,'1234567890124');").unwrap();
        assert_eq!(snapshot(&c,1,"store",10).unwrap().entries.len(),2);
        assert_eq!(history(&c,1).unwrap()["data"].as_array().unwrap().len(),0);
        let first=action_for("1","scan","presence",Some("1234567890123"));
        let v=apply(&c,1,first.clone()).unwrap();assert_eq!(v["summary"]["found"],1);assert_eq!(v["entries"][0]["actual"],20);
        assert_eq!(apply(&c,1,first).unwrap()["entries"][0]["actual"],20);
        assert_eq!(apply(&c,1,action_for("2","scan","presence",Some("1234567890124"))).unwrap()["entries"][0]["actual"],20);
        assert_eq!(apply(&c,1,action_for("3","scan","quantity",Some("1234567890123"))).unwrap()["entries"][0]["actual"],1);
        let v=apply(&c,1,action_for("4","scan","quantity",Some("unknown-code"))).unwrap();assert_eq!(v["summary"]["extra"],1);
        let v=apply(&c,1,action_for("5","undo","quantity",None)).unwrap();assert_eq!(v["summary"]["extra"],0);
        let v=apply(&c,1,action_for("6","finish","quantity",None)).unwrap();assert!(v["finished_at"].is_string());
        assert!(apply(&c,1,action_for("7","scan","quantity",Some("1234567890123"))).is_err());
        assert_eq!(c.query_row("SELECT quantity FROM item WHERE id=20",[],|r|r.get::<_,i64>(0)).unwrap(),20);
        assert!(detail(&c,2,v["id"].as_i64().unwrap()).is_err());
        let id=v["id"].as_i64().unwrap();
        let r=Resolution{request_key:"resolution-test-0001".into(),action:"delete".into(),entry_keys:vec!["item:21".into()],destination:None,code:None};
        let result=resolve(&c,1,id,r.clone(),"test").unwrap();assert_eq!(result["resolved"],json!(["item:21"]));
        assert_eq!(resolve(&c,1,id,r,"test").unwrap()["resolved"],json!(["item:21"]));
        assert!(c.query_row("SELECT deleted_at IS NOT NULL FROM item WHERE id=21",[],|row|row.get::<_,bool>(0)).unwrap());
        assert!(remove(&c,2,id,"test").is_err());
        let before=detail(&c,1,id).unwrap()["entries"].clone();
        remove(&c,1,id,"test").unwrap();
        remove(&c,1,id,"test").unwrap();
        assert!(detail(&c,1,id).is_err());
        assert_eq!(history(&c,1).unwrap()["data"].as_array().unwrap().len(),0);
        assert!(apply(&c,1,action_for("8","scan","presence",Some("1234567890123"))).is_err());
        assert!(c.query_row("SELECT deleted_at IS NOT NULL FROM item WHERE id=21",[],|row|row.get::<_,bool>(0)).unwrap());
        c.execute("UPDATE inventory SET deleted_at=NULL WHERE id=?1",[id]).unwrap();
        assert_eq!(detail(&c,1,id).unwrap()["entries"],before);
    }
}
