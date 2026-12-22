use super::*;
pub(crate) fn fixture() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch(r#"
    CREATE TABLE item(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,title_print TEXT,store_id INTEGER,category_id INTEGER,vendor_id INTEGER,quantity INTEGER,release_code_on_writeoff INTEGER DEFAULT 0,partial_writeoff INTEGER DEFAULT 0,created_at TEXT,updated_at TEXT,deleted_at TEXT);
    CREATE TABLE store(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,title_print TEXT,parent_id INTEGER,warehouse_id INTEGER,warehouse_root_id INTEGER,created_at TEXT,updated_at TEXT,deleted_at TEXT);
    CREATE TABLE category(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,parent_id INTEGER,created_at TEXT,updated_at TEXT,deleted_at TEXT);
    CREATE TABLE vendor(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,description TEXT,logo_id INTEGER,created_at TEXT,updated_at TEXT,deleted_at TEXT);
    CREATE TABLE access_grant(id INTEGER PRIMARY KEY,owner_id INTEGER,user_id INTEGER,entity_type TEXT,entity_id INTEGER,rights TEXT,created_at TEXT,updated_at TEXT,parent_grant_id INTEGER REFERENCES access_grant(id) ON DELETE CASCADE,UNIQUE(owner_id,entity_type,entity_id,user_id));
    CREATE TABLE warehouse(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,created_at TEXT,updated_at TEXT,deleted_at TEXT);
    CREATE TABLE "user"(id INTEGER PRIMARY KEY,name TEXT,email TEXT,password TEXT,avatar_id INTEGER,created_at TEXT,updated_at TEXT,deleted_at TEXT,blocked_at TEXT);
    INSERT INTO "user"(id,name,email,password) VALUES(1,'Test','test@example.test','$2y$04$R7tl8Bm0T7a9qz18QX3OWOXFrM1bR37SAF2pAmL4ZZSksFrk.Tfk2'),(2,'Other','other@example.test',NULL);
    CREATE TABLE user_token(id INTEGER PRIMARY KEY,user_id INTEGER,name TEXT,token TEXT UNIQUE,expires_at TEXT,revoked_at TEXT,created_at TEXT,updated_at TEXT);
    CREATE TABLE audit_log(id INTEGER PRIMARY KEY,actor_id INTEGER,owner_id INTEGER,target_user_id INTEGER,unit_id INTEGER,vendor_id INTEGER,property_group_id INTEGER,item_id INTEGER,category_id INTEGER,dictionary_id INTEGER,warehouse_id INTEGER,store_id INTEGER,property_id INTEGER,dictionary_value_id INTEGER,label_list_id INTEGER,label_preset_id INTEGER,access_grant_id INTEGER,action TEXT,payload TEXT,client_ip TEXT,user_agent TEXT,created_at TEXT);
    CREATE TABLE code(id INTEGER PRIMARY KEY,code TEXT,user_id INTEGER,item_id INTEGER,store_id INTEGER,label_list_id INTEGER,sort INTEGER DEFAULT 0,created_at TEXT,updated_at TEXT);
    CREATE TABLE thumbnail(id INTEGER PRIMARY KEY,key TEXT UNIQUE,width INTEGER,height INTEGER,crop TEXT,format TEXT);
    INSERT INTO thumbnail(key,width,height,crop,format) VALUES('22x22_cover',22,22,'cover','avif'),('38x38_contain',38,38,'contain','avif');
    CREATE TABLE image(id INTEGER PRIMARY KEY,path TEXT,sha256 TEXT UNIQUE,mime TEXT,width INTEGER,height INTEGER,original_name TEXT,size INTEGER,created_at TEXT,updated_at TEXT);
    CREATE TABLE image_m2m_item(id INTEGER PRIMARY KEY,image_id INTEGER,item_id INTEGER,alt TEXT,weight INTEGER,created_at TEXT,updated_at TEXT);
    CREATE TABLE image_m2m_store(id INTEGER PRIMARY KEY,image_id INTEGER,store_id INTEGER,alt TEXT,weight INTEGER,created_at TEXT,updated_at TEXT);
    CREATE TABLE image_m2m_category(id INTEGER PRIMARY KEY,image_id INTEGER,category_id INTEGER,alt TEXT,weight INTEGER,created_at TEXT,updated_at TEXT);
    CREATE TABLE image_m2m_warehouse(id INTEGER PRIMARY KEY,image_id INTEGER,warehouse_id INTEGER,alt TEXT,weight INTEGER,created_at TEXT,updated_at TEXT);
    CREATE TABLE unit(id INTEGER PRIMARY KEY,user_id INTEGER,title_short TEXT,title_full TEXT,created_at TEXT,updated_at TEXT,deleted_at TEXT);
    CREATE TABLE property_group(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,created_at TEXT,updated_at TEXT,deleted_at TEXT);
    CREATE TABLE dictionary(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,created_at TEXT,updated_at TEXT,deleted_at TEXT);
    CREATE TABLE dictionary_value(id INTEGER PRIMARY KEY,dictionary_id INTEGER,title TEXT,created_at TEXT,updated_at TEXT,deleted_at TEXT);
    CREATE TABLE property(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,type TEXT,group_id INTEGER,unit_id INTEGER,dictionary_id INTEGER,created_at TEXT,updated_at TEXT,deleted_at TEXT);
    CREATE TABLE item_property(id INTEGER PRIMARY KEY,item_id INTEGER,property_id INTEGER,value TEXT,dictionary_value_id INTEGER,sort INTEGER DEFAULT 0,created_at TEXT,updated_at TEXT);
    CREATE TABLE item_partial_property(item_id INTEGER,property_id INTEGER,step REAL,is_full_reason INTEGER,sort INTEGER,created_at TEXT,updated_at TEXT,UNIQUE(item_id,property_id));
    CREATE TABLE item_partial_remaining(item_id INTEGER,property_id INTEGER,remaining REAL,created_at TEXT,updated_at TEXT,UNIQUE(item_id,property_id));
    CREATE TABLE stock_operation(id INTEGER PRIMARY KEY,user_id INTEGER,direction TEXT,comment TEXT,created_at TEXT,updated_at TEXT,reversed_at TEXT,reversed_operation_id INTEGER);
    CREATE TABLE stock_operation_item(id INTEGER PRIMARY KEY,operation_id INTEGER,item_id INTEGER,owner_id INTEGER,item_title TEXT,quantity INTEGER,before INTEGER,after INTEGER,released_code_id INTEGER,property_id INTEGER,property_title TEXT,amount REAL,property_before REAL,property_after REAL,created_at TEXT,updated_at TEXT,source_row_id INTEGER,reversed_quantity INTEGER NOT NULL DEFAULT 0,reversed_amount REAL NOT NULL DEFAULT 0);
    CREATE TABLE option(user_id INTEGER UNIQUE,menu_order TEXT,menu_hidden TEXT,operation_mode TEXT,locale TEXT,link_click TEXT,remember_operation_mode INTEGER,theme TEXT,accent TEXT,created_at TEXT,updated_at TEXT);
    CREATE TABLE font(id INTEGER PRIMARY KEY,name TEXT,key TEXT);
    INSERT INTO font VALUES(1,'Roboto Condensed Bold','robotocondensedb');
    CREATE TABLE label_preset(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,is_system INTEGER DEFAULT 0,barcode_position TEXT,show_text INTEGER DEFAULT 1,show_borders INTEGER DEFAULT 1,font_id INTEGER,created_at TEXT,updated_at TEXT,deleted_at TEXT,page_width REAL DEFAULT 210,page_height REAL DEFAULT 297,page_margin_top REAL DEFAULT 10,page_margin_right REAL DEFAULT 10,page_margin_bottom REAL DEFAULT 10,page_margin_left REAL DEFAULT 10,cell_width REAL DEFAULT 78,cell_height REAL DEFAULT 23,cell_pad_top REAL DEFAULT 3,cell_pad_right REAL DEFAULT 5,cell_pad_bottom REAL DEFAULT 5,cell_pad_left REAL DEFAULT 5,barcode_text_gap REAL DEFAULT 2,barcode_size REAL DEFAULT 13,font_size_min REAL DEFAULT 5,font_size_max REAL DEFAULT 24,font_size_step REAL DEFAULT 0.5,line_height_factor REAL DEFAULT 1.25);
    INSERT INTO label_preset(id,title,is_system,barcode_position,font_id) VALUES(1,'System',1,'left',1);
    CREATE TABLE label_list(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,label_preset_id INTEGER,print_all_codes INTEGER DEFAULT 0,created_at TEXT,updated_at TEXT,deleted_at TEXT);
    CREATE TABLE label_list_m2m_item(label_list_id INTEGER,item_id INTEGER,created_at TEXT,updated_at TEXT,copies INTEGER NOT NULL DEFAULT 1,UNIQUE(label_list_id,item_id));
    CREATE TABLE label_list_m2m_store(label_list_id INTEGER,store_id INTEGER,created_at TEXT,updated_at TEXT,copies INTEGER NOT NULL DEFAULT 1,UNIQUE(label_list_id,store_id));
    INSERT INTO store(id,user_id,title) VALUES(1,1,'Полка');
    INSERT INTO property(id,user_id,title,type) VALUES(1,1,'Объём','float');
    INSERT INTO item_property(id,item_id,property_id,value) VALUES(1,1,1,'10');
    INSERT INTO item_partial_property(item_id,property_id,step,is_full_reason,sort) VALUES(1,1,1.0,1,0);
    INSERT INTO item_partial_remaining(item_id,property_id,remaining) VALUES(1,1,3.0);
    INSERT INTO stock_operation(id,direction,created_at) VALUES(1,'replenish','2026-01-01');
    INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after) VALUES(1,1,1,'Болт М6',12,0,12);
    INSERT INTO item(id,user_id,title,store_id,quantity,deleted_at) VALUES
      (1,1,'Болт М6',1,12,NULL),(2,1,'Гайка',1,5,NULL),
      (3,2,'Private',NULL,2,NULL),(4,1,'Deleted',NULL,1,'2026-01-01');
    INSERT INTO code(id,code,user_id,item_id,store_id) VALUES
      (1,'0123456789012',1,1,NULL),(2,'0123456789012',1,1,NULL),
      (3,'duplicate',1,1,NULL),(4,'duplicate',1,2,NULL),
      (5,'private00',2,3,NULL),(6,'deleted00',1,4,NULL),
      (7,'abcdef12-3456-7890-abcd-ef1234567890',1,1,NULL),
      (8,'store000',1,NULL,1),(9,'blank000',1,NULL,NULL);
    "#).unwrap();
    crate::image_write::init(&c).unwrap();
    c.execute_batch(include_str!("../../migrations/sqlite/023.sql")).unwrap();
    c.execute_batch(include_str!("../../migrations/sqlite/024.sql")).unwrap();
    c.execute_batch(include_str!("../../migrations/sqlite/025.sql")).unwrap();
    c.execute_batch(include_str!("../../migrations/sqlite/027.sql")).unwrap();
    c.execute_batch(include_str!("../../migrations/sqlite/030.sql")).unwrap();
    c
}
#[test]
fn scan_preserves_zeros_and_deduplicates() {
    let c=fixture();
    let result=lookup(&c,1," 0123456789012\r\n").unwrap();
    assert_eq!(result["data"]["payload"]["id"],1);
    assert_eq!(result["data"]["payload"]["quantity"],12);
    assert_eq!(result["data"]["payload"]["store_title"],"Полка");
    assert_eq!(result["data"]["payload"]["partial"][0]["total"],113.0);
}
#[test]
fn ambiguity_uuid_storage_and_blank() {
    let c=fixture();
    assert_eq!(lookup(&c,1,"duplicate").unwrap()["matches"].as_array().unwrap().len(),2);
    assert_eq!(lookup(&c,1,"duplicate").unwrap()["matches"][0]["payload"]["id"],1);
    assert_eq!(lookup(&c,1,"ABCDEF1234567890ABCDEF1234567890").unwrap()["data"]["payload"]["id"],1);
    assert_eq!(lookup(&c,1,"store000").unwrap()["data"]["type"],"store");
    assert_eq!(lookup(&c,1,"blank000").unwrap()["blank"],true);
}
#[test]
fn missing_deleted_private_and_injection() {
    let c=fixture();
    for code in ["private00","deleted00","unknown00","' OR 1=1 --"] {
        assert!(matches!(lookup(&c,1,code),Err(ApiError::Missing)));
    }
    assert!(matches!(lookup(&c,1,"123"),Err(ApiError::Bad(_))));
    assert!(matches!(item_detail(&c,1,3),Err(ApiError::Missing)));
}
#[tokio::test]
async fn http_contract() {
    use tower::ServiceExt;
    use axum::{body::{Body,to_bytes},http::Request};
    let app=router(App{db:Arc::new(Mutex::new(fixture())),owner:1,port:8082,frontend:None,image_root:None,request_token:None,login_limit:Default::default()});
    for (method,path,status) in [
        ("GET","/api/code/search?q=0123456789012",200),
        ("GET","/api/code",200),
        ("GET","/api/code/uuid",200),
        ("GET","/api/image/22x22_cover/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",307),
        ("GET","/api/system/session",200),
        ("GET","/api/version",200),
        ("GET","/api/store/all",200),
        ("GET","/api/item/1",200),
        ("GET","/api/category/all",200),
        ("GET","/api/property/all",200),
        ("GET","/api/unknown",501),
        ("POST","/api/operation",415),
        ("PUT","/api/item/1",415),
        ("GET","/scanner",200),
    ] {
        let r=app.clone().oneshot(Request::builder().method(method).uri(path).header("host","127.0.0.1:8082").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(r.status().as_u16(),status,"{method} {path}");
        if path=="/api/code"||path=="/api/code/uuid"{
            let b=to_bytes(r.into_body(),1024).await.unwrap();
            let code=std::str::from_utf8(&b).unwrap();
            assert_eq!(code.len(),36);assert_eq!(&code[14..15],"7");
        }else if path=="/api/version"{
            let b=to_bytes(r.into_body(),1024).await.unwrap();
            let v:Value=serde_json::from_slice(&b).unwrap();
            assert_eq!(v["version"],env!("HOMESTORE_VERSION"));assert_eq!(v["commit"],env!("HOMESTORE_COMMIT"));
        }else if path=="/api/code/search?q=0123456789012"{
            let b=to_bytes(r.into_body(),1024*1024).await.unwrap();
            let v:Value=serde_json::from_slice(&b).unwrap();
            assert_eq!(v["data"]["payload"]["id"],1);
        }
    }
    let r=app.oneshot(Request::builder().uri("/api/item/1").header("host","evil.example").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(),StatusCode::FORBIDDEN);
}
#[tokio::test]
async fn external_link_navigation_but_not_cross_origin_api() {
    use tower::ServiceExt;
    use axum::{body::Body,http::Request};
    let app=router(App{db:Arc::new(Mutex::new(fixture())),owner:1,port:8082,frontend:None,image_root:None,request_token:None,login_limit:Default::default()});
    for (method,path,mode,dest,status) in [
        ("GET","/","navigate","document",200),
        ("GET","/scanner","navigate","document",200),
        ("GET","/","no-cors","iframe",403),
        ("GET","/","cors","empty",200),
        ("HEAD","/","navigate","document",200),
        ("GET","/api/item/1","navigate","document",403),
        ("GET","/api/item/1","cors","empty",403),
        ("POST","/","navigate","document",403),
        ("GET","/files/images/src/example.png","no-cors","image",403),
    ] {
        let r=app.clone().oneshot(Request::builder().method(method).uri(path)
            .header("host","127.0.0.1:8082").header("sec-fetch-site","cross-site")
            .header("sec-fetch-mode",mode).header("sec-fetch-dest",dest)
            .body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(r.status().as_u16(),status,"{method} {path} {mode} {dest}");
    }
    let r=app.oneshot(Request::builder().uri("/")
        .header("host","127.0.0.1:8082").header("sec-fetch-site","cross-site")
        .header("sec-fetch-mode","navigate").header("sec-fetch-dest","document")
        .header("origin","https://example.com").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(),StatusCode::OK);
}
#[tokio::test]
async fn frontend_reload_and_deep_links() {
    use tower::ServiceExt;
    use axum::{body::Body,http::Request};
    let dir=std::env::temp_dir().join(format!("homestore-ui-{}",crate::item_write::fresh_code().unwrap()));
    fs::create_dir_all(dir.join("_nuxt")).unwrap();
    fs::write(dir.join("index.html"),"<html>HomeStore</html>").unwrap();
    fs::write(dir.join("_nuxt/app.js"),"console.log('test')").unwrap();
    let app=router(App{db:Arc::new(Mutex::new(fixture())),owner:1,port:8082,frontend:Some(dir.canonicalize().unwrap()),image_root:None,request_token:None,login_limit:Default::default()});
    for (method,path,site,status) in [
        ("GET","/","cross-site",200),
        ("GET","/items/1","cross-site",200),
        ("GET","/items/1?tab=images","cross-site",200),
        ("GET","/items/1?tab=images","same-site",200),
        ("GET","/categories","same-site",200),
        ("GET","/_nuxt/app.js","cross-site",200),
        ("GET","/api/item/1","cross-site",403),
        ("GET","/api/item/1","same-origin",200),
        ("POST","/api/item","cross-site",403),
    ] {
        let r=app.clone().oneshot(Request::builder().method(method).uri(path)
            .header("host","127.0.0.1:8082").header("sec-fetch-site",site)
            .body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(r.status().as_u16(),status,"{method} {path} {site}");
    }
    fs::remove_dir_all(dir).unwrap();
}
#[tokio::test]
async fn http_item_lifecycle_and_owner_guard() {
    use tower::ServiceExt;
    use axum::{body::{Body,to_bytes},http::Request};
    let db=Arc::new(Mutex::new(fixture()));
    let mut state=App{db:db.clone(),owner:1,port:8082,frontend:None,image_root:None,request_token:None,login_limit:Default::default()};
    async fn request(app:&Router,method:&str,path:&str,body:Value)->(u16,Value){
        let response=app.clone().oneshot(Request::builder().method(method).uri(path)
            .header("host","127.0.0.1:8082").header("content-type","application/json")
            .body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let status=response.status().as_u16();
        let bytes=to_bytes(response.into_body(),1024*1024).await.unwrap();
        (status,serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
    let input=json!({"title":"Тестовый товар","quantity":3,"codes":["http-test-001"],"properties":[],"partial_properties":[],"images":[]});
    let app=router(state.clone());
    let(status,v)=request(&app,"POST","/api/item",input).await;
    assert_eq!(status,201,"{v}");
    let id=v["data"]["payload"]["id"].as_i64().unwrap();
    let path=format!("/api/item/{id}");
    let(status,v)=request(&app,"GET",&path,Value::Null).await;
    assert_eq!(status,200);assert_eq!(v["data"]["can_edit"],true);assert_eq!(v["data"]["can_delete"],true);
    let(status,v)=request(&app,"PUT",&path,json!({"title":"Изменённый товар","quantity":5})).await;
    assert_eq!(status,200,"{v}");assert_eq!(v["data"]["payload"]["quantity"],5);
    let(status,v)=request(&app,"GET","/api/code/search?q=http-test-001",Value::Null).await;
    assert_eq!(status,200);assert_eq!(v["data"]["payload"]["title"],"Изменённый товар");
    state.owner=2;
    let(status,_)=request(&router(state),"DELETE",&path,Value::Null).await;
    assert_eq!(status,404);
    let(status,_)=request(&app,"DELETE",&path,Value::Null).await;
    assert_eq!(status,204);
    let(status,_)=request(&app,"GET",&path,Value::Null).await;
    assert_eq!(status,404);
    let(status,_)=request(&app,"GET","/api/code/search?q=http-test-001",Value::Null).await;
    assert_eq!(status,404);
}
#[test]
fn cli_has_no_readonly_mode() {
    assert!(Args::try_parse_from(["homestore"]).is_ok());
    assert!(Args::try_parse_from(["homestore","--write"]).is_ok());
    assert!(Args::try_parse_from(["homestore","--read-only"]).is_err());
}
#[test]
fn detail_list_and_cyrillic_search() {
    let c=fixture();
    assert_eq!(item_detail(&c,1,1).unwrap()["data"]["codes"].as_array().unwrap().len(),4);
    assert_eq!(items(&c,1,1,1,(None,None,None)).unwrap()["meta"]["total"],2);
    assert_eq!(search(&c,1,"БОЛТ").unwrap()["data"][0]["payload"]["id"],1);
    assert_eq!(search(&c,1,"ПОЛКА").unwrap()["data"][0]["type"],"store");
}

#[tokio::test]
async fn lan_guard_allows_only_configured_host_and_same_origin(){
    use tower::ServiceExt;
    use axum::{body::Body,http::Request};
    let ip="192.168.1.10".parse().unwrap();
    for owner in [0,1]{
    let app=router_network(App{db:Arc::new(Mutex::new(fixture())),owner,port:8082,frontend:None,image_root:None,request_token:None,login_limit:Default::default()},Some(ip));
    let allowed=if owner==0{401}else{200};
    for(host,origin,status) in [
        ("192.168.1.10:8082","http://192.168.1.10:8082",allowed),
        ("192.168.1.11:8082","http://192.168.1.11:8082",403),
        ("evil.example:8082","http://evil.example:8082",403),
        ("192.168.1.10:8082","http://evil.example",403),
        ("127.0.0.1:8082","http://127.0.0.1:8082",allowed),
    ]{
        let res=app.clone().oneshot(Request::builder().uri("/api/item/1").header("host",host).header("origin",origin).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status().as_u16(),status,"{host} {origin} owner={owner}");
    }
    }
}

#[tokio::test]
async fn index_page_sizes_are_consistent(){
    use tower::ServiceExt;
    use axum::{body::{Body,to_bytes},http::Request};
    let app=router(App{db:Arc::new(Mutex::new(fixture())),owner:1,port:8082,frontend:None,image_root:None,request_token:None,login_limit:Default::default()});
    for endpoint in ["/api/item","/api/category","/api/warehouse","/api/vendor","/api/property","/api/unit","/api/dictionary","/api/label-list","/api/label-preset","/api/user","/api/trash/item","/api/code/conflicts","/api/audit-log","/api/stock-operation","/api/access/history","/api/label-list/shared"]{
        for size in [None,Some(5),Some(25),Some(100)]{
            let path=if let Some(n)=size{format!("{endpoint}?page=1&per_page={n}")}else{endpoint.to_owned()};
            let r=app.clone().oneshot(Request::builder().uri(&path).header("host","127.0.0.1:8082").body(Body::empty()).unwrap()).await.unwrap();
            let status=r.status();let b=to_bytes(r.into_body(),1024*1024).await.unwrap();
            assert_eq!(status,StatusCode::OK,"{path}: {}",String::from_utf8_lossy(&b));
            let v:Value=serde_json::from_slice(&b).unwrap();
            let expected=size.unwrap_or(10);
            assert_eq!(v["meta"]["per_page"],expected,"{path}");
            assert!(v["data"].as_array().unwrap().len()<=expected as usize,"{path}");
        }
    }
}

#[tokio::test]
async fn item_files_http_contract(){
    use tower::ServiceExt;
    use axum::{body::{Body,to_bytes},http::Request};
    async fn request(app:&Router,method:&str,path:&str,ct:&str,body:Vec<u8>)->(u16,Vec<u8>){
        let res=app.clone().oneshot(Request::builder().method(method).uri(path)
            .header("host","127.0.0.1:8082").header("content-type",ct).body(Body::from(body)).unwrap()).await.unwrap();
        let status=res.status().as_u16();
        (status,to_bytes(res.into_body(),1024*1024).await.unwrap().to_vec())
    }
    let dir=std::env::temp_dir().join(format!("homestore-http-files-{}",crate::item_write::fresh_code().unwrap()));
    std::fs::create_dir_all(&dir).unwrap();
    let db=Arc::new(Mutex::new(fixture()));
    let mut state=App{db:db.clone(),owner:1,port:8082,frontend:None,image_root:Some(dir.canonicalize().unwrap()),request_token:None,login_limit:Default::default()};
    let app=router(state.clone());
    let ct="multipart/form-data; boundary=hs-file-test";
    let pdf=b"%PDF-1.4 fixture data";
    let body=format!("--hs-file-test\r\nContent-Disposition: form-data; name=\"item\"\r\n\r\n{}\r\n--hs-file-test\r\nContent-Disposition: form-data; name=\"file\"; filename=\"datasheet.pdf\"\r\nContent-Type: application/pdf\r\n\r\n{}\r\n--hs-file-test--\r\n",json!({"title":"Datasheet test","quantity":1}),std::str::from_utf8(pdf).unwrap());
    let (status,b)=request(&app,"POST","/api/item/with-files",ct,body.into_bytes()).await;
    assert_eq!(status,201,"{}",String::from_utf8_lossy(&b));
    let created:Value=serde_json::from_slice(&b).unwrap();
    let item=created["data"]["payload"]["id"].as_i64().unwrap();
    let list=format!("/api/item/{item}/files");
    let (status,b)=request(&app,"GET",&list,"application/json",Vec::new()).await;
    assert_eq!(status,200);
    let v:Value=serde_json::from_slice(&b).unwrap();
    assert_eq!(v["data"].as_array().unwrap().len(),1);
    let id=v["data"][0]["id"].as_i64().unwrap();
    assert_eq!(v["data"][0]["original_name"],"datasheet.pdf");
    let file=format!("{list}/{id}");
    let (status,b)=request(&app,"GET",&file,"application/json",Vec::new()).await;
    assert_eq!(status,200);assert_eq!(b,pdf);
    let (status,b)=request(&app,"PATCH",&file,"application/json",json!({"description":"Test datasheet"}).to_string().into_bytes()).await;
    assert_eq!(status,200);assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["data"]["description"],"Test datasheet");
    state.owner=2;
    let (status,_)=request(&router(state),"GET",&file,"application/json",Vec::new()).await;
    assert_eq!(status,404);
    let (status,b)=request(&app,"POST","/api/item","application/json",json!({"title":"Copy with files","copy_files_from":item}).to_string().into_bytes()).await;
    assert_eq!(status,201,"{}",String::from_utf8_lossy(&b));
    let copy=serde_json::from_slice::<Value>(&b).unwrap()["data"]["payload"]["id"].as_i64().unwrap();
    let (status,_)=request(&app,"DELETE",&file,"application/json",Vec::new()).await;
    assert_eq!(status,204);
    let (status,b)=request(&app,"GET",&format!("/api/item/{copy}/files"),"application/json",Vec::new()).await;
    assert_eq!(status,200);assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["data"][0]["description"],"Test datasheet");
    std::fs::remove_dir_all(dir).unwrap();
}
