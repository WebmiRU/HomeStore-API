//! SQLite migrations shared with the Go schema. No implicit destructive changes
//! to unversioned imported databases.
use rusqlite::{Connection,OptionalExtension,TransactionBehavior,params};
use std::io;
pub(crate) const VERSION:i64=30;
const SQL:&[&str]=&[
    include_str!("../migrations/sqlite/001.sql"),
    include_str!("../migrations/sqlite/002.sql"),
    include_str!("../migrations/sqlite/003.sql"),
    include_str!("../migrations/sqlite/004.sql"),
    include_str!("../migrations/sqlite/005.sql"),
    include_str!("../migrations/sqlite/006.sql"),
    include_str!("../migrations/sqlite/007.sql"),
    include_str!("../migrations/sqlite/008.sql"),
    include_str!("../migrations/sqlite/009.sql"),
    include_str!("../migrations/sqlite/010.sql"),
    include_str!("../migrations/sqlite/011.sql"),
    include_str!("../migrations/sqlite/012.sql"),
    include_str!("../migrations/sqlite/013.sql"),
    include_str!("../migrations/sqlite/014.sql"),
    include_str!("../migrations/sqlite/015.sql"),
    include_str!("../migrations/sqlite/016.sql"),
    include_str!("../migrations/sqlite/017.sql"),
    include_str!("../migrations/sqlite/018.sql"),
    include_str!("../migrations/sqlite/019.sql"),
];
type Result<T>=std::result::Result<T,Box<dyn std::error::Error>>;
fn invalid(s:impl Into<String>)->Box<dyn std::error::Error>{io::Error::new(io::ErrorKind::InvalidData,s.into()).into()}
fn table_exists(c:&Connection,name:&str)->rusqlite::Result<bool>{
    c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1)",[name],|r|r.get(0))
}
fn marker(c:&Connection)->rusqlite::Result<bool>{table_exists(c,"migrations")}
fn normalize_upload(c:&Connection)->Result<()>{
    if table_exists(c,"rust_image_upload")?{
        if table_exists(c,"image_upload")?{return Err(invalid("Both old and new image upload tables exist; refusing to discard data"))}
        c.execute_batch("ALTER TABLE rust_image_upload RENAME TO image_upload")?;
    }
    c.execute_batch(include_str!("../migrations/sqlite/020.sql"))?;
    Ok(())
}
fn obsolete_import_ledger(c:&Connection)->Result<bool>{
    if !marker(c)?{return Ok(false)}
    let mut stmt=c.prepare("SELECT name FROM pragma_table_info('migrations') ORDER BY name")?;
    let cols=stmt.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(cols==["batch","id","migration"])
}
fn normalize_ledger(c:&Connection)->Result<()>{
    if table_exists(c,"homestore_go_migrations")?{
        if marker(c)?{
            if !obsolete_import_ledger(c)?{return Err(invalid("Both old and new migration ledgers exist; refusing to discard history"))}
            // A recognized obsolete import ledger is not this schema's
            // version ledger. The transaction rolls back on invalid versions.
            c.execute_batch("DROP TABLE migrations")?;
        }
        c.execute_batch("ALTER TABLE homestore_go_migrations RENAME TO migrations")?;
    }
    Ok(())
}
fn version(c:&Connection)->rusqlite::Result<i64>{
    c.query_row("SELECT COALESCE(max(version),0) FROM migrations",[],|r|r.get(0))
}
fn clean(c:&Connection)->rusqlite::Result<bool>{
    c.query_row("PRAGMA foreign_key_check",[],|_|Ok(false)).optional().map(|r|r.unwrap_or(true))
}
pub(crate) fn apply(c:&mut Connection)->Result<()>{
    let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    normalize_ledger(&tx)?;
    let obsolete=obsolete_import_ledger(&tx)?;
    if !marker(&tx)?||obsolete{
        let tables:i64=tx.query_row("SELECT count(*) FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",[],|r|r.get(0))?;
        if tables>0{
            // The import utility can produce a complete schema without the Go marker.
            // Verify required columns before recording the imported schema.
            for sql in [
                "SELECT id,name,email,password,deleted_at FROM \"user\" LIMIT 0",
                "SELECT id,user_id,title,title_print,quantity,partial_writeoff,release_code_on_writeoff FROM item LIMIT 0",
                "SELECT id,user_id,item_id,store_id,label_list_id,sort FROM code LIMIT 0",
                "SELECT id,source_row_id,reversed_quantity,reversed_amount FROM stock_operation_item LIMIT 0",
                "SELECT item_id,property_id,remaining FROM item_partial_remaining LIMIT 0",
                "SELECT id,path,sha256,mime FROM image LIMIT 0",
                "SELECT id,key,width,height,crop,format FROM thumbnail LIMIT 0",
                "SELECT id,label_preset_id,print_all_codes FROM label_list LIMIT 0",
                "SELECT id,font_id,barcode_size FROM label_preset LIMIT 0",
                "SELECT id,name,key FROM font LIMIT 0"
            ]{tx.prepare(sql).map_err(|e|invalid(format!("Unversioned SQLite schema is incompatible: {e}; use the import utility")))?;}
            // The one additive account-status field is safe on compatible imports.
            let has_blocked:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('user') WHERE name='blocked_at')",[],|r|r.get(0))?;
            if !has_blocked{tx.execute_batch(SQL[17])?;}
            let has_parent:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('access_grant') WHERE name='parent_grant_id')",[],|r|r.get(0))?;
            if !has_parent{tx.execute_batch(SQL[18])?;}
            normalize_upload(&tx)?;
            if obsolete{tx.execute_batch("DROP TABLE migrations")?;}
            tx.execute_batch("CREATE TABLE migrations(version INTEGER PRIMARY KEY, applied_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP); WITH RECURSIVE versions(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM versions WHERE n<20) INSERT INTO migrations(version) SELECT n FROM versions;")?;
            eprintln!("Registered compatible unversioned SQLite import");
            tx.commit()?;
            return apply(c)
        }
        tx.execute_batch("CREATE TABLE migrations(version INTEGER PRIMARY KEY, applied_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP)")?;
    }
    let v=version(&tx)?;
    if !(0..=VERSION).contains(&v){return Err(invalid(format!("Unsupported SQLite schema version {v}")))}
    // Ensure the ledger has no gaps; prevent accidentally applying changes to
    // a manually altered or partly imported schema.
    let count:i64=tx.query_row("SELECT count(*) FROM migrations",[],|r|r.get(0))?;
    if count!=v{return Err(invalid("SQLite migration ledger has gaps"))}
    for n in v+1..=15{
        tx.execute_batch(SQL[(n-1) as usize])?;
        tx.execute("INSERT INTO migrations(version) VALUES(?1)",[n])?;
    }
    if v==19{
        normalize_upload(&tx)?;
        tx.execute("INSERT INTO migrations(version) VALUES(20)",[])?;
    }
    if v==20{
        if table_exists(&tx,"rust_image_upload")?||!table_exists(&tx,"image_upload")?{return Err(invalid("Invalid image upload schema at version 20"))}
    }
    tx.commit()?;
    if v<16{
        // Rebuild referenced image table on the same connection, with FK checks
        // disabled only during this migration. Validate before committing.
        c.execute_batch("PRAGMA foreign_keys=OFF")?;
        let result=(||->Result<()>{
            let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            match version(&tx)?{
                16=>{},
                15=>{
                    tx.execute_batch(SQL[15])?;
                    if !clean(&tx)?{return Err(invalid("Image migration would leave broken foreign keys"))}
                    tx.execute("INSERT INTO migrations(version) VALUES(16)",[])?;
                },
                _=>return Err(invalid("Unexpected version before image migration")),
            }
            tx.commit()?;Ok(())
        })();
        let restore=c.execute_batch("PRAGMA foreign_keys=ON");
        restore?;result?;
    }
    if v<17{
        // Обычная миграция вслед за перестройкой образов из 16.
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(SQL[16])?;
        tx.execute("INSERT INTO migrations(version) VALUES(17)",[])?;
        tx.commit()?;
    }
    if v<18{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==17{
            tx.execute_batch(SQL[17])?;
            tx.execute("INSERT INTO migrations(version) VALUES(18)",[])?;
        }
        tx.commit()?;
    }
    if v<19{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==18{tx.execute_batch(SQL[18])?;tx.execute("INSERT INTO migrations(version) VALUES(19)",[])?;}
        tx.commit()?;
    }
    if v<20{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==19{
            normalize_upload(&tx)?;
            tx.execute("INSERT INTO migrations(version) VALUES(20)",[])?;
        }
        tx.commit()?;
    }
    if v<21{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==20{
            tx.execute_batch(include_str!("../migrations/sqlite/021.sql"))?;
            tx.execute("INSERT INTO migrations(version) VALUES(21)",[])?;
        }
        tx.commit()?;
    }
    if v<22{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==21{
            tx.execute_batch(include_str!("../migrations/sqlite/022.sql"))?;
            tx.execute("INSERT INTO migrations(version) VALUES(22)",[])?;
        }
        tx.commit()?;
    }
    if v<23{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==22{
            tx.execute_batch(include_str!("../migrations/sqlite/023.sql"))?;
            tx.execute("INSERT INTO migrations(version) VALUES(23)",[])?;
        }
        tx.commit()?;
    }
    if v<24{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==23{
            tx.execute_batch(include_str!("../migrations/sqlite/024.sql"))?;
            tx.execute("INSERT INTO migrations(version) VALUES(24)",[])?;
        }
        tx.commit()?;
    }
    if v<25{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==24{
            tx.execute_batch(include_str!("../migrations/sqlite/025.sql"))?;
            tx.execute("INSERT INTO migrations(version) VALUES(25)",[])?;
        }
        tx.commit()?;
    }
    if v<26{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==25{
            let has_borders:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('label_preset') WHERE name='show_borders')",[],|r|r.get(0))?;
            if !has_borders{tx.execute_batch(include_str!("../migrations/sqlite/026.sql"))?;}
            tx.execute_batch(include_str!("../migrations/label-70x42-4-system.sql"))?;
            tx.execute("INSERT INTO migrations(version) VALUES(26)",[])?;
        }
        tx.commit()?;
    }
    if v<27{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==26{
            tx.execute_batch(include_str!("../migrations/sqlite/027.sql"))?;
            tx.execute("INSERT INTO migrations(version) VALUES(27)",[])?;
        }
        tx.commit()?;
    }
    if v<28{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==27{
            tx.execute_batch(include_str!("../migrations/pt-sans-narrow-bold.sql"))?;
            tx.execute("INSERT INTO migrations(version) VALUES(28)",[])?;
        }
        tx.commit()?;
    }
    if v<29{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==28{
            tx.execute_batch(include_str!("../migrations/sqlite/029.sql"))?;
            tx.execute("INSERT INTO migrations(version) VALUES(29)",[])?;
        }
        tx.commit()?;
    }
    if v<30{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version(&tx)?==29{
            tx.execute_batch(include_str!("../migrations/sqlite/030.sql"))?;
            tx.execute("INSERT INTO migrations(version) VALUES(30)",[])?;
        }
        tx.commit()?;
    }
    Ok(())
}
pub(crate) fn seed_local(c:&mut Connection)->Result<i64>{
    let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let existing=tx.query_row("SELECT id FROM \"user\" WHERE deleted_at IS NULL AND blocked_at IS NULL ORDER BY id LIMIT 1",[],|r|r.get::<_,i64>(0)).optional()?;
    if let Some(id)=existing{tx.commit()?;return Ok(id)}
    let count:i64=tx.query_row("SELECT count(*) FROM \"user\"",[],|r|r.get(0))?;
    if count>0{return Err(invalid("Database contains only deleted users; restore an account"))}
    tx.execute("INSERT INTO \"user\"(name,email,password,created_at,updated_at) VALUES('Пользователь','local@homestore.invalid',NULL,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",[])?;
    let id=tx.last_insert_rowid();
    tx.execute("INSERT INTO audit_log(owner_id,target_user_id,action,payload,user_agent,created_at) VALUES(?1,?1,'user.created',?2,'local seed',CURRENT_TIMESTAMP)",params![id,serde_json::json!({"snapshot":{"id":id,"name":"Пользователь","email":"local@homestore.invalid"}}).to_string()])?;
    // Стандартные шаблоны этикеток «Лоток 1л» и «Хранилища» для нового локального
    // пользователя. Миграция 017 идемпотентна: копии получают только те живые
    // пользователи, у которых их ещё нет, — здесь это только что созданный владелец.
    tx.execute_batch(SQL[16])?;
    tx.commit()?;Ok(id)
}
#[cfg(test)]
#[path="tests/migrations.rs"]
mod tests;
