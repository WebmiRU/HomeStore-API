//! S3-compatible backup transport. No SDK, redirects or unbounded responses.
//! Use the original Go keys and AWS SigV4 with a signed payload.
use crate::ApiError;
use hmac::{Hmac,Mac};
use reqwest::{blocking::{Body,Client as Http,Response},Url};
use serde_json::Value;
use sha2::{Digest,Sha256};
use std::{fs::File,io::{self,Read,Seek,SeekFrom,Write},time::Duration};

type Result<T>=std::result::Result<T,ApiError>;
fn bad(message:&str)->ApiError{ApiError::Validation("s3".into(),message.into())}
// Retry only transient transport failures. No retries for credentials,
// missing objects, corruption or other permanent validation errors.
fn transient(e:&ApiError)->bool{
    match e{
        ApiError::Validation(field,msg) if field=="s3"=>{
            matches!(msg.as_str(),"Не удалось подключиться к S3"|"Ошибка загрузки S3")||
            msg.strip_prefix("S3 вернул HTTP ").and_then(|n|n.parse::<u16>().ok())
                .is_some_and(|n|matches!(n,408|429|500|502|503|504))
        }
        _=>false,
    }
}
fn retry<T>(mut f:impl FnMut()->Result<T>)->Result<T>{
    for attempt in 0..3{
        match f(){
            Err(e) if attempt<2&&transient(&e)=>std::thread::sleep(Duration::from_millis(200u64<<attempt)),
            result=>return result,
        }
    }
    unreachable!()
}
fn hex(bytes:&[u8])->String{bytes.iter().map(|b|format!("{b:02x}")).collect()}
fn sha(bytes:&[u8])->String{hex(&Sha256::digest(bytes))}
fn mac(key:&[u8],data:&str)->Vec<u8>{
    let mut m=Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    m.update(data.as_bytes());m.finalize().into_bytes().to_vec()
}
// AWS query parameters require RFC3986 encoding and sorting, not form encoding.
fn encode(s:&str)->String{
    let mut out=String::new();
    for b in s.bytes(){
        if b.is_ascii_alphanumeric()||b"-._~".contains(&b){out.push(b as char)}
        else{out.push_str(&format!("%{b:02X}"))}
    }
    out
}
fn query(pairs:&[(&str,&str)])->String{
    let mut pairs=pairs.iter().map(|(k,v)|(encode(k),encode(v))).collect::<Vec<_>>();
    pairs.sort();
    pairs.into_iter().map(|(k,v)|format!("{k}={v}")).collect::<Vec<_>>().join("&")
}
fn valid_key(k:&str)->bool{
    !k.is_empty()&&k.len()<=1024&&k.bytes().all(|b|b.is_ascii_alphanumeric()||b"_./-".contains(&b))
        &&k.split('/').all(|p|!matches!(p,""|"."|".."))
}
fn host(u:&Url)->Result<String>{
    let h=u.host_str().ok_or_else(||bad("Некорректный адрес S3"))?;
    Ok(if let Some(p)=u.port(){format!("{h}:{p}")}else{h.into()})
}
struct Signature<'a>{method:&'a str,path:&'a str,query:&'a str,host:&'a str,payload:&'a str,date:&'a str,region:&'a str,access:&'a str,secret:&'a str}
fn authorization(s:Signature<'_>)->String{
    let day=&s.date[..8];
    let signed="host;x-amz-content-sha256;x-amz-date";
    let canonical=format!("{}\n{}\n{}\nhost:{}\nx-amz-content-sha256:{}\nx-amz-date:{}\n\n{signed}\n{}",s.method,s.path,s.query,s.host,s.payload,s.date,s.payload);
    let scope=format!("{day}/{}/s3/aws4_request",s.region);
    let msg=format!("AWS4-HMAC-SHA256\n{}\n{scope}\n{}",s.date,sha(canonical.as_bytes()));
    let k=mac(format!("AWS4{}",s.secret).as_bytes(),day);
    let k=mac(&k,s.region);let k=mac(&k,"s3");let k=mac(&k,"aws4_request");
    format!("AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={}",s.access,hex(&mac(&k,&msg)))
}
pub(crate) struct Object{pub key:String,pub size:u64}
pub(crate) struct S3{url:Url,base:String,region:String,access:String,secret:String,http:Http}
impl S3{
    pub(crate) fn new(profile:&Value)->Result<Self>{
        let row=crate::system::merge_s3_profiles(&serde_json::json!([profile]),&serde_json::json!([]))?;
        let p=&row[0];
        let field=|k:&str|p[k].as_str().unwrap_or("").to_owned();
        let mut url=Url::parse(&field("endpoint")).map_err(|_|bad("Некорректный адрес S3"))?;
        if !url.username().is_empty()||url.password().is_some()||url.query().is_some()||url.fragment().is_some(){
            return Err(bad("Некорректный адрес S3"))
        }
        let prefix=url.path().trim_end_matches('/').to_owned();
        let bucket=field("bucket");
        let base=if p["path_style"]==true{format!("{prefix}/{bucket}")}
        else{
            let domain=url.host_str().ok_or_else(||bad("Некорректный адрес S3"))?;
            if domain.starts_with('[')||domain.parse::<std::net::IpAddr>().is_ok(){
                return Err(bad("Для IP-адреса S3 используйте Path-style"))
            }
            url.set_host(Some(&format!("{bucket}.{domain}"))).map_err(|_|bad("Некорректный адрес S3"))?;
            prefix
        };
        let http=Http::builder().redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(1200))
            .build().map_err(|_|bad("Не удалось создать клиент S3"))?;
        Ok(Self{url,base,region:field("region"),access:field("access_key"),secret:field("secret_key"),http})
    }
    fn address(&self,key:Option<&str>,q:&str)->Result<Url>{
        let path=match key{
            Some(k) if valid_key(k)=>format!("{}/{k}",self.base),
            Some(_)=>return Err(bad("Некорректный ключ объекта S3")),
            None if self.base.is_empty()=>"/".to_owned(),
            None=>self.base.clone(),
        };
        let mut u=self.url.clone();u.set_path(&path);u.set_query(if q.is_empty(){None}else{Some(q)});
        if u.path()!=path||u.query().unwrap_or("")!=q{return Err(bad("Некорректный путь S3"))}
        Ok(u)
    }
    fn request(&self,method:reqwest::Method,key:Option<&str>,q:&str,payload:&str,body:Option<(Body,&str)>)->Result<Response>{
        let u=self.address(key,q)?;
        let h=host(&u)?;
        let date=chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let auth=authorization(Signature{method:method.as_str(),path:u.path(),query:q,host:&h,payload,date:&date,region:&self.region,access:&self.access,secret:&self.secret});
        let mut request=self.http.request(method,u).header("host",h).header("x-amz-date",date)
            .header("x-amz-content-sha256",payload).header("authorization",auth);
        if let Some((body,mime))=body{
            request=request.header("content-type",mime).body(body);
        }
        // Keep image requests bounded independently of large archive transfers.
        if key.is_some_and(|k|k.starts_with("images/src/")||k.starts_with("documents/")){request=request.timeout(Duration::from_secs(30));}
        let response=request.send().map_err(|_|bad("Не удалось подключиться к S3"))?;
        if response.status().is_success(){return Ok(response)}
        if response.status()==reqwest::StatusCode::NOT_FOUND{return Err(ApiError::Missing)}
        Err(bad(&format!("S3 вернул HTTP {}",response.status().as_u16())))
    }
    // A unique disposable object proves read/write/delete access. Never
    // replace or delete an object that was present before the probe.
    pub(crate) fn verify_setup(&self)->Result<()>{
        let key=format!("images/src/homestore-setup-{}.probe",crate::item_write::fresh_code()?);
        let data=b"HomeStore first-launch storage probe";
        match self.request(reqwest::Method::GET,Some(&key),"",&sha(b""),None){
            Err(ApiError::Missing)=>{},
            Ok(_)=>return Err(bad("Проверочный ключ S3 уже существует")),
            Err(e)=>return Err(e),
        }
        let result=(||->Result<()>{
            self.request(reqwest::Method::PUT,Some(&key),"",&sha(data),Some((Body::from(data.to_vec()),"application/octet-stream")))?;
            let mut got=Vec::new();self.get(&key,&mut got,1024)?;
            if got!=data{return Err(bad("Не совпадают данные проверочного объекта S3"))}
            Ok(())
        })();
        let removed=self.request(reqwest::Method::DELETE,Some(&key),"",&sha(b""),None);
        if let Err(e)=result{return Err(e)}
        removed?;
        match self.request(reqwest::Method::GET,Some(&key),"",&sha(b""),None){
            Err(ApiError::Missing)=>Ok(()),
            _=>Err(bad("Не удалось подтвердить удаление проверочного объекта S3")),
        }
    }
    pub(crate) fn put(&self,key:&str,file:File,size:u64)->Result<()>{self.put_file(key,file,size,"application/zip")}
    pub(crate) fn put_text(&self,key:&str,file:File,size:u64)->Result<()>{self.put_file(key,file,size,"text/plain; charset=utf-8")}
    fn put_file(&self,key:&str,mut file:File,size:u64,mime:&str)->Result<()>{
        if size==0||size>crate::backup::MAX_ARCHIVE as u64{return Err(bad("Некорректный размер архива"))}
        let mut h=Sha256::new();
        let actual=io::copy(&mut (&mut file).take(size+1),&mut HashWriter(&mut h)).map_err(|_|bad("Ошибка чтения архива"))?;
        if actual!=size{return Err(bad("Размер архива изменился"))}
        let digest=hex(&h.finalize());
        // Every attempt uses the same immutable object key, size and digest.
        retry(||{
            file.seek(SeekFrom::Start(0)).map_err(|_|bad("Ошибка чтения архива"))?;
            let body=file.try_clone().map_err(|_|bad("Ошибка чтения архива"))?;
            self.request(reqwest::Method::PUT,Some(key),"",&digest,Some((Body::sized(body,size),mime)))?;
            Ok(())
        })
    }
    pub(crate) fn get(&self,key:&str,out:&mut impl Write,limit:u64)->Result<u64>{
        let mut response=self.request(reqwest::Method::GET,Some(key),"",&sha(b""),None)?;
        let expected=response.content_length();
        if expected.is_some_and(|n|n>limit){return Err(bad("Объект S3 слишком большой"))}
        let n=io::copy(&mut (&mut response).take(limit+1),out).map_err(|_|bad("Ошибка загрузки S3"))?;
        if n==0||n>limit||expected.is_some_and(|e|e!=n){return Err(bad("Некорректный размер объекта S3"))}
        Ok(n)
    }
    // Content-addressed originals use the same key as the database and Go
    // storage. Refuse mismatched bytes instead of returning or overwriting
    // a corrupt object. No bucket-wide access or deletion is needed.
    pub(crate) fn get_original(&self,key:&str)->Result<Vec<u8>>{
        let hash=original_hash(key)?;
        retry(||{
            let mut b=Vec::new();self.get(key,&mut b,20*1024*1024)?;
            if sha(&b)!=hash{return Err(bad("Контрольная сумма изображения S3 не совпадает"))}
            Ok(b)
        })
    }
    pub(crate) fn put_original(&self,key:&str,data:&[u8],mime:&str)->Result<()>{
        let hash=original_hash(key)?;
        if data.is_empty()||data.len()>20*1024*1024||sha(data)!=hash{return Err(bad("Некорректное изображение S3"))}
        match self.get_original(key){
            Ok(existing) if existing==data=>return Ok(()),
            Ok(_)=>return Err(bad("Объект S3 с этим хешем уже существует")),
            Err(ApiError::Missing)=>{},
            Err(e)=>return Err(e),
        }
        retry(||{
            self.request(reqwest::Method::PUT,Some(key),"",hash,Some((Body::from(data.to_vec()),mime)))?;
            Ok(())
        })
    }
    pub(crate) fn list_backups(&self)->Result<Vec<Object>>{
        let mut out=Vec::new();let mut token=String::new();let mut tokens=std::collections::BTreeSet::new();
        for _ in 0..100{
            let mut params=vec![("list-type","2"),("max-keys","1000"),("prefix","backups/")];
            if !token.is_empty(){params.push(("continuation-token",&token));}
            let q=query(&params);
            let mut response=retry(||self.request(reqwest::Method::GET,None,&q,&sha(b""),None))?;
            let mut xml=String::new();
            if (&mut response).take(4*1024*1024+1).read_to_string(&mut xml).map_err(|_|bad("Некорректный ответ S3"))?>4*1024*1024{
                return Err(bad("Слишком большой список S3"))
            }
            let doc=roxmltree::Document::parse(&xml).map_err(|_|bad("Некорректный XML S3"))?;
            let root=doc.root_element();
            if root.tag_name().name()!="ListBucketResult"{return Err(bad("Некорректный список S3"))}
            let child=|n:roxmltree::Node<'_, '_>,name:&str|->Option<String>{
                n.children().find(|c|c.has_tag_name(name)).and_then(|c|c.text()).map(str::to_owned)
                .or_else(||n.children().find(|c|c.is_element()&&c.tag_name().name()==name).and_then(|c|c.text()).map(str::to_owned))
            };
            for n in root.children().filter(|n|n.is_element()&&n.tag_name().name()=="Contents"){
                let key=child(n,"Key").ok_or_else(||bad("Нет ключа объекта S3"))?;
                let size=child(n,"Size").and_then(|x|x.parse().ok()).ok_or_else(||bad("Нет размера объекта S3"))?;
                out.push(Object{key,size});
                if out.len()>100000{return Err(bad("Слишком много объектов S3"))}
            }
            match child(root,"IsTruncated").as_deref(){
                Some("false")=>return Ok(out),
                Some("true")=>{},
                _=>return Err(bad("Некорректная пагинация S3"))
            }
            token=child(root,"NextContinuationToken").filter(|s|!s.is_empty()&&s.len()<=8192).ok_or_else(||bad("Некорректная пагинация S3"))?;
            if !tokens.insert(token.clone()){return Err(bad("Повторяющийся токен S3"))}
        }
        Err(bad("Слишком много страниц S3"))
    }
}
fn original_hash(key:&str)->Result<&str>{
    let filename=key.strip_prefix("images/src/").filter(|f|crate::media::valid_filename(f))
        .or_else(||key.strip_prefix("documents/").filter(|_|crate::item_files::valid_key(key)))
        .ok_or_else(||bad("Некорректный ключ файла S3"))?;
    Ok(&filename[..64])
}
struct HashWriter<'a>(&'a mut Sha256);
impl Write for HashWriter<'_>{
    fn write(&mut self,b:&[u8])->io::Result<usize>{self.0.update(b);Ok(b.len())}
    fn flush(&mut self)->io::Result<()>{Ok(())}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn canonical_query_and_safe_paths(){
        assert_eq!(query(&[("prefix","backups/"),("continuation-token","a+b/="),("list-type","2")]),"continuation-token=a%2Bb%2F%3D&list-type=2&prefix=backups%2F");
        assert!(valid_key("backups/homestore-20261211T000000Z.zip"));
        for k in ["","/a","a//b","a/../b","a/./b","a?b","a%2fb"]{assert!(!valid_key(k));}
    }
    #[test]
    fn hmac_matches_rfc4231(){
        assert_eq!(hex(&mac(&[0x0b;20],"Hi There")),"b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
    }
}
