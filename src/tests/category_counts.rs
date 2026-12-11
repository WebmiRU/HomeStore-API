use super::*;

#[test]
fn category_counts_include_unique_cards_at_all_depths_and_respect_owner(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO category(id,user_id,title,parent_id,deleted_at) VALUES
        (10,1,'Root',NULL,NULL),
        (11,1,'Child',10,NULL),
        (12,1,'Grandchild',11,NULL),
        (13,1,'Empty',10,NULL),
        (14,1,'Deleted child',10,'2026-01-01'),
        (15,2,'Foreign child',10,NULL),
        (16,1,'Other root',NULL,NULL);
        UPDATE item SET category_id=10,quantity=500 WHERE id=1;
        UPDATE item SET category_id=12,quantity=0 WHERE id=2;
        UPDATE item SET category_id=11 WHERE id=4;
        UPDATE item SET category_id=10 WHERE id=3;
        INSERT INTO item(id,user_id,title,category_id,quantity,deleted_at) VALUES
        (10,1,'In child',11,25,NULL),
        (11,1,'In deleted child',14,7,NULL),
        (12,2,'Foreign card',15,10,NULL),
        (13,1,'Unrelated',16,10,NULL);").unwrap();
    let rows=records(&c,1,"category").unwrap();
    let get=|id:i64|rows.iter().find(|r|r["id"].as_i64()==Some(id)).unwrap();
    assert_eq!(get(10)["items_count"],1);
    assert_eq!(get(10)["items_total"],3);
    assert_eq!(get(11)["items_count"],1);
    assert_eq!(get(11)["items_total"],2);
    assert_eq!(get(12)["items_total"],1);
    assert_eq!(get(13)["items_total"],0);
    assert_eq!(get(16)["items_total"],1);
    assert!(!rows.iter().any(|r|r["id"]==14||r["id"]==15));
    // Moving a card immediately changes counts, without caches or migrations.
    c.execute("UPDATE item SET category_id=16 WHERE id=2",[]).unwrap();
    let rows=records(&c,1,"category").unwrap();
    assert_eq!(rows.iter().find(|r|r["id"]==10).unwrap()["items_total"],2);
    assert_eq!(rows.iter().find(|r|r["id"]==16).unwrap()["items_total"],2);
}

#[test]
fn category_counts_terminate_on_legacy_cycle_without_duplicate_cards(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO category(id,user_id,title,parent_id) VALUES(20,1,'A',21),(21,1,'B',20);
        UPDATE item SET category_id=20 WHERE id=1;
        UPDATE item SET category_id=21 WHERE id=2;").unwrap();
    let rows=records(&c,1,"category").unwrap();
    for id in [20,21]{
        let row=rows.iter().find(|r|r["id"]==id).unwrap();
        assert_eq!(row["items_count"],1);
        assert_eq!(row["items_total"],2);
    }
}
