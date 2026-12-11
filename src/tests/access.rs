use super::*;
#[test]
fn view_grant_is_scoped_and_revoked_immediately(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(10,1,'Shared'),(11,1,'Private'); UPDATE store SET warehouse_id=10,warehouse_root_id=10 WHERE id=1; INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(10,1,'Other shelf',11,11); INSERT INTO item(id,user_id,title,store_id) VALUES(20,1,'Private object',10);").unwrap();
    assert!(owner(&c,2,"item",1).is_err());
    let v=save(&c,1,None,json!({"warehouse_id":10,"user_id":2,"rights":["view"]}),"test").unwrap();
    let grant=v["data"]["id"].as_i64().unwrap();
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
    remove(&c,1,grant,"test").unwrap();assert!(owner(&c,2,"item",1).is_err());
}
