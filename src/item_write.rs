//! Ordinary item CRUD. Advanced stock modes fail closed until their invariants are ported.
use super::{ApiError,ApiResult,auth::{self,Scoped},writes,item_detail,payload,candidates};
use axum::{extract::Path,http::{HeaderMap,StatusCode},response::{IntoResponse,Response},Json};
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
use std::collections::{HashSet,BTreeMap};
fn invalid(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
fn simple(c:&Connection,o:i64,id:i64)->Result<bool,ApiError>{
    let p=payload(c,o,"item",id)?;
    if p["partial_writeoff"]==true||p["release_code_on_writeoff"]==true{return Ok(false)}
    let advanced:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM item_partial_property WHERE item_id=?1) OR EXISTS(SELECT 1 FROM item_partial_remaining WHERE item_id=?1)",[id],|r|r.get(0))?;
    Ok(!advanced)
}
pub(crate) fn capability(c:&Connection,o:i64,r:&mut Value,writable:bool)->Result<(),ApiError>{
    if writable {
        let deletable=simple(c,o,r["payload"]["id"].as_i64().ok_or(ApiError::Internal)?)?;
        r["rights"]=if deletable{json!(["view","edit","delete"])}else{json!(["view","edit"])};r["can_edit"]=json!(true);r["can_delete"]=json!(deletable);
    }
    Ok(())
}
pub(crate) fn text(v:&Value,key:&str,required:bool)->Result<Option<String>,ApiError>{
    if v.is_null()&&!required{return Ok(None)}
    let s=v.as_str().ok_or_else(||invalid(key,"Expected a string"))?.trim();
    if s.chars().count()>500 || required&&s.is_empty(){return Err(invalid(key,"Invalid title"))}
    Ok(if s.is_empty(){None}else{Some(s.into())})
}
pub(crate) fn number(v:&Value,key:&str,min:i64)->Result<Option<i64>,ApiError>{
    if v.is_null()||v.as_str()==Some(""){return Ok(None)}
    let n=v.as_i64().or_else(||v.as_str().and_then(|s|s.parse().ok())).filter(|n|*n>=min).ok_or_else(||invalid(key,"Invalid integer"))?;
    Ok(Some(n))
}
pub(crate) fn reference(c:&Connection,o:i64,t:&str,id:Option<i64>)->Result<(),ApiError>{
    if let Some(id)=id{
        let exists:bool=c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {t} WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL)"),params![id,o],|r|r.get(0))?;
        if !exists{return Err(invalid(&format!("{t}_id"),"Invalid reference"))}
    }
    Ok(())
}
pub(crate) fn fresh_code()->Result<String,ApiError>{
    let mut b=[0u8;16];getrandom::getrandom(&mut b).map_err(|_|ApiError::Internal)?;
    let ms=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_|ApiError::Internal)?.as_millis() as u64;
    b[..6].copy_from_slice(&ms.to_be_bytes()[2..]);b[6]=(b[6]&15)|0x70;b[8]=(b[8]&63)|0x80;
    let s:String=b.iter().map(|x|format!("{x:02x}")).collect();
    Ok(format!("{}-{}-{}-{}-{}",&s[..8],&s[8..12],&s[12..16],&s[16..20],&s[20..]))
}
fn codes(c:&Connection,o:i64,id:i64,input:&Value,release:bool)->Result<(),ApiError>{
    let list=if input.is_null(){Vec::new()}else{input.as_array().cloned().ok_or_else(||invalid("codes","Expected an array"))?};
    if list.len()>100{return Err(invalid("codes","Maximum 100 codes"))}
    let mut wanted=Vec::new();let mut seen=HashSet::new();
    for x in list{
        if x.is_null(){continue}
        let s=x.as_str().ok_or_else(||invalid("codes","Expected a string"))?.trim();
        if s.is_empty(){continue}
        if !(8..=256).contains(&s.len()){return Err(invalid("codes","Invalid code length"))}
        if seen.insert(s.to_owned()){wanted.push(s.to_owned())}
    }
    if wanted.is_empty()&&!release{wanted.push(fresh_code()?)}
    let mut stmt=c.prepare("SELECT id,code FROM code WHERE item_id=?1 ORDER BY sort,id")?;
    let old=stmt.query_map([id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut used=HashSet::new();
    for (sort,code) in wanted.iter().enumerate(){
        let (a,b,d)=candidates(code);
        let conflict:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM code c JOIN store s ON s.id=c.store_id WHERE s.user_id=?1 AND s.deleted_at IS NULL AND c.code IN (?2,?3,?4))",params![o,a,b,d],|r|r.get(0))?;
        if conflict{return Err(invalid("codes","Код уже привязан к хранилищу"))}
        if let Some((n,_))=old.iter().find(|(n,s)|s==code&&!used.contains(n)){
            used.insert(*n);c.execute("UPDATE code SET sort=?1,updated_at=CURRENT_TIMESTAMP WHERE id=?2 AND item_id=?3",params![sort as i64,n,id])?;
        }else if let Some(n)=c.query_row("SELECT id FROM code WHERE user_id=?1 AND code=?2 AND item_id IS NULL AND store_id IS NULL ORDER BY id DESC LIMIT 1",params![o,code],|r|r.get::<_,i64>(0)).optional()?{
            c.execute("UPDATE code SET item_id=?1,sort=?2,updated_at=CURRENT_TIMESTAMP WHERE id=?3",params![id,sort as i64,n])?;
        }else{
            c.execute("INSERT INTO code(code,item_id,user_id,sort,created_at,updated_at) VALUES(?1,?2,?3,?4,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![code,id,o,sort as i64])?;
        }
    }
    for (n,_) in old{if !used.contains(&n){
        // Keep a printed label attached to its original set; release rather than erase it.
        c.execute("UPDATE code SET item_id=NULL,sort=0,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND item_id=?2 AND label_list_id IS NOT NULL",params![n,id])?;
        c.execute("DELETE FROM code WHERE id=?1 AND item_id=?2",params![n,id])?;
    }}
    Ok(())
}
fn movement(c:&Connection,o:i64,id:i64,title:&str,before:i64,after:i64,comment:&str)->Result<(),ApiError>{
    if before==after{return Ok(())}
    let (direction,delta)=if after>before{("replenish",after-before)}else{("writeoff",before-after)};
    c.execute("INSERT INTO stock_operation(user_id,direction,comment,created_at,updated_at) VALUES(?1,?2,?3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,direction,comment])?;
    let op=c.last_insert_rowid();
    c.execute("INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![op,id,o,title,delta,before,after])?;
    Ok(())
}
fn conflicts(c:&Connection,o:i64,id:i64)->ApiResult{
    let mut s=c.prepare("SELECT DISTINCT c.code,i.id,i.title FROM code c JOIN item i ON i.id=c.item_id WHERE i.user_id=?1 AND i.deleted_at IS NULL AND i.id<>?2 AND c.code IN (SELECT code FROM code WHERE item_id=?2) ORDER BY c.code,i.id")?;
    let rows=s.query_map(params![o,id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?)))?;
    let mut result:BTreeMap<String,Vec<Value>>=BTreeMap::new();
    for r in rows{let (code,id,title)=r?;result.entry(code).or_default().push(json!({"id":id,"title":title}));}
    Ok(if result.is_empty(){json!([])}else{json!(result)})
}
fn save(c:&Connection,o:i64,id:Option<i64>,body:Value,agent:&str)->ApiResult{
    let map=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    if map.get("images").is_some_and(|v|!v.is_null()&&!v.as_array().is_some_and(|a|a.is_empty())){return Err(ApiError::NotImplemented)}
    let before=if let Some(id)=id{payload(c,o,"item",id)?}else{Value::Null};
    let old=if let Some(id)=id{crate::operations::settings(c,o,id)?}else{Vec::new()};
    if before["partial_writeoff"]==true&&old.is_empty(){return Err(invalid("partial_properties","Некорректные старые настройки"))}
    let old_coded=before["release_code_on_writeoff"]==true;
    let release=if let Some(v)=map.get("release_code_on_writeoff"){
        match v{Value::Bool(b)=>*b,_ if v==&json!(0)||v==&json!("0")=>false,_ if v==&json!(1)||v==&json!("1")=>true,_=>return Err(invalid("release_code_on_writeoff","Invalid boolean"))}
    }else{old_coded};
    let field=|k:&str|map.get(k).or_else(||before.get(k)).unwrap_or(&Value::Null);
    let title=text(field("title"),"title",true)?.ok_or(ApiError::Internal)?;
    let print=text(field("title_print"),"title_print",false)?;
    let store=number(field("store_id"),"store_id",1)?;
    let category=number(field("category_id"),"category_id",1)?;
    let vendor=number(field("vendor_id"),"vendor_id",1)?;
    let mut quantity=number(field("quantity"),"quantity",0)?;
    let old_qty=before["quantity"].as_i64().unwrap_or(1);
    if !old.is_empty()&&quantity.unwrap_or(1)!=old_qty{return Err(invalid("quantity","Изменяйте частичный остаток складской операцией"))}
    if old_coded||release{quantity=before["quantity"].as_i64();}
    for (t,k,value) in [("store","store_id",store),("category","category_id",category),("vendor","vendor_id",vendor)]{
        // Existing soft-deleted references are retained if unchanged.
        if id.is_none()||before[k].as_i64()!=value{reference(c,o,t,value)?}
    }
    let item_id=if let Some(id)=id{
        if c.execute("UPDATE item SET title=?1,title_print=?2,store_id=?3,category_id=?4,vendor_id=?5,quantity=?6,updated_at=CURRENT_TIMESTAMP WHERE id=?7 AND user_id=?8 AND deleted_at IS NULL",params![title,print,store,category,vendor,quantity,id,o])?!=1{return Err(ApiError::Missing)}id
    }else{
        c.execute("INSERT INTO item(user_id,title,title_print,store_id,category_id,vendor_id,quantity,release_code_on_writeoff,partial_writeoff,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,0,0,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,title,print,store,category,vendor,quantity])?;
        c.last_insert_rowid()
    };
    if let Some(v)=map.get("codes"){codes(c,o,item_id,v,release)?}
    else if let Some(v)=map.get("code"){codes(c,o,item_id,&json!([v]),release)?}
    else if id.is_none(){codes(c,o,item_id,&Value::Null,release)?}
    if let Some(v)=map.get("properties"){if !v.is_null(){crate::properties::replace(c,o,item_id,v)?;}}
    let base=if old.is_empty(){quantity.unwrap_or(1)}else{old_qty};
    let (next_q,next)=crate::norms::apply(c,o,item_id,base,&old,&body)?;
    if release&&!next.is_empty(){return Err(invalid("partial_properties","Индивидуальные коды несовместимы с частичным списанием"))}
    if release{quantity=Some(c.query_row("SELECT count(*) FROM code WHERE item_id=?1",[item_id],|r|r.get::<_,i64>(0))?);}
    else if !next.is_empty(){quantity=Some(next_q);}
    c.execute("UPDATE item SET quantity=?1,release_code_on_writeoff=?2,partial_writeoff=?3 WHERE id=?4 AND user_id=?5",params![quantity,release,!next.is_empty(),item_id,o])?;
    let after=payload(c,o,"item",item_id)?;
    let action=if id.is_some(){"updated"}else{"created"};
    let data=if id.is_some(){let mut changes=writes::changes(&before,&after);if map.contains_key("properties"){changes["properties_changed"]=json!(true)}if map.contains_key("partial_properties"){changes["partial_settings_changed"]=json!(true)}if map.contains_key("partial_norms"){changes["partial_norms"]=body["partial_norms"].clone()}if map.contains_key("codes")||map.contains_key("code"){changes["codes_changed"]=json!(true)}json!({"changes":changes})}else{json!({"snapshot":after})};
    writes::audit(c,"item",o,item_id,action,data,agent)?;
    if old.is_empty()&&next.is_empty(){
        if id.is_some(){movement(c,o,item_id,&title,old_qty,quantity.unwrap_or(1),"Изменение количества")?}
        else if let Some(n)=quantity{movement(c,o,item_id,&title,0,n,"Заведение карточки")?}
    }else if id.is_none()&&!next.is_empty(){
        crate::operations::norm_journal(c,o,item_id,&title,0,quantity.unwrap_or(1),&old,&next,true,agent)?;
    }else if !old.is_empty()&&!next.is_empty()&&map.contains_key("partial_norms"){
        crate::operations::norm_journal(c,o,item_id,&title,old_qty,quantity.unwrap_or(1),&old,&next,false,agent)?;
    }
    let mut r=item_detail(c,o,item_id)?;
    capability(c,o,&mut r["data"],true)?;
    r["data"]["conflicts"]=conflicts(c,o,item_id)?;
    Ok(r)
}
fn delete(c:&Connection,o:i64,id:i64,agent:&str)->ApiResult{
    if !simple(c,o,id)?{return Err(ApiError::NotImplemented)}
    let before=payload(c,o,"item",id)?;
    if c.execute("UPDATE item SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL",params![id,o])?!=1{return Err(ApiError::Missing)}
    writes::audit(c,"item",o,id,"deleted",json!({"snapshot":before}),agent)?;
    Ok(Value::Null)
}
pub(crate) async fn create(Scoped(a):Scoped,h:HeaderMap,Json(body):Json<Value>)->Result<Response,ApiError>{
    let agent=auth::agent(&h);Ok((StatusCode::CREATED,Json(writes::run(a,move|c,o|save(c,o,None,body,&agent)).await?)).into_response())
}
pub(crate) async fn update(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>,ApiError>{
    let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|save(c,o,Some(id),body,&agent)).await?))
}
pub(crate) async fn remove(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap)->Result<StatusCode,ApiError>{
    let agent=auth::agent(&h);writes::run(a,move|c,o|delete(c,o,id,&agent)).await?;Ok(StatusCode::NO_CONTENT)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn ordinary_item_and_stock_journal(){
        let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
        let r=save(&tx,1,None,json!({"title":"Test item","quantity":3,"store_id":1,"codes":["blank000"]}),"test").unwrap();
        let id=r["data"]["payload"]["id"].as_i64().unwrap();
        assert_eq!(r["data"]["payload"]["quantity"],3);
        assert_eq!(crate::lookup(&tx,1,"blank000").unwrap()["data"]["payload"]["id"],id);
        assert!(matches!(save(&tx,2,Some(id),json!({"title":"bad"}),"test"),Err(ApiError::Missing)));
        assert!(matches!(save(&tx,1,Some(id),json!({"partial_properties":[{}]}),"test"),Err(ApiError::Validation(..))));
        assert!(matches!(save(&tx,1,Some(1),json!({"quantity":99}),"test"),Err(ApiError::Validation(..))));
        save(&tx,1,Some(id),json!({"quantity":1}),"test").unwrap();
        let movements:i64=tx.query_row("SELECT count(*) FROM stock_operation_item WHERE item_id=?1",[id],|r|r.get(0)).unwrap();
        assert_eq!(movements,2);
        save(&tx,1,Some(id),json!({"properties":[{"property_id":1,"values":[{"value":"10,5"},{"value":"10.5"}]}]}),"test").unwrap();
        assert_eq!(crate::properties::item_properties(&tx,1,id).unwrap().len(),1);
        delete(&tx,1,id,"test").unwrap();
        assert!(matches!(crate::lookup(&tx,1,"blank000"),Err(ApiError::Missing)));
        tx.commit().unwrap();
    }
    #[test]
    fn new_partial_and_coded_cards(){
        let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
        let r=save(&tx,1,None,json!({"title":"Bottle","quantity":2,"properties":[{"property_id":1,"values":[{"value":"10"}]}],"partial_properties":[{"property_id":1,"step":1}]}),"test").unwrap();
        assert_eq!(r["data"]["payload"]["partial_writeoff"],true);
        assert_eq!(r["data"]["partial"][0]["total"],20.0);
        let id=r["data"]["payload"]["id"].as_i64().unwrap();
        let r=save(&tx,1,Some(id),json!({"properties":[{"property_id":1,"values":[{"value":"5"}]}],"partial_norms":{"1":"recalculate"}}),"test").unwrap();
        assert_eq!(r["data"]["payload"]["quantity"],4);
        assert_eq!(r["data"]["partial"][0]["total"],20.0);
        let r=save(&tx,1,None,json!({"title":"Coded","codes":["coded0001","coded0002"],"release_code_on_writeoff":true}),"test").unwrap();
        assert_eq!(r["data"]["payload"]["quantity"],2);
        tx.commit().unwrap();
    }
    #[test]
    fn rollback_on_code_conflict(){
        let mut c=crate::tests::fixture();
        {let tx=c.transaction().unwrap();assert!(matches!(save(&tx,1,None,json!({"title":"bad","codes":["store000"]}),"test"),Err(ApiError::Validation(..))));}
        let n:i64=c.query_row("SELECT count(*) FROM item",[],|r|r.get(0)).unwrap();assert_eq!(n,4);
    }
}
