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
