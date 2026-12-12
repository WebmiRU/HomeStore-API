use super::*;
#[test]
fn filters_and_scrubs_legacy_snapshots(){
    let c=crate::tests::fixture();
    c.execute("INSERT INTO audit_log(owner_id,actor_id,item_id,action,payload,created_at) VALUES(1,1,1,'item.updated',?1,'2026-01-01 10:00:00')",[json!({"snapshot":{"password":"secret","title":"Bolt"},"changes":{"token":["a","b"]}}).to_string()]).unwrap();
    c.execute("INSERT INTO audit_log(owner_id,actor_id,item_id,action,payload) VALUES(2,2,3,'item.updated','{}')",[]).unwrap();
    let f=Filter{entity_type:Some("item".into()),entity_id:Some(1),group_by:Some("day,action".into()),..Default::default()};
    let v=listing(&c,1,&f).unwrap();
    assert_eq!(v["meta"]["total"],1);assert_eq!(v["data"][0]["entity_type"],"item");
    assert_eq!(v["data"][0]["payload"]["snapshot"]["title"],"Bolt");
    assert!(v["data"][0]["payload"]["snapshot"].get("password").is_none());
    assert!(v["data"][0]["payload"]["changes"].get("token").is_none());
    assert_eq!(listing(&c,2,&f).unwrap()["meta"]["total"],0);
    assert_eq!(stats(&c,1,&f).unwrap()["data"][0]["count"],1);
    assert_eq!(balance(&c,1,&f).unwrap()["data"][0]["qty"],12);
    assert_eq!(balance(&c,2,&f).unwrap()["data"],json!([]));
}

#[test]
fn partial_history_sums_decimal_amounts_by_property_and_direction(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO stock_operation(id,direction,created_at) VALUES(2,'replenish','2026-01-02');
        INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,property_id,property_title,amount,property_before,property_after) VALUES
        (2,1,1,'Bolt',0,1,'Volume',0.1,10,9.9),
        (2,1,1,'Bolt',0,1,'Volume',0.2,9.9,9.7),
        (2,1,1,'Bolt',0,1,'Volume',0.05,9.7,9.75),
        (2,2,1,'Other',0,1,'Volume',5,10,5);").unwrap();
    let f=Filter{entity_type:Some("item".into()),entity_id:Some(1),..Default::default()};
    let v=partial(&c,1,&f).unwrap();
    assert_eq!(v["data"][0]["writeoff"],json!(0.3));
    assert_eq!(v["data"][0]["replenish"],json!(0.05));
    assert_eq!(partial(&c,2,&f).unwrap()["data"],json!([]));
}

#[test]
fn historical_entity_audit_follows_transfer_without_exposing_personal_logs(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO \"user\"(id,name,email) VALUES(3,'Recipient','three@example.test'),(4,'Next','four@example.test'),(5,'Unrelated','five@example.test');
        INSERT INTO audit_log(owner_id,actor_id,item_id,action,payload) VALUES(2,2,3,'item.updated','{}');
        INSERT INTO audit_log(owner_id,actor_id,target_user_id,action,payload) VALUES(2,2,2,'user.updated','{}');
        INSERT INTO audit_log(owner_id,actor_id,action,payload) VALUES(2,2,'item.fake','{\"entity_type\":\"item\",\"entity_id\":3}');
        UPDATE item SET user_id=3 WHERE id=3;
        INSERT INTO audit_log(owner_id,actor_id,target_user_id,action,payload) VALUES(3,1,3,'user.ownership_received','{\"source_id\":2,\"target_id\":3}');
        INSERT INTO audit_log(owner_id,actor_id,item_id,action,payload) VALUES(2,2,3,'item.after_transfer','{}');
        INSERT INTO audit_log(owner_id,actor_id,item_id,action,payload) VALUES(3,3,3,'item.updated','{}');
        UPDATE item SET user_id=4 WHERE id=3;
        INSERT INTO audit_log(owner_id,actor_id,target_user_id,action,payload) VALUES(4,1,4,'user.ownership_received','{\"source_id\":3,\"target_id\":4}');").unwrap();
    let f=Filter{entity_type:Some("item".into()),entity_id:Some(3),..Default::default()};
    let v=listing(&c,4,&f).unwrap();
    assert_eq!(v["meta"]["total"],2,"{v}");
    assert!(v["data"].as_array().unwrap().iter().all(|r|r["action"]=="item.updated"));
    assert_eq!(stats(&c,4,&f).unwrap()["data"][0]["count"],2);
    assert_eq!(listing(&c,5,&f).unwrap()["meta"]["total"],0);
    // Generic audit remains scoped to the current account, not all predecessors.
    assert_eq!(listing(&c,4,&Filter::default()).unwrap()["meta"]["total"],1);
    let account=Filter{entity_type:Some("user".into()),entity_id:Some(2),..Default::default()};
    assert_eq!(listing(&c,4,&account).unwrap()["meta"]["total"],0);
    // The prior recipient no longer inherits owner 2's entity history.
    assert_eq!(listing(&c,3,&f).unwrap()["meta"]["total"],1);
}

#[test]
fn scoped_transfer_audit_does_not_inherit_unrelated_entity_history(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO \"user\"(id,name,email) VALUES(3,'Recipient','three@example.test');
        INSERT INTO item(id,user_id,title) VALUES(90,2,'Transferred'),(91,3,'Already owned');
        INSERT INTO audit_log(owner_id,actor_id,item_id,action,payload) VALUES(2,2,90,'item.before_transfer','{}'),(2,2,91,'item.unrelated','{}');
        UPDATE item SET user_id=3 WHERE id=90;
        INSERT INTO audit_log(owner_id,actor_id,item_id,action,payload) VALUES(3,1,90,'ownership.entity_received','{\"source_id\":2,\"target_id\":3}');
        INSERT INTO audit_log(owner_id,actor_id,item_id,action,payload) VALUES(2,2,90,'item.after_transfer','{}');").unwrap();
    let filter=|id|Filter{entity_type:Some("item".into()),entity_id:Some(id),..Default::default()};
    let v=listing(&c,3,&filter(90)).unwrap();
    assert_eq!(v["meta"]["total"],2,"{v}");
    assert!(v["data"].as_array().unwrap().iter().any(|r|r["action"]=="item.before_transfer"));
    assert_eq!(listing(&c,3,&filter(91)).unwrap()["meta"]["total"],0);
    assert_eq!(listing(&c,3,&Filter::default()).unwrap()["meta"]["total"],1);
}
