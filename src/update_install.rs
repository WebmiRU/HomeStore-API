//! Offline replacement of managed program resources. No runtime data is moved.
//! The caller MUST hold the installation lock, stop all servers, and complete
//! a recoverable data backup before calling this module. Not exposed to HTTP yet.
#![allow(dead_code)]
use super::{Result,update_download};
use crate::ApiError;
use sha2::{Digest,Sha256};
use std::{fs::{self,File},io::{Read,Write},path::{Path,PathBuf}};
const PENDING:&str=".homestore-update-pending";
const INSTALL_LOCK:&str=".homestore-install.lock";
fn exists(p:&Path)->Result<bool>{
    match fs::symlink_metadata(p){
        Ok(_)=>Ok(true),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(false),Err(e)=>io(Err(e))
    }
}
fn sync_dir(p:&Path)->Result<()>{
    #[cfg(unix)]{io(io(File::open(p))?.sync_all())?;}
    #[cfg(not(unix))]{let _=p;}
    Ok(())
}
fn move_path(from:&Path,to:&Path)->Result<()>{
    io(fs::rename(from,to))?;
    sync_dir(from.parent().ok_or(ApiError::Internal)?)?;
    sync_dir(to.parent().ok_or(ApiError::Internal)?)?;
    Ok(())
}
pub(super) fn install_lock(root:&Path)->Result<File>{
    directory(root)?;
    let path=root.join(INSTALL_LOCK);
    if exists(&path)?{regular(&path,false)?;}
    let file=io(fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path))?;
    file.try_lock().map_err(|_|bad("Установка HomeStore уже используется другим процессом"))?;
    Ok(file)
}
pub(super) fn guard_running()->Result<Option<File>>{
    // Managed Linux packages use a read-only system install tree. The
    // portable update lock must not prevent a packaged service from starting.
    if cfg!(target_os="linux")&&super::update_policy::distribution()!="portable"{return Ok(None)}
    let exe=io(std::env::current_exe())?;
    let Some(root)=exe.parent() else{return Ok(None)};
    let name=exe.file_name().and_then(|n|n.to_str()).unwrap_or("");
    if !matches!(name,"HomeStore.exe"|"homestore"){return Ok(None)}
    // A package must not fall through to a fresh setup if an interrupted
    // update has temporarily moved its frontend or executable.
    let pending=root.join(PENDING);
    if !exists(&pending)?&&!root.join("data/frontend/index.html").is_file(){return Ok(None)}
    // A managed or read-only installation must not create portable lock
    // files in system directories. Still reject unfinished transactions.
    if cfg!(target_os="linux")&&matches!(super::update_policy::block_reason(root,false),Some("deb"|"rpm"|"package"|"system_path"|"permissions"|"docker"|"flatpak")){
        if exists(&pending)?{return Err(bad("Незавершённое обновление HomeStore"))}
        return Ok(None)
    }
    let lock=install_lock(root)?;
    if exists(&pending)?{return Err(bad("Незавершённое обновление HomeStore. Не запускайте программу до восстановления предыдущих файлов."))}
    Ok(Some(lock))
}
fn journal(stage:&Path,version:&str,os:&str,exe:&str,expected:&str,commit:&str,backup:serde_json::Value)->Result<()>{
    let mut f=io(fs::OpenOptions::new().write(true).create_new(true).open(stage.join("journal.json")))?;
    let v=serde_json::json!({"format":1,"version":version,"platform":os,"executable":exe,"sha256":expected,"commit":commit,"backup":backup});
    io(f.write_all(v.to_string().as_bytes()))?;io(f.sync_all())?;sync_dir(stage)
}
fn read_journal(stage:&Path)->Result<(String,String,String)>{
    directory(stage)?;let path=stage.join("journal.json");regular(&path,false)?;
    let mut bytes=Vec::new();io(io(File::open(path))?.take(16385).read_to_end(&mut bytes))?;
    if bytes.len()>16384{return Err(bad("Повреждён журнал обновления"))}
    let v:serde_json::Value=serde_json::from_slice(&bytes).map_err(|_|bad("Повреждён журнал обновления"))?;
    let os=v["platform"].as_str().unwrap_or("");let exe=v["executable"].as_str().unwrap_or("");
    if v["format"]!=1||!matches!((os,exe),("windows","HomeStore.exe")|("linux","homestore")){
        return Err(bad("Неподдерживаемый журнал обновления"))
    }
    let commit=v["commit"].as_str().filter(|s|s.len()==40&&s.bytes().all(|b|b.is_ascii_hexdigit()))
        .ok_or_else(||bad("Повреждён идентификатор сборки в журнале"))?;
    Ok((os.into(),exe.into(),commit.into()))
}
fn recover_program(root:&Path,stage:&Path,exe:&str)->Result<()>{
    directory(root)?;directory(&root.join("data"))?;directory(stage)?;
    let new=stage.join("new");let old=stage.join("old");
    directory(&new)?;directory(&new.join("data"))?;
    if exists(&old)?{directory(&old)?;if exists(&old.join("data"))?{directory(&old.join("data"))?;}}
    let entries=[(exe,false),("data/frontend",true),("data/fonts",true)];
    // Preflight every path; a crash between the two renames is recognizable
    // from the three locations, without guessing which version is installed.
    for(name,is_dir)in entries{
        let r=root.join(name);let o=old.join(name);let n=new.join(name);
        let state=(exists(&r)?,exists(&o)?,exists(&n)?);
        if !matches!(state,(true,false,true)|(false,true,true)|(true,true,false)){
            return Err(bad("Неоднозначное состояние обновления; требуется ручное восстановление"))
        }
        for(p,present)in [(&r,state.0),(&o,state.1),(&n,state.2)]{if present{regular(p,is_dir)?;}}
    }
    for(name,_)in entries.into_iter().rev(){
        let r=root.join(name);let o=old.join(name);let n=new.join(name);
        if exists(&o)?{
            if exists(&r)?{move_path(&r,&n)?;}
            move_path(&o,&r)?;
        }
    }
    Ok(())
}
fn recover_locked(root:&Path)->Result<PathBuf>{
    let stage=root.join(PENDING);
    let(_,exe,_)=read_journal(&stage)?;
    recover_program(root,&stage,&exe)?;
    // Preserve the entire journal and both versions for diagnosis. Moving
    // the marker last also makes interrupted recovery safe to repeat.
    let recovered=root.join(format!(".homestore-update-recovered-{}",crate::item_write::fresh_code()?));
    move_path(&stage,&recovered)?;
    Ok(recovered)
}
pub(super) fn recover_pending(root:&Path)->Result<PathBuf>{
    let _lock=install_lock(root)?;
    recover_locked(root)
}

