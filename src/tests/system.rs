use super::*;
#[test]
fn archive_names_are_strict(){
    assert!(valid_name("homestore-20261211T034300Z-019abcd0-1234-7000-8000-0123456789ab.zip"));
    assert!(!valid_name("../homestore-20261211T034300Z-019abcd0-1234-7000-8000-0123456789ab.zip"));
    assert!(!valid_name("homestore-20261211T034300Z-019abcd0-1234-7000-8000-0123456789ab.zip.exe"));
}
#[test]
fn merge_config_preserves_secrets(){
    let mut c=defaults(8082);overlay(&mut c,json!({"database":{"postgres":{"password":"secret"}},"backup":{"path":"archives"}}));
    assert_eq!(c["database"]["postgres"]["password"],"secret");assert_eq!(c["backup"]["include_config"],true);
    let opt=options(&c["backup"]).unwrap();assert!(!opt.include_db_credentials);
}

#[test]
fn legacy_port_and_explicit_configuration(){
    let dir=std::env::temp_dir().join(format!("homestore-settings-{}",item_write::fresh_code().unwrap()));
    fs::create_dir_all(&dir).unwrap();let path=dir.join("config.json");
    assert_eq!(configured_port(&path,Some("127.0.0.1:8081")).unwrap(),8082);
    assert_eq!(configured_port(&path,Some("127.0.0.1:9000")).unwrap(),9000);
    fs::write(port_marker(&path),b"8081").unwrap();
    assert_eq!(configured_port(&path,Some("127.0.0.1:8081")).unwrap(),8081);
    assert!(local_port(&json!("0.0.0.0:8082")).is_err());
    assert_eq!(local_port(&json!("127.0.0.1:9000")).unwrap(),9000);
    fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn http_local_backup_roundtrip_and_confirmation(){
    use crate::{router,App};
    use tower::ServiceExt;
    use axum::{body::{Body,to_bytes},http::Request};
    let dir=std::env::temp_dir().join(format!("homestore-http-backup-{}",item_write::fresh_code().unwrap()));
    fs::create_dir_all(dir.join("data/files")).unwrap();
    let path=dir.join("data/database.sqlite");let config=dir.join("config.json");
    fs::write(&config,serde_json::to_vec(&defaults(8082)).unwrap()).unwrap();
    let mut db=crate::open_db(&path).unwrap();crate::migrations::apply(&mut db).unwrap();crate::image_write::init(&db).unwrap();crate::migrations::seed_local(&mut db).unwrap();
    db.execute("INSERT INTO item(user_id,title,quantity) VALUES(1,'Original',2)",[]).unwrap();
    db.execute("INSERT INTO \"user\"(id,name,email) VALUES(2,'Other','other@example.test')",[]).unwrap();
    let root=dir.join("data/files").canonicalize().unwrap();
    let runtime=Runtime::new(&config,&path,1,1,8082,Some(root.clone())).unwrap();
    let mut state=App{db:Arc::new(Mutex::new(db)),owner:1,port:8082,frontend:None,image_root:Some(root),request_token:None,login_limit:Default::default()};
    let app=router(state.clone()).layer(Extension(runtime.clone()));
    async fn req(app:&axum::Router,method:&str,url:&str,b:Body)->(u16,Vec<u8>){
        let res=app.clone().oneshot(Request::builder().method(method).uri(url).header("host","127.0.0.1:8082").header("content-type",if url.contains("restore"){"application/zip"}else{"application/json"}).body(b).unwrap()).await.unwrap();
        (res.status().as_u16(),to_bytes(res.into_body(),8*1024*1024).await.unwrap().to_vec())
    }
    let (status,body)=req(&app,"PUT","/api/system/settings",Body::from(r#"{"console_colors":false}"#)).await;
    assert_eq!(status,200,"{}",String::from_utf8_lossy(&body));
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["config"]["console_colors"],false);
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).unwrap()["console_colors"],false);
    assert_eq!(req(&app,"PUT","/api/system/settings",Body::from(r#"{"console_colors":"false"}"#)).await.0,422);
    assert_eq!(req(&app,"PUT","/api/system/settings",Body::from(r#"{"console_colors":true}"#)).await.0,200);
    let (status,v)=req(&app,"POST","/api/system/backups",Body::from(json!({"include_images":true,"include_config":true,"include_db_credentials":false,"include_s3_credentials":false}).to_string())).await;
    assert_eq!(status,200,"{}",String::from_utf8_lossy(&v));
    let v:Value=serde_json::from_slice(&v).unwrap();let name=v["name"].as_str().unwrap();
    let(status,bytes)=req(&app,"GET",&format!("/api/system/backups/{name}"),Body::empty()).await;
    assert_eq!(status,200);assert!(bytes.starts_with(b"PK"));
    state.db.lock().unwrap().execute("UPDATE item SET title='Changed'",[]).unwrap();
    assert_eq!(req(&app,"POST","/api/system/backups/restore",Body::from(bytes.clone())).await.0,422);
    state.owner=2;let other=router(state.clone()).layer(Extension(runtime));
    assert_eq!(req(&other,"GET","/api/system/backups",Body::empty()).await.0,403);
    let(status,b)=req(&app,"POST","/api/system/backups/restore?confirm=replace&restore_config=true",Body::from(bytes)).await;
    assert_eq!(status,200,"{}",String::from_utf8_lossy(&b));
    let v:Value=serde_json::from_slice(&b).unwrap();assert_eq!(v["data_restored"],true);assert_eq!(v["config_restored"],true);
    assert_eq!(state.db.lock().unwrap().query_row("SELECT title FROM item",[],|row|row.get::<_,String>(0)).unwrap(),"Original");
    drop(other);drop(app);drop(state);fs::remove_dir_all(dir).unwrap();
}
