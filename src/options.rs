//! Persistent per-user UI options; partial updates are atomic.
use super::{App,ApiError,ApiResult,auth::{self,Scoped},parse_json,writes};
use axum::{http::HeaderMap,routing::get,Json,Router};
use rusqlite::{Connection,OptionalExtension,params};
use serde_json::{json,Value};
const ENUMS:&[(&str,&[&str],&str)]=&[
    ("operation_mode",&["search","replenish","writeoff"],"search"),
    ("link_click",&["navigate","filter"],"navigate"),
    ("theme",&["dark","light","system"],"system"),
    ("accent",&["green","purple","blue","amber","red","teal","pink","slate"],"blue"),
];
fn invalid(k:&str)->ApiError{ApiError::Validation(k.into(),"Некорректное значение настройки".into())}
fn keys(v:&Value,k:&str,strict:bool)->Result<Value,ApiError>{
    let Some(list)=v.as_array()else{if strict{return Err(invalid(k))}return Ok(json!([]))};
    if strict&&list.len()>200{return Err(invalid(k))}
    let mut out=Vec::new();
    for x in list.iter().take(200){
        if let Some(s)=x.as_str().map(str::trim).filter(|s|!s.is_empty()&&s.chars().count()<=64){
            if !out.contains(&s){out.push(s)}
        }else if strict{return Err(invalid(k))}
    }
    Ok(json!(out))
}
pub(crate) fn defaults()->Value{
    json!({"menu_order":[],"menu_hidden":[],"operation_mode":"search","locale":"ru","link_click":"navigate","remember_operation_mode":true,"show_favorites":true,"theme":"system","accent":"blue"})
}
fn load(c:&Connection,o:i64)->ApiResult{
    let raw=c.query_row("SELECT json_object('menu_order',json(menu_order),'menu_hidden',json(menu_hidden),'operation_mode',operation_mode,'locale',locale,'link_click',link_click,'theme',theme,'accent',accent,'show_favorites',json(CASE WHEN show_favorites THEN 'true' ELSE 'false' END),'remember_operation_mode',json(CASE WHEN remember_operation_mode THEN 'true' ELSE 'false' END)) FROM option WHERE user_id=?1",[o],|r|r.get::<_,String>(0)).optional()?;
    let Some(raw)=raw else{return Ok(defaults())};
    let mut v=parse_json(raw)?;
    normalize(&mut v)?;Ok(v)
}
pub(crate) fn normalize(v:&mut Value)->Result<(),ApiError>{
    for (k,allowed,default) in ENUMS{
        if !v[*k].as_str().is_some_and(|s|allowed.contains(&s)){v[*k]=json!(default)}
    }
    if !v["locale"].as_str().is_some_and(crate::web::valid_locale){v["locale"]=json!("ru")}
    for k in ["menu_order","menu_hidden"]{v[k]=keys(&v[k],k,false)?;}
    Ok(())
}
pub(crate) fn apply_patch(before:&Value,body:&Value)->ApiResult{
    let map=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    let mut after=before.clone();
    for(k,allowed,_)in ENUMS{
        if let Some(v)=map.get(*k){
            after[*k]=json!(v.as_str().map(str::trim).filter(|s|allowed.contains(s)).ok_or_else(||invalid(k))?);
        }
    }
    if let Some(v)=map.get("locale"){after["locale"]=json!(v.as_str().filter(|s|crate::web::valid_locale(s)).ok_or_else(||invalid("locale"))?);}
    for k in ["menu_order","menu_hidden"]{if let Some(v)=map.get(k){after[k]=keys(v,k,true)?;}}
    if let Some(v)=map.get("show_favorites"){after["show_favorites"]=json!(v.as_bool().ok_or_else(||invalid("show_favorites"))?);}
    if let Some(v)=map.get("remember_operation_mode"){
        let b=match v{Value::Bool(b)=>*b,_ if v==&json!(0)||v==&json!("0")=>false,_ if v==&json!(1)||v==&json!("1")=>true,_=>return Err(invalid("remember_operation_mode"))};
        after["remember_operation_mode"]=json!(b);
    }
    Ok(after)
}
fn save(c:&Connection,o:i64,body:Value,agent:&str)->ApiResult{
    let before=load(c,o)?;let after=apply_patch(&before,&body)?;
    c.execute("INSERT INTO option(user_id,menu_order,menu_hidden,operation_mode,locale,link_click,remember_operation_mode,theme,accent,show_favorites,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) ON CONFLICT(user_id) DO UPDATE SET menu_order=excluded.menu_order,menu_hidden=excluded.menu_hidden,operation_mode=excluded.operation_mode,locale=excluded.locale,link_click=excluded.link_click,remember_operation_mode=excluded.remember_operation_mode,theme=excluded.theme,accent=excluded.accent,show_favorites=excluded.show_favorites,updated_at=CURRENT_TIMESTAMP",params![o,after["menu_order"].to_string(),after["menu_hidden"].to_string(),after["operation_mode"].as_str(),after["locale"].as_str(),after["link_click"].as_str(),after["remember_operation_mode"].as_bool(),after["theme"].as_str(),after["accent"].as_str(),after["show_favorites"].as_bool()])?;
    let changed=after.as_object().ok_or(ApiError::Internal)?.keys().filter(|k|before[*k]!=after[*k]).collect::<Vec<_>>();
    if !changed.is_empty(){
        c.execute("INSERT INTO audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?1,?1,'option.updated',?2,'127.0.0.1',?3,CURRENT_TIMESTAMP)",params![o,json!({"changed":changed,"entity_type":"user","entity_id":o}).to_string(),agent])?;
    }
    Ok(json!({"data":after}))
}
async fn read(Scoped(a):Scoped)->Result<Json<Value>,ApiError>{a.read(|c,o|Ok(json!({"data":load(c,o)?}))).await}
async fn update(Scoped(a):Scoped,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>,ApiError>{let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|save(c,o,v,&agent)).await?))}
pub(crate) fn routes()->Router<App>{Router::new().route("/option",get(read).put(update))}
#[cfg(test)]
#[path="tests/options.rs"]
mod tests;
