use super::*;
#[test]
fn fresh_db_and_idempotent_seed(){
    let mut c=Connection::open_in_memory().unwrap();c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    apply(&mut c).unwrap();assert_eq!(version(&c).unwrap(),VERSION);assert!(clean(&c).unwrap());
    assert_eq!(seed_local(&mut c).unwrap(),1);assert_eq!(seed_local(&mut c).unwrap(),1);
    let p=crate::labels::preset(&c,1,1,false).unwrap();assert!(p["is_system"]==true);
    let titles:Vec<String>=c.prepare("SELECT title FROM label_preset WHERE user_id=?1 AND deleted_at IS NULL ORDER BY id").unwrap().query_map([1],|r|r.get::<_,String>(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
    assert_eq!(titles,vec!["Лоток 1л".to_string(),"Хранилища".to_string()]);
    c.execute("INSERT INTO item(user_id,title,quantity) VALUES(1,'Fresh database',2)",[]).unwrap();
    let id=c.last_insert_rowid();apply(&mut c).unwrap();
    assert_eq!(crate::item_detail(&c,1,id).unwrap()["data"]["payload"]["title"],"Fresh database");
    assert!(clean(&c).unwrap());
}
#[test]
fn upgrade_v15_preserves_images_and_sequence(){
    let mut c=Connection::open_in_memory().unwrap();c.execute_batch("PRAGMA foreign_keys=ON;CREATE TABLE homestore_go_migrations(version INTEGER PRIMARY KEY,applied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP)").unwrap();
    for n in 1..=15{c.execute_batch(SQL[n-1]).unwrap();c.execute("INSERT INTO homestore_go_migrations(version) VALUES(?1)",[n as i64]).unwrap();}
    c.execute_batch("INSERT INTO image(id,path,sha256,mime) VALUES(5,'a','hash','image/png');INSERT INTO \"user\"(name,email,avatar_id) VALUES('A','a@b',5);INSERT INTO image(id,path,sha256,mime) VALUES(99,'b','hash2','image/png');DELETE FROM image WHERE id=99;").unwrap();
    apply(&mut c).unwrap();assert_eq!(version(&c).unwrap(),VERSION);
    assert_eq!(c.query_row("SELECT avatar_id FROM \"user\"",[],|r|r.get::<_,i64>(0)).unwrap(),5);
    c.execute("INSERT INTO image DEFAULT VALUES",[]).unwrap();assert!(c.last_insert_rowid()>99);assert!(clean(&c).unwrap());
    assert_eq!(c.query_row("PRAGMA foreign_keys",[],|r|r.get::<_,i64>(0)).unwrap(),1);
}
#[test]
fn reject_unknown_schema_without_changes(){
    let mut c=Connection::open_in_memory().unwrap();c.execute_batch("CREATE TABLE unrelated(id INTEGER)").unwrap();
    assert!(apply(&mut c).is_err());assert!(!marker(&c).unwrap());
}


#[test]
fn upgrade_populated_go_v16_keeps_stock_history_and_custom_presets(){
    let mut c=Connection::open_in_memory().unwrap();
    c.execute_batch("PRAGMA foreign_keys=ON;CREATE TABLE homestore_go_migrations(version INTEGER PRIMARY KEY,applied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP)").unwrap();
    for n in 1..=15{
        c.execute_batch(SQL[n-1]).unwrap();
        c.execute("INSERT INTO homestore_go_migrations(version) VALUES(?1)",[n as i64]).unwrap();
    }
    c.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
    c.execute_batch(SQL[15]).unwrap();
    c.execute_batch("INSERT INTO homestore_go_migrations(version) VALUES(16);PRAGMA foreign_keys=ON").unwrap();
    c.execute_batch(r#"
        INSERT INTO "user"(id,name,email,deleted_at) VALUES
        (11,'Owner','owner@test.invalid',NULL),(22,'Other','other@test.invalid',NULL),(33,'Deleted','deleted@test.invalid','2026-01-01');
        INSERT INTO warehouse(id,user_id,title) VALUES(40,11,'Warehouse');
        INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(41,11,'Shelf',40,40);
        INSERT INTO category(id,user_id,title) VALUES(50,11,'Hardware');
        INSERT INTO category(id,user_id,title,parent_id) VALUES(51,11,'Bolts',50);
        INSERT INTO item(id,user_id,title,store_id,category_id,quantity,deleted_at) VALUES
        (60,11,'Bolt',41,51,2,NULL),(61,11,'Empty stock',41,50,0,NULL),(62,11,'Deleted item',41,51,1,'2026-01-01'),(63,22,'Private',NULL,NULL,9,NULL);
        INSERT INTO code(id,user_id,item_id,code) VALUES(70,11,60,'0000123456789');
        INSERT INTO image(id,path,sha256,mime) VALUES(80,'images/src/test.svg','legacy-test-hash','image/svg+xml');
        INSERT INTO image_m2m_item(item_id,image_id,alt,weight) VALUES(60,80,'Original',0);
        INSERT INTO stock_operation(id,user_id,direction,comment,created_at) VALUES
        (90,11,'replenish','Initial','2026-01-01'),(91,11,'writeoff','Used','2026-01-02');
        INSERT INTO stock_operation_item(id,operation_id,item_id,owner_id,item_title,quantity,before,after,reversed_quantity) VALUES
        (100,90,60,11,'Bolt',3,0,3,0),(101,91,60,11,'Bolt',1,3,2,0);
        INSERT INTO label_preset(id,user_id,title,cell_width,show_text) VALUES(110,11,'Лоток 1л',70,0);
        INSERT INTO label_list(id,user_id,title,label_preset_id) VALUES(120,11,'Existing set',110);
        INSERT INTO label_list_m2m_item(label_list_id,item_id) VALUES(120,60);
    "#).unwrap();
    // Snapshot everything that must not change during the version upgrade.
    let snapshot=|c:&Connection|{
        let mut result=Vec::new();
        for table in ["item","code","category","store","warehouse","image","image_m2m_item","stock_operation","stock_operation_item","label_list","label_list_m2m_item"]{
            let mut s=c.prepare(&format!("SELECT * FROM {table} ORDER BY id")).or_else(|_|c.prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))).unwrap();
            let columns=s.column_count()-usize::from(table=="label_list_m2m_item" && s.column_names().contains(&"copies"));
            let rows=s.query_map([],|r|(0..columns).map(|i|r.get::<_,rusqlite::types::Value>(i)).collect::<rusqlite::Result<Vec<_>>>()).unwrap();
            result.push(rows.collect::<rusqlite::Result<Vec<_>>>().unwrap());
        }
        result
    };
    let before=snapshot(&c);
    apply(&mut c).unwrap();
    apply(&mut c).unwrap();
    assert_eq!(version(&c).unwrap(),VERSION);
    assert_eq!(snapshot(&c),before);
    assert_eq!(c.query_row("SELECT copies FROM label_list_m2m_item WHERE label_list_id=120",[],|r|r.get::<_,i64>(0)).unwrap(),1);
    assert!(clean(&c).unwrap());
    assert_eq!(c.query_row("SELECT cell_width FROM label_preset WHERE id=110",[],|r|r.get::<_,f64>(0)).unwrap(),70.);
    for (owner,count) in [(11,2),(22,2),(33,0)]{
        assert_eq!(c.query_row("SELECT count(*) FROM label_preset WHERE user_id=?1 AND deleted_at IS NULL",[owner],|r|r.get::<_,i64>(0)).unwrap(),count);
    }
    let category=crate::catalog::records(&c,11,"category").unwrap();
    let root=category.iter().find(|r|r["id"]==50).unwrap();
    assert_eq!(root["items_count"],1);
    assert_eq!(root["items_total"],2);
    assert_eq!(crate::journal::detail(&c,11,91).unwrap()["rows"][0]["remaining"],1);
    assert!(crate::journal::detail(&c,22,91).is_err());
    let p=crate::labels::preset(&c,11,110,false).unwrap();
    assert_eq!(p["cell_width"],70.);
    assert_eq!(p["labels_per_sheet"],24);
}

#[test]
fn legacy_names_preserve_upload_permissions_and_migration_history(){
    let mut c=Connection::open_in_memory().unwrap();
    c.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    apply(&mut c).unwrap();
    seed_local(&mut c).unwrap();
    c.execute_batch("INSERT INTO image(id,path,sha256) VALUES(50,'fixture','hash'); INSERT INTO image_upload VALUES(1,50); DROP TABLE item_favorite; ALTER TABLE option DROP COLUMN show_favorites; ALTER TABLE label_list_m2m_item DROP COLUMN copies; ALTER TABLE label_list_m2m_store DROP COLUMN copies; DROP TABLE label_preset_style; DROP TABLE import_pending_asset; DROP TABLE import_catalog_match; DROP TABLE item_file; DROP TABLE inventory_event; DROP TABLE inventory_entry; DROP TABLE inventory; DELETE FROM migrations WHERE version>=20; UPDATE migrations SET applied_at='2026-01-01' WHERE version=19; ALTER TABLE migrations RENAME TO homestore_go_migrations; ALTER TABLE image_upload RENAME TO rust_image_upload;").unwrap();
    apply(&mut c).unwrap();apply(&mut c).unwrap();
    assert_eq!(version(&c).unwrap(),VERSION);
    assert_eq!(c.query_row("SELECT applied_at FROM migrations WHERE version=19",[],|r|r.get::<_,String>(0)).unwrap(),"2026-01-01");
    assert_eq!(c.query_row("SELECT image_id FROM image_upload WHERE user_id=1",[],|r|r.get::<_,i64>(0)).unwrap(),50);
    assert!(!table_exists(&c,"homestore_go_migrations").unwrap());
    assert!(!table_exists(&c,"rust_image_upload").unwrap());
    assert!(clean(&c).unwrap());
}

#[test]
fn recognized_import_ledger_is_replaced_only_after_schema_validation(){
    let mut c=Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE migrations(id INTEGER PRIMARY KEY,migration TEXT,batch INTEGER); INSERT INTO migrations VALUES(1,'old',1)").unwrap();
    assert!(apply(&mut c).is_err());
    assert_eq!(c.query_row("SELECT migration FROM migrations",[],|r|r.get::<_,String>(0)).unwrap(),"old");
    c.execute_batch("DROP TABLE migrations").unwrap();
    apply(&mut c).unwrap();seed_local(&mut c).unwrap();
    c.execute_batch("INSERT INTO item(user_id,title,quantity) VALUES(1,'Preserved',3); ALTER TABLE migrations RENAME TO homestore_go_migrations; DROP TABLE item_favorite; ALTER TABLE option DROP COLUMN show_favorites; ALTER TABLE label_list_m2m_item DROP COLUMN copies; ALTER TABLE label_list_m2m_store DROP COLUMN copies; DROP TABLE label_preset_style; DROP TABLE import_pending_asset; DROP TABLE import_catalog_match; DROP TABLE item_file; DROP TABLE inventory_event; DROP TABLE inventory_entry; DROP TABLE inventory; DELETE FROM homestore_go_migrations WHERE version>=20; CREATE TABLE migrations(id INTEGER PRIMARY KEY,migration TEXT,batch INTEGER); INSERT INTO migrations VALUES(1,'old',1)").unwrap();
    apply(&mut c).unwrap();
    assert_eq!(version(&c).unwrap(),VERSION);
    assert_eq!(c.query_row("SELECT quantity FROM item WHERE title='Preserved'",[],|r|r.get::<_,i64>(0)).unwrap(),3);
    assert!(!table_exists(&c,"homestore_go_migrations").unwrap());
}
#[test]
fn conflicting_ledgers_are_not_deleted(){
    let mut c=Connection::open_in_memory().unwrap();
    apply(&mut c).unwrap();
    c.execute_batch("CREATE TABLE homestore_go_migrations(version INTEGER PRIMARY KEY, applied_at TIMESTAMP); INSERT INTO homestore_go_migrations VALUES(19,'2026-01-01')").unwrap();
    assert!(apply(&mut c).is_err());
    assert_eq!(version(&c).unwrap(),VERSION);
    assert!(table_exists(&c,"homestore_go_migrations").unwrap());
}
#[test]
fn schema_object_names_are_implementation_neutral(){
    let mut c=Connection::open_in_memory().unwrap();
    apply(&mut c).unwrap();
    let mut stmt=c.prepare("SELECT name FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'").unwrap();
    for row in stmt.query_map([],|r|r.get::<_,String>(0)).unwrap(){
        let name=row.unwrap();
        assert!(!["homestore_","go_","rust_","php_","laravel_"].iter().any(|prefix|name.starts_with(*prefix)),"Unexpected schema object: {name}");
    }
}

#[test]
fn inventory_v21_migration_preserves_existing_checks(){
    let mut c=Connection::open_in_memory().unwrap();
    apply(&mut c).unwrap();crate::migrations::seed_local(&mut c).unwrap();
    c.execute_batch("DROP INDEX inventory_trash_idx; ALTER TABLE inventory DROP COLUMN deleted_at; DROP TABLE item_favorite; ALTER TABLE option DROP COLUMN show_favorites; ALTER TABLE label_list_m2m_item DROP COLUMN copies; ALTER TABLE label_list_m2m_store DROP COLUMN copies; DROP TABLE label_preset_style; DROP TABLE import_pending_asset; DROP TABLE import_catalog_match; DROP TABLE item_file; DELETE FROM migrations WHERE version>=22; INSERT INTO inventory(user_id,session_key,root_id,root_kind,title,locations) VALUES(1,'old-inventory-0001',10,'store','Existing','[]');").unwrap();
    apply(&mut c).unwrap();
    assert_eq!(version(&c).unwrap(),VERSION);
    assert_eq!(c.query_row("SELECT title FROM inventory WHERE deleted_at IS NULL",[],|r|r.get::<_,String>(0)).unwrap(),"Existing");
}

#[test]
fn trial_label_migration_promotes_in_place_and_preserves_other_templates(){
    let mut c=Connection::open_in_memory().unwrap();apply(&mut c).unwrap();seed_local(&mut c).unwrap();
    c.execute_batch("DELETE FROM label_preset WHERE title='Этикетка 70х42.4мм'; DROP TABLE item_favorite; ALTER TABLE option DROP COLUMN show_favorites; ALTER TABLE label_list_m2m_item DROP COLUMN copies; ALTER TABLE label_list_m2m_store DROP COLUMN copies; DROP TABLE label_preset_style; ALTER TABLE label_preset DROP COLUMN show_borders; DELETE FROM migrations WHERE version>=26; INSERT INTO label_preset(user_id,title,page_width,page_height,cell_width,cell_height,page_margin_top,page_margin_bottom,page_margin_left,page_margin_right,cell_pad_top,cell_pad_right,cell_pad_bottom,cell_pad_left,barcode_position,barcode_text_gap,barcode_size,show_text,font_id,font_size_min,font_size_max,font_size_step,line_height_factor) VALUES(1,'Этикетка 70х42.4мм',210,297,70,42.4,0.1,0.1,0,0,6,6,6,6,'left',3,18,1,(SELECT id FROM font WHERE key='robotocondensedb'),7,18,0.5,1.2);").unwrap();
    let id=c.last_insert_rowid();
    c.execute("INSERT INTO label_list(user_id,title,label_preset_id) VALUES(1,'Print',?1)",[id]).unwrap();
    c.execute("INSERT INTO label_preset(user_id,title,page_width,page_height,cell_width,cell_height) VALUES(1,'Обычная бумага',210,297,70,42.4)",[]).unwrap();
    apply(&mut c).unwrap();
    let p=crate::labels::preset(&c,1,id,false).unwrap();
    assert_eq!(p["show_borders"],false);assert_eq!(p["is_system"],true);assert!(p["user_id"].is_null());
    assert_eq!(p["labels_per_sheet"],21);
    assert_eq!(c.query_row("SELECT label_preset_id FROM label_list WHERE title='Print'",[],|r|r.get::<_,i64>(0)).unwrap(),id);
    assert!(c.query_row("SELECT show_borders FROM label_preset WHERE title='Обычная бумага'",[],|r|r.get::<_,bool>(0)).unwrap());
    apply(&mut c).unwrap();
    assert_eq!(c.query_row("SELECT count(*) FROM label_preset WHERE title='Этикетка 70х42.4мм'",[],|r|r.get::<_,i64>(0)).unwrap(),1);
}

#[test]
fn pt_narrow_upgrade_preserves_existing_fonts(){
    let mut c=Connection::open_in_memory().unwrap();
    apply(&mut c).unwrap();
    c.execute_batch("DELETE FROM font WHERE key='ptsansnarrowb'; DROP TABLE item_favorite; ALTER TABLE option DROP COLUMN show_favorites; ALTER TABLE label_list_m2m_item DROP COLUMN copies; ALTER TABLE label_list_m2m_store DROP COLUMN copies; DELETE FROM migrations WHERE version>=28").unwrap();
    let count=c.query_row("SELECT count(*) FROM font",[],|r|r.get::<_,i64>(0)).unwrap();
    apply(&mut c).unwrap();apply(&mut c).unwrap();
    assert_eq!(c.query_row("SELECT count(*) FROM font",[],|r|r.get::<_,i64>(0)).unwrap(),count+1);
    assert_eq!(c.query_row("SELECT name FROM font WHERE key='ptsansnarrowb'",[],|r|r.get::<_,String>(0)).unwrap(),"PT Sans Narrow Bold");
    assert!(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/fonts/ptsansnarrowb.z").is_file());
}
