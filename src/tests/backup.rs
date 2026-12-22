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

fn new_db()->Connection{
    let mut c=Connection::open_in_memory().unwrap();
    c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    crate::migrations::apply(&mut c).unwrap();
    crate::image_write::init(&c).unwrap();
    crate::migrations::seed_local(&mut c).unwrap();
    c
}
fn archive_options(images:bool)->Options{
    Options{include_images:images,include_config:false,include_db_credentials:false,include_s3_credentials:false}
}
#[test]
fn image_roundtrip_and_corrupt_archive_leave_database_unchanged(){
    let mut c=new_db();
    let dir=std::env::temp_dir().join(format!("homestore-backup-images-{}",crate::item_write::fresh_code().unwrap()));
    fs::create_dir_all(&dir).unwrap();
    let root=dir.canonicalize().unwrap();
    let bytes=br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1 1L15 15"/></svg>"#;
    let img=image_write::persist(&c,1,&root,"icon.svg",bytes,image_write::inspect(bytes).unwrap()).unwrap();
    let id=img["id"].as_i64().unwrap();
    c.execute("INSERT INTO item(id,user_id,title,quantity) VALUES(100,1,'Original',4)",[]).unwrap();
    c.execute("INSERT INTO image_m2m_item(item_id,image_id,alt,weight) VALUES(100,?1,'Icon',0)",[id]).unwrap();
    let key=img["url"].as_str().unwrap().strip_prefix("/files/").unwrap();
    let mut out=Cursor::new(Vec::new());
    let manifest=create(&c,Some(&root),serde_json::json!({}),archive_options(true),&mut out).unwrap();
    assert_eq!(manifest.image_count,1);
    let mut z=ZipArchive::new(Cursor::new(out.get_ref())).unwrap();
    assert_eq!(entry(&mut z,key,MAX_IMAGE).unwrap(),bytes);
    // Repack a valid ZIP with a deliberately incorrect image checksum.
    let mut broken=Cursor::new(Vec::new());
    {
        let mut writer=ZipWriter::new(&mut broken);
        for i in 0..z.len(){
            let mut f=z.by_index(i).unwrap();
            let name=f.name().to_owned();
            let mut data=Vec::new();f.read_to_end(&mut data).unwrap();
            if name==key{data=b"corrupt image".to_vec();}
            writer.start_file(name,SimpleFileOptions::default()).unwrap();
            writer.write_all(&data).unwrap();
        }
        writer.finish().unwrap();
    }
    c.execute("UPDATE item SET title='Changed',quantity=8 WHERE id=100",[]).unwrap();
    fs::remove_file(root.join(key)).unwrap();
    assert!(restore(&mut c,Some(&root),Cursor::new(broken.get_ref()),1,false).is_err());
    assert_eq!(c.query_row("SELECT quantity FROM item WHERE id=100",[],|r|r.get::<_,i64>(0)).unwrap(),8);
    assert!(!root.join(key).exists());
    restore(&mut c,Some(&root),Cursor::new(out.get_ref()),1,false).unwrap();
    assert_eq!(fs::read(root.join(key)).unwrap(),bytes);
    assert_eq!(c.query_row("SELECT quantity FROM item WHERE id=100",[],|r|r.get::<_,i64>(0)).unwrap(),4);
    assert_eq!(crate::media::images(&c,1,"item",100).unwrap()[0]["alt"],"Icon");
    // A data-only backup neither reads nor includes the missing original.
    fs::remove_file(root.join(key)).unwrap();
    let mut data_only=Cursor::new(Vec::new());
    assert_eq!(create(&c,None,serde_json::json!({}),archive_options(false),&mut data_only).unwrap().image_count,0);
    assert!(create(&c,Some(&root),serde_json::json!({}),archive_options(true),Cursor::new(Vec::new())).is_err());
    restore(&mut c,Some(&root),Cursor::new(data_only.get_ref()),1,false).unwrap();
    assert!(!root.join(key).exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn password_mode_refuses_unusable_admin_hash_before_commit(){
    let mut c=new_db();
    c.execute("UPDATE \"user\" SET password='xxxx12invalid' WHERE id=1",[]).unwrap();
    let mut out=Cursor::new(Vec::new());
    create(&c,None,serde_json::json!({}),archive_options(false),&mut out).unwrap();
    let hash=bcrypt::hash("backup-test-password",4).unwrap();
    assert!(crate::auth::valid_password_hash(&hash));
    c.execute("UPDATE \"user\" SET password=?1 WHERE id=1",[&hash]).unwrap();
    assert!(restore(&mut c,None,Cursor::new(out.get_ref()),1,true).is_err());
    assert_eq!(c.query_row("SELECT password FROM \"user\" WHERE id=1",[],|r|r.get::<_,String>(0)).unwrap(),hash);
    let mut valid=Cursor::new(Vec::new());
    create(&c,None,serde_json::json!({}),archive_options(true),&mut valid).unwrap();
    restore(&mut c,None,Cursor::new(valid.get_ref()),1,true).unwrap();
}

#[test]
fn archive_media_limit_is_independent_of_logical_data() {
    assert!(MAX_ARCHIVE > MAX_DATA);
    assert!(MAX_ARCHIVE < u32::MAX as usize);
    assert_eq!(MAX_DATA,256*1024*1024);
    let mut z=ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut size=MAX_DATA;
    add(&mut z,"test.bin",b"data",&mut size).unwrap();
    assert_eq!(size,MAX_DATA+4);
    size=MAX_ARCHIVE;
    assert!(add(&mut z,"overflow.bin",b"x",&mut size).is_err());
}

#[test]
fn streamed_tables_validate_reordered_fields_and_reject_bad_rows(){
    let mut out=Cursor::new(Vec::new());
    let mut z=ZipWriter::new(&mut out);
    let mut size=0;
    add(&mut z,"rows.json",br#"{"rows":[["1","x"],["2",null]],"columns":["id","title"]}"#,&mut size).unwrap();
    add(&mut z,"bad.json",br#"{"columns":["id","title"],"rows":[["1"],["2","x"]]}"#,&mut size).unwrap();
    add(&mut z,"extra.json",br#"{"columns":["id"],"rows":[["1"]],"extra":true}"#,&mut size).unwrap();
    add(&mut z,"duplicate.json",br#"{"columns":["id"],"rows":[],"rows":[]}"#,&mut size).unwrap();
    z.finish().unwrap();
    let mut z=ZipArchive::new(Cursor::new(out.into_inner())).unwrap();
    let mut rows=Vec::new();
    assert_eq!(scan_table(&mut z,"rows.json",|r|{rows.push(r);Ok(())}).unwrap(),vec!["id","title"]);
    assert_eq!(rows.len(),2);assert_eq!(rows[1][1],None);
    for name in ["bad.json","extra.json","duplicate.json"]{assert!(scan_table(&mut z,name,|_|Ok(())).is_err());}
}

#[test]
fn backup_refuses_broken_source_foreign_keys_without_mutating_data(){
    let c=new_db();
    c.execute_batch("PRAGMA foreign_keys=OFF; INSERT INTO item(id,user_id,title,quantity,category_id) VALUES(100,1,'Legacy item',4,999999); PRAGMA foreign_keys=ON;").unwrap();
    let mut out=Cursor::new(Vec::new());
    let result=create(&c,None,serde_json::json!({}),archive_options(false),&mut out);
    assert!(matches!(result,Err(ApiError::Validation(ref field,ref message)) if field=="backup" && message.contains("внешние связи")));
    assert_eq!(c.query_row("SELECT category_id FROM item WHERE id=100",[],|r|r.get::<_,i64>(0)).unwrap(),999999);
    assert_eq!(c.query_row("SELECT quantity FROM item WHERE id=100",[],|r|r.get::<_,i64>(0)).unwrap(),4);
    c.execute("UPDATE item SET category_id=NULL WHERE id=100",[]).unwrap();
    let mut valid=Cursor::new(Vec::new());
    create(&c,None,serde_json::json!({}),archive_options(false),&mut valid).unwrap();
    validate_archive(Cursor::new(valid.into_inner())).unwrap();
}

#[test]
fn shared_attachment_original_is_included_once_and_restored(){
    let mut c=new_db();
    let dir=std::env::temp_dir().join(format!("homestore-backup-files-{}",crate::item_write::fresh_code().unwrap()));
    fs::create_dir_all(&dir).unwrap();let root=dir.canonicalize().unwrap();
    let b=b"%PDF-1.4 document";
    let u=crate::item_files::prepare("datasheet.pdf".into(),b.to_vec()).unwrap();
    image_write::store_file(&root,&u.key,b).unwrap();
    c.execute_batch("INSERT INTO item(id,user_id,title) VALUES(100,1,'A'),(101,1,'B')").unwrap();
    for item in [100,101]{
        c.execute("INSERT INTO item_file(item_id,path,sha256,mime,original_name,size) VALUES(?1,?2,?3,?4,?5,?6)",rusqlite::params![item,u.key,u.hash,u.mime,u.name,b.len() as i64]).unwrap();
    }
    let mut out=Cursor::new(Vec::new());
    let m=create(&c,Some(&root),serde_json::json!({}),archive_options(true),&mut out).unwrap();
    assert_eq!(m.image_count,1);
    fs::remove_file(root.join(&u.key)).unwrap();
    c.execute("DELETE FROM item_file",[]).unwrap();
    restore(&mut c,Some(&root),Cursor::new(out.get_ref()),1,false).unwrap();
    assert_eq!(fs::read(root.join(&u.key)).unwrap(),b);
    assert_eq!(c.query_row("SELECT count(*) FROM item_file",[],|r|r.get::<_,i64>(0)).unwrap(),2);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn import_queue_and_catalog_mappings_survive_backup_and_old_archive_restore(){
    let mut c=new_db();
    c.execute_batch("INSERT INTO item(id,user_id,title) VALUES(100,1,'Queued product'); INSERT INTO vendor(id,user_id,title) VALUES(100,1,'IR');").unwrap();
    c.execute("INSERT INTO import_catalog_match(user_id,kind,source_key,target_id) VALUES(1,'vendor','test-match',100)",[]).unwrap();
    let asset=serde_json::json!({"sha256":"","name":"datasheet.pdf","url":"https://example.com/data.pdf","description":"Pending document"}).to_string();
    c.execute("INSERT INTO import_pending_asset(user_id,item_id,kind,asset,source_key,reason) VALUES(1,100,'file',?1,'test-source','download')",[&asset]).unwrap();
    let mut out=Cursor::new(Vec::new());
    create(&c,None,serde_json::json!({}),archive_options(false),&mut out).unwrap();
    c.execute_batch("DELETE FROM import_pending_asset; DELETE FROM import_catalog_match;").unwrap();
    restore(&mut c,None,Cursor::new(out.get_ref()),1,false).unwrap();
    assert_eq!(c.query_row("SELECT target_id FROM import_catalog_match WHERE user_id=1",[],|r|r.get::<_,i64>(0)).unwrap(),100);
    assert_eq!(c.query_row("SELECT asset FROM import_pending_asset WHERE item_id=100",[],|r|r.get::<_,String>(0)).unwrap(),asset);
    let old=new_db();
    old.execute_batch("DROP TABLE item_favorite; ALTER TABLE option DROP COLUMN show_favorites; ALTER TABLE label_list_m2m_item DROP COLUMN copies; ALTER TABLE label_list_m2m_store DROP COLUMN copies; DROP TABLE import_pending_asset; DROP TABLE import_catalog_match; DELETE FROM migrations WHERE version>=24; INSERT INTO item(id,user_id,title,quantity) VALUES(100,1,'Old archive',7);").unwrap();
    let mut older=Cursor::new(Vec::new());
    create(&old,None,serde_json::json!({}),archive_options(false),&mut older).unwrap();
    restore(&mut c,None,Cursor::new(older.get_ref()),1,false).unwrap();
    assert_eq!(c.query_row("SELECT count(*) FROM import_pending_asset",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    assert_eq!(c.query_row("SELECT count(*) FROM import_catalog_match",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    assert_eq!(c.query_row("SELECT quantity FROM item WHERE id=100",[],|r|r.get::<_,i64>(0)).unwrap(),7);
}

#[test]
fn old_label_backup_without_border_setting_is_compatible(){
    use std::collections::BTreeSet;
    assert!(compatible_columns("label_preset",BTreeSet::from(["id","title"]),BTreeSet::from(["id","title","show_borders"])));
    assert!(!compatible_columns("label_preset",BTreeSet::from(["id"]),BTreeSet::from(["id","title","show_borders"])));
}

#[test]
fn favorites_backup_roundtrip_and_v29_restore(){
    let mut c=new_db();
    c.execute_batch("INSERT INTO item(id,user_id,title) VALUES(100,1,'First'),(101,1,'Second'); INSERT INTO item_favorite(user_id,item_id,sort_order) VALUES(1,101,0),(1,100,-1); INSERT INTO option(user_id,menu_order,menu_hidden,operation_mode,locale,link_click,remember_operation_mode,theme,accent,show_favorites) VALUES(1,'[]','[]','search','ru','navigate',1,'system','blue',0);").unwrap();
    let mut out=Cursor::new(Vec::new());
    create(&c,None,serde_json::json!({}),archive_options(false),&mut out).unwrap();
    c.execute_batch("DELETE FROM item_favorite; UPDATE option SET show_favorites=1;").unwrap();
    restore(&mut c,None,Cursor::new(out.get_ref()),1,false).unwrap();
    let ids=c.prepare("SELECT item_id FROM item_favorite WHERE user_id=1 ORDER BY sort_order,id").unwrap().query_map([],|r|r.get::<_,i64>(0)).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
    assert_eq!(ids,[100,101]);
    assert!(!c.query_row("SELECT show_favorites FROM option WHERE user_id=1",[],|r|r.get::<_,bool>(0)).unwrap());
    c.execute_batch("DROP TABLE item_favorite; ALTER TABLE option DROP COLUMN show_favorites; DELETE FROM migrations WHERE version=30;").unwrap();
    let mut old=Cursor::new(Vec::new());
    create(&c,None,serde_json::json!({}),archive_options(false),&mut old).unwrap();
    crate::migrations::apply(&mut c).unwrap();
    restore(&mut c,None,Cursor::new(old.get_ref()),1,false).unwrap();
    assert_eq!(c.query_row("SELECT count(*) FROM item_favorite",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    assert!(c.query_row("SELECT show_favorites FROM option WHERE user_id=1",[],|r|r.get::<_,bool>(0)).unwrap());
}
