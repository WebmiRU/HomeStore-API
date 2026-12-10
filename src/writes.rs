//! First transactional CRUD slice, intentionally restricted to independent catalogs.
use super::{App,ApiError,ApiResult,auth::{self,Scoped},catalog,parse_json};
use axum::{extract::Path,http::{HeaderMap,StatusCode},response::{IntoResponse,Response},Json};
use rusqlite::{params,Connection,OptionalExtension,TransactionBehavior,types::Value as SqlValue};
use serde_json::{json,Value};

fn table(kind:&str)->Result<&'static str,ApiError>{
    match kind{"property"=>Ok("property"),"store"=>Ok("store"),"category"=>Ok("category"),"dictionary"=>Ok("dictionary"),"warehouse"=>Ok("warehouse"),"vendor"=>Ok("vendor"),"unit"=>Ok("unit"),"property-group"=>Ok("property_group"),_=>Err(ApiError::NotImplemented)}
}
fn validation(field:&str,msg:&str)->ApiError{ApiError::Validation(field.into(),msg.into())}
fn fields(t:&str)->&'static [(&'static str,usize,bool)]{
    match t{"vendor"=>&[("title",500,false),("description",10000,true)],"unit"=>&[("title_short",16,false),("title_full",255,false)],_=>&[("title",500,false)]}
}
fn snapshot(c:&Connection,t:&str,o:i64,id:i64)->ApiResult{
    let cols=fields(t).iter().map(|(key,_,_)|format!(",'{key}',{key}")).collect::<String>();
    let extra=match t{"vendor"=>",'logo_id',logo_id","category"=>",'parent_id',parent_id",_=>""};
    let sql=format!("SELECT json_object('id',id,'user_id',user_id,'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT),'deleted_at',CAST(deleted_at AS TEXT){cols}{extra}) FROM {t} WHERE user_id=?1 AND id=?2");
    c.query_row(&sql,params![o,id],|r|r.get::<_,String>(0)).optional()?.map(parse_json).transpose()?.ok_or(ApiError::Missing)
}
fn save(c:&Connection,o:i64,kind:&str,id:Option<i64>,body:Value,agent:&str)->ApiResult{
    let t=table(kind)?;
    if t=="store"||t=="property"{return crate::entities::save(c,o,t,id,body,agent)}
    let map=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    let before=if let Some(id)=id{let x=snapshot(c,t,o,id)?;if !x["deleted_at"].is_null(){return Err(ApiError::Missing)}x}else{Value::Null};
    let mut values=Vec::new();
    for &(key,max,nullable) in fields(t){
        let v=map.get(key).or_else(||before.get(key)).unwrap_or(&Value::Null);
        let val=if v.is_null()&&nullable{SqlValue::Null}else{
            let s=v.as_str().ok_or_else(||validation(key,"Expected a string"))?.trim();
            if s.is_empty()&&!nullable{return Err(validation(key,"The field is required"))}
            if s.chars().count()>max{return Err(validation(key,"Value too long"))}
            if nullable&&s.is_empty(){SqlValue::Null}else{SqlValue::Text(s.to_owned())}
        };
        values.push(val);
    }
    let parent=if t=="category" {
        let v=map.get("parent_id").or_else(||before.get("parent_id")).unwrap_or(&Value::Null);
        let p=crate::item_write::number(v,"parent_id",1)?;
        crate::item_write::reference(c,o,"category",p)?;
        if let (Some(id),Some(p))=(id,p){
            let cycle:bool=c.query_row("WITH RECURSIVE tree(id) AS (SELECT ?1 UNION SELECT x.parent_id FROM category x JOIN tree t ON t.id=x.id WHERE x.user_id=?2 AND x.parent_id IS NOT NULL) SELECT EXISTS(SELECT 1 FROM tree WHERE id=?3)",params![p,o,id],|r|r.get(0))?;
            if cycle{return Err(validation("parent_id","Нельзя создать цикл категорий"))}
        }
        Some(p)
    }else{None};
    if map.get("images").is_some_and(|v|!v.is_null()&&!v.as_array().is_some_and(|a|a.is_empty())){return Err(ApiError::NotImplemented)}
    if t=="dictionary" && id.is_some() && map.contains_key("values"){return Err(validation("values","Редактируйте значения отдельными запросами"))}
    let key=fields(t)[0].0;
    let duplicate:bool=if let Some(p)=parent{
        c.query_row("SELECT EXISTS(SELECT 1 FROM category WHERE user_id=?1 AND title=?2 AND id<>?3 AND deleted_at IS NULL AND parent_id IS ?4)",params![o,&values[0],id.unwrap_or(0),p],|r|r.get(0))?
    }else{c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {t} WHERE user_id=?1 AND {key}=?2 AND id<>?3 AND deleted_at IS NULL)"),params![o,&values[0],id.unwrap_or(0)],|r|r.get(0))?};
    if duplicate{return Err(validation(key,"Такое название уже существует"))}
    let mut names=fields(t).iter().map(|(k,_,_)|*k).collect::<Vec<_>>();
    if let Some(p)=parent{names.push("parent_id");values.push(p.map(SqlValue::Integer).unwrap_or(SqlValue::Null));}
    let n=values.len();
    let new_id=if let Some(id)=id{
        let assign=names.iter().enumerate().map(|(i,k)|format!("{k}=?{}",i+1)).collect::<Vec<_>>().join(",");
        let sql=format!("UPDATE {t} SET {assign},updated_at=CURRENT_TIMESTAMP WHERE user_id=?{} AND id=?{} AND deleted_at IS NULL",n+1,n+2);
        values.push(SqlValue::Integer(o));values.push(SqlValue::Integer(id));
        if c.execute(&sql,rusqlite::params_from_iter(values))?!=1{return Err(ApiError::Missing)}id
    }else{
        let bind=(1..=n+1).map(|i|format!("?{i}")).collect::<Vec<_>>().join(",");
        let sql=format!("INSERT INTO {t} ({},user_id,created_at,updated_at) VALUES({bind},CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",names.join(","));
        values.push(SqlValue::Integer(o));c.execute(&sql,rusqlite::params_from_iter(values))?;c.last_insert_rowid()
    };
    let after=snapshot(c,t,o,new_id)?;
    let action=if id.is_some(){"updated"}else{"created"};
    let data=if id.is_some(){json!({"changes":changes(&before,&after)})}else{json!({"snapshot":after})};
    audit(c,t,o,new_id,action,data,agent)?;
    if t=="dictionary"{if let Some(values)=map.get("values"){let rows=values.as_array().filter(|v|v.len()<=1000).ok_or_else(||validation("values","Invalid values"))?;for v in rows{crate::entities::dictionary_value(c,o,new_id,None,&json!({"title":v}),agent)?;}}}
    let result=catalog::records(c,o,kind)?.into_iter().find(|x|x["id"].as_i64()==Some(new_id)).ok_or(ApiError::Internal)?;
    Ok(json!({"data":result}))
}
pub(crate) fn changes(before:&Value,after:&Value)->Value{
    let mut out=serde_json::Map::new();
    if let Some(fields)=after.as_object(){for(k,v)in fields{if before[k]!=*v{out.insert(k.clone(),json!([before[k],v]));}}}
    Value::Object(out)
}
fn delete(c:&Connection,o:i64,kind:&str,id:i64,agent:&str)->ApiResult{
    let t=table(kind)?;
    if t=="store"||t=="property"{return crate::entities::delete(c,o,t,id,agent)}
    let before=snapshot(c,t,o,id)?;
    if !before["deleted_at"].is_null(){return Err(ApiError::Missing)}
    if t=="dictionary"{
        let mut s=c.prepare("SELECT id FROM dictionary_value WHERE dictionary_id=?1 AND deleted_at IS NULL")?;
        let ids=s.query_map([id],|r|r.get::<_,i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for child in ids{crate::entities::delete_value(c,o,id,child,agent)?;}
    }
    if t=="category"{
        let mut s=c.prepare("WITH RECURSIVE tree(id) AS (SELECT ?1 UNION SELECT x.id FROM category x JOIN tree t ON x.parent_id=t.id WHERE x.user_id=?2 AND x.deleted_at IS NULL) SELECT id FROM tree")?;
        let ids=s.query_map(params![id,o],|r|r.get::<_,i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for child in ids.into_iter().rev(){
            let snapshot=snapshot(c,t,o,child)?;
            c.execute("UPDATE category SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND user_id=?2",params![child,o])?;
            audit(c,t,o,child,"deleted",json!({"snapshot":snapshot}),agent)?;
        }
        return Ok(Value::Null)
    }
    if t=="warehouse"{
        let occupied:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM store WHERE (warehouse_id=?1 OR warehouse_root_id=?1) AND deleted_at IS NULL)",[id],|r|r.get(0))?;
        if occupied{return Err(validation("warehouse","Сначала переместите хранилища"))}
    }
    if c.execute(&format!("UPDATE {t} SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL"),params![id,o])?!=1{return Err(ApiError::Missing)}
    let after=snapshot(c,t,o,id)?;
    audit(c,t,o,id,"deleted",json!({"snapshot":after}),agent)?;
    Ok(Value::Null)
}
pub(crate) fn audit(c:&Connection,t:&str,o:i64,id:i64,action:&str,mut data:Value,agent:&str)->Result<(),ApiError>{
    data["entity_type"]=json!(t);data["entity_id"]=json!(id);
    c.execute(&format!("INSERT INTO audit_log(actor_id,owner_id,{t}_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?1,?2,?3,?4,'127.0.0.1',?5,CURRENT_TIMESTAMP)"),params![o,id,format!("{t}.{action}"),data.to_string(),agent])?;
    Ok(())
}
pub(crate) async fn run<F>(a:App,f:F)->ApiResult where F:FnOnce(&Connection,i64)->ApiResult+Send+'static{
    if !a.writable{return Err(ApiError::NotImplemented)}
    let o=a.owner;let db=a.db.clone();let token=a.request_token.clone();
    tokio::task::spawn_blocking(move||{
        let mut c=db.lock().map_err(|_|ApiError::Internal)?;
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        auth::check_actor(&tx,o,token.as_deref())?;
        let result=f(&tx,o)?;
        tx.commit()?;Ok(result)
    }).await.map_err(|_|ApiError::Internal)?
}
pub(crate) async fn create(Scoped(a):Scoped,Path(kind):Path<String>,h:HeaderMap,Json(body):Json<Value>)->Result<Response,ApiError>{
    table(&kind)?;let agent=auth::agent(&h);
    Ok((StatusCode::CREATED,Json(run(a,move|c,o|save(c,o,&kind,None,body,&agent)).await?)).into_response())
}
pub(crate) async fn update(Scoped(a):Scoped,Path((kind,id)):Path<(String,i64)>,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>,ApiError>{
    table(&kind)?;let agent=auth::agent(&h);
    Ok(Json(run(a,move|c,o|save(c,o,&kind,Some(id),body,&agent)).await?))
}
pub(crate) async fn remove(Scoped(a):Scoped,Path((kind,id)):Path<(String,i64)>,h:HeaderMap)->Result<StatusCode,ApiError>{
    table(&kind)?;let agent=auth::agent(&h);
    run(a,move|c,o|delete(c,o,&kind,id,&agent)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn catalog_crud_and_rollback(){
        let mut c=crate::tests::fixture();
        let tx=c.transaction().unwrap();
        let v=save(&tx,1,"vendor",None,json!({"title":"Maker","description":"Example"}),"test").unwrap();
        let id=v["data"]["id"].as_i64().unwrap();
        assert!(matches!(save(&tx,2,"vendor",Some(id),json!({"title":"No"}),"test"),Err(ApiError::Missing)));
        assert!(matches!(save(&tx,1,"vendor",None,json!({"title":"Maker"}),"test"),Err(ApiError::Validation(..))));
        save(&tx,1,"vendor",Some(id),json!({"title":"New"}),"test").unwrap();
        delete(&tx,1,"vendor",id,"test").unwrap();
        assert!(catalog::records(&tx,1,"vendor").unwrap().is_empty());
        tx.commit().unwrap();
        c.execute_batch("CREATE TRIGGER reject_audit BEFORE INSERT ON audit_log BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
        {
            let tx=c.transaction().unwrap();
            assert!(save(&tx,1,"unit",None,json!({"title_short":"kg","title_full":"kilogram"}),"test").is_err());
        }
        let count:i64=c.query_row("SELECT count(*) FROM unit",[],|r|r.get(0)).unwrap();assert_eq!(count,0);
    }
}
