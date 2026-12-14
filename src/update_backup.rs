//! Conservative reuse of a completed local SQLite backup. A second backup
//! is required for external stores or if the physical source changed.
use super::{Result,invalid,io_error,protect_user_path,valid_name};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{fs,io::{Read,Write},path::{Path,PathBuf}};
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection{
    pub context:super::UpdateBackupContext,
    pub receipt:Value,
    pub include_images:bool,
    pub include_config:bool,
    pub name:String,
}
fn suffix(path:&Path,suffix:&str)->PathBuf{
    let mut name=path.as_os_str().to_os_string();name.push(suffix);PathBuf::from(name)
}
fn hash_file(path:&Path,limit:u64)->std::io::Result<(u64,String)>{
    let m=fs::symlink_metadata(path)?;
    if !m.is_file()||m.file_type().is_symlink()||m.len()>limit{
        return Err(std::io::Error::other("Invalid backup input"))
    }
    let mut file=fs::File::open(path)?;
    let mut h=Sha256::new();let mut buf=[0u8;65536];let mut bytes=0u64;
    loop{
        let n=file.read(&mut buf)?;if n==0{break}
        bytes=bytes.saturating_add(n as u64);
        if bytes>limit{return Err(std::io::Error::other("Backup input too large"))}
        h.update(&buf[..n]);
    }
    if bytes!=m.len()||file.metadata()?.len()!=bytes{return Err(std::io::Error::other("Backup input changed"))}
    Ok((bytes,format!("{:x}",h.finalize())))
}
// A conservative physical fingerprint, not a database version number.
// WAL checkpointing may cause a false mismatch, never a reason to skip a
// required backup. Unsupported/journaled inputs simply use the offline path.
pub(super) fn fingerprint(config:&Path,db:&Path)->Option<String>{
    if fs::symlink_metadata(suffix(db,"-journal")).is_ok(){return None}
    let mut parts=vec![hash_file(config,1024*1024).ok()?,hash_file(db,crate::backup::MAX_ARCHIVE as u64).ok()?];
    let wal=suffix(db,"-wal");
    match fs::symlink_metadata(&wal){
        Ok(m)if m.len()==0=>{},
        Ok(_)=>parts.push(hash_file(&wal,crate::backup::MAX_ARCHIVE as u64).ok()?),
        Err(e)if e.kind()==std::io::ErrorKind::NotFound=>{},
        Err(_)=>return None,
    }
    let mut h=Sha256::new();
    for (size,digest) in parts{h.update(size.to_le_bytes());h.update(digest.as_bytes());}
    Some(format!("{:x}",h.finalize()))
}
pub(super) fn archive_hash(path:&Path)->std::io::Result<String>{
    Ok(hash_file(path,crate::backup::MAX_ARCHIVE as u64)?.1)
}
pub(super) fn try_reuse(root:&Path,selection:&Selection)->Result<Option<Value>>{
    if !selection.include_images||!selection.include_config||selection.receipt["type"]!="local"{return Ok(None)}
    let Some(snapshot)=selection.receipt["source_fingerprint"].as_str() else{return Ok(None)};
    let config=root.join("config.json");
    let cfg:Value=serde_json::from_slice(&fs::read(&config).map_err(io_error)?).map_err(|_|invalid("update","Некорректная конфигурация"))?;
    if cfg["database"]["driver"]!="sqlite"||cfg["images"]["type"]!="local"{return Ok(None)}
    let Some(db)=cfg["database"]["sqlite_path"].as_str() else{return Ok(None)};
    let db=protect_user_path(root,&root.join(db))?.canonicalize().map_err(io_error)?;
    if fingerprint(&config,&db).as_deref()!=Some(snapshot){return Ok(None)}
    let path=PathBuf::from(selection.receipt["path"].as_str().ok_or_else(||invalid("update","Не указан путь резервной копии"))?);
    if !valid_name(&selection.name)||path.file_name().and_then(|n|n.to_str())!=Some(selection.name.as_str()){
        return Err(invalid("update","Некорректный архив резервной копии"))
    }
    let path=protect_user_path(root,&path)?;
    let expected=selection.receipt["sha256"].as_str().ok_or_else(||invalid("update","Не указан контрольный хэш резервной копии"))?;
    let (size,digest)=hash_file(&path,crate::backup::MAX_ARCHIVE as u64).map_err(io_error)?;
    if selection.receipt["size"].as_u64()!=Some(size)||digest!=expected{
        return Err(invalid("update","Подготовленная резервная копия была изменена. Обновление остановлено."))
    }
    // A validated SHA-256 binds exactly the previously validated ZIP bytes.
    // Re-check the source after reading the archive as well.
    if fingerprint(&config,&db).as_deref()!=Some(snapshot){return Ok(None)}
    Ok(Some(json!({"name":selection.name,"target":"local","profile":"","receipt":selection.receipt,"reused":true})))
}
pub(super) fn recovery_text(name:&str,version:&str)->String{
    let current=env!("HOMESTORE_VERSION");
    let release=if super::update_check::stable(current).is_some(){
        format!("https://github.com/WebmiRU/HomeStore-API/releases/tag/v{current}")
    }else{"https://github.com/WebmiRU/HomeStore-API/releases".into()};
    format!("HomeStore — {current} -> {version}\nBackup / Резервная копия: {name}\nCreated / Создана: {}\nPrevious version / Предыдущая версия: {release}\n\nЕсли обновление не удалось, не удаляйте исходную БД и архив. Не заменяйте только EXE: схема БД могла измениться. Установите предыдущую версию в отдельный каталог, настройте новую пустую БД (для PostgreSQL — отдельную базу) и используйте раздел «Резервные копии» → «Восстановить», выбрав указанный ZIP. Проверьте данные и изображения, прежде чем заменять рабочую установку. Если параметры доступа не включены, введите их вручную.\n\nIf the update fails, retain the original database and archive. Do not downgrade only the executable. Install the previous version separately, configure a new empty database, and restore the ZIP via Backups. Check the restored data before replacing the working installation. Enter credentials manually if they were excluded.\n",chrono::Local::now().to_rfc3339())
}
pub(super) fn write_recovery(path:&Path,text:&str)->std::io::Result<()>{
    let mut options=fs::OpenOptions::new();options.write(true).create_new(true);
    #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;options.mode(0o600);}
    let mut f=options.open(path)?;f.write_all(text.as_bytes())?;f.sync_all()
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn prepared_archive_reuse_and_tamper_check(){
        let dir=std::env::temp_dir().join(format!("homestore-reuse-{}",crate::item_write::fresh_code().unwrap()));
        fs::create_dir_all(dir.join("data/backups")).unwrap();let dir=dir.canonicalize().unwrap();
        let cfg=dir.join("config.json");let db=dir.join("data/database.sqlite");
        fs::write(&cfg,br#"{"database":{"driver":"sqlite","sqlite_path":"data/database.sqlite"},"images":{"type":"local","path":"data/files"}}"#).unwrap();
        fs::write(&db,b"data").unwrap();
        let name=format!("homestore-20261214T000000Z-{}.zip",crate::item_write::fresh_code().unwrap());
        let path=dir.join("data/backups").join(&name);fs::write(&path,b"previously validated archive").unwrap();
        let context=serde_json::from_value(json!({"version":"0.9.2","location":{"type":"local","path":"data/backups","s3_id":""}})).unwrap();
        let mut selection=Selection{context,name,include_images:true,include_config:true,receipt:json!({"type":"local","path":crate::web::display_path(&path),"size":fs::metadata(&path).unwrap().len(),"sha256":archive_hash(&path).unwrap(),"source_fingerprint":fingerprint(&cfg,&db).unwrap()})};
        assert_eq!(try_reuse(&dir,&selection).unwrap().unwrap()["reused"],true);
        selection.include_images=false;assert!(try_reuse(&dir,&selection).unwrap().is_none());selection.include_images=true;
        fs::write(&db,b"changed").unwrap();assert!(try_reuse(&dir,&selection).unwrap().is_none());fs::write(&db,b"data").unwrap();
        fs::write(&path,b"tampered").unwrap();assert!(try_reuse(&dir,&selection).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]fn changes_in_db_or_wal_invalidate_receipt(){
        let dir=std::env::temp_dir().join(format!("homestore-fingerprint-{}",crate::item_write::fresh_code().unwrap()));
        fs::create_dir_all(&dir).unwrap();let cfg=dir.join("config.json");let db=dir.join("database.sqlite");
        fs::write(&cfg,b"config").unwrap();fs::write(&db,b"data").unwrap();
        let initial=fingerprint(&cfg,&db).unwrap();
        fs::write(suffix(&db,"-wal"),b"new").unwrap();assert_ne!(fingerprint(&cfg,&db).unwrap(),initial);
        fs::remove_file(suffix(&db,"-wal")).unwrap();assert_eq!(fingerprint(&cfg,&db).unwrap(),initial);
        fs::write(&db,b"changed").unwrap();assert_ne!(fingerprint(&cfg,&db).unwrap(),initial);
        fs::write(suffix(&db,"-journal"),b"journal").unwrap();assert!(fingerprint(&cfg,&db).is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
