use super::*;
use std::io::Cursor;
#[test]
fn roundtrip_and_redaction(){
    let mut c=Connection::open_in_memory().unwrap();c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    crate::migrations::apply(&mut c).unwrap();crate::image_write::init(&c).unwrap();
    crate::migrations::seed_local(&mut c).unwrap();
    c.execute_batch("INSERT INTO item(user_id,title,quantity) VALUES(1,'Original',4);INSERT INTO user_token(user_id,token) VALUES(1,'sensitive-token');").unwrap();
    let mut out=Cursor::new(Vec::new());
    let opt=Options{include_images:false,include_config:true,include_db_credentials:false,include_s3_credentials:false};
    create(&c,None,serde_json::json!({"database":{"postgres":{"password":"db-secret"}},"s3":[{"access_key":"access","secret_key":"s3-secret"}]}),opt,&mut out).unwrap();
    let mut z=ZipArchive::new(Cursor::new(out.get_ref())).unwrap();
    let cfg=String::from_utf8(entry(&mut z,"config.json",1024*1024).unwrap()).unwrap();assert!(!cfg.contains("db-secret"));assert!(!cfg.contains("s3-secret"));
    let tokens=String::from_utf8(entry(&mut z,"data/user_token.json",MAX_TABLE).unwrap()).unwrap();assert!(!tokens.contains("sensitive-token"));
    c.execute("UPDATE item SET title='Changed'",[]).unwrap();
    assert!(restore(&mut c,None,Cursor::new(out.get_ref()),2,false).is_err());
    assert_eq!(c.query_row("SELECT title FROM item",[],|r|r.get::<_,String>(0)).unwrap(),"Changed");
    restore(&mut c,None,Cursor::new(out.get_ref()),1,false).unwrap();
    assert_eq!(c.query_row("SELECT title FROM item",[],|r|r.get::<_,String>(0)).unwrap(),"Original");
    assert_eq!(c.query_row("SELECT count(*) FROM user_token WHERE revoked_at IS NULL",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    assert!(restore(&mut c,None,Cursor::new(b"not zip"),1,false).is_err());
    assert_eq!(c.query_row("SELECT title FROM item",[],|r|r.get::<_,String>(0)).unwrap(),"Original");
}
