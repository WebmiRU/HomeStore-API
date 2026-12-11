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
    fs::write(port_marker(&path),b"1").unwrap();
    assert_eq!(configured_port(&path,Some("127.0.0.1:8081")).unwrap(),8081);
    assert!(local_port(&json!("0.0.0.0:8082")).is_err());
    assert_eq!(local_port(&json!("127.0.0.1:9000")).unwrap(),9000);
    fs::remove_dir_all(dir).unwrap();
}
