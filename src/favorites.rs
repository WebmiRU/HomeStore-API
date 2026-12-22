//! Personal favorites do not modify the catalog item or its stock.
use super::{access, auth::{self,Scoped}, writes, App, ApiError, ApiResult};
use axum::{extract::Path,http::HeaderMap,routing::get,Json,Router};
use rusqlite::{Connection,OptionalExtension,params};
use serde::Deserialize;
use serde_json::{json,Value};

#[derive(Deserialize)]
pub(crate) struct FavoriteUpdate {pub favorite:bool, #[serde(default)] pub sort_order:i32}

pub(crate) fn state(order:Option<i32>)->Value{
    json!({"favorite":order.is_some(),"sort_order":order.unwrap_or(0)})
}
fn get_state(c:&Connection,o:i64,id:i64)->ApiResult{
    access::owner(c,o,"item",id)?;
    let order=c.query_row("SELECT sort_order FROM item_favorite WHERE user_id=?1 AND item_id=?2",params![o,id],|r|r.get::<_,i32>(0)).optional()?;
    Ok(json!({"data":state(order)}))
}
fn save(c:&Connection,o:i64,id:i64,v:FavoriteUpdate,agent:&str)->ApiResult{
    let before=get_state(c,o,id)?;
    let next=if v.favorite{Some(v.sort_order)}else{None};
    let after=state(next);
    if before["data"]!=after{
        if let Some(order)=next{
            c.execute("INSERT INTO item_favorite(user_id,item_id,sort_order) VALUES(?1,?2,?3) ON CONFLICT(user_id,item_id) DO UPDATE SET sort_order=excluded.sort_order",params![o,id,order])?;
        }else{
            c.execute("DELETE FROM item_favorite WHERE user_id=?1 AND item_id=?2",params![o,id])?;
        }
        c.execute("INSERT INTO audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) VALUES(?1,?1,?1,'item.favorite.updated',?2,'127.0.0.1',?3,CURRENT_TIMESTAMP)",params![o,json!({"entity_type":"item","entity_id":id,"favorite":after["favorite"],"sort_order":after["sort_order"]}).to_string(),agent])?;
    }
    Ok(json!({"data":after}))
}
fn list(c:&Connection,o:i64)->ApiResult{
    let shared=access::has_shares(c,o)?;
    let tree=if shared{access::TREE}else{""};
    let sql=format!("{tree} SELECT i.id,i.user_id FROM item_favorite f JOIN item i ON i.id=f.item_id WHERE f.user_id=?1 AND ({}) ORDER BY f.sort_order,f.id",access::scope(shared,"item","i"));
    let mut stmt=c.prepare(&sql)?;
    let rows=stmt.query_map([o],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?;
    let mut out=Vec::new();
    for row in rows{
        let(id,owner)=row?;
        let mut p=super::payload(c,owner,"item",id)?;
        p["images"]=json!(crate::media::images(c,owner,"item",id)?);
        p["code"]=json!(c.query_row("SELECT code FROM code WHERE item_id=?1 ORDER BY sort,id LIMIT 1",[id],|r|r.get::<_,String>(0)).optional()?);
        super::scan_rights(c,&mut p,o,"item");
        out.push(json!({"type":"item","rank":1.0,"sim":1.0,"payload":p}));
    }
    Ok(json!({"data":out}))
}
async fn list_api(Scoped(a):Scoped)->Result<Json<Value>,ApiError>{a.read(list).await}
async fn get_api(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,o|get_state(c,o,id)).await}
async fn put_api(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap,Json(v):Json<FavoriteUpdate>)->Result<Json<Value>,ApiError>{
    let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|save(c,o,id,v,&agent)).await?))
}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/favorites",get(list_api)).route("/favorites/{id}",get(get_api).put(put_api))
}

#[cfg(test)]
mod tests{
    use super::*;
    fn set(c:&Connection,o:i64,id:i64,favorite:bool,sort_order:i32){save(c,o,id,FavoriteUpdate{favorite,sort_order},"test").unwrap();}
    fn ids(c:&Connection,o:i64)->Vec<i64>{list(c,o).unwrap()["data"].as_array().unwrap().iter().map(|r|r["payload"]["id"].as_i64().unwrap()).collect()}
    #[test]
    fn stable_order_and_visibility(){
        let c=crate::tests::fixture();
        assert_eq!(get_state(&c,1,1).unwrap()["data"],state(None));
        set(&c,1,2,true,0);set(&c,1,1,true,0);
        assert_eq!(ids(&c,1),[2,1]);assert!(ids(&c,2).is_empty());
        set(&c,1,1,true,-1);assert_eq!(ids(&c,1),[1,2]);
        set(&c,1,1,true,0);assert_eq!(ids(&c,1),[2,1]);
        set(&c,1,2,false,0);set(&c,1,2,true,0);assert_eq!(ids(&c,1),[1,2]);
        assert!(save(&c,2,1,FavoriteUpdate{favorite:true,sort_order:0},"test").is_err());
        assert!(get_state(&c,1,3).is_err());
        c.execute("UPDATE item SET deleted_at=CURRENT_TIMESTAMP WHERE id=1",[]).unwrap();
        assert_eq!(ids(&c,1),[2]);
    }
}
