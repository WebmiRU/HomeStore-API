use super::*;
#[test]fn history_owner_and_filters(){
    let c=crate::tests::fixture();
    assert_eq!(detail(&c,1,1).unwrap()["rows"][0]["quantity"],12);
    assert!(detail(&c,2,1).is_err());
    let f=Filters{direction:Some("replenish".into()),..Default::default()};
    assert_eq!(listing(&c,1,f).unwrap()["meta"]["total"],1);
    assert_eq!(summarize(&c,1,Filters::default()).unwrap()["replenish"]["units"],12);
}

#[test]
fn journal_remaining_is_decimal_and_item_summary_excludes_other_rows(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO stock_operation(id,direction,created_at) VALUES(2,'writeoff','2026-01-02');
        INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after,property_id,amount,reversed_amount)
        VALUES(2,1,1,'Partial',0,12,12,1,0.3,0.1),(2,2,1,'Ordinary',3,5,2,NULL,NULL,0);").unwrap();
    let v=detail(&c,1,2).unwrap();
    assert_eq!(v["rows"][0]["remaining"],json!(0.2));
    let v=summarize(&c,1,Filters{item_id:Some(1),..Default::default()}).unwrap();
    assert_eq!(v["writeoff"]["operations"],1);
    assert_eq!(v["writeoff"]["units"],0);
    let v=summarize(&c,1,Filters{item_id:Some(2),..Default::default()}).unwrap();
    assert_eq!(v["writeoff"]["units"],3);
}
