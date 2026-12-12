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

#[test]
fn shared_stock_checks_current_grants_and_records_actor(){
    let mut c=crate::tests::fixture();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(10,1,'Shared'),(11,1,'Private'); UPDATE store SET warehouse_id=10,warehouse_root_id=10 WHERE id=1; INSERT INTO store(id,user_id,title,warehouse_id) VALUES(10,1,'Other',11);INSERT INTO item(id,user_id,title,store_id,quantity) VALUES(20,1,'Private',10,3);INSERT INTO code(code,user_id,item_id) VALUES('private-20',1,20);INSERT INTO access_grant(owner_id,user_id,entity_type,entity_id,rights) VALUES(1,2,'warehouse',10,'[\"view\"]');").unwrap();
    let body=||json!({"type":"operation.writeoff","payload":[{"code":"duplicate","item_id":2,"quantity":1}]});
    assert!(matches!(apply_body(&c,2,body(),"test"),Err(ApiError::Forbidden)));
    c.execute("UPDATE access_grant SET rights='[\"view\",\"edit\"]'",[]).unwrap();
    let tx=c.transaction().unwrap();
    let v=apply_body(&tx,2,body(),"test").unwrap();let op=v["operation"]["id"].as_i64().unwrap();
    assert_eq!(v["rows"][0]["owner_id"],1);assert_eq!(v["operation"]["user_id"],2);
    assert_eq!(tx.query_row("SELECT actor_id FROM audit_log WHERE item_id=2 ORDER BY id DESC LIMIT 1",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    let r=v["operation"]["rows"][0]["id"].as_i64().unwrap();
    reverse_body(&tx,2,op,json!({"rows":[{"row_id":r,"quantity":1}]}),"test").unwrap();
    assert_eq!(payload(&tx,1,"item",2).unwrap()["quantity"],5);
    tx.commit().unwrap();
    {let tx=c.transaction().unwrap();assert!(apply_body(&tx,2,json!({"type":"operation.writeoff","payload":[{"code":"duplicate","item_id":2,"quantity":1},{"code":"private-20","quantity":1}]}),"test").is_err());}
    assert_eq!(payload(&c,1,"item",2).unwrap()["quantity"],5);
    c.execute("DELETE FROM access_grant",[]).unwrap();
    assert!(apply_body(&c,2,body(),"test").is_err());
}

#[test]
fn insufficient_stock_rolls_back_whole_batch_and_journal() {
    let mut c = crate::tests::fixture();
    let before = c.query_row("SELECT count(*) FROM stock_operation", [], |r| r.get::<_, i64>(0)).unwrap();
    let audit_before = c.query_row("SELECT count(*) FROM audit_log", [], |r| r.get::<_, i64>(0)).unwrap();
    {
        let tx = c.transaction().unwrap();
        let body = json!({"type":"operation.writeoff","payload":[
            {"code":"duplicate","item_id":2,"quantity":2},
            {"code":"duplicate","item_id":2,"quantity":4}
        ]});
        assert!(apply_body(&tx, 1, body, "test").is_err());
    }
    assert_eq!(payload(&c, 1, "item", 2).unwrap()["quantity"], 5);
    assert_eq!(c.query_row("SELECT count(*) FROM stock_operation", [], |r| r.get::<_, i64>(0)).unwrap(), before);
    assert_eq!(c.query_row("SELECT count(*) FROM audit_log", [], |r| r.get::<_, i64>(0)).unwrap(), audit_before);
}

#[test]
fn reversal_rejects_duplicate_rows_without_changing_stock() {
    let mut c = crate::tests::fixture();
    let (op, row) = {
        let tx = c.transaction().unwrap();
        let result = apply_body(&tx, 1, json!({"type":"operation.writeoff","payload":[
            {"code":"duplicate","item_id":2,"quantity":2}
        ]}), "test").unwrap();
        let op = result["operation"]["id"].as_i64().unwrap();
        let row = result["operation"]["rows"][0]["id"].as_i64().unwrap();
        tx.commit().unwrap();
        (op, row)
    };
    {
        let tx = c.transaction().unwrap();
        assert!(reverse_body(&tx, 1, op, json!({"rows":[
            {"row_id":row,"quantity":1},{"row_id":row,"quantity":1}
        ]}), "test").is_err());
    }
    assert_eq!(payload(&c, 1, "item", 2).unwrap()["quantity"], 3);
    assert_eq!(c.query_row("SELECT reversed_quantity FROM stock_operation_item WHERE id=?1", [row], |r| r.get::<_, i64>(0)).unwrap(), 0);
    let tx = c.transaction().unwrap();
    reverse_body(&tx, 1, op, json!({"rows":[{"row_id":row,"quantity":2}]}), "test").unwrap();
    assert_eq!(payload(&tx, 1, "item", 2).unwrap()["quantity"], 5);
    tx.commit().unwrap();
}

#[test]
fn reverse_after_later_replenishment_and_restore_unique_code(){
    let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
    let result=apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"duplicate","item_id":2,"quantity":5}]}),"test").unwrap();
    let id=result["operation"]["id"].as_i64().unwrap();
    let row=result["operation"]["rows"][0]["id"].as_i64().unwrap();
    apply_body(&tx,1,json!({"type":"operation.replenish","payload":[{"code":"duplicate","item_id":2,"quantity":3}]}),"test").unwrap();
    reverse_body(&tx,1,id,json!({"rows":[{"row_id":row,"quantity":2}]}),"test").unwrap();
    assert_eq!(payload(&tx,1,"item",2).unwrap()["quantity"],5);
    assert!(reverse_body(&tx,1,id,json!({"rows":[{"row_id":row,"quantity":4}]}),"test").is_err());
    reverse_body(&tx,1,id,json!({"rows":[{"row_id":row,"quantity":3}]}),"test").unwrap();
    assert_eq!(payload(&tx,1,"item",2).unwrap()["quantity"],8);
    tx.execute("UPDATE item SET quantity=1,release_code_on_writeoff=1 WHERE id=2",[]).unwrap();
    let result=apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"duplicate","item_id":2}]}),"test").unwrap();
    let id=result["operation"]["id"].as_i64().unwrap();
    let row=result["operation"]["rows"][0]["id"].as_i64().unwrap();
    reverse_body(&tx,1,id,json!({"rows":[{"row_id":row,"quantity":1}]}),"test").unwrap();
    assert_eq!(payload(&tx,1,"item",2).unwrap()["quantity"],1);
    assert_eq!(tx.query_row("SELECT item_id FROM code WHERE id=4",[],|r|r.get::<_,Option<i64>>(0)).unwrap(),Some(2));
    tx.commit().unwrap();
}

