use super::*;
#[test]
fn svg_validation_and_dedup(){
    let c=crate::tests::fixture();
    let dir=std::env::temp_dir().join(format!("homestore-test-{}",crate::item_write::fresh_code().unwrap()));
    fs::create_dir_all(&dir).unwrap();let root=dir.canonicalize().unwrap();
    let data=br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1 1L15 15"/></svg>"#;
    assert!(inspect(br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#).is_err());
    assert!(inspect(br#"<svg xmlns="http://www.w3.org/2000/svg"><use href="https://example.test/a.svg"/></svg>"#).is_err());
    let a=persist(&c,1,&root,"icon.svg",data,inspect(data).unwrap()).unwrap();
    let id=a["id"].as_i64().unwrap();
    assert!(!visible(&c,2,id).unwrap());
    assert!(attach(&c,2,"item",3,id,None,"test").is_err());
    assert!(attach(&c,1,"item",1,id,Some("Icon".into()),"test").unwrap());
    assert!(!attach(&c,1,"item",1,id,None,"test").unwrap());
    assert_eq!(persist(&c,1,&root,"copy.svg",data,inspect(data).unwrap()).unwrap()["id"],id);
    assert_eq!(media::images(&c,1,"item",1).unwrap().len(),1);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn vendor_logo_read_and_write_scopes(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO vendor(id,user_id,title) VALUES(10,1,'Maker'),(11,2,'Other');INSERT INTO image(id,path,sha256,mime,width,height) VALUES(50,'images/src/logo.png','logo','image/png',80,40);INSERT INTO rust_image_upload(user_id,image_id) VALUES(1,50);").unwrap();
    let v=set_logo(&c,1,10,Some(50),"test").unwrap();
    assert_eq!(v["data"]["logo_url"],"/files/images/src/logo.png");
    assert_eq!(v["data"]["logo_thumbs"]["cover"],40);
    c.execute("DELETE FROM rust_image_upload",[]).unwrap();
    assert!(read_visible(&c,1,50).unwrap());assert!(!read_visible(&c,2,50).unwrap());
    assert!(set_logo(&c,2,10,None,"test").is_err());
    assert!(set_logo(&c,2,11,Some(50),"test").is_err());
    assert_eq!(set_logo(&c,1,10,None,"test").unwrap()["data"]["logo_id"],Value::Null);
}
