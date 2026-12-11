use super::*;
#[test]
fn administrator_and_self_service_are_isolated(){
    let c=crate::tests::fixture();
    let p=||Patch{name:Some("New user".into()),email:Some("new@example.test".into()),password:None};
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
