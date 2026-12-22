use super::*;
#[test]
fn view_grant_is_scoped_and_revoked_immediately(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(10,1,'Shared'),(11,1,'Private'); UPDATE store SET warehouse_id=10,warehouse_root_id=10 WHERE id=1; INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(10,1,'Other shelf',11,11); INSERT INTO item(id,user_id,title,store_id) VALUES(20,1,'Private object',10);").unwrap();
    assert!(!has_shares(&c,2).unwrap());
    assert!(owner(&c,2,"item",1).is_err());
    let v=save(&c,1,None,json!({"warehouse_id":10,"user_id":2,"rights":["view"]}),"test").unwrap();
    let grant=v["data"]["id"].as_i64().unwrap();
    assert!(has_shares(&c,2).unwrap());assert!(!has_shares(&c,1).unwrap());
    assert_eq!(owner(&c,2,"item",1).unwrap(),1);
    assert!(owner(&c,2,"item",20).is_err());
    assert!(owner(&c,2,"warehouse",11).is_err());
    assert!(save(&c,2,Some(grant),json!({"rights":["view"]}),"test").is_err());
    assert!(save(&c,1,Some(grant),json!({"rights":["edit"]}),"test").is_err());
    let v=crate::items(&c,2,1,100,(None,None,None)).unwrap();
    let found=v["data"].as_array().unwrap().iter().find(|v|v["payload"]["id"]==1).unwrap();
    assert_eq!(found["can_edit"],false);assert_eq!(found["is_owner"],false);
    assert!(!v["data"].as_array().unwrap().iter().any(|v|v["payload"]["id"]==20));
    assert!(crate::payload(&c,2,"item",1).is_err()); // all mutation paths remain owner-only
    remove(&c,1,grant,"test").unwrap();assert!(!has_shares(&c,2).unwrap());assert!(owner(&c,2,"item",1).is_err());
}

