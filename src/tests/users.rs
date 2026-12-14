use super::*;
#[test]
fn administrator_and_self_service_are_isolated(){
    let c=crate::tests::fixture();
    let p=||Patch{name:Some("New user".into()),email:Some("new@example.test".into()),password:None,..Default::default()};
    assert!(matches!(save(&c,2,None,p(),Some("hash".into()),false,None,"test"),Err(ApiError::Forbidden)));
    let v=save(&c,1,None,p(),Some(hash("password-test").unwrap()),true,None,"test").unwrap();
    let id=v["data"]["id"].as_i64().unwrap();
    assert!(v["data"].get("password").is_none());
    assert!(matches!(save(&c,2,Some(id),Patch::default(),None,false,None,"test"),Err(ApiError::Forbidden)));
    let v=save(&c,id,Some(id),Patch{name:Some("Renamed".into()),..Default::default()},None,false,None,"test").unwrap();
    assert_eq!(v["data"]["name"],"Renamed");
    assert!(remove(&c,1,1,1,"test").is_err());
    c.execute("INSERT INTO user_token(user_id,token) VALUES(?1,'active')",[id]).unwrap();
    remove(&c,1,id,1,"test").unwrap();assert!(profile(&c,id).is_err());
    assert_eq!(c.query_row("SELECT count(*) FROM user_token WHERE user_id=?1 AND revoked_at IS NULL",[id],|r|r.get::<_,i64>(0)).unwrap(),0);
}

