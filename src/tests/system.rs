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
    for address in ["8.8.8.8","127.0.0.1"]{
        assert_eq!(req(&app,"PUT","/api/system/settings",Body::from(json!({"lan_ip":address}).to_string())).await.0,422);
    }
    assert!(serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).unwrap()["lan_ip"].is_null());
    let saved=serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).unwrap();
    let (restored,_)=restored_preferences(&runtime,&saved,json!({"version":1,"lan_ip":"192.168.1.10","listen":"0.0.0.0:9000"})).unwrap();
    assert!(restored["lan_ip"].is_null());
    assert_eq!(restored["listen"],"127.0.0.1:9000");
    assert_eq!(req(&app,"PUT","/api/system/settings",Body::from(r#"{"console_colors":true}"#)).await.0,200);
    let profile=json!({"id":"a","name":"Archive","endpoint":"https://storage.example.test","region":"us-east-1","bucket":"homestore-backups","path_style":true,"access_key":"EXAMPLEKEY","secret_key":"example-secret"});
    let(status,b)=req(&app,"PUT","/api/system/settings",Body::from(json!({"s3":[profile]}).to_string())).await;
    assert_eq!(status,200,"{}",String::from_utf8_lossy(&b));
    let exposed:Value=serde_json::from_slice(&b).unwrap();
    assert_eq!(exposed["config"]["s3"][0]["access_key"],"");
    assert_eq!(exposed["config"]["s3"][0]["secret_key"],"");
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).unwrap()["s3"][0]["secret_key"],"example-secret");
    let mut edited=exposed["config"]["s3"].clone();edited[0]["name"]=json!("Renamed");
    assert_eq!(req(&app,"PUT","/api/system/settings",Body::from(json!({"s3":edited}).to_string())).await.0,200);
    edited[0]["endpoint"]=json!("https://other.example.test");
    assert_eq!(req(&app,"PUT","/api/system/settings",Body::from(json!({"s3":edited}).to_string())).await.0,422);
    assert_eq!(req(&app,"PUT","/api/system/settings",Body::from(json!({"backup":{"type":"s3","s3_id":"missing"}}).to_string())).await.0,422);
    let pg=json!({"host":"db.example.test","port":5432,"database":"home","user":"home","password":"pg-example-secret","ssl_mode":"require"});
    let(status,b)=req(&app,"POST","/api/system/postgres/profile",Body::from(pg.to_string())).await;
    assert_eq!(status,200,"{}",String::from_utf8_lossy(&b));
    let exposed:Value=serde_json::from_slice(&b).unwrap();
    assert_eq!(exposed["active_driver"],"sqlite");
    assert_eq!(exposed["config"]["database"]["driver"],"sqlite");
    assert_eq!(exposed["config"]["database"]["postgres"]["password"],"");
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).unwrap()["database"]["postgres"]["password"],"pg-example-secret");
    let mut candidate=exposed["config"]["database"]["postgres"].clone();candidate["host"]=json!("other.example.test");
    assert_eq!(req(&app,"POST","/api/system/postgres/profile",Body::from(candidate.to_string())).await.0,200);
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).unwrap()["database"]["postgres"]["password"],"");
    assert_eq!(req(&app,"PUT","/api/system/settings",Body::from(json!({"database":{"driver":"postgres"}}).to_string())).await.0,422);
    let(status,b)=req(&app,"POST","/api/system/backups/jobs",Body::from(json!({"include_images":true,"include_config":true,"include_db_credentials":false,"include_s3_credentials":false}).to_string())).await;
    assert_eq!(status,202,"{}",String::from_utf8_lossy(&b));
    let created:Value=serde_json::from_slice(&b).unwrap();let jid=created["id"].as_str().unwrap();
    let mut completed=false;
    for _ in 0..200{
        let(status,b)=req(&app,"GET","/api/system/backups/jobs",Body::empty()).await;
        assert_eq!(status,200,"{}",String::from_utf8_lossy(&b));let list:Value=serde_json::from_slice(&b).unwrap();
        assert_eq!(list[0]["id"],jid);
        if list[0]["status"]=="completed"{assert!(list[0]["name"].is_string());completed=true;break;}
        assert_ne!(list[0]["status"],"failed","{list}");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(completed);assert!(config.with_extension("backup-jobs.json").is_file());
    assert_eq!(req(&app,"POST",&format!("/api/system/backups/jobs/{jid}/cancel"),Body::empty()).await.0,422);
    let (status,v)=req(&app,"POST","/api/system/backups",Body::from(json!({"include_images":true,"include_config":true,"include_db_credentials":false,"include_s3_credentials":false}).to_string())).await;
    assert_eq!(status,200,"{}",String::from_utf8_lossy(&v));
    let v:Value=serde_json::from_slice(&v).unwrap();let name=v["name"].as_str().unwrap();
    let(status,bytes)=req(&app,"GET",&format!("/api/system/backups/{name}"),Body::empty()).await;
    assert_eq!(status,200);assert!(bytes.starts_with(b"PK"));
    state.db.lock().unwrap().execute("UPDATE item SET title='Changed'",[]).unwrap();
    assert_eq!(req(&app,"POST","/api/system/backups/restore",Body::from(bytes.clone())).await.0,422);
    state.owner=2;let other=router(state.clone()).layer(Extension(runtime));
    assert_eq!(req(&other,"GET","/api/system/backups",Body::empty()).await.0,403);
    assert_eq!(req(&other,"GET","/api/system/backups/jobs",Body::empty()).await.0,403);
    let(status,b)=req(&app,"POST","/api/system/backups/restore?confirm=replace&restore_config=true",Body::from(bytes)).await;
    assert_eq!(status,200,"{}",String::from_utf8_lossy(&b));
    let v:Value=serde_json::from_slice(&b).unwrap();assert_eq!(v["data_restored"],true);assert_eq!(v["config_restored"],true);
    assert_eq!(state.db.lock().unwrap().query_row("SELECT title FROM item",[],|row|row.get::<_,String>(0)).unwrap(),"Original");
    drop(other);drop(app);drop(state);fs::remove_dir_all(dir).unwrap();
}

