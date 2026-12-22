//! PostgreSQL user preferences, same validation as SQLite.
use super::Result;
use crate::{ApiError,options};
use serde_json::{json,Value};
use tokio_postgres::{GenericClient,Transaction};
fn err(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL options SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));ApiError::Internal
}
const SELECT:&str="SELECT jsonb_build_object('menu_order',menu_order,'menu_hidden',menu_hidden,'operation_mode',operation_mode,'locale',locale,'link_click',link_click,'theme',theme,'accent',accent,'remember_operation_mode',remember_operation_mode,'show_favorites',show_favorites)::text FROM public.option WHERE user_id=$1";
pub(super) async fn load(c:&impl GenericClient,o:i64)->Result<Value>{
    let Some(row)=c.query_opt(SELECT,&[&o]).await.map_err(err)? else{return Ok(options::defaults())};
    let mut v=crate::parse_json(row.get(0))?;options::normalize(&mut v)?;Ok(v)
}
pub(super) async fn save(tx:&Transaction<'_>,o:i64,body:Value,agent:&str)->Result<Value>{
    // Serialize concurrent partial edits, even when the options row does not yet exist.
    tx.query_one("SELECT pg_advisory_xact_lock($1)",&[&o]).await.map_err(err)?;
    let before=load(tx,o).await?;let after=options::apply_patch(&before,&body)?;
    tx.execute("INSERT INTO public.option(user_id,menu_order,menu_hidden,operation_mode,locale,link_click,remember_operation_mode,theme,accent,show_favorites,created_at,updated_at)
        VALUES($1,$2::text::jsonb,$3::text::jsonb,$4,$5,$6,$7,$8,$9,$10,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)
        ON CONFLICT(user_id) DO UPDATE SET menu_order=excluded.menu_order,menu_hidden=excluded.menu_hidden,operation_mode=excluded.operation_mode,locale=excluded.locale,link_click=excluded.link_click,remember_operation_mode=excluded.remember_operation_mode,theme=excluded.theme,accent=excluded.accent,show_favorites=excluded.show_favorites,updated_at=CURRENT_TIMESTAMP",
        &[&o,&after["menu_order"].to_string(),&after["menu_hidden"].to_string(),&after["operation_mode"].as_str(),&after["locale"].as_str(),&after["link_click"].as_str(),&after["remember_operation_mode"].as_bool(),&after["theme"].as_str(),&after["accent"].as_str(),&after["show_favorites"].as_bool()]).await.map_err(err)?;
    let changed=after.as_object().ok_or(ApiError::Internal)?.keys().filter(|k|before[*k]!=after[*k]).collect::<Vec<_>>();
    if !changed.is_empty(){
        tx.execute("INSERT INTO public.audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) VALUES($1,$1,$1,'option.updated',$2::text::jsonb,'127.0.0.1',$3,CURRENT_TIMESTAMP)",
            &[&o,&json!({"changed":changed,"entity_type":"user","entity_id":o}).to_string(),&agent]).await.map_err(err)?;
    }
    Ok(json!({"data":after}))
}
