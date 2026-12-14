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

#[test]
fn regeneration_preserves_code_rows_stock_and_other_users(){
    let c=crate::tests::fixture();
    let before=conflict_rows(&c,1).unwrap();assert!(before.len()>=2);
    let stock=c.query_row("SELECT COALESCE(sum(quantity),0) FROM item WHERE user_id=1",[],|r|r.get::<_,i64>(0)).unwrap();
    let unaffected=c.query_row("SELECT count(*) FROM code WHERE user_id=2",[],|r|r.get::<_,i64>(0)).unwrap();
    assert!(regenerate(&c,1,Regenerate{confirm:false,code:None},"test").is_err());
    let result=regenerate(&c,1,Regenerate{confirm:true,code:None},"test").unwrap();
    assert_eq!(result["regenerated"],before.len());
    assert_eq!(conflicts(&c,1,1,25).unwrap()["meta"]["total"],0);
    for(id,old,item,_)in before{let (new,target):(String,i64)=c.query_row("SELECT code,item_id FROM code WHERE id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();assert_ne!(new,old);assert_eq!(target,item);}
    assert_eq!(c.query_row("SELECT COALESCE(sum(quantity),0) FROM item WHERE user_id=1",[],|r|r.get::<_,i64>(0)).unwrap(),stock);
    assert_eq!(c.query_row("SELECT count(*) FROM code WHERE user_id=2",[],|r|r.get::<_,i64>(0)).unwrap(),unaffected);
    assert_eq!(regenerate(&c,1,Regenerate{confirm:true,code:None},"test").unwrap()["regenerated"],0);
}

#[test]
fn uuid_alias_collision_is_detected_and_repaired_without_changing_other_codes(){
    let c=crate::tests::fixture();
    c.execute("INSERT INTO code(code,user_id,item_id,sort) VALUES('ABCDEF1234567890ABCDEF1234567890',1,2,2)",[]).unwrap();
    let groups=conflicts(&c,1,1,25).unwrap();
    assert_eq!(groups["meta"]["total"],2);
    let r=regenerate(&c,1,Regenerate{confirm:true,code:Some("ABCDEF1234567890ABCDEF1234567890".into())},"test").unwrap();
    assert_eq!(r["regenerated"],2);
    assert_eq!(conflicts(&c,1,1,25).unwrap()["meta"]["total"],1);
    assert_eq!(c.query_row("SELECT code FROM code WHERE id=3",[],|r|r.get::<_,String>(0)).unwrap(),"duplicate");
}
