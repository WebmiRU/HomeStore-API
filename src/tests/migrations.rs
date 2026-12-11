use super::*;
#[test]
fn fresh_db_and_idempotent_seed(){
    let mut c=Connection::open_in_memory().unwrap();c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    apply(&mut c).unwrap();assert_eq!(version(&c).unwrap(),17);assert!(clean(&c).unwrap());
    assert_eq!(seed_local(&mut c).unwrap(),1);assert_eq!(seed_local(&mut c).unwrap(),1);
    let p=crate::labels::preset(&c,1,1,false).unwrap();assert!(p["is_system"]==true);
    let titles:Vec<String>=c.prepare("SELECT title FROM label_preset WHERE user_id=?1 AND deleted_at IS NULL ORDER BY id").unwrap().query_map([1],|r|r.get::<_,String>(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
    assert_eq!(titles,vec!["Лоток 1л".to_string(),"Хранилища".to_string()]);
    c.execute("INSERT INTO item(user_id,title,quantity) VALUES(1,'Fresh database',2)",[]).unwrap();
    let id=c.last_insert_rowid();apply(&mut c).unwrap();
    assert_eq!(crate::item_detail(&c,1,id).unwrap()["data"]["payload"]["title"],"Fresh database");
    assert!(clean(&c).unwrap());
}
#[test]
fn upgrade_v15_preserves_images_and_sequence(){
    let mut c=Connection::open_in_memory().unwrap();c.execute_batch("PRAGMA foreign_keys=ON;CREATE TABLE homestore_go_migrations(version INTEGER PRIMARY KEY,applied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP)").unwrap();
    for n in 1..=15{c.execute_batch(SQL[n-1]).unwrap();c.execute("INSERT INTO homestore_go_migrations(version) VALUES(?1)",[n as i64]).unwrap();}
    c.execute_batch("INSERT INTO image(id,path,sha256,mime) VALUES(5,'a','hash','image/png');INSERT INTO \"user\"(name,email,avatar_id) VALUES('A','a@b',5);INSERT INTO image(id,path,sha256,mime) VALUES(99,'b','hash2','image/png');DELETE FROM image WHERE id=99;").unwrap();
    apply(&mut c).unwrap();assert_eq!(version(&c).unwrap(),17);
    assert_eq!(c.query_row("SELECT avatar_id FROM \"user\"",[],|r|r.get::<_,i64>(0)).unwrap(),5);
    c.execute("INSERT INTO image DEFAULT VALUES",[]).unwrap();assert!(c.last_insert_rowid()>99);assert!(clean(&c).unwrap());
    assert_eq!(c.query_row("PRAGMA foreign_keys",[],|r|r.get::<_,i64>(0)).unwrap(),1);
}
#[test]
fn reject_unknown_schema_without_changes(){
    let mut c=Connection::open_in_memory().unwrap();c.execute_batch("CREATE TABLE unrelated(id INTEGER)").unwrap();
    assert!(apply(&mut c).is_err());assert!(!marker(&c).unwrap());
}
