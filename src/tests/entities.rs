use super::*;
#[test]fn store_tree_and_dictionary(){
    let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
    tx.execute("INSERT INTO warehouse(id,user_id,title) VALUES(1,1,'Warehouse')",[]).unwrap();
    let p=save(&tx,1,"store",None,json!({"title":"Box","warehouse_id":1}),"test").unwrap()["data"]["id"].as_i64().unwrap();
    let child=save(&tx,1,"store",None,json!({"title":"Drawer","parent_id":p}),"test").unwrap()["data"]["id"].as_i64().unwrap();
    assert_eq!(row(&tx,1,"store",child).unwrap()["warehouse_root_id"],1);
    assert!(save(&tx,1,"store",Some(p),json!({"warehouse_id":null,"parent_id":child}),"test").is_err());
    assert!(delete(&tx,1,"store",p,"test").is_err());
    tx.execute("INSERT INTO dictionary(id,user_id,title) VALUES(1,1,'Color')",[]).unwrap();
    let id=dictionary_value(&tx,1,1,None,&json!({"title":"Red"}),"test").unwrap()["data"]["id"].as_i64().unwrap();
    assert!(dictionary_value(&tx,2,1,Some(id),&json!({"title":"Bad"}),"test").is_err());
    delete_value(&tx,1,1,id,"test").unwrap();
    assert!(value_row(&tx,1,1,id).is_err());
    tx.commit().unwrap();
}