#[tokio::test]
async fn http_shared_reads_never_enable_mutations(){
    use crate::{App,router};
    use std::sync::{Arc,Mutex};
    use tower::ServiceExt;
    use axum::{body::{Body,to_bytes},http::Request};
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(10,1,'Shared');UPDATE store SET warehouse_id=10,warehouse_root_id=10 WHERE id=1;").unwrap();
    let id=save(&c,1,None,json!({"warehouse_id":10,"user_id":2,"rights":["view"]}),"test").unwrap()["data"]["id"].as_i64().unwrap();
    let state=App{db:Arc::new(Mutex::new(c)),owner:2,port:8082,frontend:None,image_root:None,request_token:None,login_limit:Default::default()};
    let app=router(state.clone());
    async fn req(app:&axum::Router,method:&str,url:&str,v:Value)->(u16,Value){
        let r=app.clone().oneshot(Request::builder().method(method).uri(url).header("host","127.0.0.1:8082").header("content-type","application/json").body(Body::from(v.to_string())).unwrap()).await.unwrap();
        let status=r.status().as_u16();let b=to_bytes(r.into_body(),1024*1024).await.unwrap();
        (status,serde_json::from_slice(&b).unwrap_or(Value::Null))
    }
    let(status,v)=req(&app,"GET","/api/item/1",Value::Null).await;
    assert_eq!(status,200);assert_eq!(v["data"]["can_edit"],false);
    let(status,v)=req(&app,"GET","/api/code/search?q=0123456789012",Value::Null).await;
    assert_eq!(status,200);assert_eq!(v["data"]["payload"]["can_edit"],false);
    assert_eq!(req(&app,"GET","/api/warehouse/10/contents",Value::Null).await.0,200);
    let(status,v)=req(&app,"PUT","/api/favorites/1",json!({"favorite":true,"sort_order":0})).await;
    assert_eq!(status,200,"{v}");assert_eq!(v["data"]["favorite"],true);
    let(status,v)=req(&app,"GET","/api/favorites",Value::Null).await;
    assert_eq!(status,200,"{v}");assert_eq!(v["data"][0]["payload"]["id"],1);
    assert_eq!(v["data"][0]["payload"]["can_writeoff"],false);
    assert_eq!(state.db.lock().unwrap().query_row("SELECT count(*) FROM item_favorite WHERE user_id=1",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    assert_eq!(req(&app,"PUT","/api/favorites/4",json!({"favorite":true,"sort_order":0})).await.0,404);
    assert_eq!(req(&app,"PUT","/api/favorites/2",json!({"favorite":true,"sort_order":1})).await.0,200);

    assert_eq!(req(&app,"PUT","/api/item/1",json!({"title":"Attempt"})).await.0,403);
    assert_eq!(req(&app,"DELETE","/api/item/1",Value::Null).await.0,403);
    {
        let c=state.db.lock().unwrap();
        save(&c,1,Some(id),json!({"rights":["view","replenish","writeoff","correct","return"]}),"test").unwrap();
    }
    assert_eq!(req(&app,"DELETE","/api/item/1",Value::Null).await.0,403);
    {
        let c=state.db.lock().unwrap();
        save(&c,1,Some(id),json!({"rights":["view","delete"]}),"test").unwrap();
    }
    let(_,v)=req(&app,"GET","/api/item/1",Value::Null).await;
    assert_eq!(v["data"]["can_delete"],true);assert_eq!(v["data"]["can_stock"],false);assert_eq!(v["data"]["can_edit"],false);
    assert_eq!(req(&app,"DELETE","/api/store/1",Value::Null).await.0,422);
    assert_eq!(req(&app,"DELETE","/api/item/1",Value::Null).await.0,204);
    assert_eq!(state.db.lock().unwrap().query_row("SELECT actor_id,owner_id FROM audit_log WHERE action='item.deleted' ORDER BY id DESC LIMIT 1",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).unwrap(),(2,1));
    assert_eq!(req(&app,"POST","/api/item",json!({"title":"Denied create","store_id":1})).await.0,403);
    assert_eq!(req(&app,"POST","/api/store",json!({"title":"Denied child","parent_id":1})).await.0,403);
    {
        let c=state.db.lock().unwrap();
        save(&c,1,Some(id),json!({"rights":["view","create"]}),"test").unwrap();
    }
    let(status,root)=req(&app,"POST","/api/store",json!({"title":"Shared root","warehouse_id":10})).await;
    assert_eq!(status,201,"{root}");assert_eq!(root["data"]["user_id"],1);assert_eq!(root["data"]["can_create"],true);
    let root=root["data"]["id"].as_i64().unwrap();
    let(status,child)=req(&app,"POST","/api/store",json!({"title":"Shared child","parent_id":root})).await;
    assert_eq!(status,201,"{child}");assert_eq!(child["data"]["user_id"],1);assert_eq!(child["data"]["warehouse_root_id"],10);
    let(status,v)=req(&app,"POST","/api/item",json!({"title":"Shared creation","store_id":1,"quantity":2})).await;
    assert_eq!(status,201,"{v}");assert_eq!(v["data"]["payload"]["user_id"],1);assert_eq!(v["data"]["is_owner"],false);
    let new=v["data"]["payload"]["id"].as_i64().unwrap();
    assert_eq!(state.db.lock().unwrap().query_row("SELECT actor_id,owner_id FROM audit_log WHERE item_id=?1 AND action='item.created'",[new],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).unwrap(),(2,1));
    assert_eq!(req(&app,"POST","/api/item",json!({"title":"Private reference","store_id":1,"category_id":1})).await.0,422);
    assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),json!({"title":"Denied rename"})).await.0,403);
    {
        let c=state.db.lock().unwrap();
        save(&c,1,Some(id),json!({"rights":["view","modify"]}),"test").unwrap();
    }
    let(status,v)=req(&app,"PUT",&format!("/api/item/{new}"),json!({"title":"Renamed shared"})).await;
    assert_eq!(status,200,"{v}");assert_eq!(v["data"]["payload"]["title"],"Renamed shared");assert_eq!(v["data"]["can_edit"],true);assert_eq!(v["data"]["can_stock"],false);
    {
        let c=state.db.lock().unwrap();
        c.execute_batch("INSERT INTO image(id,path,sha256,mime) VALUES(999,'images/src/test.svg','test','image/svg+xml');").unwrap();
        c.execute("INSERT INTO image_m2m_item(item_id,image_id,weight) VALUES(?1,999,0)",[new]).unwrap();
        save(&c,1,Some(id),json!({"rights":["view","replenish","writeoff","correct","return"]}),"test").unwrap();
    }
    let photo=format!("/api/image/item/{new}/image/999");
    assert_eq!(req(&app,"PATCH",&format!("{photo}/alt"),json!({"alt":"Denied"})).await.0,403);
    {
        let c=state.db.lock().unwrap();
        save(&c,1,Some(id),json!({"rights":["view","modify"]}),"test").unwrap();
    }
    assert_eq!(req(&app,"PATCH",&format!("{photo}/alt"),json!({"alt":"Shared image"})).await.0,200);
    assert_eq!(req(&app,"POST",&format!("/api/image/item/{new}/image/reorder"),json!({"ids":[999]})).await.0,200);
    assert_eq!(req(&app,"DELETE",&photo,Value::Null).await.0,204);
    assert_eq!(state.db.lock().unwrap().query_row("SELECT actor_id,owner_id FROM audit_log WHERE item_id=?1 AND action='image.detached'",[new],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).unwrap(),(2,1));
    assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),json!({"quantity":999})).await.0,422);
    assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),json!({"store_id":root})).await.0,403);
    {
        let c=state.db.lock().unwrap();
        save(&c,1,Some(id),json!({"rights":["view","move"]}),"test").unwrap();
    }
    assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),json!({"store_id":root,"title":"Denied rename"})).await.0,403);
    let(status,moved)=req(&app,"PUT",&format!("/api/item/{new}"),json!({"store_id":root})).await;
    assert_eq!(status,200,"{moved}");assert_eq!(moved["data"]["payload"]["store_id"],root);assert_eq!(moved["data"]["payload"]["quantity"],2);
    assert_eq!(moved["data"]["can_move"],true);assert_eq!(moved["data"]["can_edit"],false);
    {
        let c=state.db.lock().unwrap();
        save(&c,1,Some(id),json!({"rights":["view","modify","move"]}),"test").unwrap();
    }
    assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),json!({"store_id":null})).await.0,403);
    assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),json!({"store_id":999999})).await.0,404);
    assert_eq!(state.db.lock().unwrap().query_row("SELECT quantity FROM item WHERE id=?1",[new],|r|r.get::<_,i64>(0)).unwrap(),2);
    assert_eq!(req(&app,"PUT",&format!("/api/store/{root}"),json!({"title":"Renamed storage"})).await.0,200);
    assert_eq!(req(&app,"PUT","/api/warehouse/10",json!({"title":"Renamed warehouse"})).await.0,200);
    assert_eq!(req(&app,"PUT",&format!("/api/store/{root}"),json!({"warehouse_id":999})).await.0,404);
    let child=child["data"]["id"].as_i64().unwrap();
    let(status,v)=req(&app,"PUT",&format!("/api/store/{child}"),json!({"warehouse_id":10,"parent_id":null,"code":"sharedstorecode01"})).await;
    assert_eq!(status,200,"{v}");assert_eq!(v["data"]["parent_id"],Value::Null);assert_eq!(v["data"]["warehouse_root_id"],10);
    assert_eq!(req(&app,"PUT",&format!("/api/store/{root}"),json!({"warehouse_id":null,"parent_id":root})).await.0,422);
    let(status,v)=req(&app,"PUT",&format!("/api/item/{new}"),json!({"codes":["shareditemcode01","shareditemcode02"]})).await;
    assert_eq!(status,200,"{v}");assert_eq!(v["data"]["payload"]["quantity"],2);assert_eq!(v["data"]["codes"],json!(["shareditemcode01","shareditemcode02"]));
    assert_eq!(state.db.lock().unwrap().query_row("SELECT actor_id,owner_id FROM audit_log WHERE item_id=?1 AND action='item.updated' ORDER BY id DESC LIMIT 1",[new],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).unwrap(),(2,1));
    assert_eq!(req(&app,"GET",&format!("/api/access/catalog/{root}"),Value::Null).await.0,403);
    {
        let c=state.db.lock().unwrap();
        c.execute("INSERT INTO category(id,user_id,title) VALUES(999,1,'Owner reference')",[]).unwrap();
        save(&c,1,Some(id),json!({"rights":["view","modify","create","catalog"]}),"test").unwrap();
    }
    let(status,v)=req(&app,"GET",&format!("/api/access/catalog/{root}"),Value::Null).await;
    assert_eq!(status,200,"{v}");assert!(v["data"]["categories"].as_array().unwrap().iter().any(|c|c["id"]==999&&c.get("items_count").is_none()));
    let(status,v)=req(&app,"PUT",&format!("/api/item/{new}"),json!({"category_id":999})).await;
    assert_eq!(status,200,"{v}");assert_eq!(v["data"]["payload"]["category_id"],999);
    assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),json!({"category_id":999,"quantity":999})).await.0,403);
    let(status,v)=req(&app,"POST","/api/item",json!({"title":"Catalog item","store_id":root,"category_id":999,"quantity":1})).await;
    assert_eq!(status,201,"{v}");assert_eq!(v["data"]["payload"]["category_id"],999);
    remove(&state.db.lock().unwrap(),1,id,"test").unwrap();
    assert_eq!(req(&app,"GET",&format!("/api/access/catalog/{root}"),Value::Null).await.0,404);
    assert_eq!(req(&app,"GET","/api/favorites",Value::Null).await.1["data"],json!([]));
    assert_eq!(req(&app,"GET","/api/favorites/2",Value::Null).await.0,404);
    assert_eq!(req(&app,"GET","/api/item/1",Value::Null).await.0,404);
    assert_eq!(req(&app,"GET",&format!("/api/item/{new}"),Value::Null).await.0,404);
    assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),json!({"title":"After revoke"})).await.0,404);
    assert_eq!(req(&app,"DELETE",&format!("/api/item/{new}"),Value::Null).await.0,404);
    assert_eq!(state.db.lock().unwrap().query_row("SELECT user_id,quantity FROM item WHERE id=?1 AND deleted_at IS NULL",[new],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).unwrap(),(1,2));
    assert_eq!(req(&app,"GET","/api/code/search?q=0123456789012",Value::Null).await.0,404);
}

