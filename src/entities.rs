//! Owner-scoped store tree, property definitions and dictionary values.
use super::{ApiError,ApiResult,auth::{self,Scoped},catalog,item_write::{number,text,reference,fresh_code},parse_json,writes};
use axum::{extract::Path,http::{HeaderMap,StatusCode},response::{IntoResponse,Response},Json};
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
fn invalid(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
fn row(c:&Connection,o:i64,t:&str,id:i64)->ApiResult{
    let fields=match t{"store"=>",'title_print',title_print,'parent_id',parent_id,'warehouse_id',warehouse_id,'warehouse_root_id',warehouse_root_id","property"=>",'type',type,'group_id',group_id,'unit_id',unit_id,'dictionary_id',dictionary_id",_=>return Err(ApiError::Internal)};
    let sql=format!("SELECT json_object('id',id,'user_id',user_id,'title',title,'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT),'deleted_at',CAST(deleted_at AS TEXT){fields}) FROM {t} WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL");
    c.query_row(&sql,params![id,o],|r|r.get::<_,String>(0)).optional()?.map(parse_json).transpose()?.ok_or(ApiError::Missing)
}
pub(crate) fn bind(c:&Connection,o:i64,id:i64,code:&str)->Result<(),ApiError>{
    let code=code.trim();
    if !(8..=256).contains(&code.len()){return Err(invalid("code","Invalid code length"))}
    let(a,b,d)=super::candidates(code);
    let collision:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM code x LEFT JOIN item i ON i.id=x.item_id LEFT JOIN store s ON s.id=x.store_id WHERE x.code IN(?2,?3,?4) AND ((i.user_id=?1 AND i.deleted_at IS NULL) OR (s.user_id=?1 AND s.id<>?5 AND s.deleted_at IS NULL) OR (x.user_id=?1 AND x.item_id IS NOT NULL)))",params![o,a,b,d,id],|r|r.get(0))?;
    if collision{return Err(invalid("code","Код уже используется"))}
    let existing:Option<i64>=c.query_row("SELECT id FROM code WHERE store_id=?1 AND code IN(?2,?3,?4) ORDER BY CASE WHEN code=?2 THEN 0 ELSE 1 END,id LIMIT 1",params![id,a,b,d],|r|r.get(0)).optional()?;
    let keep=if let Some(cid)=existing{cid}else if let Some(cid)=c.query_row("SELECT id FROM code WHERE user_id=?1 AND code IN(?2,?3,?4) AND item_id IS NULL AND store_id IS NULL ORDER BY CASE WHEN code=?2 THEN 0 ELSE 1 END,id DESC LIMIT 1",params![o,a,b,d],|r|r.get::<_,i64>(0)).optional()?{
        c.execute("UPDATE code SET store_id=?1,updated_at=CURRENT_TIMESTAMP WHERE id=?2",params![id,cid])?;cid
    }else{
        c.execute("INSERT INTO code(code,user_id,store_id,sort,created_at,updated_at) VALUES(?1,?2,?3,0,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![d,o,id])?;c.last_insert_rowid()
    };
    c.execute("UPDATE code SET store_id=NULL,updated_at=CURRENT_TIMESTAMP WHERE store_id=?1 AND id<>?2 AND label_list_id IS NOT NULL",params![id,keep])?;
    c.execute("DELETE FROM code WHERE store_id=?1 AND id<>?2",params![id,keep])?;
    Ok(())
}
pub(crate) fn save(c:&Connection,actor:i64,t:&str,id:Option<i64>,body:Value,agent:&str)->ApiResult{
    let o=if t=="store"&&id.is_none(){crate::access::new_store_owner(c,actor,&body)?}else{actor};
    save_owned(c,actor,o,t,id,body,agent)
}
// Call only after the shared authorization checks in the same transaction.
pub(crate) fn save_owned(c:&Connection,actor:i64,o:i64,t:&str,id:Option<i64>,body:Value,agent:&str)->ApiResult{
    let next=save_record(c,actor,o,t,id,body,agent)?;
    let mut result=catalog::records(c,o,t)?.into_iter().find(|x|x["id"].as_i64()==Some(next)).ok_or(ApiError::Internal)?;
    if actor==o{catalog::entity_rights(&mut result,t);}else{crate::access::capabilities(c,actor,t,next,&mut result);}
    Ok(json!({"data":result}))
}
fn save_record(c:&Connection,actor:i64,o:i64,t:&str,id:Option<i64>,body:Value,agent:&str)->Result<i64,ApiError>{
    let map=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    let before=if let Some(id)=id{row(c,o,t,id)?}else{Value::Null};
    let field=|k:&str|map.get(k).or_else(||before.get(k)).unwrap_or(&Value::Null);
    let title=text(field("title"),"title",true)?.ok_or(ApiError::Internal)?;
    let next=if t=="store"{
        let print=text(field("title_print"),"title_print",false)?;
        let parent=number(field("parent_id"),"parent_id",1)?;
        let warehouse=number(field("warehouse_id"),"warehouse_id",1)?;
        if parent.is_some()&&warehouse.is_some(){return Err(invalid("parent_id","Выберите склад или родительское хранилище"))}
        reference(c,o,"store",parent)?;reference(c,o,"warehouse",warehouse)?;
        let mut descendants=Vec::new();
        if let Some(id)=id{
            let mut s=c.prepare("WITH RECURSIVE tree(id) AS (SELECT ?1 UNION SELECT x.id FROM store x JOIN tree t ON t.id=x.parent_id) SELECT s.id,s.user_id FROM store s JOIN tree t ON t.id=s.id")?;
            let rows=s.query_map([id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,Option<i64>>(1)?)))?;
            for r in rows{let(n,owner)=r?;if owner!=Some(o){return Err(ApiError::Forbidden)}descendants.push(n)}
            if parent.is_some_and(|p|descendants.contains(&p)){return Err(invalid("parent_id","Цикл хранилищ"))}
        }
        let root=if let Some(p)=parent{
            c.query_row("SELECT COALESCE(warehouse_root_id,warehouse_id) FROM store WHERE id=?1",[p],|r|r.get::<_,Option<i64>>(0))?
        }else{warehouse};
        reference(c,o,"warehouse",root)?;
        let next=if let Some(id)=id{
            c.execute("UPDATE store SET title=?1,title_print=?2,parent_id=?3,warehouse_id=?4,warehouse_root_id=?5,updated_at=CURRENT_TIMESTAMP WHERE id=?6 AND user_id=?7",params![title,print,parent,warehouse,root,id,o])?;
            for d in descendants{if d!=id{c.execute("UPDATE store SET warehouse_root_id=?1 WHERE id=?2 AND user_id=?3",params![root,d,o])?;}}id
        }else{
            c.execute("INSERT INTO store(user_id,title,title_print,parent_id,warehouse_id,warehouse_root_id,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,title,print,parent,warehouse,root])?;c.last_insert_rowid()
        };
        if id.is_none()&&map.get("code").is_none_or(|v|v.is_null()||v.as_str().is_some_and(|s|s.trim().is_empty())){bind(c,o,next,&fresh_code()?)?}
        else if let Some(v)=map.get("code"){
            if v.is_null()||v.as_str()==Some(""){
                c.execute("UPDATE code SET store_id=NULL,updated_at=CURRENT_TIMESTAMP WHERE store_id=?1 AND label_list_id IS NOT NULL",[next])?;
                c.execute("DELETE FROM code WHERE store_id=?1",[next])?;
            }else{bind(c,o,next,v.as_str().ok_or_else(||invalid("code","Invalid code"))?)?}
        }
        next
    }else{
        let kind=field("type").as_str().filter(|k|matches!(*k,"string"|"int"|"float"|"bool"|"dictionary")).ok_or_else(||invalid("type","Invalid property type"))?;
        let group=number(field("group_id"),"group_id",1)?;
        let mut unit=number(field("unit_id"),"unit_id",1)?;
        let mut dictionary=number(field("dictionary_id"),"dictionary_id",1)?;
        if kind=="dictionary"{unit=None;if dictionary.is_none(){return Err(invalid("dictionary_id","Выберите справочник"))}}
        else{dictionary=None}
        reference(c,o,"property_group",group)?;reference(c,o,"unit",unit)?;reference(c,o,"dictionary",dictionary)?;
        let duplicate:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM property WHERE user_id=?1 AND title=?2 AND id<>?3 AND deleted_at IS NULL)",params![o,title,id.unwrap_or(0)],|r|r.get(0))?;
        if duplicate{return Err(invalid("title","Такое свойство уже существует"))}
        if let Some(id)=id{
            // A consumable definition cannot change its type/unit while referenced.
            if before["type"]!=kind||before["unit_id"].as_i64()!=unit||before["dictionary_id"].as_i64()!=dictionary||map.contains_key("conversion_values"){
                let used:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM item_partial_property WHERE property_id=?1)",[id],|r|r.get(0))?;
                if used{return Err(invalid("type","Свойство используется для частичного списания"))}
            }
            if before["type"]!=kind || before["dictionary_id"].as_i64()!=dictionary || map.contains_key("conversion_values") {
                let values=crate::properties::convert_usage(c,o,id,kind,dictionary,map.get("conversion_values"))?;
                if values.as_array().is_some_and(|v|!v.is_empty()){writes::audit_as(c,t,actor,o,id,"updated",json!({"converted_values":values}),agent)?;}
            }
            c.execute("UPDATE property SET title=?1,type=?2,group_id=?3,unit_id=?4,dictionary_id=?5,updated_at=CURRENT_TIMESTAMP WHERE id=?6 AND user_id=?7",params![title,kind,group,unit,dictionary,id,o])?;id
        }else{
            c.execute("INSERT INTO property(user_id,title,type,group_id,unit_id,dictionary_id,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,title,kind,group,unit,dictionary])?;c.last_insert_rowid()
        }
    };
    if let Some(v)=map.get("images"){crate::image_write::attach_input_as(c,actor,o,t,next,v,agent)?;}
    if let Some(v)=map.get("label_list_ids"){if t!="store"||id.is_some(){return Err(ApiError::Bad("Label list IDs require store creation"))}crate::labels::attach_created(c,actor,o,t,next,v)?;}
    let after=row(c,o,t,next)?;
    let mut changes=writes::changes(&before,&after);
    if t=="store"&&map.contains_key("code"){changes["codes_changed"]=json!(true);}
    writes::audit_as(c,t,actor,o,next,if id.is_some(){"updated"}else{"created"},if id.is_some(){json!({"changes":changes})}else{json!({"snapshot":after})},agent)?;
    Ok(next)
}
// One transaction covers every store, original code, photo link and optional print set.
pub(crate) fn series_plan(body:&Value)->Result<(Vec<Value>,Option<i64>,Option<String>),ApiError>{
    let map=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    if map.contains_key("code"){return Err(invalid("code","Коды серии создаются автоматически"))}
    let count=body["count"].as_i64().filter(|n|(1..=1000).contains(n)).ok_or_else(||invalid("count","Количество от 1 до 1000"))?;
    let title=text(&body["title"],"title",true)?.ok_or(ApiError::Internal)?;
    let print=text(&body["title_print"],"title_print",false)?;
    let parse=|s:&str,required:bool,k:&str|->Result<Option<(usize,usize,i64)>,ApiError>{
        let Some(a)=s.find('{')else{
            if required||s.contains('}') {return Err(invalid(k,"Укажите один счётчик в фигурных скобках, например {51}"))}
            return Ok(None)
        };
        let b=s[a+1..].find('}').map(|b|a+1+b).ok_or_else(||invalid(k,"Неверный счётчик"))?;
        let digits=&s[a+1..b];
        if s[..a].contains('}')||s[b+1..].contains(['{','}'])||digits.is_empty()||!digits.bytes().all(|d|d.is_ascii_digit()){
            return Err(invalid(k,"Укажите один целочисленный счётчик"))
        }
        let start=digits.parse::<i64>().ok().filter(|n|*n<=9_007_199_254_740_991-count+1).ok_or_else(||invalid(k,"Слишком большое значение счётчика"))?;
        Ok(Some((a,b,start)))
    };
    let marker=parse(&title,true,"title")?.ok_or(ApiError::Internal)?;
    let print_marker=match &print{Some(s)=>parse(s,false,"title_print")?,None=>None};
    let expand=|s:&str,(a,b,start):(usize,usize,i64),offset:i64|format!("{}{}{}",&s[..a],start+offset,&s[b+1..]);
    let preset=number(&body["label_preset_id"],"label_preset_id",1)?;
    let label_title=text(&body["label_list_title"],"label_list_title",false)?;
    let mut rows=Vec::new();
    for offset in 0..count{
        let mut row=json!({"title":expand(&title,marker,offset),"title_print":print.as_ref().map(|s|print_marker.map_or_else(||s.clone(),|m|expand(s,m,offset))),"parent_id":body["parent_id"],"warehouse_id":body["warehouse_id"]});
        if let Some(images)=map.get("images"){row["images"]=images.clone();}
        if let Some(lists)=map.get("label_list_ids"){row["label_list_ids"]=lists.clone();}
        rows.push(row);
    }
    let label_title=if preset.is_some(){Some(label_title.unwrap_or_else(||format!("{} — {}",rows[0]["title"].as_str().unwrap_or(""),rows.last().and_then(|v|v["title"].as_str()).unwrap_or(""))))}else{None};
    Ok((rows,preset,label_title))
}
pub(crate) fn check_series_sheet(count:usize,preset:&Value)->Result<(),ApiError>{
    let n=preset["labels_per_sheet"].as_u64().filter(|n|*n>0).ok_or_else(||invalid("label_preset_id","Шаблон не содержит этикеток"))?;
    if count as u64%n!=0{return Err(invalid("count","Количество должно быть кратно числу этикеток на листе"))}
    Ok(())
}
pub(crate) fn create_series(c:&Connection,actor:i64,body:Value,agent:&str)->ApiResult{
    let (rows,preset,title)=series_plan(&body)?;
    let o=crate::access::new_store_owner(c,actor,&rows[0])?;
    let label=if let Some(p)=preset{
        if o!=actor{return Err(invalid("label_preset_id","Список этикеток общей серии создаёт владелец хранилища"))}
        check_series_sheet(rows.len(),&crate::labels::preset(c,o,p,false)?)?;
        Some(crate::labels::save_set(c,o,None,json!({"title":title,"label_preset_id":p}),agent)?["data"]["id"].as_i64().ok_or(ApiError::Internal)?)
    }else{None};
    let mut ids=Vec::new();
    for row in rows{
        let id=save_record(c,actor,o,"store",None,row,agent)?;
        if let Some(l)=label{crate::labels::link(c,o,l,"store",id,true)?;}
        ids.push(id);
    }
    Ok(json!({"data":{"store_ids":ids,"label_list_id":label}}))
}
pub(crate) async fn series(Scoped(a):Scoped,h:HeaderMap,Json(body):Json<Value>)->Result<(StatusCode,Json<Value>),ApiError>{
    let agent=auth::agent(&h);
    Ok((StatusCode::CREATED,Json(writes::run(a,move|c,o|create_series(c,o,body,&agent)).await?)))
}
#[allow(dead_code)]
pub(crate) fn delete(c:&Connection,o:i64,t:&str,id:i64,agent:&str)->ApiResult{delete_as(c,o,o,t,id,agent)}
pub(crate) fn delete_as(c:&Connection,actor:i64,o:i64,t:&str,id:i64,agent:&str)->ApiResult{
    let before=row(c,o,t,id)?;
    if t=="property"{
        let used:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM item_partial_property WHERE property_id=?1)",[id],|r|r.get(0))?;
        if used{return Err(invalid("property","Свойство используется для частичного списания"))}
    }else{
        let used:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM store WHERE parent_id=?1 AND deleted_at IS NULL) OR EXISTS(SELECT 1 FROM item WHERE store_id=?1 AND deleted_at IS NULL)",[id],|r|r.get(0))?;
        if used{return Err(invalid("store","Сначала переместите содержимое хранилища"))}
    }
    c.execute(&format!("UPDATE {t} SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND user_id=?2"),params![id,o])?;
    writes::audit_as(c,t,actor,o,id,"deleted",json!({"snapshot":before}),agent)?;Ok(Value::Null)
}
fn value_row(c:&Connection,o:i64,dict:i64,id:i64)->ApiResult{
    c.query_row("SELECT json_object('id',v.id,'dictionary_id',v.dictionary_id,'title',v.title,'created_at',CAST(v.created_at AS TEXT),'updated_at',CAST(v.updated_at AS TEXT)) FROM dictionary_value v JOIN dictionary d ON d.id=v.dictionary_id WHERE d.user_id=?1 AND d.id=?2 AND v.id=?3 AND d.deleted_at IS NULL AND v.deleted_at IS NULL",params![o,dict,id],|r|r.get::<_,String>(0)).optional()?.map(parse_json).transpose()?.ok_or(ApiError::Missing)
}
pub(crate) fn dictionary_value(c:&Connection,o:i64,dict:i64,id:Option<i64>,body:&Value,agent:&str)->ApiResult{
    reference(c,o,"dictionary",Some(dict))?;
    let before=if let Some(id)=id{value_row(c,o,dict,id)?}else{Value::Null};
    let title=text(body.get("title").unwrap_or(&before["title"]),"title",true)?.ok_or(ApiError::Internal)?;
    let dup:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM dictionary_value WHERE dictionary_id=?1 AND title=?2 AND id<>?3 AND deleted_at IS NULL)",params![dict,title,id.unwrap_or(0)],|r|r.get(0))?;
    if dup{return Err(invalid("title","Такое значение уже существует"))}
    let next=if let Some(id)=id{c.execute("UPDATE dictionary_value SET title=?1,updated_at=CURRENT_TIMESTAMP WHERE dictionary_id=?2 AND id=?3",params![title,dict,id])?;id}else{
        c.execute("INSERT INTO dictionary_value(dictionary_id,title,created_at,updated_at) VALUES(?1,?2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![dict,title])?;c.last_insert_rowid()
    };
    let after=value_row(c,o,dict,next)?;
    writes::audit(c,"dictionary_value",o,next,if id.is_some(){"updated"}else{"created"},if id.is_some(){json!({"changes":writes::changes(&before,&after)})}else{json!({"snapshot":after})},agent)?;
    Ok(json!({"data":after}))
}
pub(crate) fn delete_value(c:&Connection,o:i64,dict:i64,id:i64,agent:&str)->ApiResult{
    let before=value_row(c,o,dict,id)?;
    c.execute("UPDATE dictionary_value SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND dictionary_id=?2",params![id,dict])?;
    writes::audit(c,"dictionary_value",o,id,"deleted",json!({"snapshot":before}),agent)?;Ok(Value::Null)
}
pub(crate) async fn create_value(Scoped(a):Scoped,Path(dict):Path<i64>,h:HeaderMap,Json(body):Json<Value>)->Result<Response,ApiError>{
    let agent=auth::agent(&h);Ok((StatusCode::CREATED,Json(writes::run(a,move|c,o|dictionary_value(c,o,dict,None,&body,&agent)).await?)).into_response())
}
pub(crate) async fn update_value(Scoped(a):Scoped,Path((dict,id)):Path<(i64,i64)>,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>,ApiError>{
    let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|dictionary_value(c,o,dict,Some(id),&body,&agent)).await?))
}
pub(crate) async fn remove_value(Scoped(a):Scoped,Path((dict,id)):Path<(i64,i64)>,h:HeaderMap)->Result<StatusCode,ApiError>{
    let agent=auth::agent(&h);writes::run(a,move|c,o|delete_value(c,o,dict,id,&agent)).await?;Ok(StatusCode::NO_CONTENT)
}
#[cfg(test)]
#[path = "tests/entities.rs"]
mod tests;