#[test]
fn s3_profile_edits_do_not_reuse_keys_for_another_destination(){
    let original=json!([{"id":"a","name":"Archive","endpoint":"https://storage.example.test:9000","region":"us-east-1",
        "bucket":"homestore-backups","path_style":true,"access_key":"EXAMPLEKEY","secret_key":"example-secret"}]);
    let saved=merge_s3_profiles(&original,&json!([])).unwrap();
    let mut edit=original.clone();
    edit[0]["access_key"]=json!("");edit[0]["secret_key"]=json!("");
    edit[0]["name"]=json!("Renamed");
    let v=merge_s3_profiles(&edit,&saved).unwrap();
    assert_eq!(v[0]["access_key"],"EXAMPLEKEY");assert_eq!(v[0]["secret_key"],"example-secret");
    for (field,value) in [("endpoint",json!("https://other.example.test")),("bucket",json!("other-bucket")),("region",json!("eu-west-1")),("path_style",json!(false)),("access_key",json!("NEWKEY"))]{
        let mut changed=edit.clone();changed[0][field]=value;
        assert!(merge_s3_profiles(&changed,&saved).is_err(),"{field}");
    }
    let mut changed=original.clone();changed[0]["endpoint"]=json!("https://user:pass@storage.example.test");
    assert!(merge_s3_profiles(&changed,&saved).is_err());
    changed[0]["endpoint"]=json!("https://storage.example.test/?a=1");
    assert!(merge_s3_profiles(&changed,&saved).is_err());
    let mut duplicate=original.clone();duplicate.as_array_mut().unwrap().push(original[0].clone());
    assert!(merge_s3_profiles(&duplicate,&saved).is_err());
    assert_eq!(merge_s3_profiles(&json!([]),&saved).unwrap(),json!([]));
}

#[test]
fn lan_addresses_allow_wildcard_and_assigned_interfaces(){
    assert_eq!(lan_address(None).unwrap(),None);
    for ip in ["0.0.0.0","192.168.1.10","10.0.0.5","172.16.0.2"]{assert!(lan_address(Some(ip)).unwrap().is_some());}
    assert_eq!(network_options().as_array().unwrap().last().unwrap(),"0.0.0.0");
    for ip in ["127.0.0.1","8.8.8.8","::1","localhost","224.0.0.1"]{assert!(lan_address(Some(ip)).is_err(),"{ip}");}
}

#[test]
fn single_user_and_lan_preferences_are_independent(){
    let dir=std::env::temp_dir().join(format!("homestore-lan-settings-{}",item_write::fresh_code().unwrap()));
    fs::create_dir_all(dir.join("data/files")).unwrap();
    let config=dir.join("config.json");let db=dir.join("data/database.sqlite");
    fs::write(&config,serde_json::to_vec(&defaults(8082)).unwrap()).unwrap();
    let mut conn=crate::open_db(&db).unwrap();
    crate::migrations::apply(&mut conn).unwrap();
    crate::migrations::seed_local(&mut conn).unwrap();
    assert!(!password_ready(&conn,1).unwrap());
    let mut runtime=Runtime::new(&config,&db,1,1,8082,Some(dir.join("data/files").canonicalize().unwrap())).unwrap();
    // Simulate an already bound private interface, so CI does not depend on
    // a specific LAN address actually being assigned to its host.
    runtime.set_lan(Some("192.168.1.10".parse().unwrap()));
    let response=save_settings_common(&runtime,None,json!({"single_user_mode":true,"lan_ip":"192.168.1.10"})).unwrap();
    assert_eq!(response["config"]["single_user_mode"],true);
    assert_eq!(response["config"]["lan_ip"],"192.168.1.10");
    assert_eq!(response["active_urls"],json!(["http://127.0.0.1:8082/","http://192.168.1.10:8082/"]));
    let response=save_settings_common(&runtime,None,json!({"lan_ip":null})).unwrap();
    assert_eq!(response["config"]["single_user_mode"],true);
    assert!(response["config"]["lan_ip"].is_null());
    assert_eq!(response["restart_required"],true);
    drop(conn);drop(runtime);fs::remove_dir_all(dir).unwrap();
}
