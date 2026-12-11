use super::*;
#[test]
fn conflicts_and_orphans_are_scoped(){
    let c=crate::tests::fixture();
    let a=conflicts(&c,1,1,25).unwrap();
    assert_eq!(a["meta"]["total"],1);
    assert_eq!(a["data"][0]["code"],"duplicate");
    assert_eq!(conflicts(&c,2,1,25).unwrap()["meta"]["total"],0);
    c.execute("INSERT INTO code(code,user_id,created_at) VALUES('orphan1',1,datetime('now','-31 days')),('orphan2',2,datetime('now','-31 days'))",[]).unwrap();
    assert_eq!(summary(&c,1).unwrap()["buckets"][1]["count"],1);
    assert_eq!(remove(&c,1,30).unwrap()["deleted"],1);
    assert_eq!(summary(&c,2).unwrap()["total"],1);
    assert!(age(Some(-1)).is_err());
    assert_eq!(conflicts(&c,1,1,25).unwrap()["meta"]["total"],1);
}
