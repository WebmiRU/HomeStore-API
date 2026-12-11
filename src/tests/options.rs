use super::*;
#[test]
fn saves_partial_preferences_and_isolates_users(){
    let c=crate::tests::fixture();
    assert_eq!(load(&c,1).unwrap(),defaults());
    save(&c,1,json!({"theme":"dark","menu_order":["items","items"," stores "],"operation_mode":"writeoff","remember_operation_mode":false}),"test").unwrap();
    let v=load(&c,1).unwrap();
    assert_eq!(v["theme"],"dark");assert_eq!(v["menu_order"],json!(["items","stores"]));assert_eq!(v["operation_mode"],"writeoff");assert_eq!(v["remember_operation_mode"],false);
    save(&c,1,json!({"accent":"teal"}),"test").unwrap();assert_eq!(load(&c,1).unwrap()["theme"],"dark");
    assert_eq!(load(&c,2).unwrap(),defaults());
    assert!(save(&c,1,json!({"theme":"bad"}),"test").is_err());assert_eq!(load(&c,1).unwrap()["theme"],"dark");
}
