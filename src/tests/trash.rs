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
    assert_eq!(listing(&c,1,false,"item",1).unwrap()["data"][0]["id"],1);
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
