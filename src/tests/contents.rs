use super::*;
#[test]fn contents_scoped_and_counted(){
    let c=crate::tests::fixture();
    let data=contents_scoped(&c,1,1,false,false).unwrap();
    let items=all_items(&c,1,1).unwrap();
    assert_eq!(data["data"]["items_count"].as_u64().unwrap() as usize,items["data"].as_array().unwrap().len());
    assert_eq!(data["data"]["items_total"],data["data"]["items_count"]);
    assert!(contents_scoped(&c,2,1,false,false).is_err());
}
