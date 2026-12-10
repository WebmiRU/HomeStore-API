use super::*;
#[test]
fn catalog_crud_and_rollback(){
    let mut c=crate::tests::fixture();
    let tx=c.transaction().unwrap();
    let v=save(&tx,1,"vendor",None,json!({"title":"Maker","description":"Example"}),"test").unwrap();
    let id=v["data"]["id"].as_i64().unwrap();
    assert!(matches!(save(&tx,2,"vendor",Some(id),json!({"title":"No"}),"test"),Err(ApiError::Missing)));
    assert!(matches!(save(&tx,1,"vendor",None,json!({"title":"Maker"}),"test"),Err(ApiError::Validation(..))));
    save(&tx,1,"vendor",Some(id),json!({"title":"New"}),"test").unwrap();
    delete(&tx,1,"vendor",id,"test").unwrap();
    assert!(catalog::records(&tx,1,"vendor").unwrap().is_empty());
    tx.commit().unwrap();
    c.execute_batch("CREATE TRIGGER reject_audit BEFORE INSERT ON audit_log BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
    {
        let tx=c.transaction().unwrap();
        assert!(save(&tx,1,"unit",None,json!({"title_short":"kg","title_full":"kilogram"}),"test").is_err());
    }
    let count:i64=c.query_row("SELECT count(*) FROM unit",[],|r|r.get(0)).unwrap();assert_eq!(count,0);
}