#[test]
fn blocking_preserves_ownership_and_revokes_sessions(){
    let c=crate::tests::fixture();
    c.execute("INSERT INTO warehouse(id,user_id,title) VALUES(77,2,'Shared')",[]).unwrap();
    c.execute("INSERT INTO user_token(user_id,token) VALUES(2,'old')",[]).unwrap();
    assert!(matches!(set_blocked(&c,2,1,1,true,"test"),Err(ApiError::Forbidden)));
    assert!(matches!(set_blocked(&c,1,1,1,true,"test"),Err(ApiError::Forbidden)));
    assert!(!set_blocked(&c,1,1,2,true,"test").unwrap()["data"]["blocked_at"].is_null());
    assert!(auth::active(&c,2).is_err());
    assert_eq!(c.query_row("SELECT user_id FROM warehouse WHERE id=77",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    assert_eq!(c.query_row("SELECT count(*) FROM user_token WHERE user_id=2 AND revoked_at IS NULL",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    assert!(set_blocked(&c,1,1,2,false,"test").unwrap()["data"]["blocked_at"].is_null());
    assert!(auth::active(&c,2).is_ok());
    assert_eq!(c.query_row("SELECT count(*) FROM user_token WHERE user_id=2 AND revoked_at IS NULL",[],|r|r.get::<_,i64>(0)).unwrap(),0);
}

#[test]
fn deleted_account_recovery_preserves_owner_and_blocks_login(){
    let c=crate::tests::fixture();
    c.execute("INSERT INTO warehouse(id,user_id,title) VALUES(88,2,'Recovered')",[]).unwrap();
    remove(&c,1,2,1,"test").unwrap();
    let rows=recovery_rows(&c).unwrap();
    assert!(rows["data"].as_array().unwrap().iter().any(|u|u["id"]==2&&u["warehouses"].as_i64().unwrap()>=1));
    c.execute("UPDATE \"user\" SET password=?1 WHERE id=1",[bcrypt::hash("root-test",4).unwrap()]).unwrap();
    let confirmation=||RecoveryConfirmation{password:"root-test".into(),reason:"restore owner".into()};
    assert!(matches!(recover(&c,3,1,2,"test",confirmation()),Err(ApiError::Forbidden)));
    assert!(recover(&c,1,1,2,"test",RecoveryConfirmation{password:"wrong".into(),reason:"restore owner".into()}).is_err());
    assert!(profile(&c,2).is_err());
    assert!(recover(&c,1,1,2,"test",RecoveryConfirmation{password:"root-test".into(),reason:" ".into()}).is_err());
    let user=recover(&c,1,1,2,"test",confirmation()).unwrap();
    assert!(!user["data"]["blocked_at"].is_null());
    assert!(auth::active(&c,2).is_err());
    assert_eq!(c.query_row("SELECT user_id FROM warehouse WHERE id=88",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    assert!(recover(&c,1,1,2,"test",confirmation()).is_err());
}


#[test]
fn ownership_preview_is_root_only_and_includes_trash(){
    let c=crate::tests::fixture();
    c.execute("INSERT INTO warehouse(id,user_id,title) VALUES(90,2,'Owned')",[]).unwrap();
    c.execute("INSERT INTO warehouse(id,user_id,title,deleted_at) VALUES(91,2,'Trash',CURRENT_TIMESTAMP)",[]).unwrap();
    assert!(matches!(ownership_preview(&c,2,1,2),Err(ApiError::Forbidden)));
    assert!(matches!(ownership_preview(&c,1,1,1),Err(ApiError::Forbidden)));
    assert!(matches!(ownership_preview(&c,1,1,999999),Err(ApiError::Missing)));
    let v=ownership_preview(&c,1,1,2).unwrap();
    assert!(v["data"]["warehouse"].as_i64().unwrap()>=1);
    assert!(v["data"]["trash"].as_i64().unwrap()>=1);
    assert!(v["data"].get("password").is_none());
    remove(&c,1,2,1,"test").unwrap();
    assert_eq!(ownership_preview(&c,1,1,2).unwrap()["data"]["warehouse"],v["data"]["warehouse"]);
}

#[test]
fn existing_root_password_cannot_be_replaced_without_confirmation(){
    let c=crate::tests::fixture();
    let old=bcrypt::hash("root-test",4).unwrap();
    c.execute("UPDATE \"user\" SET password=?1 WHERE id=1",[&old]).unwrap();
    let next=bcrypt::hash("new-root-test",4).unwrap();
    let patch=||Patch{password:Some("new-root-test".into()),..Default::default()};
    assert!(save(&c,1,Some(1),patch(),Some(next.clone()),true,Some("session"),"test").is_err());
    assert_eq!(root_password(&c,1).unwrap().as_deref(),Some(old.as_str()));
    assert!(save(&c,1,Some(1),Patch{current_password:Some("root-test".into()),..patch()},Some(next),true,Some("session"),"test").is_ok());
}

#[test]
fn transfer_deleted_owner_to_existing_account_preserves_ids_and_actor(){
    let mut c=crate::tests::fixture();
    c.execute("INSERT INTO \"user\"(id,name,email) VALUES(3,'Recipient','recipient@example.test')",[]).unwrap();
    c.execute("UPDATE \"user\" SET password=?1 WHERE id=1",[bcrypt::hash("root-test",4).unwrap()]).unwrap();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(92,2,'Owned'); INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(92,2,'Box',92,92); INSERT INTO item(id,user_id,title,store_id,quantity) VALUES(92,2,'Part',92,5); INSERT INTO code(code,user_id,item_id) VALUES('transfer-code',2,92); INSERT INTO stock_operation(id,user_id,direction) VALUES(92,2,'replenish'); INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity) VALUES(92,92,2,'Part',5); INSERT INTO access_grant(owner_id,user_id,entity_type,entity_id,rights) VALUES(2,1,'warehouse',92,'[\"view\"]');").unwrap();
    remove(&c,1,2,1,"test").unwrap();
    assert!(matches!(transfer_preview(&c,2,1,2,3),Err(ApiError::Forbidden)));
    // Recipient already owns a warehouse; a name collision blocks transfer,
    // a distinct name leaves both records intact.
    c.execute("INSERT INTO warehouse(id,user_id,title) VALUES(93,3,'Owned')",[]).unwrap();
    let conflict=transfer_preview(&c,1,1,2,3).unwrap();
    assert_eq!(conflict["allowed"],false);
    assert!(conflict["blockers"].as_array().unwrap().iter().any(|b|b=="conflict:warehouse"));
    c.execute("UPDATE warehouse SET title='Existing' WHERE id=93",[]).unwrap();
    c.execute("INSERT INTO item(id,user_id,title,store_id) VALUES(93,3,'Foreign',92)",[]).unwrap();
    let cross=transfer_preview(&c,1,1,2,3).unwrap();
    assert_eq!(cross["allowed"],false);
    assert!(cross["blockers"].as_array().unwrap().iter().any(|b|b=="cross_owner:item"));
    c.execute("DELETE FROM item WHERE id=93",[]).unwrap();
    c.execute("INSERT INTO code(code,user_id) VALUES('transfer-code',3)",[]).unwrap();
    let code_conflict=transfer_preview(&c,1,1,2,3).unwrap();
    assert!(code_conflict["blockers"].as_array().unwrap().iter().any(|b|b=="conflict:codes"));
    c.execute("DELETE FROM code WHERE user_id=3",[]).unwrap();
    let plan=transfer_preview(&c,1,1,2,3).unwrap();
    assert_eq!(plan["allowed"],true,"{plan}");
    let payload=|expected:Value|TransferConfirmation{target_id:3,expected,password:"root-test".into(),reason:"transfer test".into(),confirm_revoke:true};
    {
        let tx=c.transaction().unwrap();
        assert!(transfer(&tx,1,1,2,payload(Value::Null),"test").is_err());
    }
    assert_eq!(c.query_row("SELECT user_id FROM item WHERE id=92",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    // A failure late in the transaction must undo owner changes and revocations.
    c.execute_batch("CREATE TRIGGER fail_transfer_audit BEFORE INSERT ON audit_log WHEN NEW.action='user.ownership_received' BEGIN SELECT RAISE(ABORT,'test failure'); END;").unwrap();
    {
        let tx=c.transaction().unwrap();
        assert!(transfer(&tx,1,1,2,payload(plan.clone()),"test").is_err());
    }
    assert_eq!(c.query_row("SELECT user_id FROM item WHERE id=92",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    assert_eq!(c.query_row("SELECT count(*) FROM access_grant WHERE owner_id=2",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    c.execute_batch("DROP TRIGGER fail_transfer_audit").unwrap();
    {
        let tx=c.transaction().unwrap();
        transfer(&tx,1,1,2,payload(plan),"test").unwrap();
        tx.commit().unwrap();
    }
    assert_eq!(c.query_row("SELECT user_id FROM item WHERE id=92",[],|r|r.get::<_,i64>(0)).unwrap(),3);
    assert_eq!(c.query_row("SELECT quantity FROM item WHERE id=92",[],|r|r.get::<_,i64>(0)).unwrap(),5);
    assert_eq!(c.query_row("SELECT user_id FROM code WHERE item_id=92",[],|r|r.get::<_,i64>(0)).unwrap(),3);
    assert_eq!(c.query_row("SELECT owner_id FROM stock_operation_item WHERE item_id=92",[],|r|r.get::<_,i64>(0)).unwrap(),3);
    assert_eq!(c.query_row("SELECT user_id FROM stock_operation WHERE id=92",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    assert_eq!(c.query_row("SELECT count(*) FROM access_grant WHERE owner_id=2 OR user_id=2",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    assert_eq!(c.query_row("SELECT user_id FROM warehouse WHERE id=93",[],|r|r.get::<_,i64>(0)).unwrap(),3);
    assert_eq!(transfer_preview(&c,1,1,2,3).unwrap()["allowed"],false);
    assert!(profile(&c,2).is_err());
}

#[test]
fn scoped_warehouse_transfer_preserves_other_owner_data_and_grants(){
    let mut c=crate::tests::fixture();
    c.execute("INSERT INTO \"user\"(id,name,email) VALUES(3,'Recipient','recipient@example.test')",[]).unwrap();
    c.execute("UPDATE \"user\" SET password=?1 WHERE id=1",[bcrypt::hash("root-test",4).unwrap()]).unwrap();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(92,2,'Moved'),(93,2,'Kept');
        INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(92,2,'Box',92,92);
        INSERT INTO store(id,user_id,title,parent_id,warehouse_root_id,deleted_at) VALUES(93,2,'Nested',92,92,CURRENT_TIMESTAMP);
        INSERT INTO item(id,user_id,title,store_id,quantity) VALUES(92,2,'Part',93,5);
        INSERT INTO code(code,user_id,item_id) VALUES('scoped-code',2,92);
        INSERT INTO stock_operation(id,user_id,direction) VALUES(92,2,'replenish');
        INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity) VALUES(92,92,2,'Part',5);
        INSERT INTO access_grant(owner_id,user_id,entity_type,entity_id,rights) VALUES(2,1,'warehouse',92,'[\"view\"]'),(2,1,'warehouse',93,'[\"view\"]');").unwrap();
    let list=ObjectListQuery{kind:"warehouse".into(),page:None,q:Some("Moved".into()),per_page:None};
    assert_eq!(object_list(&c,1,1,2,&list).unwrap()["data"][0]["id"],92);
    assert!(matches!(object_list(&c,2,1,2,&list),Err(ApiError::Forbidden)));
    let p=ObjectTarget{kind:"warehouse".into(),entity_id:92,target_id:3};
    assert!(matches!(object_preview(&c,2,1,2,&p),Err(ApiError::Forbidden)));
    c.execute("UPDATE item SET category_id=99 WHERE id=92",[]).unwrap();
    assert!(object_preview(&c,1,1,2,&p).unwrap()["blockers"].as_array().unwrap().iter().any(|b|b=="catalog_links"));
    c.execute("UPDATE item SET category_id=NULL WHERE id=92",[]).unwrap();
    c.execute("INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity) VALUES(92,3,2,'Outside',1)",[]).unwrap();
    assert!(object_preview(&c,1,1,2,&p).unwrap()["blockers"].as_array().unwrap().iter().any(|b|b=="mixed_history"));
    c.execute("DELETE FROM stock_operation_item WHERE operation_id=92 AND item_id=3",[]).unwrap();
    let plan=object_preview(&c,1,1,2,&p).unwrap();
    assert_eq!(plan["allowed"],true,"{plan}");
    assert_eq!(plan["counts"]["store"],2);
    let payload=|expected|ObjectConfirmation{kind:"warehouse".into(),entity_id:92,target_id:3,expected,password:"root-test".into(),reason:"test".into(),confirm_revoke:true};
    {
        let tx=c.transaction().unwrap();
        assert!(object_apply(&tx,1,1,2,payload(Value::Null),"test").is_err());
    }
    c.execute_batch("CREATE TRIGGER fail_scoped_audit BEFORE INSERT ON audit_log WHEN NEW.action='ownership.entity_received' BEGIN SELECT RAISE(ABORT,'test failure'); END;").unwrap();
    {
        let tx=c.transaction().unwrap();
        assert!(object_apply(&tx,1,1,2,payload(plan.clone()),"test").is_err());
    }
    assert_eq!(c.query_row("SELECT user_id FROM item WHERE id=92",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    assert_eq!(c.query_row("SELECT count(*) FROM access_grant WHERE entity_id=92",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    c.execute_batch("DROP TRIGGER fail_scoped_audit").unwrap();
    {
        let tx=c.transaction().unwrap();
        object_apply(&tx,1,1,2,payload(plan),"test").unwrap();tx.commit().unwrap();
    }
    assert_eq!(c.query_row("SELECT user_id FROM item WHERE id=92",[],|r|r.get::<_,i64>(0)).unwrap(),3);
    assert_eq!(c.query_row("SELECT user_id FROM warehouse WHERE id=93",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    assert_eq!(c.query_row("SELECT count(*) FROM access_grant WHERE owner_id=2 AND entity_id=93",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    assert_eq!(c.query_row("SELECT count(*) FROM access_grant WHERE entity_id=92",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    assert!(auth::active(&c,2).is_ok());
    let p=ObjectTarget{kind:"item".into(),entity_id:3,target_id:3};
    let plan=object_preview(&c,1,1,2,&p).unwrap();assert_eq!(plan["allowed"],true,"{plan}");
    let tx=c.transaction().unwrap();
    object_apply(&tx,1,1,2,ObjectConfirmation{kind:"item".into(),entity_id:3,target_id:3,expected:plan,password:"root-test".into(),reason:"test".into(),confirm_revoke:true},"test").unwrap();
    tx.commit().unwrap();
    assert_eq!(c.query_row("SELECT user_id FROM item WHERE id=3",[],|r|r.get::<_,i64>(0)).unwrap(),3);
}