#[test]
fn partial_fractional_return_matches_journal_remaining(){
    let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
    let result=apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"0123456789012","parts":[{"property_id":1,"amount":0.3}]}]}),"test").unwrap();
    let id=result["operation"]["id"].as_i64().unwrap();
    let row=result["operation"]["rows"][0]["id"].as_i64().unwrap();
    reverse_body(&tx,1,id,json!({"rows":[{"row_id":row,"quantity":1,"amount":0.1}]}),"test").unwrap();
    let remaining=crate::journal::detail(&tx,1,id).unwrap()["rows"][0]["remaining"].clone();
    assert_eq!(remaining,json!(0.2));
    reverse_body(&tx,1,id,json!({"rows":[{"row_id":row,"quantity":1,"amount":remaining}]}),"test").unwrap();
    assert_eq!(crate::journal::detail(&tx,1,id).unwrap()["rows"][0]["remaining"],json!(0.0));
    assert_eq!(total(12,&settings(&tx,1,1).unwrap()[0]).unwrap(),Decimal::from(113));
    assert_eq!(decimal(&json!(1e-7)).unwrap(),dec("0.0000001").unwrap());
    tx.commit().unwrap();
}

#[test]
fn two_consumable_properties_are_changed_together_or_not_at_all(){
    let mut c=crate::tests::fixture();
    c.execute_batch("UPDATE item SET quantity=2 WHERE id=1;
        UPDATE item_partial_remaining SET remaining=10 WHERE item_id=1 AND property_id=1;
        INSERT INTO property(id,user_id,title,type) VALUES(2,1,'Масса','float');
        INSERT INTO item_property(item_id,property_id,value) VALUES(1,2,'5');
        INSERT INTO item_partial_property(item_id,property_id,step,is_full_reason,sort) VALUES(1,2,1,1,1);
        INSERT INTO item_partial_remaining(item_id,property_id,remaining) VALUES(1,2,5);").unwrap();
    let before=|c:&Connection|{let s=settings(c,1,1).unwrap();(total(2,&s[0]).unwrap(),total(2,&s[1]).unwrap())};
    {
        let tx=c.transaction().unwrap();
        assert!(apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"0123456789012","parts":[{"property_id":1,"amount":15}]}]}),"test").is_err());
    }
    assert_eq!(before(&c),(Decimal::from(20),Decimal::from(10)));
    let tx=c.transaction().unwrap();
    let v=apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"0123456789012","parts":[{"property_id":1,"amount":15},{"property_id":2,"amount":7.5}]}]}),"test").unwrap();
    assert_eq!(payload(&tx,1,"item",1).unwrap()["quantity"],1);
    let s=settings(&tx,1,1).unwrap();
    assert_eq!(total(1,&s[0]).unwrap(),Decimal::from(5));
    assert_eq!(total(1,&s[1]).unwrap(),dec("2.5").unwrap());
    assert_eq!(v["operation"]["rows"].as_array().unwrap().len(),2);
    let op=v["operation"]["id"].as_i64().unwrap();
    let rows=v["operation"]["rows"].as_array().unwrap();
    let ids=(rows[0]["id"].as_i64().unwrap(),rows[1]["id"].as_i64().unwrap());
    reverse_body(&tx,1,op,json!({"rows":[{"row_id":ids.0,"quantity":1,"amount":15},{"row_id":ids.1,"quantity":1,"amount":7.5}]}),"test").unwrap();
    assert_eq!(payload(&tx,1,"item",1).unwrap()["quantity"],2);
    assert_eq!(before(&tx),(Decimal::from(20),Decimal::from(10)));
    tx.commit().unwrap();
}

