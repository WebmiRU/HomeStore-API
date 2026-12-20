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
    link(&tx,1,id,"store",1,true).unwrap();
    let patch=json!({"label_copies":[{"kind":"item","id":1,"copies":3},{"kind":"store","id":1,"copies":2}]});
    save_set(&tx,1,Some(id),patch,"test").unwrap();
    link(&tx,1,id,"item",1,true).unwrap();
    let saved=set(&tx,1,id).unwrap();
    assert_eq!(saved["items"][0]["label_copies"],3);
    assert_eq!(saved["stores"][0]["label_copies"],2);
    for invalid in [json!(0),json!(-1),json!(1.5),json!(10001),json!("2")] {
        assert!(copy_patch(&json!({"label_copies":[{"kind":"item","id":1,"copies":invalid}]})).is_err());
    }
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

#[test]
fn system_style_layers_are_isolated_and_geometry_is_immutable(){
    let mut c=crate::tests::fixture();let tx=c.transaction().unwrap();
    let factory=preset(&tx,1,1,false).unwrap();
    let edit=|scope:&str,changes:Value|StyleEdit{scope:scope.into(),changes};
    assert!(matches!(edit_style(&tx,2,1,false,edit("global",json!({"font_size_max":20})),"test"),Err(ApiError::Forbidden)));
    edit_style(&tx,1,1,true,edit("global",json!({"font_size_max":20,"show_borders":false})),"test").unwrap();
    edit_style(&tx,2,1,false,edit("personal",json!({"font_size_max":18})),"test").unwrap();
    let first=preset(&tx,1,1,false).unwrap();let second=preset(&tx,2,1,false).unwrap();
    assert_eq!(first["font_size_max"].as_f64(),Some(20.0));
    assert_eq!(second["font_size_max"].as_f64(),Some(18.0));
    assert_eq!(second["show_borders"],false);
    assert_eq!(second["labels_per_sheet"],factory["labels_per_sheet"]);
    assert_eq!(second["cell_width"],factory["cell_width"]);
    assert_eq!(raw_preset(&tx,1,1,false).unwrap()["font_size_max"],factory["font_size_max"]);
    assert_eq!(preset_for_actor(&tx,1,2,1,false).unwrap()["font_size_max"],second["font_size_max"]);
    assert!(edit_style(&tx,2,1,false,edit("personal",json!({"cell_width":100})),"test").is_err());
    assert!(edit_style(&tx,2,1,false,edit("personal",json!({"barcode_size":1000})),"test").is_err());
    edit_style(&tx,2,1,false,edit("personal",Value::Null),"test").unwrap();
    assert_eq!(preset(&tx,2,1,false).unwrap()["font_size_max"].as_f64(),Some(20.0));
    edit_style(&tx,1,1,true,edit("global",Value::Null),"test").unwrap();
    assert_eq!(preset(&tx,2,1,false).unwrap()["font_size_max"],factory["font_size_max"]);
    assert_eq!(tx.query_row("SELECT count(*) FROM label_preset_style",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    tx.commit().unwrap();
}
