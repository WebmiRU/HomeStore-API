use super::*;
#[test]
fn filters_and_scrubs_legacy_snapshots(){
    let c=crate::tests::fixture();
    c.execute("INSERT INTO audit_log(owner_id,actor_id,item_id,action,payload,created_at) VALUES(1,1,1,'item.updated',?1,'2026-01-01 10:00:00')",[json!({"snapshot":{"password":"secret","title":"Bolt"},"changes":{"token":["a","b"]}}).to_string()]).unwrap();
    c.execute("INSERT INTO audit_log(owner_id,actor_id,item_id,action,payload) VALUES(2,2,3,'item.updated','{}')",[]).unwrap();
    let f=Filter{entity_type:Some("item".into()),entity_id:Some(1),group_by:Some("day,action".into()),..Default::default()};
    let v=listing(&c,1,&f).unwrap();
    assert_eq!(v["meta"]["total"],1);assert_eq!(v["data"][0]["entity_type"],"item");
    assert_eq!(v["data"][0]["payload"]["snapshot"]["title"],"Bolt");
    assert!(v["data"][0]["payload"]["snapshot"].get("password").is_none());
    assert!(v["data"][0]["payload"]["changes"].get("token").is_none());
    assert_eq!(listing(&c,2,&f).unwrap()["meta"]["total"],0);
    assert_eq!(stats(&c,1,&f).unwrap()["data"][0]["count"],1);
    assert_eq!(balance(&c,1,&f).unwrap()["data"][0]["qty"],12);
    assert_eq!(balance(&c,2,&f).unwrap()["data"],json!([]));
}