fn bad(message:&str)->ApiError{ApiError::Validation("update".into(),message.into())}
fn io<T>(r:std::io::Result<T>)->Result<T>{r.map_err(|e|{eprintln!("update install: {e}");bad("Не удалось заменить программные файлы")})}
fn zip<T>(r:zip::result::ZipResult<T>)->Result<T>{r.map_err(|_|bad("Некорректный архив обновления"))}
fn directory(p:&Path)->Result<()>{
    let m=io(fs::symlink_metadata(p))?;
    if m.file_type().is_symlink()||!m.is_dir(){return Err(bad("Недопустимый каталог установки"))}
    #[cfg(windows)]{
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes()&0x400!=0{return Err(bad("Недопустимая точка перенаправления"))}
    }
    Ok(())
}
fn regular(p:&Path,is_dir:bool)->Result<()>{
    if is_dir{return directory(p)}
    let m=io(fs::symlink_metadata(p))?;
    if m.file_type().is_symlink()||!m.is_file(){return Err(bad("Недопустимый программный файл"))}
    #[cfg(windows)]{
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes()&0x400!=0{return Err(bad("Недопустимая точка перенаправления"))}
    }
    Ok(())
}
struct Workspace{path:PathBuf,keep:bool}
impl Drop for Workspace{fn drop(&mut self){if !self.keep{let _=fs::remove_dir_all(&self.path);}}}
fn workspace(root:&Path)->Result<Workspace>{
    let p=root.join(format!(".homestore-update-{}",crate::item_write::fresh_code()?));
    let b=fs::DirBuilder::new();
    #[cfg(unix)]
    let b={use std::os::unix::fs::DirBuilderExt;let mut b=b;b.mode(0o700);b};
    io(b.create(&p))?;Ok(Workspace{path:p,keep:false})
}
fn copy_verified(source:&Path,dest:&Path,expected:&str)->Result<()>{
    if expected.len()!=64||!expected.bytes().all(|b|b.is_ascii_hexdigit()){return Err(bad("Некорректная контрольная сумма"))}
    let mut input=io(File::open(source))?;let mut output=io(fs::OpenOptions::new().write(true).create_new(true).open(dest))?;
    let mut h=Sha256::new();let mut total=0u64;let mut buf=[0u8;65536];
    loop{let n=io(input.read(&mut buf))?;if n==0{break}
        total+=n as u64;if total>512*1024*1024{return Err(bad("Архив слишком велик"))}
        h.update(&buf[..n]);io(output.write_all(&buf[..n]))?;
    }
    if format!("{:x}",h.finalize())!=expected.to_ascii_lowercase(){return Err(bad("Контрольная сумма архива не совпадает"))}
    io(output.sync_all())?;Ok(())
}
fn extract(path:&Path,dest:&Path,exe:&str)->Result<()>{
    let mut z=zip(zip::ZipArchive::new(io(File::open(path))?))?;
    for i in 0..z.len(){
        let mut f=zip(z.by_index(i))?;
        let n=f.name().to_owned();
        // Only these three managed paths are replaced. Default locale files
        // inside frontend are updated; data/locales may contain user edits.
        if n!=exe&&!n.starts_with("data/frontend/")&&!n.starts_with("data/fonts/"){continue}
        let relative=f.enclosed_name().ok_or_else(||bad("Недопустимый путь архива"))?;
        let target=dest.join(relative);
        io(fs::create_dir_all(target.parent().ok_or(ApiError::Internal)?))?;
        let mut out=io(fs::OpenOptions::new().write(true).create_new(true).open(&target))?;
        let size=io(std::io::copy(&mut f,&mut out))?;
        if size!=f.size(){return Err(bad("Размер распакованного файла не совпадает"))}
        io(out.sync_all())?;
        #[cfg(unix)]{
            use std::os::unix::fs::PermissionsExt;
            io(fs::set_permissions(&target,fs::Permissions::from_mode(if n==exe{0o755}else{0o644})))?;
        }
    }
    Ok(())
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Phase{OldMoved,NewMoved}
fn replace_program(root:&Path,stage:&mut Workspace,exe:&str,mut before_move:impl FnMut(usize)->Result<()>)->Result<()>{
    let old=stage.path.join("old");let new=stage.path.join("new");
    io(fs::create_dir(&old))?;io(fs::create_dir(old.join("data")))?;
    let entries=[(exe,false),("data/frontend",true),("data/fonts",true)];
    // Preflight every destination BEFORE changing anything. Refuse missing
    // or redirected paths; this is an update, not a fresh installation.
    directory(root)?;directory(&root.join("data"))?;
    for (name,is_dir) in entries{regular(&root.join(name),is_dir)?;regular(&new.join(name),is_dir)?;}
    let mut moved=Vec::<(&str,Phase)>::new();
    let result=(||->Result<()>{
        for (i,(name,_)) in entries.iter().enumerate(){
            before_move(i*2)?;
            io(fs::rename(root.join(name),old.join(name)))?;
            moved.push((name,Phase::OldMoved));
            sync_dir(root.join(name).parent().ok_or(ApiError::Internal)?)?;
            sync_dir(old.join(name).parent().ok_or(ApiError::Internal)?)?;
            before_move(i*2+1)?;
            io(fs::rename(new.join(name),root.join(name)))?;
            moved.last_mut().ok_or(ApiError::Internal)?.1=Phase::NewMoved;
            sync_dir(new.join(name).parent().ok_or(ApiError::Internal)?)?;
            sync_dir(root.join(name).parent().ok_or(ApiError::Internal)?)?;
        }Ok(())
    })();
    if let Err(error)=result{
        let mut failed=false;
        for (name,phase) in moved.into_iter().rev(){
            if phase==Phase::NewMoved{
                if let Err(e)=fs::rename(root.join(name),new.join(name)){
                    eprintln!("update rollback: {name}: {e}");failed=true;continue
                }
            }
            if let Err(e)=fs::rename(old.join(name),root.join(name)){
                eprintln!("update rollback: {name}: {e}");failed=true;
            }
        }
        if failed{
            stage.keep=true;
            eprintln!("Update recovery files retained at {}",stage.path.display());
            return Err(bad("Не удалось полностью отменить обновление; сохранены файлы для восстановления"))
        }
        return Err(error)
    }
    // Keep the previous program files until the external controller has
    // confirmed successful startup. Do not delete the user's data directory.
    stage.keep=true;Ok(())
}
pub(super) fn prepare_and_replace(root:&Path,archive:&Path,expected_sha256:&str,version:&str,os:&str,exe:&str)->Result<PathBuf>{
    prepare_after_backup(root,archive,expected_sha256,version,os,exe,||Ok(serde_json::Value::Null))
}
fn prepare_after_backup(root:&Path,archive:&Path,expected_sha256:&str,version:&str,os:&str,exe:&str,backup:impl FnOnce()->Result<serde_json::Value>)->Result<PathBuf>{
    // Hard-code the only executable names managed by this release format.
    if !matches!((os,exe),("windows","HomeStore.exe")|("linux","homestore")){return Err(bad("Недопустимая платформа"))}
    directory(root)?;directory(&root.join("data"))?;
    if exists(&root.join(PENDING))?{return Err(bad("Сначала восстановите незавершённое обновление"))}
    let mut stage=workspace(root)?;
    let copy=stage.path.join("package.zip");
    copy_verified(archive,&copy,expected_sha256)?;
    let commit=update_download::verify_archive(&copy,version,os,exe,||Ok(()))?;
    let new=stage.path.join("new");io(fs::create_dir(&new))?;
    extract(&copy,&new,exe)?;
    // A verified, recoverable backup must exist before publishing the pending
    // journal or moving any live path. The local controller holds the lock.
    let receipt=backup()?;
    journal(&stage.path,version,os,exe,expected_sha256,&commit,receipt)?;
    let pending=root.join(PENDING);
    // The marker is present before any live program path changes.
    io(fs::rename(&stage.path,&pending))?;
    stage.path=pending;stage.keep=true;
    sync_dir(root)?;
    replace_program(root,&mut stage,exe,|_|Ok(()))?;
    Ok(stage.path.clone())
}
fn probe_identity(executable:&Path,probe:&Path)->Result<serde_json::Value>{
    use std::process::{Command,Stdio};
    // This only reads compile-time identity, never opens a database or runs migrations.
    // A file avoids console-stdout differences in Windows GUI subsystem builds.
    let mut child=io(Command::new(executable).arg("--build-info").arg(probe)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn())?;
    let deadline=std::time::Instant::now()+std::time::Duration::from_secs(10);
    loop{
        if io(child.try_wait())?.is_some(){break}
        if std::time::Instant::now()>=deadline{
            let _=child.kill();let _=child.wait();
            return Err(bad("Новая версия не ответила на проверку запуска"))
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let status=io(child.wait())?;
    let mut bytes=Vec::new();
    if status.success(){io(io(File::open(&probe))?.take(4097).read_to_end(&mut bytes))?;}
    let v:serde_json::Value=serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    if !status.success()||bytes.len()>4096||!v.is_object(){return Err(bad("Не удалось проверить исполняемый файл"))}
    Ok(v)
}
fn check_probe(root:&Path,exe:&str,version:&str)->Result<()>{
    let pending=root.join(PENDING);
    let(_,_,commit)=read_journal(&pending)?;
    let v=probe_identity(&root.join(exe),&pending.join("probe.json"))?;
    if v["version"].as_str()!=Some(version)||v["commit"].as_str()!=Some(commit.as_str()){
        return Err(bad("Новый исполняемый файл не подтвердил версию"))
    }
    if cfg!(target_os="linux")&&v["distribution"]!="portable"{return Err(bad("Пакет обновления не является Linux Portable"))}
    if let Some(metadata)=update_download::archive_metadata(&pending.join("package.zip"))?{
        for k in ["target_schema_sqlite","target_schema_postgres"]{
            if v[k]!=metadata[k]{return Err(bad("Версии схем в исполняемом файле не совпадают с манифестом"))}
        }
    }
    Ok(())
}
pub(super) fn executable_name()->Result<&'static str>{
    if cfg!(windows){Ok("HomeStore.exe")}else if cfg!(target_os="linux"){Ok("homestore")}else{Err(bad("Платформа обновления не поддерживается"))}
}
pub(super) fn verify_current_locked(root:&Path)->Result<()>{
    if exists(&root.join(PENDING))?{return Err(bad("Сначала восстановите незавершённое обновление"))}
    let exe=executable_name()?;
    regular(&root.join(exe),false)?;
    let stage=workspace(root)?;
    let v=probe_identity(&root.join(exe),&stage.path.join("current.json"))?;
    if v["version"]!=env!("HOMESTORE_VERSION")||v["commit"]!=env!("HOMESTORE_COMMIT")||
        (cfg!(target_os="linux")&&v["distribution"]!="portable"){
        return Err(bad("Контроллер не соответствует установленной версии HomeStore"))
    }
    Ok(())
}
pub(super) fn local_install(root:&Path,archive:&Path,sha:&str,version:&str,wait:bool,backup:impl FnOnce()->Result<serde_json::Value>)->Result<PathBuf>{
    super::update_policy::require(root,wait)?;
    let exe=executable_name()?;let os=std::env::consts::OS;
    if super::update_check::stable(version).is_none(){return Err(bad("Некорректная версия обновления"))}
    if super::update_check::stable(env!("HOMESTORE_VERSION")).is_some_and(|current|super::update_check::stable(version).is_some_and(|next|next<=current)){
        return Err(bad("Обновление должно иметь более новую версию"))
    }
    let deadline=std::time::Instant::now()+std::time::Duration::from_secs(180);
    let _lock=loop{
        match install_lock(root){
            Ok(lock)=>break lock,
            Err(e) if !wait||std::time::Instant::now()>=deadline=>return Err(e),
            Err(_)=>std::thread::sleep(std::time::Duration::from_millis(250)),
        }
    };
    super::update_policy::require(root,wait)?;
    verify_current_locked(root)?;
    if let Err(e)=prepare_after_backup(root,archive,sha,version,os,exe,backup){
        // No new executable has been started. A rollback of program files
        // is safe; on ambiguity retain the pending marker and all files.
        if exists(&root.join(PENDING))?{
            if let Err(recovery)=recover_locked(root){eprintln!("Update recovery required: {recovery:?}");}
        }
        return Err(e)
    }
    if let Err(e)=check_probe(root,exe,version){
        recover_locked(root)?;
        return Err(e)
    }
    // The smoke probe succeeded without opening the real DB. Retain the old
    // binary and the backup receipt before allowing a normal startup.
    let retained=root.join(format!(".homestore-update-installed-{}",crate::item_write::fresh_code()?));
    move_path(&root.join(PENDING),&retained)?;
    Ok(retained)
}

#[cfg(test)]
mod tests{
    use super::*;
    fn fixture()->(Workspace,PathBuf){
        let dir=workspace(&std::env::temp_dir()).unwrap();
        let root=dir.path.join("install");
        for (base,contents) in [(&root,b"old".as_slice()),(&dir.path.join("new"),b"new".as_slice())]{
            fs::create_dir_all(base.join("data/frontend")).unwrap();
            fs::create_dir_all(base.join("data/fonts")).unwrap();
            fs::write(base.join("homestore"),contents).unwrap();
            fs::write(base.join("data/frontend/index.html"),contents).unwrap();
            fs::write(base.join("data/fonts/test"),contents).unwrap();
        }
        fs::write(root.join("config.json"),b"config").unwrap();
        fs::write(root.join("data/database.sqlite"),b"db").unwrap();
        fs::create_dir(root.join("data/locales")).unwrap();
        fs::write(root.join("data/locales/ru.json"),b"custom").unwrap();
        (dir,root)
    }
    fn check(root:&Path,contents:&[u8]){
        for file in ["homestore","data/frontend/index.html","data/fonts/test"]{assert_eq!(fs::read(root.join(file)).unwrap(),contents)}
        for(file,bytes)in [("config.json",b"config".as_slice()),("data/database.sqlite",b"db".as_slice()),("data/locales/ru.json",b"custom".as_slice())]{
            assert_eq!(fs::read(root.join(file)).unwrap(),bytes);
        }
    }
    fn archive(path:&Path,version:&str,corrupt:bool)->String{
        let mut z=zip::ZipWriter::new(File::create(path).unwrap());
        let mut manifest=serde_json::Map::new();
        for name in ["homestore","data/frontend/index.html","data/frontend/scanner.html",
            "data/frontend/_nuxt/app.js","data/fonts/robotocondensedb.z","data/fonts/test",
            "data/locales/ru.json","data/locales/en.json"]{
            let bytes=b"new";
            z.start_file(name,zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(bytes).unwrap();
            let hash=if corrupt&&name=="homestore"{"0".repeat(64)}else{format!("{:x}",Sha256::digest(bytes))};
            manifest.insert(name.into(),serde_json::json!({"size":bytes.len(),"sha256":hash}));
        }
        let v=serde_json::json!({"version":version,"commit":"0123456789012345678901234567890123456789",
            "platform":"linux","files":manifest});
        z.start_file("manifest.json",zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(v.to_string().as_bytes()).unwrap();
        z.start_file("START.txt",zip::write::SimpleFileOptions::default()).unwrap();z.write_all(b"test").unwrap();
        z.finish().unwrap();
        format!("{:x}",Sha256::digest(fs::read(path).unwrap()))
    }
    #[test]fn full_verified_archive_replacement(){
        let(stage,root)=fixture();
        let package=stage.path.join("release.zip");
        let sum=archive(&package,"1.0.0",false);
        let recovery=prepare_and_replace(&root,&package,&sum,"1.0.0","linux","homestore").unwrap();
        check(&root,b"new");
        assert_eq!(fs::read(recovery.join("old/homestore")).unwrap(),b"old");
        #[cfg(unix)]{
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(root.join("homestore")).unwrap().permissions().mode()&0o777,0o755);
        }
    }
    #[test]fn corrupt_or_wrong_version_never_changes_installation(){
        let(stage,root)=fixture();
        let package=stage.path.join("release.zip");
        let sum=archive(&package,"1.0.0",false);
        assert!(prepare_and_replace(&root,&package,&"0".repeat(64),"1.0.0","linux","homestore").is_err());
        assert!(prepare_and_replace(&root,&package,&sum,"1.0.1","linux","homestore").is_err());
        let sum=archive(&package,"1.0.0",true);
        assert!(prepare_and_replace(&root,&package,&sum,"1.0.0","linux","homestore").is_err());
        check(&root,b"old");
        assert!(!fs::read_dir(&root).unwrap().any(|e|e.unwrap().file_name().to_string_lossy().starts_with(".homestore-update-")));
    }
    #[test]fn interrupted_rename_recovery_is_repeatable(){
        for stop in 0..=6{
            let(stage,root)=fixture();
            let old=stage.path.join("old");let new=stage.path.join("new");
            fs::create_dir_all(old.join("data")).unwrap();
            let mut steps=0;
            for name in ["homestore","data/frontend","data/fonts"]{
                if steps<stop{fs::rename(root.join(name),old.join(name)).unwrap();steps+=1;}
                if steps<stop{fs::rename(new.join(name),root.join(name)).unwrap();steps+=1;}
            }
            recover_program(&root,&stage.path,"homestore").unwrap();
            check(&root,b"old");
            recover_program(&root,&stage.path,"homestore").unwrap();
            check(&root,b"old");
        }
    }
    #[test]fn pending_journal_recovers_and_preserves_backup(){
        let(stage,root)=fixture();
        let package=stage.path.join("release.zip");
        let sum=archive(&package,"1.0.0",false);
        let pending=prepare_and_replace(&root,&package,&sum,"1.0.0","linux","homestore").unwrap();
        assert_eq!(pending,root.join(PENDING));
        check(&root,b"new");
        let recovered=recover_pending(&root).unwrap();
        check(&root,b"old");
        assert!(!pending.exists());assert!(recovered.join("journal.json").is_file());
    }
    #[test]fn installation_lock_excludes_second_process(){
        let(stage,root)=fixture();
        let lock=install_lock(&root).unwrap();
        assert!(install_lock(&root).is_err());
        drop(lock);
        assert!(install_lock(&root).is_ok());
        drop(stage);
    }
    #[test]fn backup_failure_never_changes_installation(){
        let(stage,root)=fixture();
        let package=stage.path.join("release.zip");
        let sum=archive(&package,"1.0.0",false);
        assert!(prepare_after_backup(&root,&package,&sum,"1.0.0","linux","homestore",||Err(ApiError::Internal)).is_err());
        check(&root,b"old");
        assert!(!root.join(PENDING).exists());
    }
    #[test]fn rollback_at_each_rename(){
        for step in 0..6{
            let(mut stage,root)=fixture();
            assert!(replace_program(&root,&mut stage,"homestore",|i|if i==step{Err(ApiError::Internal)}else{Ok(())}).is_err());
            check(&root,b"old");assert!(!stage.keep);
        }
    }
    #[test]fn replaces_only_managed_files_and_retains_previous_version(){
        let(mut stage,root)=fixture();
        replace_program(&root,&mut stage,"homestore",|_|Ok(())).unwrap();
        check(&root,b"new");assert_eq!(fs::read(stage.path.join("old/homestore")).unwrap(),b"old");
        assert!(stage.keep);stage.keep=false;
    }
}
