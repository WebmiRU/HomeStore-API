use super::*;
#[test]
fn label_sets_presets_and_blank_codes(){
    let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
    let p=preset(&tx,1,1,false).unwrap();
    assert_eq!(p["labels_per_sheet"],24);
    assert!(matches!(remove_preset(&tx,1,1,"test"),Err(ApiError::Forbidden)));
    let mut new=p.clone();new["title"]=json!("My template");
    let v=save_preset(&tx,1,None,new,"test").unwrap();
    let pid=v["data"]["id"].as_i64().unwrap();assert!(preset(&tx,2,pid,false).is_err());
    let v=save_set(&tx,1,None,json!({"title":"Print","label_preset_id":pid}),"test").unwrap();
    let id=v["data"]["id"].as_i64().unwrap();
    link(&tx,1,id,"item",1,true).unwrap();link(&tx,1,id,"item",1,true).unwrap();
    assert_eq!(set(&tx,1,id).unwrap()["items"].as_array().unwrap().len(),1);
    assert!(link(&tx,1,id,"item",3,true).is_err());assert!(set(&tx,2,id).is_err());
    link(&tx,1,id,"item",1,false).unwrap();assert!(set(&tx,1,id).unwrap()["items"].as_array().unwrap().is_empty());
    let blank=blank(&tx,1,json!({"label_preset_id":pid}),"test").unwrap();
    assert_eq!(blank["data"]["codes_count"],24);
    let bid=blank["data"]["id"].as_i64().unwrap();
    let code:String=tx.query_row("SELECT code FROM code WHERE label_list_id=?1 LIMIT 1",[bid],|r|r.get(0)).unwrap();
    assert_eq!(crate::lookup(&tx,1,&code).unwrap()["blank"],true);
    remove_set(&tx,1,id,"test").unwrap();assert!(set(&tx,1,id).is_err());tx.commit().unwrap();
}


#[test]
fn invalid_preset_cannot_be_saved_and_imported_invalid_grid_cannot_make_labels(){
    let c=crate::tests::fixture();
    let mut v=preset(&c,1,1,false).unwrap();
    v["title"]=json!("Invalid");
    v["cell_width"]=json!(1000);
    assert!(save_preset(&c,1,None,v,"test").is_err());
    assert_eq!(c.query_row("SELECT count(*) FROM label_preset",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    c.execute("UPDATE label_preset SET cell_width=1000 WHERE id=1",[]).unwrap();
    assert_eq!(preset(&c,1,1,false).unwrap()["labels_per_sheet"],0);
    assert!(blank(&c,1,json!({"label_preset_id":1}),"test").is_err());
    assert_eq!(c.query_row("SELECT count(*) FROM label_list",[],|r|r.get::<_,i64>(0)).unwrap(),0);
}
