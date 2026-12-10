use super::*;
#[test]fn ordinary_and_partial(){
    let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
    let v=apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"duplicate","item_id":2,"quantity":2}]}),"test").unwrap();
    assert_eq!(v["rows"][0]["after"],3);
    let v=apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"0123456789012","parts":[{"property_id":1,"amount":"3.1"}]}]}),"test").unwrap();
    assert_eq!(v["rows"][0]["after"],11);assert_eq!(v["rows"][0]["property_after"],109.9);
    let v=apply_body(&tx,1,json!({"type":"operation.replenish","payload":[{"code":"0123456789012","parts":[{"property_id":1,"amount":"0.1"}]}]}),"test").unwrap();
    assert_eq!(v["rows"][0]["property_after"],110.0);
    tx.commit().unwrap();
}
#[test]fn rollback_and_isolation(){
    let mut c=crate::tests::fixture();
    {let tx=c.transaction().unwrap();assert!(apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"duplicate","item_id":2,"quantity":1},{"code":"private00","quantity":1}]}),"test").is_err());}
    assert_eq!(payload(&c,1,"item",2).unwrap()["quantity"],5);
    assert!(apply_body(&c,1,json!({"type":"operation.writeoff","payload":[{"code":"duplicate","quantity":1}]}),"test").is_err());
}
#[test]fn correction_and_reverse(){
    let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
    let op=correct_body(&tx,1,json!({"payload":[{"item_id":2,"quantity":8},{"item_id":1,"properties":[{"property_id":1,"actual":"109.9"}]}]}),"test").unwrap();
    let id=op["data"]["id"].as_i64().unwrap();let rows=op["data"]["rows"].as_array().unwrap();
    let ordinary=rows.iter().find(|x|x["item_id"]==2).unwrap()["id"].as_i64().unwrap();
    let part=rows.iter().find(|x|x["item_id"]==1).unwrap()["id"].as_i64().unwrap();
    reverse_body(&tx,1,id,json!({"rows":[{"row_id":ordinary,"quantity":2},{"row_id":part,"quantity":1,"amount":"3.1"}]}),"test").unwrap();
    assert_eq!(payload(&tx,1,"item",2).unwrap()["quantity"],6);
    assert_eq!(payload(&tx,1,"item",1).unwrap()["quantity"],12);
    assert!(reverse_body(&tx,1,id,json!({"rows":[{"row_id":ordinary,"quantity":2}]}),"test").is_err());
    reverse_body(&tx,1,id,json!({"rows":[{"row_id":ordinary,"quantity":1}]}),"test").unwrap();
    assert_eq!(payload(&tx,1,"item",2).unwrap()["quantity"],5);
    tx.commit().unwrap();
}
#[test]fn code_release(){
    let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
    tx.execute("UPDATE item SET quantity=1,release_code_on_writeoff=1 WHERE id=2",[]).unwrap();
    let v=apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"duplicate","item_id":2,"quantity":1}]}),"test").unwrap();
    assert_eq!(v["rows"][0]["after"],0);
    assert_eq!(tx.query_row("SELECT item_id FROM code WHERE id=4",[],|r|r.get::<_,Option<i64>>(0)).unwrap(),None);
    tx.commit().unwrap();
}