#[test]
fn current_grant_vocabulary_is_unambiguous(){
    assert!(rights(&json!(["view","edit"])).is_err());
    let v=canonical_grant(json!({"rights":["view","edit"]})).unwrap();
    assert_eq!(v["rights"],json!(["view","replenish","writeoff","correct","return"]));
    assert_eq!(canonical_grant(json!({"rights":["view","modify"]})).unwrap()["rights"],json!(["view","modify"]));
    assert!(rights(&json!(["view","modify","replenish"])).is_ok());
}

#[test]
fn moving_between_warehouses_requires_both_grants_and_same_owner(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(10,1,'From'),(11,1,'To'),(12,2,'Foreign'); UPDATE store SET warehouse_id=10,warehouse_root_id=10 WHERE id=1; INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(10,1,'Destination',11,11),(11,2,'Foreign',12,12);").unwrap();
    let grant=save(&c,1,None,json!({"warehouse_id":10,"user_id":2,"rights":["view","move"]}),"test").unwrap()["data"]["id"].as_i64().unwrap();
    let dest=save(&c,1,None,json!({"warehouse_id":11,"user_id":2,"rights":["view"]}),"test").unwrap()["data"]["id"].as_i64().unwrap();
    assert!(matches!(rename(&c,2,"item",1,&json!({"store_id":10}),"test"),Err(ApiError::Forbidden)));
    assert!(matches!(rename(&c,2,"item",1,&json!({"store_id":11}),"test"),Err(ApiError::Forbidden)));
    save(&c,1,Some(dest),json!({"rights":["view","move"]}),"test").unwrap();
    save(&c,1,Some(grant),json!({"rights":["view"]}),"test").unwrap();
    assert!(matches!(rename(&c,2,"item",1,&json!({"store_id":10}),"test"),Err(ApiError::Forbidden)));
    save(&c,1,Some(grant),json!({"rights":["view","move"]}),"test").unwrap();
    rename(&c,2,"item",1,&json!({"store_id":10}),"test").unwrap();
    assert_eq!(crate::payload(&c,1,"item",1).unwrap()["store_id"],10);
}

