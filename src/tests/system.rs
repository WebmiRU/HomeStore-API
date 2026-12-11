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
