use super::*;
fn db()->Connection{
    let mut c=Connection::open_in_memory().unwrap();
    c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    crate::migrations::apply(&mut c).unwrap();crate::migrations::seed_local(&mut c).unwrap();
    c.execute_batch("INSERT INTO \"user\"(id,name,email) VALUES(2,'Other','other@example.test');INSERT INTO item(id,user_id,title,deleted_at) VALUES(1,1,'Bolt',CURRENT_TIMESTAMP),(2,2,'Private',CURRENT_TIMESTAMP);INSERT INTO vendor(id,user_id,title,deleted_at) VALUES(1,1,'Brand',CURRENT_TIMESTAMP);INSERT INTO vendor(id,user_id,title) VALUES(2,1,'Brand');").unwrap();
    c
}
#[test]
fn restore_counts_and_duplicate_conflicts(){
    let c=db();assert_eq!(counts(&c,1,false).unwrap()["counts"]["item"],1);
    assert_eq!(listing(&c,1,false,"item",1,10).unwrap()["data"][0]["id"],1);
    assert_eq!(restore(&c,1,false,"item",vec![1,2],"test").unwrap()["restored"],1);
    assert_eq!(counts(&c,2,false).unwrap()["counts"]["item"],1);
    let r=restore(&c,1,false,"vendor",vec![1],"test").unwrap();assert_eq!(r["restored"],0);assert!(r["failed"]["Brand"].is_string());
}
#[test]
fn purge_is_atomic_and_preserves_labels(){
    let mut c=db();
    c.execute_batch("INSERT INTO label_list(id,user_id,title) VALUES(1,1,'Labels');INSERT INTO code(code,user_id,item_id,label_list_id) VALUES('physical-label',1,1,1);INSERT INTO store(id,user_id,title,deleted_at) VALUES(10,1,'Parent',CURRENT_TIMESTAMP);INSERT INTO store(id,user_id,title,parent_id) VALUES(11,2,'Foreign',10);").unwrap();
    let tx=c.transaction().unwrap();
    assert!(purge(&tx,1,"store",vec![10],"test").is_err());tx.rollback().unwrap();
    let tx=c.transaction().unwrap();
    assert_eq!(purge(&tx,1,"item",vec![1,2],"test").unwrap()["purged"],1);tx.commit().unwrap();
    assert_eq!(c.query_row("SELECT item_id FROM code WHERE code='physical-label'",[],|r|r.get::<_,Option<i64>>(0)).unwrap(),None);
    assert_eq!(counts(&c,2,false).unwrap()["counts"]["item"],1);
    assert!(purge(&c,1,"user",vec![2],"test").is_err());
}