#[test]
fn incoming_access_is_recipient_scoped_and_reflects_revocation(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(10,1,'Shared');").unwrap();
    let grant=save(&c,1,None,json!({"warehouse_id":10,"user_id":2,"rights":["view","move"]}),"test").unwrap()["data"]["id"].as_i64().unwrap();
    let v=incoming(&c,2).unwrap();
    assert_eq!(v["data"][0]["owner"]["id"],1);
    assert_eq!(v["data"][0]["warehouse"]["id"],10);
    assert_eq!(v["data"][0]["rights"],json!(["view","move"]));
    assert!(v["data"][0]["owner"].get("email").is_none());
    assert_eq!(incoming(&c,1).unwrap()["data"],json!([]));
    assert!(matches!(remove(&c,2,grant,"test"),Err(ApiError::Missing)));
    remove(&c,1,grant,"test").unwrap();
    assert_eq!(incoming(&c,2).unwrap()["data"],json!([]));
}

#[test]
fn delegated_rights_cannot_escalate_or_survive_parent_revocation(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO \"user\"(id,name,email) VALUES(3,'Recipient','three@example.test'),(4,'Outsider','four@example.test'); INSERT INTO warehouse(id,user_id,title) VALUES(10,1,'Shared'); UPDATE store SET warehouse_id=10,warehouse_root_id=10 WHERE id=1;").unwrap();
    let parent=save(&c,1,None,json!({"warehouse_id":10,"user_id":2,"rights":["view","writeoff","manage_access"]}),"test").unwrap()["data"]["id"].as_i64().unwrap();
    let request=|user,rights:Value|json!({"user_id":user,"rights":rights});
    assert!(delegate(&c,4,parent,request(3,json!(["view"])),"test").is_err());
    assert!(delegate(&c,2,parent,request(3,json!(["view","replenish"])),"test").is_err());
    assert!(delegate(&c,2,parent,request(3,json!(["view","manage_access"])),"test").is_err());
    let child=delegate(&c,2,parent,request(3,json!(["view","writeoff"])),"test").unwrap()["data"]["id"].as_i64().unwrap();
    assert_eq!(owner(&c,3,"item",1).unwrap(),1);
    assert!(authorize(&c,3,"item",1,"writeoff").is_ok());
    assert!(authorize(&c,3,"item",1,"replenish").is_err());
    assert!(delegate(&c,3,child,request(4,json!(["view"])),"test").is_err());
    assert!(save(&c,1,Some(child),json!({"rights":["view","manage_access"]}),"test").is_err());
    assert!(revoke_delegate(&c,4,child,"test").is_err());
    assert_eq!(delegated(&c,2).unwrap()["data"][0]["id"],child);
    c.execute("UPDATE \"user\" SET blocked_at=CURRENT_TIMESTAMP WHERE id=2",[]).unwrap();
    assert!(owner(&c,3,"item",1).is_err());assert_eq!(incoming(&c,3).unwrap()["data"],json!([]));
    c.execute("UPDATE \"user\" SET blocked_at=NULL WHERE id=2",[]).unwrap();
    assert!(authorize(&c,3,"item",1,"writeoff").is_ok());
    save(&c,1,Some(parent),json!({"rights":["view","manage_access"]}),"test").unwrap();
    assert!(owner(&c,3,"item",1).is_err());
    let h=history(&c,3,1,10).unwrap();
    assert_eq!(h["meta"]["total"],2,"{h}");
    assert_eq!(h["data"][0]["action"],"access_grant.deleted");
    assert_eq!(h["data"][0]["reason"],"parent_revoked");
    assert_eq!(history(&c,4,1,10).unwrap()["meta"]["total"],0);
    assert!(h["data"][0].get("payload").is_none());
    save(&c,1,Some(parent),json!({"rights":["view","writeoff","manage_access"]}),"test").unwrap();
    assert!(owner(&c,3,"item",1).is_err());
    let child=delegate(&c,2,parent,request(3,json!(["view"])),"test").unwrap()["data"]["id"].as_i64().unwrap();
    revoke_delegate(&c,2,child,"test").unwrap();
    assert!(owner(&c,3,"item",1).is_err());
    delegate(&c,2,parent,request(3,json!(["view"])),"test").unwrap();
    remove(&c,1,parent,"test").unwrap();
    assert!(owner(&c,3,"item",1).is_err());
}
