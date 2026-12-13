//! Offline replacement of managed program resources. No runtime data is moved.
//! The caller MUST hold the installation lock, stop all servers, and complete
//! a recoverable data backup before calling this module. Not exposed to HTTP yet.
#![allow(dead_code)]
use super::{Result,update_download};
use crate::ApiError;
use sha2::{Digest,Sha256};
use std::{fs::{self,File},io::{Read,Write},path::{Path,PathBuf}};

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
    let mut b=fs::DirBuilder::new();
    #[cfg(unix)]{use std::os::unix::fs::DirBuilderExt;b.mode(0o700);}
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
            before_move(i*2+1)?;
            io(fs::rename(new.join(name),root.join(name)))?;
            moved.last_mut().ok_or(ApiError::Internal)?.1=Phase::NewMoved;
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
    // Hard-code the only executable names managed by this release format.
    if !matches!((os,exe),("windows","HomeStore.exe")|("linux","homestore")){return Err(bad("Недопустимая платформа"))}
    directory(root)?;directory(&root.join("data"))?;
    let mut stage=workspace(root)?;
    let copy=stage.path.join("package.zip");
    copy_verified(archive,&copy,expected_sha256)?;
    update_download::verify_archive(&copy,version,os,exe,||Ok(()))?;
    let new=stage.path.join("new");io(fs::create_dir(&new))?;
    extract(&copy,&new,exe)?;
    replace_program(root,&mut stage,exe,|_|Ok(()))?;
    Ok(stage.path.clone())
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
