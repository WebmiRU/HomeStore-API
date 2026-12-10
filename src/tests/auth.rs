use super::*;
#[test]
fn auth_lifecycle(){
    let mut c=crate::tests::fixture();
    let r=issue(&mut c,Credentials{email:"test@example.test".into(),password:"fixture-password".into()},"test").unwrap();
    let t=r["token"].as_str().unwrap();
    assert_eq!(t.len(),128);assert_eq!(authenticated(&c,t).unwrap(),1);
    c.execute("UPDATE user_token SET revoked_at=CURRENT_TIMESTAMP WHERE token=?1",[t]).unwrap();
    assert!(matches!(authenticated(&c,t),Err(ApiError::Unauthorized)));
    let n:i64=c.query_row("SELECT count(*) FROM audit_log WHERE action='auth.login'",[],|r|r.get(0)).unwrap();
    assert_eq!(n,1);
}
