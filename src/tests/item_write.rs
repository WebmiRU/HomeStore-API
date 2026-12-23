use super::*;
#[test]
fn ordinary_item_and_stock_journal(){
    let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
    let r=save(&tx,1,None,json!({"title":"Test item","quantity":3,"store_id":1,"codes":["blank000"]}),"test").unwrap();
    let id=r["data"]["payload"]["id"].as_i64().unwrap();
    assert_eq!(r["data"]["payload"]["quantity"],3);
    assert_eq!(crate::lookup(&tx,1,"blank000").unwrap()["data"]["payload"]["id"],id);
    assert!(matches!(save(&tx,2,Some(id),json!({"title":"bad"}),"test"),Err(ApiError::Missing)));
    assert!(matches!(save(&tx,1,Some(id),json!({"partial_properties":[{}]}),"test"),Err(ApiError::Validation(..))));
    assert!(matches!(save(&tx,1,Some(1),json!({"quantity":99}),"test"),Err(ApiError::Validation(..))));
    save(&tx,1,Some(id),json!({"quantity":1}),"test").unwrap();
    let movements:i64=tx.query_row("SELECT count(*) FROM stock_operation_item WHERE item_id=?1",[id],|r|r.get(0)).unwrap();
    assert_eq!(movements,2);
    save(&tx,1,Some(id),json!({"properties":[{"property_id":1,"values":[{"value":"10,5"},{"value":"10.5"}]}]}),"test").unwrap();
    assert_eq!(crate::properties::item_properties(&tx,1,id).unwrap().len(),1);
    delete(&tx,1,id,"test").unwrap();
    assert!(matches!(crate::lookup(&tx,1,"blank000"),Err(ApiError::Missing)));
    tx.commit().unwrap();
}
#[test]
fn new_partial_and_coded_cards(){
    let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
    let r=save(&tx,1,None,json!({"title":"Bottle","quantity":2,"properties":[{"property_id":1,"values":[{"value":"10"}]}],"partial_properties":[{"property_id":1,"step":1}]}),"test").unwrap();
    assert_eq!(r["data"]["payload"]["partial_writeoff"],true);
    assert_eq!(r["data"]["partial"][0]["total"],20.0);
    let id=r["data"]["payload"]["id"].as_i64().unwrap();
    let r=save(&tx,1,Some(id),json!({"properties":[{"property_id":1,"values":[{"value":"5"}]}],"partial_norms":{"1":"recalculate"}}),"test").unwrap();
    assert_eq!(r["data"]["payload"]["quantity"],4);
    assert_eq!(r["data"]["partial"][0]["total"],20.0);
    let r=save(&tx,1,None,json!({"title":"Coded","codes":["coded0001","coded0002"],"release_code_on_writeoff":true}),"test").unwrap();
    assert_eq!(r["data"]["payload"]["quantity"],2);
    tx.commit().unwrap();
}
#[test]
fn rollback_on_code_conflict(){
    let mut c=crate::tests::fixture();
    {let tx=c.transaction().unwrap();assert!(matches!(save(&tx,1,None,json!({"title":"bad","codes":["store000"]}),"test"),Err(ApiError::Validation(..))));}
    let n:i64=c.query_row("SELECT count(*) FROM item",[],|r|r.get(0)).unwrap();assert_eq!(n,4);
}

#[test]
fn move_item_preserves_quantity_codes_and_stock_history(){
    let mut c=crate::tests::fixture();
    let tx=c.transaction().unwrap();
    tx.execute("INSERT INTO store(id,user_id,title) VALUES(2,1,'Другой ящик'),(3,2,'Private')",[]).unwrap();
    let before:i64=tx.query_row("SELECT count(*) FROM stock_operation_item WHERE item_id=2",[],|r|r.get(0)).unwrap();
    let result=save(&tx,1,Some(2),json!({"store_id":2}),"test").unwrap();
    assert_eq!(result["data"]["payload"]["store_id"],2);
    assert_eq!(result["data"]["payload"]["quantity"],5);
    assert_eq!(tx.query_row("SELECT item_id FROM code WHERE id=4",[],|r|r.get::<_,Option<i64>>(0)).unwrap(),Some(2));
    let audit:String=tx.query_row("SELECT payload FROM audit_log WHERE item_id=2 AND action='item.updated' ORDER BY id DESC LIMIT 1",[],|r|r.get(0)).unwrap();
    let audit:Value=serde_json::from_str(&audit).unwrap();
    assert_eq!(audit["changes"]["store_id"],json!([1,2]));
    assert_eq!(tx.query_row("SELECT count(*) FROM stock_operation_item WHERE item_id=2",[],|r|r.get::<_,i64>(0)).unwrap(),before);
    assert!(save(&tx,1,Some(2),json!({"store_id":3}),"test").is_err());
    assert_eq!(payload(&tx,1,"item",2).unwrap()["store_id"],2);
    tx.commit().unwrap();
}

#[test]
fn placement_sets_absolute_quantity_and_preserves_unchecked_stock(){
    let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
    tx.execute("INSERT INTO store(id,user_id,title) VALUES(2,1,'Destination'),(3,2,'Private')",[]).unwrap();
    let before=payload(&tx,1,"item",2).unwrap();
    assert_eq!(before["quantity"],5);
    let r=place(&tx,1,json!({"store_id":2,"items":[{"item_id":2,"expected_store_id":1,"expected_quantity":5,"quantity":3}]}),"test").unwrap();
    assert_eq!(r["data"][0]["quantity"],3);
    assert_eq!(payload(&tx,1,"item",2).unwrap()["store_id"],2);
    assert_eq!(tx.query_row("SELECT quantity FROM item WHERE id=2",[],|r|r.get::<_,i64>(0)).unwrap(),3);
    let movement:(i64,i64)=tx.query_row("SELECT before,after FROM stock_operation_item WHERE item_id=2 ORDER BY id DESC LIMIT 1",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!(movement,(5,3));
    place(&tx,1,json!({"store_id":1,"items":[{"item_id":2,"expected_store_id":2,"expected_quantity":3}]}),"test").unwrap();
    assert_eq!(payload(&tx,1,"item",2).unwrap()["quantity"],3);
    assert!(place(&tx,1,json!({"store_id":3,"items":[{"item_id":2,"expected_store_id":1,"expected_quantity":3}]}),"test").is_err());
    assert!(place(&tx,1,json!({"store_id":2,"items":[{"item_id":2,"expected_store_id":1,"expected_quantity":5,"quantity":1}]}),"test").is_err());
    assert!(place(&tx,1,json!({"store_id":2,"items":[{"item_id":2,"expected_store_id":1,"expected_quantity":3},{"item_id":999,"expected_store_id":null,"expected_quantity":null}]}),"test").is_err());
    assert_eq!(payload(&tx,1,"item",2).unwrap()["store_id"],1);
    assert_eq!(tx.query_row("SELECT item_id FROM code WHERE id=4",[],|r|r.get::<_,Option<i64>>(0)).unwrap(),Some(2));
    tx.commit().unwrap();
}
