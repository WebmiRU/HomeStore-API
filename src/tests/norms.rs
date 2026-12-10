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
