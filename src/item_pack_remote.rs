//! Network assets in portable packs. No proxy, cookies, credentials, private
//! addresses or automatic redirects. Resolve once and pin the validated IPs.
use crate::{ApiError,item_pack::{Asset,Pack,Selection,MAX_BYTES}};
use serde_json::{json,Value};
use std::{collections::BTreeMap,net::{IpAddr,Ipv4Addr,Ipv6Addr},sync::{Arc,Mutex,OnceLock},time::{Duration,Instant}};
type Result<T>=std::result::Result<T,ApiError>;
fn bad(s:&str)->ApiError{ApiError::Validation("pack".into(),s.into())}
const MAX_REMOTE:usize=128;
const MAX_JOBS:usize=4;
type Jobs=BTreeMap<(i64,String),(Option<String>,Progress)>;
static JOBS:OnceLock<Mutex<Jobs>>=OnceLock::new();
fn jobs()->&'static Mutex<Jobs>{JOBS.get_or_init(||Mutex::new(BTreeMap::new()))}
#[derive(Clone)]
pub(crate) struct Progress(Arc<Mutex<Value>>,Arc<tokio::sync::Notify>);
impl Progress{
    pub(crate) fn new()->Self{Self(Arc::new(Mutex::new(json!({"stage":"reading","current":0,"total":0}))),Arc::new(tokio::sync::Notify::new()))}
    pub(crate) fn set(&self,stage:&str,current:usize,total:usize,name:Option<&str>){
        if let Ok(mut v)=self.0.lock(){if v["stage"]!="cancelling"&&v["stage"]!="committing"{*v=json!({"stage":stage,"current":current,"total":total,"name":name});}}
    }
    pub(crate) fn detail(&self,kind:&str,name:&str){
        if let Ok(mut v)=self.0.lock(){if v["stage"]=="saving"{v["detail_kind"]=json!(kind);v["detail_name"]=json!(name);}}
    }
    fn network(&self,phase:&str,host:&str,received:u64,total:Option<u64>){
        if let Ok(mut v)=self.0.lock(){if v["stage"]=="downloading"{v["phase"]=json!(phase);v["host"]=json!(host);v["received_bytes"]=json!(received);v["total_bytes"]=json!(total);}}
    }
    fn value(&self)->Value{self.0.lock().map(|v|v.clone()).unwrap_or(Value::Null)}
    pub(crate) fn check(&self)->Result<()>{
        if self.0.lock().map_err(|_|ApiError::Internal)?["stage"]=="cancelling"{return Err(bad("Import cancelled"))}Ok(())
    }
    fn cancel(&self)->Result<bool>{
        let mut v=self.0.lock().map_err(|_|ApiError::Internal)?;
        if v["stage"]=="committing"{return Ok(false)}
        v["stage"]=json!("cancelling");
        self.1.notify_one();Ok(true)
    }
    pub(crate) fn begin_commit(&self)->Result<()>{
        let mut v=self.0.lock().map_err(|_|ApiError::Internal)?;
        if v["stage"]=="cancelling"{return Err(bad("Import cancelled"))}
        *v=json!({"stage":"committing","current":0,"total":0});Ok(())
    }
    pub(crate) async fn cancelled(&self){
        loop{if self.check().is_err(){return}self.1.notified().await;}
    }
}
pub(crate) struct Job{key:(i64,String),pub progress:Progress}
impl Job{
    pub(crate) fn start(owner:i64,credential:Option<String>,h:&axum::http::HeaderMap)->Result<Self>{
        let id=match h.get("x-homestore-pack-job"){
            Some(v)=>v.to_str().ok().filter(|s|(32..=128).contains(&s.len())&&s.bytes().all(|b|b.is_ascii_hexdigit())).ok_or_else(||bad("Invalid import job"))?.to_owned(),
            None=>crate::auth::random_token()?,
        };
        let mut map=jobs().lock().map_err(|_|ApiError::Internal)?;
        if map.len()>=MAX_JOBS||map.keys().any(|(o,_)|*o==owner){return Err(bad("Another import is running"))}
        let key=(owner,id);
        let progress=Progress::new();
        map.insert(key.clone(),(credential,progress.clone()));Ok(Self{key,progress})
    }
}
impl Drop for Job{fn drop(&mut self){if let Ok(mut m)=jobs().lock(){m.remove(&self.key);}}}
// Match the exact session that started this job, without waiting on the
// database write lock. These endpoints can only inspect or cancel that job.
fn find_job(single_owner:i64,id:&str,h:&axum::http::HeaderMap)->Result<Option<Progress>>{
    let token=if single_owner>0{None}else{Some(crate::auth::token(h,false).ok_or(ApiError::Unauthorized)?)};
    let map=jobs().lock().map_err(|_|ApiError::Internal)?;
    Ok(map.iter().find(|((owner,key),(credential,_))|key==id&&if single_owner>0{*owner==single_owner&&credential.is_none()}else{credential==&token}).map(|(_,(_,p))|p.clone()))
}
pub(crate) fn status(single_owner:i64,id:String,h:&axum::http::HeaderMap)->Result<Value>{
    Ok(find_job(single_owner,&id,h)?.map(|p|p.value()).unwrap_or(Value::Null))
}
pub(crate) fn cancel(single_owner:i64,id:String,h:&axum::http::HeaderMap)->Result<Value>{
    let p=find_job(single_owner,&id,h)?.ok_or(ApiError::Missing)?;
    Ok(json!({"accepted":p.cancel()?}))
}
fn public_v4(ip:Ipv4Addr)->bool{
    let [a,b,c,_]=ip.octets();
    !(a==0||a==10||a==127||a>=224||(a==100&&(64..=127).contains(&b))||(a==169&&b==254)||(a==172&&(16..=31).contains(&b))||(a==192&&(b==168||(b==0&&(c==0||c==2))||(b==88&&c==99)))||(a==198&&(b==18||b==19||(b==51&&c==100)))||(a==203&&b==0&&c==113))
}
fn public_v6(ip:Ipv6Addr)->bool{
    let s=ip.segments();
    (s[0]&0xe000)==0x2000&&s[0]!=0x2002&&s[0]!=0x3fff&&!(s[0]==0x2001&&(s[1]<0x0200||s[1]==0x0db8))
}
fn public(ip:IpAddr)->bool{match ip{IpAddr::V4(v)=>public_v4(v),IpAddr::V6(v)=>public_v6(v)}}
pub(crate) fn url(raw:&str)->Result<reqwest::Url>{
    if raw.len()>4096||raw.chars().any(char::is_control){return Err(bad("Invalid remote URL"))}
    let u=reqwest::Url::parse(raw).map_err(|_|bad("Invalid remote URL"))?;
    let host=u.host_str().ok_or_else(||bad("Invalid remote URL"))?;
    if u.scheme()!="https"||!u.username().is_empty()||u.password().is_some()||u.port_or_known_default()!=Some(443)||u.fragment().is_some()||host.parse::<IpAddr>().is_ok()||host.contains(':')||!host.contains('.')||host.ends_with('.')||host.ends_with(".local")||host.ends_with(".localhost")||host.ends_with(".internal"){
        return Err(bad("Unsafe remote URL"));
    }
    Ok(u)
}
fn request_failure(e:reqwest::Error,fallback:&str)->ApiError{
    if e.is_timeout(){bad("timeout")}else{bad(fallback)}
}
fn detail(e:&ApiError)->String{
    match e{
        ApiError::Validation(_,s) if s=="Unsafe remote URL"||s=="Invalid remote URL"=>"unsafe".into(),
        ApiError::Validation(_,s) if s=="Remote file too large"=>"too_large".into(),
        ApiError::Validation(_,s) if s=="Remote download timeout"=>"timeout".into(),
        ApiError::Validation(_,s) if matches!(s.as_str(),"dns"|"connect"|"timeout"|"transfer"|"html"|"empty"|"redirect")||s.starts_with("http:")=>s.clone(),
        _=>"download".into(),
    }
}
fn retryable(code:&str)->bool{
    matches!(code,"dns"|"connect"|"timeout"|"transfer"|"http:408"|"http:500"|"http:502"|"http:503"|"http:504")
}
fn asset_error(asset:&Asset,code:&str)->ApiError{
    ApiError::Validation("pack_remote".into(),json!({"name":asset.name,"url":asset.url,"detail":code}).to_string())
}
async fn fetch_with_retry(raw:&str,limit:usize,p:&Progress)->Result<Vec<u8>>{
    match fetch(raw,limit,p).await{
        Err(e) if retryable(&detail(&e))=>{
            tokio::time::sleep(Duration::from_millis(500)).await;
            p.check()?;
            fetch(raw,limit,p).await
        }
        result=>result,
    }
}
async fn fetch(raw:&str,limit:usize,p:&Progress)->Result<Vec<u8>>{
    let mut target=url(raw)?;
    for hop in 0..=4{
        let host=target.host_str().ok_or_else(||bad("Invalid remote URL"))?.to_owned();
        p.network("resolving",&host,0,None);
        let addrs=tokio::time::timeout(Duration::from_secs(8),tokio::net::lookup_host((host.as_str(),443))).await.map_err(|_|bad("timeout"))?.map_err(|_|bad("dns"))?.collect::<Vec<_>>();
        if addrs.is_empty(){return Err(bad("dns"))}if addrs.iter().any(|a|!public(a.ip())){return Err(bad("Unsafe remote URL"))}
        let client=reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(8)).timeout(Duration::from_secs(20))
            .resolve_to_addrs(&host,&addrs).build().map_err(|_|bad("connect"))?;
        p.network("connecting",&host,0,None);
        let mut r=client.get(target.clone()).header("User-Agent","HomeStore/ItemPack").send().await.map_err(|e|request_failure(e,"connect"))?;
        if r.status().is_redirection(){
            if hop==4{return Err(bad("redirect"))}
            let location=r.headers().get(reqwest::header::LOCATION).and_then(|v|v.to_str().ok()).ok_or_else(||bad("redirect"))?;
            target=url(target.join(location).map_err(|_|bad("redirect"))?.as_str())?;
            continue
        }
        if !r.status().is_success(){return Err(bad(&format!("http:{}",r.status().as_u16())))}
        let ct=r.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v|v.to_str().ok()).unwrap_or("");
        if ct.split(';').next().is_some_and(|s|s.trim().eq_ignore_ascii_case("text/html")||s.trim().eq_ignore_ascii_case("application/xhtml+xml")){return Err(bad("html"))}
        if r.content_length().is_some_and(|n|n>limit as u64){return Err(bad("Remote file too large"))}
        let total=r.content_length();
        let mut bytes=Vec::new();
        p.network("receiving",&host,0,total);
        while let Some(chunk)=r.chunk().await.map_err(|e|request_failure(e,"transfer"))?{
            if bytes.len().saturating_add(chunk.len())>limit{return Err(bad("Remote file too large"))}
            bytes.extend_from_slice(&chunk);
            p.network("receiving",&host,bytes.len() as u64,total);
        }
        if bytes.is_empty(){return Err(bad("empty"))}
        return Ok(bytes)
    }
    Err(bad("redirect"))
}
#[derive(Clone,Debug)]
struct Ref{index:usize,kind:u8,pos:usize,asset:Asset}
#[derive(Clone,Debug)]
pub(crate) struct FailedAsset{pub index:usize,pub kind:u8,pub asset:Asset,pub reason:&'static str}
pub(crate) fn warning_summary(rows:&[FailedAsset])->Value{
    json!(rows.iter().map(|r|json!({"name":r.asset.name,"reason":r.reason})).collect::<Vec<_>>())
}
pub(crate) async fn prepare(pack:&mut Pack,sel:&Selection,p:&Progress)->Result<Vec<FailedAsset>>{
    p.check()?;
    let mut refs=Vec::new();
    let mut seen=std::collections::BTreeSet::new();
    for choice in &sel.selected{
        if !seen.insert(choice.index){return Err(bad("Invalid or duplicate item selection"))}
        let x=pack.items.get(choice.index).ok_or_else(||bad("Invalid or duplicate item selection"))?;
        let mut push=|a:&Asset,kind,pos|{if a.url.is_some(){refs.push(Ref{index:choice.index,kind,pos,asset:a.clone()});}};
        if sel.options.images{
            for(i,a)in x.images.iter().enumerate(){push(a,0,i)}
            if sel.options.vendor{if let Some(a)=&x.vendor_logo{push(a,2,0)}}
        }
        if sel.options.files{for(i,a)in x.files.iter().enumerate(){push(a,1,i)}}
    }
    let mut urls=BTreeMap::<String,String>::new();
    for r in &refs{let u=r.asset.url.as_ref().ok_or(ApiError::Internal)?;urls.entry(u.clone()).or_insert_with(||r.asset.name.clone());}
    if sel.download_remote&&urls.len()>MAX_REMOTE{return Err(bad("Too many remote files"))}
    let mut warnings=Vec::new();
    let mut cache=BTreeMap::<String,std::result::Result<String,(&'static str,String)>>::new();
    let mut bytes_used=pack.assets.values().map(Vec::len).sum::<usize>();
    let started=Instant::now();
    if sel.download_remote{
        let total=urls.len();
        for(i,(u,name))in urls.into_iter().enumerate(){
            p.check()?;
            p.set("downloading",i,total,Some(&name));
            let remaining=Duration::from_secs(300).saturating_sub(started.elapsed()).min(Duration::from_secs(60));
            let limit=crate::item_files::MAX_FILE.min(MAX_BYTES.saturating_sub(bytes_used));
            let result=if remaining.is_zero(){Err(bad("Remote download timeout"))}else{
                tokio::select!{
                    biased;
                    _=p.cancelled()=>return Err(bad("Import cancelled")),
                    result=tokio::time::timeout(remaining,fetch_with_retry(&u,limit,p))=>match result{Ok(v)=>v,Err(_)=>Err(bad("Remote download timeout"))},
                }
            };
            let state=match result{
                Ok(data)=>{
                    let h=crate::data_packs::image_hash(&data);
                    if !pack.assets.contains_key(&h){bytes_used+=data.len();pack.assets.insert(h.clone(),data);}
                    Ok(h)
                },
                Err(e)=>{
                    let code=detail(&e);
                    let reason=match code.as_str(){"unsafe"=>"unsafe","too_large"=>"too_large",_=>"download"};
                    Err((reason,code))
                },
            };
            cache.insert(u,state);
            p.set("downloading",i+1,total,Some(&name));
        }
    }
    p.set("validating",0,refs.len(),None);
    let total_refs=refs.len();
    // Process in reverse index order so removal never shifts an unprocessed reference.
    refs.sort_by_key(|r|(r.index,r.kind,r.pos));
    let mut image_checks=BTreeMap::new();
    for (i,r) in refs.into_iter().rev().enumerate(){
        p.check()?;
        p.set("validating",i,total_refs,Some(&r.asset.name));
        let u=r.asset.url.as_ref().ok_or(ApiError::Internal)?;
        let result=if !sel.download_remote{Err(("disabled","disabled".to_owned()))}else{match cache.get(u).ok_or(ApiError::Internal)?{
            Ok(h)=>{
                if !r.asset.sha256.is_empty()&&r.asset.sha256!=*h{Err(("checksum","checksum".to_owned()))}
                else if r.kind!=1&&! *image_checks.entry(h.clone()).or_insert_with(||crate::image_write::inspect(&pack.assets[h]).is_ok()){Err(("invalid_image","invalid_image".to_owned()))}
                else if r.kind==1&&r.asset.name.to_ascii_lowercase().ends_with(".pdf")&&!pack.assets[h].starts_with(b"%PDF-"){Err(("invalid_file","invalid_file".to_owned()))}
                else{Ok(h.clone())}
            },Err((reason,code))=>Err((*reason,code.clone())),
        }};
        let item=&mut pack.items[r.index];
        match result{
            Ok(h)=>{
                let a=match r.kind{0=>&mut item.images[r.pos],1=>&mut item.files[r.pos],_=>item.vendor_logo.as_mut().ok_or(ApiError::Internal)?};
                a.sha256=h;a.url=None;
            }
            Err((reason,code))=>{
                if sel.download_remote&&!sel.skip_unavailable{return Err(asset_error(&r.asset,&code))}
                warnings.push(FailedAsset{index:r.index,kind:r.kind,asset:r.asset,reason});
                match r.kind{0=>{item.images.remove(r.pos);},1=>{item.files.remove(r.pos);},_=>{item.vendor_logo=None;}}
            }
        }
    }
    p.check()?;p.set("validating",total_refs,total_refs,None);Ok(warnings)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn cancellation_and_commit_are_mutually_exclusive(){
        let p=Progress::new();
        assert!(p.cancel().unwrap());assert!(p.check().is_err());assert!(p.begin_commit().is_err());
        p.set("saving",1,2,None);assert_eq!(p.value()["stage"],"cancelling");
        let p=Progress::new();
        p.begin_commit().unwrap();assert!(!p.cancel().unwrap());assert!(p.check().is_ok());
    }
    #[tokio::test]async fn cancellation_wakes_pending_download(){
        let p=Progress::new();let c=p.clone();
        let task=tokio::spawn(async move{c.cancelled().await;});
        p.cancel().unwrap();
        tokio::time::timeout(Duration::from_secs(1),task).await.unwrap().unwrap();
    }
    #[test]fn progress_and_cancellation_are_scoped_to_the_starting_session(){
        let id="ab".repeat(24);
        let token="12".repeat(64);
        let mut h=axum::http::HeaderMap::new();
        h.insert("x-homestore-pack-job",id.parse().unwrap());
        h.insert("authorization",format!("Bearer {token}").parse().unwrap());
        let job=Job::start(987654321,Some(token),&h).unwrap();
        assert_eq!(status(0,id.clone(),&h).unwrap()["stage"],"reading");
        let mut other=h.clone();
        other.insert("authorization",format!("Bearer {}","34".repeat(64)).parse().unwrap());
        assert!(status(0,id.clone(),&other).unwrap().is_null());
        assert!(cancel(0,id.clone(),&other).is_err());
        assert!(cancel(987654321,id.clone(),&h).is_err());
        assert_eq!(cancel(0,id.clone(),&h).unwrap()["accepted"],true);
        assert!(job.progress.check().is_err());
        drop(job);
        assert!(status(0,id,&h).unwrap().is_null());
    }
    #[test]fn cancelled_commit_gate_rolls_back_sqlite_transaction(){
        let mut c=rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE sample(id INTEGER PRIMARY KEY);").unwrap();
        let p=Progress::new();
        {
            let tx=c.transaction().unwrap();
            tx.execute("INSERT INTO sample VALUES(1)",[]).unwrap();
            p.cancel().unwrap();
            assert!(p.begin_commit().is_err());
            // Production writes::run propagates this error and drops its transaction.
        }
        assert_eq!(c.query_row("SELECT count(*) FROM sample",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }
    #[test]fn remote_error_details_and_retry_policy(){
        let a:Asset=serde_json::from_value(json!({"name":"datasheet.pdf","url":"https://example.com/a.pdf"})).unwrap();
        let err=asset_error(&a,&detail(&bad("http:503")));
        let ApiError::Validation(field,message)=err else{panic!("expected validation error")};
        let payload:Value=serde_json::from_str(&message).unwrap();
        assert_eq!(field,"pack_remote");
        assert_eq!(payload,json!({"name":"datasheet.pdf","url":"https://example.com/a.pdf","detail":"http:503"}));
        for code in ["dns","connect","timeout","transfer","http:503"]{assert!(retryable(code))}
        for code in ["http:403","http:404","unsafe","too_large","html"]{assert!(!retryable(code))}
        assert_eq!(detail(&bad("Unsafe remote URL")),"unsafe");
        assert_eq!(detail(&bad("Remote file too large")),"too_large");
    }
    #[test]fn rejects_private_network_and_unsafe_urls(){
        for ip in ["127.0.0.1","10.0.0.1","169.254.169.254","192.168.1.1","100.64.0.1","::1","fc00::1","fe80::1","::ffff:127.0.0.1","2001:db8::1","2002:7f00:1::1"]{assert!(!public(ip.parse().unwrap()),"{ip}")}
        for ip in ["8.8.8.8","1.1.1.1","2606:4700:4700::1111"]{assert!(public(ip.parse().unwrap()),"{ip}")}
        for u in ["http://example.com/a","https://127.0.0.1/a","https://[::1]/","https://u:p@example.com/","https://example.com:8443/","https://foo.local/","file:///etc/passwd","https://localhost/"]{assert!(url(u).is_err(),"{u}")}
        assert!(url("https://example.com/datasheet.pdf").is_ok());
    }
}