#[test]
fn displayed_consumable_total_matches_decimal_stock_math(){
    let c=crate::tests::fixture();
    c.execute_batch("UPDATE item SET quantity=3 WHERE id=1;
        UPDATE item_property SET value='0.1' WHERE item_id=1 AND property_id=1;
        UPDATE item_partial_remaining SET remaining=0.1 WHERE item_id=1 AND property_id=1;").unwrap();
    let partial=crate::properties::partial(&c,1,1,3).unwrap();
    assert_eq!(partial[0]["total"],json!(0.3));
    assert_eq!(partial[0]["available"],json!(0.3));
    let s=settings(&c,1,1).unwrap();
    assert_eq!(total(3,&s[0]).unwrap(),dec("0.3").unwrap());
}

#[test]
fn partial_reversal_records_recovered_unit_count(){
    let mut c=crate::tests::fixture();
    let tx=c.transaction().unwrap();
    tx.execute("UPDATE item SET quantity=2 WHERE id=1",[]).unwrap();
    tx.execute("UPDATE item_partial_remaining SET remaining=10 WHERE item_id=1 AND property_id=1",[]).unwrap();
    let result=apply_body(&tx,1,json!({"type":"operation.writeoff","payload":[{"code":"0123456789012","parts":[{"property_id":1,"amount":15}]}]}),"test").unwrap();
    let id=result["operation"]["id"].as_i64().unwrap();
    let row=result["operation"]["rows"][0]["id"].as_i64().unwrap();
    assert_eq!(payload(&tx,1,"item",1).unwrap()["quantity"],1);
    let result=reverse_body(&tx,1,id,json!({"rows":[{"row_id":row,"quantity":1,"amount":15}]}),"test").unwrap();
    assert_eq!(payload(&tx,1,"item",1).unwrap()["quantity"],2);
    assert_eq!(result["data"]["rows"][0]["quantity"],1);
    tx.commit().unwrap();
}

#[test]
fn granular_stock_permissions_are_independent_and_legacy_edit_is_compatible(){
    let mut c=crate::tests::fixture();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(10,1,'Shared'); UPDATE store SET warehouse_id=10,warehouse_root_id=10 WHERE id=1; INSERT INTO access_grant(id,owner_id,user_id,entity_type,entity_id,rights) VALUES(1,1,2,'warehouse',10,'[\"view\",\"writeoff\"]');").unwrap();
    let body=|kind:&str|json!({"type":kind,"payload":[{"code":"duplicate","item_id":2,"quantity":1}]});
    let correction=json!({"payload":[{"item_id":2,"quantity":9}]});
    let mut flags=json!({});crate::access::capabilities(&c,2,"item",2,&mut flags);
    assert_eq!(flags["can_writeoff"],true);assert_eq!(flags["can_replenish"],false);assert_eq!(flags["can_correct"],false);assert_eq!(flags["can_return"],false);
    let tx=c.transaction().unwrap();
    assert!(matches!(apply_body(&tx,2,body("operation.replenish"),"test"),Err(ApiError::Forbidden)));
    assert!(matches!(correct_body(&tx,2,correction.clone(),"test"),Err(ApiError::Forbidden)));
    let op=apply_body(&tx,2,body("operation.writeoff"),"test").unwrap();
    let id=op["operation"]["id"].as_i64().unwrap();
    let row=op["operation"]["rows"][0]["id"].as_i64().unwrap();
    let reversal=json!({"rows":[{"row_id":row,"quantity":1}]});
    assert!(matches!(reverse_body(&tx,2,id,reversal.clone(),"test"),Err(ApiError::Forbidden)));
    tx.execute("UPDATE access_grant SET rights='[\"view\",\"return\"]' WHERE id=1",[]).unwrap();
    assert!(matches!(apply_body(&tx,2,body("operation.writeoff"),"test"),Err(ApiError::Forbidden)));
    reverse_body(&tx,2,id,reversal,"test").unwrap();
    tx.execute("UPDATE access_grant SET rights='[\"view\",\"correct\"]' WHERE id=1",[]).unwrap();
    correct_body(&tx,2,correction,"test").unwrap();
    tx.execute("UPDATE access_grant SET rights='[\"view\",\"edit\"]' WHERE id=1",[]).unwrap();
    for right in crate::access::STOCK_RIGHTS{assert!(crate::access::authorize(&tx,2,"item",2,right).is_ok())}
    assert!(crate::access::authorize(&tx,2,"item",2,"modify").is_err());
    tx.commit().unwrap();
}
