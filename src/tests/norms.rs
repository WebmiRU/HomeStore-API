use super::*;
#[test]fn norm_decision_and_exact_totals(){
    let old=vec![Setting{pid:1,title:"ml".into(),norm:Decimal::from(10),remaining:Decimal::from(3),full:true}];
    let new=vec![Setting{norm:Decimal::from(5),..old[0].clone()}];
    assert!(matches!(transition(12,&old,&new,&json!({})),Err(ApiError::NormPrompt(_))));
    let(q,r)=transition(12,&old,&new,&json!({"partial_norms":{"1":"recalculate"}})).unwrap();
    assert_eq!(q,23);assert_eq!(r[&1],Decimal::from(3));
    let(q,r)=transition(12,&old,&new,&json!({"partial_norms":{"1":"keep"}})).unwrap();
    assert_eq!(q,12);assert_eq!(r[&1],Decimal::from(3));
    let(q,r)=transition(12,&old,&new,&json!({"partial_norms":{"1":"custom"},"partial_actual":{"quantity":2,"properties":{"1":8}}})).unwrap();
    assert_eq!(q,2);assert_eq!(r[&1],Decimal::from(3));
}

#[test]
fn multi_property_norm_change_cannot_discard_other_stock(){
    let old=vec![
        Setting{pid:1,title:"A".into(),norm:Decimal::from(1000),remaining:Decimal::from(1000),full:true},
        Setting{pid:2,title:"B".into(),norm:Decimal::from(500),remaining:Decimal::from(500),full:true},
    ];
    let new=vec![Setting{norm:Decimal::from(500),..old[0].clone()},old[1].clone()];
    assert!(transition(2,&old,&new,&json!({"partial_norms":{"1":"recalculate"}})).is_err());
    assert!(transition(2,&old,&new,&json!({"partial_norms":{"1":"custom"},"partial_actual":{"quantity":4,"properties":{"1":2000,"2":1000}}})).is_err());
    let(q,r)=transition(2,&old,&new,&json!({"partial_norms":{"1":"keep"}})).unwrap();
    assert_eq!(q,2);assert_eq!(r[&2],Decimal::from(500));
}
