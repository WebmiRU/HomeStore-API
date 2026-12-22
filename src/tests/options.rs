use super::*;
#[test]
fn saves_partial_preferences_and_isolates_users(){
    let c=crate::tests::fixture();
    assert_eq!(load(&c,1).unwrap(),defaults());
    assert_eq!(load(&c,1).unwrap()["show_favorites"],true);
    save(&c,1,json!({"theme":"dark","menu_order":["items","items"," stores "],"operation_mode":"writeoff","remember_operation_mode":false,"show_favorites":false}),"test").unwrap();
    let v=load(&c,1).unwrap();
    assert_eq!(v["theme"],"dark");assert_eq!(v["menu_order"],json!(["items","stores"]));assert_eq!(v["operation_mode"],"writeoff");assert_eq!(v["remember_operation_mode"],false);assert_eq!(v["show_favorites"],false);
    save(&c,1,json!({"accent":"teal"}),"test").unwrap();assert_eq!(load(&c,1).unwrap()["theme"],"dark");assert_eq!(load(&c,1).unwrap()["show_favorites"],false);
    assert_eq!(load(&c,2).unwrap(),defaults());
    assert!(save(&c,1,json!({"theme":"bad"}),"test").is_err());assert_eq!(load(&c,1).unwrap()["theme"],"dark");assert_eq!(load(&c,1).unwrap()["show_favorites"],false);
}
