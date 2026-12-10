use super::*;
#[test]fn history_owner_and_filters(){
    let c=crate::tests::fixture();
    assert_eq!(detail(&c,1,1).unwrap()["rows"][0]["quantity"],12);
    assert!(detail(&c,2,1).is_err());
    let f=Filters{direction:Some("replenish".into()),..Default::default()};
    assert_eq!(listing(&c,1,f).unwrap()["meta"]["total"],1);
    assert_eq!(summarize(&c,1,Filters::default()).unwrap()["replenish"]["units"],12);
}
