//! Download only official, version-matched release assets. No execution or extraction here.
use super::{Result,update_check};
use crate::ApiError;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest,Sha256};
use std::{collections::BTreeSet,fs::{self,File},io::{Read,Write},path::{Path,PathBuf},sync::{Mutex,OnceLock}};

const MAX_ZIP:u64=512*1024*1024;
const MAX_UNPACKED:u64=1024*1024*1024;
const MAX_FILES:usize=20000;
fn bad(message:&str)->ApiError{ApiError::Validation("update".into(),message.into())}
fn io<T>(r:std::io::Result<T>)->Result<T>{r.map_err(|e|{eprintln!("update I/O: {e}");bad("Не удалось прочитать или сохранить обновление")})}
fn network<T>(r:std::result::Result<T,reqwest::Error>)->Result<T>{r.map_err(|_|bad("Не удалось загрузить обновление с GitHub"))}
fn zip<T>(r:zip::result::ZipResult<T>)->Result<T>{r.map_err(|_|bad("Некорректный архив обновления"))}

#[derive(Clone,Serialize)]
struct Job{version:String,status:&'static str,received:u64,total:u64,path:Option<String>,error:Option<String>,
    metadata:Option<Value>,#[serde(skip)] archive:Option<PathBuf>,#[serde(skip)] sha256:Option<String>}
pub(super) struct Artifact{pub version:String,pub archive:PathBuf,pub sha256:String,pub metadata:Option<Value>}
static JOB:OnceLock<Mutex<Option<Job>>>=OnceLock::new();
fn state()->&'static Mutex<Option<Job>>{JOB.get_or_init(||Mutex::new(None))}
fn snapshot()->Result<Option<Job>>{Ok(state().lock().map_err(|_|ApiError::Internal)?.clone())}
fn report(status:&'static str,received:u64,total:u64)->Result<()>{
    let mut lock=state().lock().map_err(|_|ApiError::Internal)?;
    let j=lock.as_mut().ok_or(ApiError::Internal)?;
    if j.status=="cancelling"{return Err(bad("Загрузка отменена"))}
    j.status=status;j.received=received;j.total=total;Ok(())
}
fn active(status:&str)->bool{matches!(status,"preparing"|"downloading"|"verifying"|"cancelling")}
fn platform()->Result<(&'static str,&'static str,&'static str)>{
    match (std::env::consts::OS,std::env::consts::ARCH){
        ("windows","x86_64")=>Ok(("windows","amd64","HomeStore.exe")),
        ("linux","x86_64")=>Ok(("linux","x86_64","homestore")),
        ("linux","aarch64")=>Ok(("linux","aarch64","homestore")),
        ("windows","aarch64")=>Ok(("windows","arm64","HomeStore.exe")),
        _=>Err(bad("Для этой платформы обновления недоступны")),
    }
}
fn client()->Result<reqwest::blocking::Client>{client_with_timeout(600)}
fn client_with_timeout(seconds:u64)->Result<reqwest::blocking::Client>{
    network(reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(seconds))
        .user_agent("HomeStore release updater")
        .redirect(reqwest::redirect::Policy::custom(|attempt|{
            let u=attempt.url();
            if attempt.previous().len()>=5 || u.scheme()!="https" ||
                !matches!(u.host_str(),Some("github.com"|"release-assets.githubusercontent.com"|"objects.githubusercontent.com")){
                attempt.error("Unexpected release redirect")
            }else{attempt.follow()}
        })).build())
}
fn fetch_small(client:&reqwest::blocking::Client,url:&str,max:u64)->Result<Vec<u8>>{
    let response=network(network(client.get(url).send())?.error_for_status())?;
    let mut bytes=Vec::new();io(response.take(max+1).read_to_end(&mut bytes))?;
    if bytes.len() as u64>max{return Err(bad("Ответ сервера слишком велик"))}Ok(bytes)
}
fn checksum(bytes:&[u8],name:&str)->Result<String>{
    let s=std::str::from_utf8(bytes).map_err(|_|bad("Некорректная контрольная сумма"))?;
    let mut parts=s.split_whitespace();
    let hash=parts.next().unwrap_or("");
    if hash.len()!=64||!hash.bytes().all(|b|b.is_ascii_hexdigit())||parts.next()!=Some(name)||parts.next().is_some(){
        return Err(bad("Некорректная контрольная сумма"))
    }
    Ok(hash.to_ascii_lowercase())
}
fn safe_name(name:&str)->bool{
    name.len()<=1024 && name.split('/').all(|p|{
        if p.is_empty()||p=="."||p==".."||p.ends_with('.')||p.ends_with(' ')||
            p.chars().any(|c|c.is_control()||matches!(c,'\\'|':'|'<'|'>'|'"'|'|'|'?'|'*')){return false}
        let stem=p.split('.').next().unwrap_or("").to_ascii_uppercase();
        !matches!(stem.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"COM1"|"COM2"|"COM3"|"COM4"|"COM5"|"COM6"|"COM7"|"COM8"|"COM9"|"LPT1"|"LPT2"|"LPT3"|"LPT4"|"LPT5"|"LPT6"|"LPT7"|"LPT8"|"LPT9")
    })
}
fn allowed(name:&str,exe:&str)->bool{
    safe_name(name)&&(name==exe||name.starts_with("data/frontend/")||name.starts_with("data/fonts/")||
        matches!(name,"data/locales/ru.json"|"data/locales/en.json"|"manifest.json"|"START.txt"))
}
// Accept legacy release manifests without these fields; once any new
// field is present, all four must be valid. A manifest cannot disable backup.
fn validate_metadata(v:&Value)->Result<()>{
    let keys=["target_schema_sqlite","target_schema_postgres","requires_backup","release_notes","sensitive_changes"];
    if !keys.iter().any(|k|v.get(*k).is_some()){return Ok(())}
    if !keys[..2].iter().all(|k|v[*k].as_i64().is_some_and(|n|n>0))||
        v["requires_backup"].as_bool()!=Some(true)||
        !v["release_notes"].as_str().is_some_and(|s|s.len()<=65536){
        return Err(bad("Некорректные метаданные обновления"))
    }
    if let Some(policy)=v.get("sensitive_changes"){
        let p=policy.as_object().ok_or_else(||bad("Некорректное описание изменений"))?;
        if p.len()!=4||!p.get("since").is_some_and(|s|s.is_null()||s.as_str().and_then(update_check::stable).is_some())||
            !["config","storage","user_data"].iter().all(|k|p.get(*k).is_some_and(|x|x.is_null()||x.is_boolean())){
            return Err(bad("Некорректное описание чувствительных изменений"))
        }
    }
    Ok(())
}
fn metadata(v:&Value)->Option<Value>{
    if v.get("target_schema_sqlite").is_none(){return None}
    Some(serde_json::json!({"target_schema_sqlite":v["target_schema_sqlite"],"target_schema_postgres":v["target_schema_postgres"],
        "requires_backup":v["requires_backup"],"release_notes":v["release_notes"],"sensitive_changes":v["sensitive_changes"]}))
}
pub(super) fn archive_metadata(path:&Path)->Result<Option<Value>>{
    let mut z=zip(zip::ZipArchive::new(io(File::open(path))?))?;
    let mut bytes=Vec::new();io(zip(z.by_name("manifest.json"))?.take(8*1024*1024+1).read_to_end(&mut bytes))?;
    if bytes.len()>8*1024*1024{return Err(bad("Манифест слишком велик"))}
    let v:Value=serde_json::from_slice(&bytes).map_err(|_|bad("Некорректный манифест"))?;
    validate_metadata(&v)?;Ok(metadata(&v))
}
pub(super) fn release_metadata(release:&Value,version:&str)->Option<Value>{
    let (os,arch,_)=platform().ok()?;
    let name=format!("HomeStore-{version}-{os}-{arch}.zip.manifest.json");
    let mut assets=release["assets"].as_array()?.iter().filter(|a|a["name"].as_str()==Some(&name));
    let a=assets.next()?;if assets.next().is_some()||a["size"].as_u64().is_none_or(|n|n==0||n>128*1024){return None}
    let url=format!("https://github.com/WebmiRU/HomeStore-API/releases/download/v{version}/{name}");
    let v:Value=serde_json::from_slice(&fetch_small(&client_with_timeout(10).ok()?,&url,128*1024).ok()?).ok()?;
    if v["version"].as_str()!=Some(version)||v["platform"].as_str()!=Some(os)||
        !v["commit"].as_str().is_some_and(|s|s.len()==40&&s.bytes().all(|b|b.is_ascii_hexdigit()))||
        !v["archive_sha256"].as_str().is_some_and(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit())){return None}
    validate_metadata(&v).ok()?;metadata(&v)
}
// Only a declaration explicitly based on this installed version can say
// that images are unaffected. A skipped or unknown release is conservative.
pub(super) fn images_required(v:Option<&Value>,current:&str)->bool{
    let Some(v)=v else{return true};let p=&v["sensitive_changes"];
    p["since"].as_str()!=Some(current)||p["storage"].as_bool()!=Some(false)||p["user_data"].as_bool()!=Some(false)
}
pub(super) fn verify_archive(path:&Path,version:&str,os:&str,exe:&str,mut progress:impl FnMut()->Result<()>)->Result<String>{
    let mut z=zip(zip::ZipArchive::new(io(File::open(path))?))?;
    if z.len()>MAX_FILES{return Err(bad("Слишком много файлов обновления"))}
    let mut names=BTreeSet::new();let mut folded=BTreeSet::new();let mut total=0u64;
    for i in 0..z.len(){
        progress()?;
        let f=zip(z.by_index(i))?;let n=f.name();
        if f.is_dir()||!allowed(n,exe)||!names.insert(n.to_owned())||!folded.insert(n.to_lowercase())||
            f.unix_mode().is_some_and(|mode|!matches!(mode&0o170000,0|0o100000)){
            return Err(bad("Недопустимый файл в обновлении"))
        }
        total=total.checked_add(f.size()).filter(|n|*n<=MAX_UNPACKED).ok_or_else(||bad("Обновление слишком велико"))?;
    }
    for name in &folded{
        let mut prefix=name.as_str();
        while let Some((parent,_))=prefix.rsplit_once('/'){
            if folded.contains(parent){return Err(bad("Конфликт файлов и каталогов"))}
            prefix=parent;
        }
    }
    let mut manifest=Vec::new();
    {let f=zip(z.by_name("manifest.json"))?;io(f.take(8*1024*1024+1).read_to_end(&mut manifest))?;}
    if manifest.len()>8*1024*1024{return Err(bad("Манифест слишком велик"))}
    let v:Value=serde_json::from_slice(&manifest).map_err(|_|bad("Некорректный манифест"))?;
    if v["version"].as_str()!=Some(version)||v["platform"].as_str()!=Some(os)||
        !v["commit"].as_str().is_some_and(|s|s.len()==40&&s.bytes().all(|b|b.is_ascii_hexdigit())){
        return Err(bad("Версия или платформа архива не совпадает"))
    }
    validate_metadata(&v)?;
    if v["target_schema_sqlite"].as_i64().is_some_and(|n|n<crate::migrations::VERSION)||v["target_schema_postgres"].as_i64().is_some_and(|n|n<crate::pg::SCHEMA_VERSION){return Err(bad("Обновление содержит более старую схему базы данных"))}
    let files=v["files"].as_object().ok_or_else(||bad("Некорректный манифест"))?;
    if !names.remove("manifest.json")||!names.remove("START.txt")||
        names!=files.keys().cloned().collect::<BTreeSet<_>>(){return Err(bad("Состав архива не совпадает с манифестом"))}
    for required in [exe,"data/frontend/index.html","data/frontend/scanner.html","data/fonts/robotocondensedb.z","data/locales/ru.json","data/locales/en.json"]{
        if !names.contains(required){return Err(bad("Неполный архив обновления"))}
    }
    if !names.iter().any(|n|n.starts_with("data/frontend/_nuxt/")){return Err(bad("Отсутствуют ресурсы интерфейса"))}
    let mut buf=[0u8;65536];
    for (name,meta) in files{
        let mut f=zip(z.by_name(name))?;
        if meta["size"].as_u64()!=Some(f.size()){return Err(bad("Размер файла не совпадает"))}
        let mut hash=Sha256::new();let mut read=0u64;
        loop{progress()?;let n=io(f.read(&mut buf))?;if n==0{break}
            read=read.checked_add(n as u64).filter(|n|*n<=f.size()).ok_or_else(||bad("Некорректный размер файла"))?;
            hash.update(&buf[..n]);}
        if read!=f.size(){return Err(bad("Размер файла не совпадает"))}
        if meta["sha256"].as_str()!=Some(format!("{:x}",hash.finalize()).as_str()){
            return Err(bad("Контрольная сумма файла не совпадает"))
        }
    }
    Ok(v["commit"].as_str().ok_or(ApiError::Internal)?.to_owned())
}
struct Stage(PathBuf,bool);
impl Drop for Stage{fn drop(&mut self){if !self.1{let _=fs::remove_dir_all(&self.0);}}}
fn download(version:&str)->Result<PathBuf>{
    let(os,arch,exe)=platform()?;
    let client=client()?;
    let latest=fetch_small(&client,"https://api.github.com/repos/WebmiRU/HomeStore-API/releases/latest",1024*1024)?;
    let release:Value=serde_json::from_slice(&latest).map_err(|_|bad("Некорректные данные релиза"))?;
    let result=update_check::result(env!("HOMESTORE_VERSION"),Some(&release))?;
    if result["available"]!=true||result["latest"].as_str()!=Some(version){return Err(bad("Версия изменилась; повторите проверку обновлений"))}
    let name=format!("HomeStore-{version}-{os}-{arch}.zip");
    let sum_name=format!("{name}.sha256");
    let assets=release["assets"].as_array().ok_or_else(||bad("Файлы релиза отсутствуют"))?;
    let find=|n:&str|->Result<u64>{
        let mut matches=assets.iter().filter(|a|a["name"].as_str()==Some(n));
        let asset=matches.next().ok_or_else(||bad("Сборка для данной платформы отсутствует"))?;
        if matches.next().is_some(){return Err(bad("Повторяющийся файл релиза"))}
        asset["size"].as_u64().ok_or_else(||bad("Некорректный размер релиза"))
    };
    let total=find(&name)?;let sum_size=find(&sum_name)?;
    if total==0||total>MAX_ZIP||sum_size==0||sum_size>4096{return Err(bad("Некорректный размер обновления"))}
    let base=format!("https://github.com/WebmiRU/HomeStore-API/releases/download/v{version}");
    report("preparing",0,total)?;
    let expected=checksum(&fetch_small(&client,&format!("{base}/{sum_name}"),4096)?,&name)?;
    let dir=std::env::temp_dir().join(format!("homestore-update-{}",crate::item_write::fresh_code()?));
    let builder=fs::DirBuilder::new();
    #[cfg(unix)]
    let builder={use std::os::unix::fs::DirBuilderExt;let mut builder=builder;builder.mode(0o700);builder};
    io(builder.create(&dir))?;
    let mut stage=Stage(dir.clone(),false);
    let path=dir.join(&name);
    let mut file=io(fs::OpenOptions::new().write(true).create_new(true).open(&path))?;
    let mut response=network(network(client.get(format!("{base}/{name}")).send())?.error_for_status())?;
    let mut buf=[0u8;65536];let mut received=0u64;let mut hash=Sha256::new();
    report("downloading",0,total)?;
    loop{
        let n=io(response.read(&mut buf))?;if n==0{break}
        received=received.checked_add(n as u64).filter(|n|*n<=total).ok_or_else(||bad("Размер архива не совпадает"))?;
        io(file.write_all(&buf[..n]))?;hash.update(&buf[..n]);report("downloading",received,total)?;
    }
    if received!=total||format!("{:x}",hash.finalize())!=expected{return Err(bad("Контрольная сумма архива не совпадает"))}
    io(file.sync_all())?;drop(file);
    report("verifying",received,total)?;
    verify_archive(&path,version,os,exe,||report("verifying",received,total))?;
    let metadata=archive_metadata(&path)?;
    let mut lock=state().lock().map_err(|_|ApiError::Internal)?;
    let j=lock.as_mut().ok_or(ApiError::Internal)?;
    if j.status=="cancelling"{return Err(bad("Загрузка отменена"))}
    // Publish only after successful full verification, atomically with the status.
    stage.1=true;j.path=Some(path.to_string_lossy().into_owned());j.archive=Some(path.clone());j.sha256=Some(expected);j.metadata=metadata;j.status="ready";
    Ok(path)
}
pub(super) fn start(version:String)->Result<Value>{
    if update_check::stable(&version).is_none(){return Err(bad("Некорректная версия"))}
    {
        let mut lock=state().lock().map_err(|_|ApiError::Internal)?;
        if let Some(j)=lock.as_ref(){
            if active(j.status)||j.status=="installing"{return Err(bad("Обновление уже выполняется"))}
            if j.status=="ready"&&j.version==version&&j.path.as_ref().is_some_and(|p|Path::new(p).is_file()){
                return serde_json::to_value(j).map_err(|_|ApiError::Internal)
            }
        }
        *lock=Some(Job{version:version.clone(),status:"preparing",received:0,total:0,path:None,error:None,metadata:None,archive:None,sha256:None});
    }
    tokio::task::spawn_blocking(move||{
        let outcome=std::panic::catch_unwind(||download(&version)).unwrap_or(Err(ApiError::Internal));
        if let Err(e)=outcome{
            if let Ok(mut lock)=state().lock(){if let Some(j)=lock.as_mut(){
                if j.status=="cancelling"{j.status="cancelled"}else{
                    j.status="failed";j.error=Some(match e{ApiError::Validation(_,s)=>s,_=>"Не удалось подготовить обновление".into()});
                }
            }}
        }
    });
    status()
}
pub(super) fn status()->Result<Value>{serde_json::to_value(snapshot()?).map_err(|_|ApiError::Internal)}
pub(super) fn reserve(version:&str)->Result<Artifact>{
    let mut lock=state().lock().map_err(|_|ApiError::Internal)?;
    let j=lock.as_mut().ok_or_else(||bad("Сначала скачайте обновление"))?;
    if j.status!="ready"||j.version!=version{return Err(bad("Проверенный архив этой версии не готов"))}
    let archive=j.archive.clone().filter(|p|p.is_file()).ok_or_else(||bad("Скачанный архив не найден"))?;
    let sha256=j.sha256.clone().ok_or(ApiError::Internal)?;
    j.status="installing";
    Ok(Artifact{version:version.into(),archive,sha256,metadata:j.metadata.clone()})
}
pub(super) fn release_reservation(){
    if let Ok(mut lock)=state().lock(){if let Some(j)=lock.as_mut(){if j.status=="installing"{j.status="ready";}}}
}
pub(super) fn cancel()->Result<Value>{
    let mut lock=state().lock().map_err(|_|ApiError::Internal)?;
    let j=lock.as_mut().ok_or(ApiError::Missing)?;
    if !active(j.status){return Err(bad("Загрузка уже завершена"))}
    j.status="cancelling";serde_json::to_value(j).map_err(|_|ApiError::Internal)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn manifest_metadata_compatibility(){
        use serde_json::json;
        assert!(validate_metadata(&json!({"version":"0.9.1"})).is_ok());
        let mut v=json!({"target_schema_sqlite":22,"target_schema_postgres":6,"requires_backup":true,"release_notes":"test"});
        assert!(validate_metadata(&v).is_ok());
        v["requires_backup"]=json!(false);
        assert!(validate_metadata(&v).is_err());
        assert!(validate_metadata(&json!({"target_schema_sqlite":22})).is_err());
    }
    #[test]fn unknown_or_skipped_release_requires_images(){
        let v=serde_json::json!({"sensitive_changes":{"since":"0.9.1","config":false,"storage":false,"user_data":false}});
        assert!(!images_required(Some(&v),"0.9.1"));assert!(images_required(Some(&v),"0.9.0"));assert!(images_required(None,"0.9.1"));
        let mut v=v;v["sensitive_changes"]["storage"]=serde_json::json!(true);assert!(images_required(Some(&v),"0.9.1"));
    }
    #[test]fn checksum_and_paths(){
        let h="a".repeat(64);
        assert_eq!(checksum(format!("{h}  update.zip\n").as_bytes(),"update.zip").unwrap(),h);
        assert!(checksum(format!("{h}  other.zip").as_bytes(),"update.zip").is_err());
        for p in ["../config.json","data/frontend/../../config.json","data/frontend/CON.txt","data/frontend/a:stream","data/frontend/x\\y","data/frontend/a."]{assert!(!allowed(p,"homestore"),"{p}")}
        assert!(!allowed("data/database.sqlite","homestore"));
        assert!(allowed("data/frontend/_nuxt/a.js","homestore"));
    }
    #[test]fn rejects_runtime_data_and_bad_manifest(){
        let path=std::env::temp_dir().join(format!("update-test-{}.zip",crate::item_write::fresh_code().unwrap()));
        let mut z=zip::ZipWriter::new(File::create(&path).unwrap());
        z.start_file("data/database.sqlite",zip::write::SimpleFileOptions::default()).unwrap();z.write_all(b"private").unwrap();z.finish().unwrap();
        assert!(verify_archive(&path,"1.0.0","linux","homestore",||Ok(())).is_err());
        fs::remove_file(path).unwrap();
    }
}