#[test]
fn restore_tree_in_reverse_order_without_detaching_children(){
    let c=db();
    c.execute_batch("INSERT INTO category(id,user_id,title,parent_id,deleted_at) VALUES
        (10,1,'Parent',NULL,CURRENT_TIMESTAMP),
        (11,1,'Child',10,CURRENT_TIMESTAMP),
        (12,1,'Grandchild',11,CURRENT_TIMESTAMP),
        (13,1,'Unselected parent',NULL,CURRENT_TIMESTAMP),
        (14,1,'Blocked child',13,CURRENT_TIMESTAMP);").unwrap();
    let r=restore(&c,1,false,"category",vec![12,11,10,14],"test").unwrap();
    assert_eq!(r["restored"],3);
    assert_eq!(r["failed"]["Blocked child"],"Сначала восстановите родительскую запись");
    assert_eq!(c.query_row("SELECT parent_id FROM category WHERE id=12 AND deleted_at IS NULL",[],|r|r.get::<_,i64>(0)).unwrap(),11);
    assert_eq!(c.query_row("SELECT count(*) FROM category WHERE id IN (13,14) AND deleted_at IS NOT NULL",[],|r|r.get::<_,i64>(0)).unwrap(),2);
}

#[test]
fn account_restore_must_use_privileged_recovery(){
    let c=crate::tests::fixture();
    c.execute("UPDATE \"user\" SET deleted_at=CURRENT_TIMESTAMP WHERE id=2",[]).unwrap();
    assert!(matches!(restore(&c,1,true,"user",vec![2],"test"),Err(ApiError::Forbidden)));
}

#[test]
fn shared_trash_requires_restore_permission_and_active_parent(){
    let mut c=db();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(10,1,'Shared'); INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(10,1,'Shelf',10,10); UPDATE item SET store_id=10 WHERE id=1; INSERT INTO store(id,user_id,title,parent_id,warehouse_root_id,deleted_at) VALUES(11,1,'Deleted shelf',10,10,CURRENT_TIMESTAMP); INSERT INTO item(id,user_id,title,store_id,deleted_at) VALUES(3,1,'Hidden child',11,CURRENT_TIMESTAMP); INSERT INTO access_grant(id,owner_id,user_id,entity_type,entity_id,rights) VALUES(1,1,2,'warehouse',10,'[\"view\",\"delete\"]');").unwrap();
    assert_eq!(counts(&c,2,false).unwrap()["counts"]["shared-item"],0);
    assert!(matches!(restore(&c,2,false,"shared-item",vec![1],"test"),Err(ApiError::Forbidden)));
    c.execute("UPDATE access_grant SET rights='[\"view\",\"restore\"]'",[]).unwrap();
    assert_eq!(counts(&c,2,false).unwrap()["counts"]["shared-item"],1);
    assert_eq!(listing(&c,2,false,"shared-item",1,10).unwrap()["can_purge"],false);
    assert!(matches!(purge(&c,2,"shared-item",vec![1],"test"),Err(ApiError::Forbidden)));
    assert!(matches!(restore(&c,2,false,"shared-item",vec![1,3],"test"),Err(ApiError::Forbidden)));
    assert_eq!(restore(&c,2,false,"shared-store",vec![11],"test").unwrap()["restored"],1);
    assert_eq!(restore(&c,2,false,"shared-item",vec![1,3],"test").unwrap()["restored"],2);
    assert_eq!(c.query_row("SELECT actor_id FROM audit_log WHERE action='item.restored' ORDER BY id DESC LIMIT 1",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    assert_eq!(c.query_row("SELECT owner_id FROM audit_log WHERE action='item.restored' ORDER BY id DESC LIMIT 1",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    c.execute_batch("UPDATE item SET deleted_at=CURRENT_TIMESTAMP WHERE id=1; DELETE FROM access_grant WHERE id=1;").unwrap();
    assert!(matches!(restore(&c,2,false,"shared-item",vec![1],"test"),Err(ApiError::Forbidden)));
}


#[test]
fn deleted_storage_cannot_be_purged_while_recoverable_items_reference_it(){
    let mut c=db();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title,deleted_at) VALUES(20,1,'Warehouse',CURRENT_TIMESTAMP); INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id,deleted_at) VALUES(20,1,'Shelf',20,20,CURRENT_TIMESTAMP); UPDATE item SET store_id=20 WHERE id=1;").unwrap();
    {
        let tx=c.transaction().unwrap();
        assert!(purge(&tx,1,"warehouse",vec![20],"test").is_err());
        assert!(purge(&tx,1,"store",vec![20],"test").is_err());
        tx.rollback().unwrap();
    }
    assert_eq!(c.query_row("SELECT store_id FROM item WHERE id=1",[],|r|r.get::<_,i64>(0)).unwrap(),20);
    assert_eq!(restore(&c,1,false,"item",vec![1],"test").unwrap()["restored"],0);
    assert_eq!(restore(&c,1,false,"warehouse",vec![20],"test").unwrap()["restored"],1);
    assert_eq!(restore(&c,1,false,"store",vec![20],"test").unwrap()["restored"],1);
    assert_eq!(restore(&c,1,false,"item",vec![1],"test").unwrap()["restored"],1);
    assert_eq!(c.query_row("SELECT store_id FROM item WHERE id=1 AND deleted_at IS NULL",[],|r|r.get::<_,i64>(0)).unwrap(),20);
}

#[test]
fn restore_refuses_live_scanner_collision_but_keeps_deleted_record(){
    let c=db();
    c.execute_batch("INSERT INTO store(id,user_id,title,deleted_at) VALUES(20,1,'Old shelf',CURRENT_TIMESTAMP); INSERT INTO code(user_id,store_id,code) VALUES(1,20,'scanner-collision'); INSERT INTO item(id,user_id,title,quantity) VALUES(30,1,'New item',5); INSERT INTO code(user_id,item_id,code) VALUES(1,30,'scanner-collision');").unwrap();
    let result=restore(&c,1,false,"store",vec![20],"test").unwrap();
    assert_eq!(result["restored"],0);
    assert!(result["failed"]["Old shelf"].is_string());
    assert_eq!(crate::lookup(&c,1,"scanner-collision").unwrap()["data"]["payload"]["id"],30);
    c.execute("UPDATE item SET deleted_at=CURRENT_TIMESTAMP WHERE id=30",[]).unwrap();
    assert_eq!(restore(&c,1,false,"store",vec![20],"test").unwrap()["restored"],1);
    assert_eq!(restore(&c,1,false,"item",vec![30],"test").unwrap()["restored"],0);
    assert_eq!(crate::lookup(&c,1,"scanner-collision").unwrap()["data"]["type"],"store");
}

#[test]
fn inventory_trash_preserves_snapshot_and_disallows_purge(){
    let c=db();
    c.execute_batch("INSERT INTO inventory(id,user_id,session_key,root_id,root_kind,title,locations,deleted_at) VALUES(10,1,'test-inventory-0001',5,'store','Box','[]',CURRENT_TIMESTAMP),(11,2,'test-inventory-0002',5,'store','Private','[]',CURRENT_TIMESTAMP); INSERT INTO inventory_entry(inventory_id,entry_key,title,expected,actual,kind,codes) VALUES(10,'item:1','Bolt',20,17,'expected','[]');").unwrap();
    assert_eq!(counts(&c,1,false).unwrap()["counts"]["inventory"],1);
    let list=listing(&c,1,false,"inventory",1,10).unwrap();
    assert_eq!(list["can_purge"],false);assert_eq!(list["data"][0]["id"],10);
    assert!(purge(&c,1,"inventory",vec![10],"test").is_err());
    assert_eq!(restore(&c,1,false,"inventory",vec![10,11],"test").unwrap()["restored"],1);
    assert_eq!(counts(&c,1,false).unwrap()["counts"]["inventory"],0);
    assert_eq!(counts(&c,2,false).unwrap()["counts"]["inventory"],1);
    assert_eq!(c.query_row("SELECT actual FROM inventory_entry WHERE inventory_id=10",[],|r|r.get::<_,i64>(0)).unwrap(),17);
}
