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

#[test]
fn mixed_operation_counts_and_filters_follow_rows(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO stock_operation(id,direction,comment,created_at) VALUES(2,'replenish','Mixed','2026-01-02');
        INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after) VALUES
        (2,1,1,'Bolt',2,12,10),(2,2,1,'Other',4,5,9);").unwrap();
    let f=Filters{comment:Some("Mixed".into()),..Default::default()};
    let v=summarize(&c,1,f).unwrap();
    assert_eq!(v["writeoff"],json!({"operations":1,"units":2}));
    assert_eq!(v["replenish"],json!({"operations":1,"units":4}));
    let f=Filters{direction:Some("writeoff".into()),item_id:Some(2),comment:Some("Mixed".into()),..Default::default()};
    assert_eq!(listing(&c,1,f).unwrap()["meta"]["total"],0);
    let f=Filters{direction:Some("writeoff".into()),item_id:Some(1),comment:Some("Mixed".into()),..Default::default()};
    assert_eq!(listing(&c,1,f).unwrap()["meta"]["total"],1);
    let f=Filters{direction:Some("writeoff".into()),comment:Some("Mixed".into()),..Default::default()};
    let v=summarize(&c,1,f).unwrap();
    assert_eq!(v["writeoff"]["units"],2);
    assert_eq!(v["replenish"]["units"],0);
}

#[test]
fn item_history_totals_cover_all_pages_and_are_scoped(){
    let c=crate::tests::fixture();
    for i in 2..=22{
        c.execute("INSERT INTO stock_operation(id,direction,created_at) VALUES(?1,'writeoff','2026-01-02')",[i]).unwrap();
        c.execute("INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after,property_id,property_title,amount,property_before,property_after) VALUES(?1,1,1,'Partial',0,12,12,1,'Volume',0.5,10,9.5)",[i]).unwrap();
        c.execute("INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after) VALUES(?1,2,1,'Other',1,5,4)",[i]).unwrap();
    }
    let one=item_history(&c,1,1,Filters{page:Some(1),per_page:Some(10),..Default::default()}).unwrap();
    let two=item_history(&c,1,1,Filters{page:Some(2),per_page:Some(10),..Default::default()}).unwrap();
    assert_eq!(one["data"].as_array().unwrap().len(),10);
    assert_eq!(one["meta"]["total"],22);
    assert_eq!(one["summary"],two["summary"]);
    assert_eq!(one["summary"]["writeoff"]["operations"],21);
    assert_eq!(one["summary"]["writeoff"]["units"],0);
    assert_eq!(one["partial_summary"],two["partial_summary"]);
    assert_eq!(one["partial_summary"][0]["writeoff"],json!(10.5));
    assert!(item_history(&c,2,1,Filters::default()).is_err());
}
