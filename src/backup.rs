//! Go-compatible logical ZIP backups, without an external database utility.
//! Validate archive and schema before changing the destination database.
use crate::{ApiError,image_write,media};
use rusqlite::{Connection,OptionalExtension,TransactionBehavior,params,types::ValueRef};
use serde::{Deserialize,Serialize};
use serde_json::Value;
use sha2::{Digest,Sha256};
use std::{collections::{BTreeMap,BTreeSet},fs,io::{Read,Write,Seek},path::Path};
use zip::{ZipArchive,ZipWriter,write::SimpleFileOptions,CompressionMethod};
// Keep the ZIP below the classic ZIP offset and S3 single-PUT limits.
pub(crate) const MAX_ARCHIVE:usize=4_000_000_000;
// Logical rows are still materialized. Keep their aggregate ceiling independent of media.
pub(crate) const MAX_DATA:usize=256*1024*1024;
pub(crate) const MAX_TABLE:usize=64*1024*1024;
const MAX_IMAGE:usize=20*1024*1024;
#[path="backup_stream.rs"] mod stream;
use stream::{write_table,scan_table};
const TABLES:&[&str]=&["image","user","unit","property_group","dictionary","dictionary_value","warehouse","category","vendor","store","property","item","font","label_preset","label_preset_style","label_list","code","option","access_grant","item_property","item_partial_property","item_partial_remaining","image_m2m_warehouse","image_m2m_category","image_m2m_store","image_m2m_item","image_m2m_label_preset","label_list_m2m_item","label_list_m2m_store","stock_operation","stock_operation_item","thumbnail","user_token","audit_log","file","inventory","inventory_entry","inventory_event","item_file","import_catalog_match","import_pending_asset","item_favorite"];
pub(crate) const INVENTORY_TABLES:&[&str]=&["inventory","inventory_entry","inventory_event"];
pub(crate) fn compatible_tables(source:&BTreeSet<&str>,dest:&BTreeSet<&str>)->bool{
    let mut dest=dest.clone();
    for t in ["item_file","import_catalog_match","import_pending_asset","label_preset_style","item_favorite"]{if !source.contains(t){dest.remove(t);}}
    if source==&dest{return true}
    let added=INVENTORY_TABLES.iter().copied().collect::<BTreeSet<_>>();
    added.is_subset(&dest)&&added.is_disjoint(source)&&source==&dest.difference(&added).copied().collect::<BTreeSet<_>>()
}
const IGNORE:&[&str]=&["migrations","image_upload","homestore_go_migrations","rust_image_upload","users","password_reset_tokens","sessions","cache","cache_locks","jobs","job_batches","failed_jobs"];
#[derive(Clone,Debug,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Options{pub include_images:bool,pub include_config:bool,pub include_db_credentials:bool,pub include_s3_credentials:bool}
#[derive(Debug,Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest{format:String,dialect:String,created:String,options:Options,tables:Vec<String>,sequences:BTreeMap<String,i64>,image_count:usize}
#[derive(Deserialize,Serialize)]
#[serde(deny_unknown_fields)]
struct Table{columns:Vec<String>,rows:Vec<Vec<Option<String>>>}
type Result<T>=std::result::Result<T,ApiError>;
fn bad(s:&str)->ApiError{ApiError::Validation("backup".into(),s.into())}
fn io<T>(r:std::io::Result<T>)->Result<T>{r.map_err(|e|{eprintln!("backup I/O: {e}");bad("Ошибка чтения или записи архива")})}
fn zip<T>(r:zip::result::ZipResult<T>)->Result<T>{r.map_err(|e|{eprintln!("backup ZIP: {e}");bad("Некорректный ZIP-архив")})}
fn ident(s:&str)->bool{!s.is_empty()&&s.len()<=128&&s.bytes().enumerate().all(|(i,b)|b.is_ascii_lowercase()||b==b'_'||(i>0&&b.is_ascii_digit()))}
fn qi(s:&str)->String{format!("\"{s}\"")}
fn schema(c:&Connection)->Result<Vec<String>>{
    let mut s=c.prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'")?;
    let found=s.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<BTreeSet<_>>>()?;
    if found.iter().any(|t|!TABLES.contains(&t.as_str())&&!IGNORE.contains(&t.as_str())){return Err(bad("В базе есть неизвестная таблица; создание архива остановлено"))}
    for t in ["user","item","store","image","user_token"]{if !found.contains(t){return Err(bad("Неполная схема базы"))}}
    Ok(TABLES.iter().filter(|t|found.contains(**t)).map(|t|t.to_string()).collect())
}
fn columns(c:&Connection,t:&str)->Result<Vec<(String,String)>>{
    let mut s=c.prepare("SELECT name,type FROM pragma_table_xinfo(?1) WHERE hidden=0 ORDER BY cid")?;
    let v=s.query_map([t],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    if v.is_empty()||v.iter().any(|(n,_)|!ident(n))||!v.iter().any(|(n,_)|n=="id"){return Err(bad("Неизвестная структура таблицы"))}Ok(v)
}
pub(crate) fn compatibility_schema(c:&Connection)->Result<Value>{
    let mut out=serde_json::Map::new();
    for t in schema(c)?{
        out.insert(t.clone(),serde_json::json!(columns(c,&t)?.into_iter().map(|(n,_)|n).collect::<Vec<_>>()));
    }
    Ok(Value::Object(out))
}
fn revoke(t:&Table,row:&mut [Option<String>],now:&str)->Result<()>{
    let ti=t.columns.iter().position(|k|k=="token").ok_or_else(||bad("Неполная таблица токенов"))?;
    let ri=t.columns.iter().position(|k|k=="revoked_at").ok_or_else(||bad("Неполная таблица токенов"))?;
    let mut b=[0u8;64];getrandom::getrandom(&mut b).map_err(|_|ApiError::Internal)?;
    row[ti]=Some(b.iter().map(|n|format!("{n:02x}")).collect());if row[ri].is_none(){row[ri]=Some(now.to_owned())}Ok(())
}
fn read_table(c:&Connection,t:&str,now:&str)->Result<Table>{
    let cols=columns(c,t)?.into_iter().map(|(n,_)|n).collect::<Vec<_>>();
    let mut s=c.prepare(&format!("SELECT {} FROM {} ORDER BY id",cols.iter().map(|n|qi(n)).collect::<Vec<_>>().join(","),qi(t)))?;
    let mut rows=s.query([])?;let mut result=Table{columns:cols,rows:Vec::new()};let mut size=0usize;
    while let Some(r)=rows.next()?{
        let mut row=Vec::new();
        for i in 0..result.columns.len(){
            let v=match r.get_ref(i)?{
                ValueRef::Null=>None,ValueRef::Integer(n)=>Some(n.to_string()),ValueRef::Real(n) if n.is_finite()=>Some(n.to_string()),
                ValueRef::Text(s)=>Some(std::str::from_utf8(s).map_err(|_|bad("Некорректный UTF-8"))?.to_owned()),_=>return Err(bad("Неподдерживаемое значение в таблице"))
            };
            size=size.saturating_add(v.as_ref().map_or(8,|s|s.len()+16));
            if size>MAX_TABLE{return Err(bad("Таблица слишком велика для архива"))}row.push(v);
        }
        if t=="user_token"{revoke(&result,&mut row,now)?;}result.rows.push(row);
    }Ok(result)
}
// The same logical values and token revocation as a portable backup, without
// a physical SQLite dump. The caller must take a consistent snapshot.
#[derive(Clone)]
pub(crate) struct TransferTable{
    pub name:String,pub columns:Vec<String>,pub rows:Vec<Vec<Option<String>>>,pub sequence:i64
}
pub(crate) fn transfer_snapshot(c:&Connection)->Result<Vec<TransferTable>>{
    let now:String=c.query_row("SELECT strftime('%Y-%m-%d %H:%M:%S','now')",[],|r|r.get(0))?;
    let mut out=Vec::new();let mut size=0usize;
    for name in schema(c)?{
        let table=read_table(c,&name,&now)?;
        let bytes=json_bytes(&table)?.len();
        size=size.saturating_add(bytes);
        if bytes>MAX_TABLE||size>MAX_DATA{return Err(bad("Данные превышают лимит переноса 256 МБ"))}
        let sequence=c.query_row("SELECT seq FROM sqlite_sequence WHERE name=?1",[&name],|r|r.get::<_,i64>(0)).optional()?.unwrap_or(0);
        out.push(TransferTable{name,columns:table.columns,rows:table.rows,sequence});
    }
    Ok(out)
}
#[cfg(test)]
pub(crate) fn write_postgres_archive<W:Write+Seek>(tables:Vec<TransferTable>,out:W,now:&str)->Result<Manifest>{
    let opt=Options{include_images:false,include_config:false,include_db_credentials:false,include_s3_credentials:false};
    let mut report=|_:&str,_:usize,_:usize|Ok(());
    let pending=begin_pg_archive(tables,out,now,opt,&mut report)?;
    Ok(finish_archive(pending,None,Value::Null,&mut report)?.0)
}
#[cfg(test)]
pub(crate) fn begin_pg_archive<W:Write+Seek>(tables:Vec<TransferTable>,out:W,now:&str,mut opt:Options,report:&mut Report<'_>)->Result<PendingArchive<W>>{
    if !opt.include_config{opt.include_db_credentials=false;opt.include_s3_credentials=false;}
    let names=tables.iter().map(|t|t.name.as_str()).collect::<BTreeSet<_>>();
    if names.len()!=tables.len()||names.iter().any(|n|!TABLES.contains(n))||["user","item","store","image","user_token"].iter().any(|n|!names.contains(n)){
        return Err(bad("Некорректный набор таблиц PostgreSQL"))
    }
    let mut m=Manifest{format:"homestore-backup-v1".into(),dialect:"postgres".into(),created:now.into(),options:opt,tables:Vec::new(),sequences:BTreeMap::new(),image_count:0};
    let mut z=ZipWriter::new(out);let mut size=0usize;let mut originals=BTreeMap::new();
    let total=tables.len();report("database",0,total)?;
    for(i,t) in tables.into_iter().enumerate(){
        if t.sequence<0||t.sequence==i64::MAX||t.columns.iter().any(|c|!ident(c))||!t.columns.iter().any(|c|c=="id")||t.columns.iter().collect::<BTreeSet<_>>().len()!=t.columns.len(){
            return Err(bad("Некорректная структура PostgreSQL"))
        }
        let mut v=Table{columns:t.columns,rows:Vec::new()};
        for mut row in t.rows{
            if row.len()!=v.columns.len(){return Err(bad("Некорректная строка PostgreSQL"))}
            if t.name=="user_token"{revoke(&v,&mut row,now)?;}
            v.rows.push(row);
        }
        if matches!(t.name.as_str(),"image"|"item_file")&&m.options.include_images{originals.extend(keys(&v,t.name=="item_file")?); }
        let encoded=json_bytes(&v)?;
        if encoded.len()>MAX_TABLE||size.saturating_add(encoded.len())>MAX_DATA{return Err(bad("Превышен лимит логических данных (256 МБ) или таблицы (64 МБ)"))}
        add(&mut z,&format!("data/{}.json",t.name),&encoded,&mut size)?;
        m.sequences.insert(t.name.clone(),t.sequence);m.tables.push(t.name);report("database",i+1,total)?;
    }
    if m.tables.len()+originals.len()+usize::from(m.options.include_config)+1>100000{return Err(bad("Слишком много файлов в архиве"))}
    Ok(PendingArchive{zip:z,manifest:m,size,originals})
}
// Stream PostgreSQL's native COPY JSON into the existing portable v1 format.
// The ZIP writer retains only one row, except for bounded image metadata.
pub(crate) enum PgEvent {
    Start(String,Vec<String>), Row(Vec<Option<String>>), End(i64),
}
pub(crate) struct PgArchiveWriter<'a,'r,W:Write+Seek>{
    pending:PendingArchive<W>, report:&'a mut Report<'r>, total:usize,
    table:Option<(String,Table)>, table_size:usize, count:usize,
}
impl<'a,'r,W:Write+Seek> PgArchiveWriter<'a,'r,W>{
    pub(crate) fn new(out:W,now:&str,mut opt:Options,total:usize,report:&'a mut Report<'r>)->Result<Self>{
        if !opt.include_config{opt.include_db_credentials=false;opt.include_s3_credentials=false;}
        report("database",0,total)?;
        let manifest=Manifest{format:"homestore-backup-v1".into(),dialect:"postgres".into(),created:now.into(),options:opt,tables:Vec::new(),sequences:BTreeMap::new(),image_count:0};
        Ok(Self{pending:PendingArchive{zip:ZipWriter::new(out),manifest,size:0,originals:BTreeMap::new()},report,total,table:None,table_size:0,count:0})
    }
    fn append(&mut self,bytes:&[u8])->Result<()>{
        self.table_size=self.table_size.saturating_add(bytes.len());
        self.pending.size=self.pending.size.saturating_add(bytes.len());
        let limit=if self.table.as_ref().is_some_and(|(n,_)|matches!(n.as_str(),"image"|"item_file")){MAX_TABLE}else{1_000_000_000};
        if self.table_size>limit||self.pending.size>MAX_ARCHIVE{return Err(bad("Превышен лимит таблицы или архива"))}
        io(self.pending.zip.write_all(bytes))
    }
    pub(crate) fn event(&mut self,event:PgEvent)->Result<()>{
        match event{
            PgEvent::Start(name,columns)=>{
                if self.table.is_some()||!TABLES.contains(&name.as_str())||self.pending.manifest.tables.contains(&name)||columns.len()>256||columns.iter().any(|c|!ident(c))||!columns.iter().any(|c|c=="id")||columns.iter().collect::<BTreeSet<_>>().len()!=columns.len(){return Err(bad("Некорректная структура PostgreSQL"))}
                let header=json_bytes(&columns)?;
                zip(self.pending.zip.start_file(format!("data/{name}.json"),SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).unix_permissions(0o600)))?;
                self.table=Some((name,Table{columns,rows:Vec::new()}));self.table_size=0;self.count=0;
                self.append(b"{\"columns\":")?;self.append(&header)?;self.append(b",\"rows\":[")?;
            },
            PgEvent::Row(mut row)=>{
                let (name,meta)=self.table.as_mut().ok_or_else(||bad("Нет активной таблицы"))?;
                if row.len()!=meta.columns.len(){return Err(bad("Некорректная строка PostgreSQL"))}
                if name=="user_token"{revoke(meta,&mut row,&self.pending.manifest.created)?;}
                let encoded=json_bytes(&row)?;
                if encoded.len()>16*1024*1024-1024{return Err(bad("Строка таблицы слишком велика"))}
                if matches!(name.as_str(),"image"|"item_file")&&self.pending.manifest.options.include_images{meta.rows.push(row);}
                if self.count>0{self.append(b",")?;}self.append(&encoded)?;
                self.count+=1;
                if self.count%4096==0{(self.report)("database",self.pending.manifest.tables.len(),self.total)?;}
            },
            PgEvent::End(sequence)=>{
                if sequence<0||sequence==i64::MAX||self.table.is_none(){return Err(bad("Некорректная последовательность ID"))}
                self.append(b"]}")?;
                let (name,meta)=self.table.take().ok_or(ApiError::Internal)?;
                if matches!(name.as_str(),"image"|"item_file")&&self.pending.manifest.options.include_images{self.pending.originals.extend(keys(&meta,name=="item_file")?);}
                self.pending.manifest.sequences.insert(name.clone(),sequence);
                self.pending.manifest.tables.push(name);
                (self.report)("database",self.pending.manifest.tables.len(),self.total)?;
            }
        }
        Ok(())
    }
    pub(crate) fn finish(self)->Result<PendingArchive<W>>{
        let m=&self.pending.manifest;
        if self.table.is_some()||m.tables.len()!=self.total||["user","item","store","image","user_token"].iter().any(|n|!m.tables.iter().any(|t|t.as_str()==*n))||m.tables.len()+self.pending.originals.len()+usize::from(m.options.include_config)+1>100000{return Err(bad("Неполный архив PostgreSQL"))}
        Ok(self.pending)
    }
}
fn keys(t:&Table,documents:bool)->Result<BTreeMap<String,String>>{
    let p=t.columns.iter().position(|x|x=="path").ok_or_else(||bad("Нет пути изображения"))?;
    let h=t.columns.iter().position(|x|x=="sha256").ok_or_else(||bad("Нет хеша изображения"))?;
    let mut out=BTreeMap::new();
    for row in &t.rows{
        if let Some(path)=row[p].as_ref().filter(|s|!s.is_empty()){
            let hash=row[h].as_ref().ok_or_else(||bad("Нет хеша изображения"))?;
            let filename=if documents{
                if !crate::item_files::valid_key(path){return Err(bad("Недопустимый путь вложения"))}
                path.strip_prefix("documents/").ok_or(ApiError::Internal)?
            }else{path.strip_prefix("images/src/").filter(|n|media::valid_filename(n)).ok_or_else(||bad("Недопустимый путь изображения"))?};
            if !filename.starts_with(&format!("{hash}.")){return Err(bad("Некорректный хеш файла"))}
            if out.insert(path.clone(),hash.clone()).is_some()&&!documents{return Err(bad("Повторяющийся путь изображения"))}
        }
    }Ok(out)
}
fn check_image(b:&[u8],hash:&str)->Result<()>{
    if b.len()>MAX_IMAGE||format!("{:x}",Sha256::digest(b))!=hash{return Err(bad("Контрольная сумма изображения не совпадает"))}Ok(())
}
fn read_image(root:&Path,path:&str,hash:&str)->Result<Vec<u8>>{
    let p=io(root.join(path).canonicalize())?;
    if !p.starts_with(root){return Err(bad("Изображение вне хранилища"))}
    let mut b=Vec::new();io(io(fs::File::open(p))?.take(MAX_IMAGE as u64+1).read_to_end(&mut b))?;check_image(&b,hash)?;Ok(b)
}
fn add<W:Write+Seek>(z:&mut ZipWriter<W>,name:&str,b:&[u8],size:&mut usize)->Result<()>{
    *size=size.saturating_add(b.len());if *size>MAX_ARCHIVE{return Err(bad("Архив превышает лимит 4 ГБ"))}
    zip(z.start_file(name,SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).unix_permissions(0o600)))?;
    io(z.write_all(b))
}
fn json_bytes<T:Serialize>(v:&T)->Result<Vec<u8>>{serde_json::to_vec(v).map_err(|_|ApiError::Internal)}
pub(crate) fn redact(mut cfg:Value,opt:&Options)->Value{
    if !opt.include_db_credentials{
        cfg["database"]["postgres"]=serde_json::json!({"host":"","port":5432,"database":"","user":"","password":"","ssl_mode":"require"});
    }
    if !opt.include_s3_credentials{if let Some(rows)=cfg["s3"].as_array_mut(){for v in rows{v["access_key"]=Value::String(String::new());v["secret_key"]=Value::String(String::new());}}}
    cfg
}
// Construct one remote client per archive, not one per image.
enum Originals<'a>{Local(&'a Path),Remote(crate::s3::S3)}
impl<'a> Originals<'a>{
    fn open(storage:Option<&'a media::ImageStore>)->Result<Self>{
        match storage.ok_or_else(||bad("Хранилище изображений недоступно"))?{
            media::ImageStore::Local(root)=>Ok(Self::Local(root)),
            media::ImageStore::Remote{profile,..}=>Ok(Self::Remote(crate::s3::S3::new(profile)?))
        }
    }
    fn read(&self,key:&str,hash:&str)->Result<Vec<u8>>{
        let b=match self{Self::Local(root)=>read_image(root,key,hash)?,Self::Remote(client)=>client.get_original(key).map_err(|_|bad("Не удалось прочитать оригинал S3 или его контрольная сумма не совпадает"))?};
        check_image(&b,hash)?;Ok(b)
    }
    fn put(&self,key:&str,b:&[u8],mime:&str)->Result<()>{
        match self{
            Self::Local(root)=>image_write::store_file(root,key,b),
            Self::Remote(client)=>client.put_original(key,b,mime).map_err(|_|bad("Не удалось восстановить оригинал S3; проверьте доступ и контрольную сумму"))
        }
    }
}
#[cfg(test)]
pub(crate) fn create<W:Write+Seek>(c:&Connection,root:Option<&Path>,cfg:Value,opt:Options,out:W)->Result<Manifest>{
    let storage=root.map(|p|media::ImageStore::Local(p.to_owned()));
    create_with_storage(c,storage.as_ref(),cfg,opt,out)
}
// Progress is a count of completed work units in the current stage, not
// elapsed-time or byte-based estimates. A callback error stops the archive
// before publication (for example a disconnected progress stream).
pub(crate) type Report<'a>=dyn FnMut(&str,usize,usize)->Result<()>+'a;
pub(crate) struct PendingArchive<W:Write+Seek>{
    zip:ZipWriter<W>,manifest:Manifest,size:usize,originals:BTreeMap<String,String>
}
#[cfg(test)]
fn create_with_storage<W:Write+Seek>(c:&Connection,storage:Option<&media::ImageStore>,cfg:Value,opt:Options,out:W)->Result<Manifest>{
    let mut report=|_:&str,_:usize,_:usize|Ok(());
    let pending=begin_archive(c,opt,out,&mut report)?;
    Ok(finish_archive(pending,storage,cfg,&mut report)?.0)
}
pub(crate) fn begin_archive<W:Write+Seek>(c:&Connection,mut opt:Options,out:W,report:&mut Report<'_>)->Result<PendingArchive<W>>{
    if !opt.include_config{opt.include_db_credentials=false;opt.include_s3_credentials=false;}
    let tables=schema(c)?;
    let now:String=c.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now')",[],|r|r.get(0))?;
    let mut m=Manifest{format:"homestore-backup-v1".into(),dialect:"sqlite".into(),created:now.clone(),options:opt,tables,sequences:BTreeMap::new(),image_count:0};
    let mut z=ZipWriter::new(out);let mut size=0usize;let mut originals=BTreeMap::new();
    let total=m.tables.len();report("database",0,total)?;
    // A structurally valid ZIP is not a recoverable backup if the source
    // already contains broken foreign keys (e.g. a legacy import).
    // Check within the same read snapshot, before publishing any archive.
    if let Some((table,rowid,parent))=c.query_row("PRAGMA foreign_key_check",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<i64>>(1)?,r.get::<_,String>(2)?))).optional()?{
        eprintln!("backup refused: foreign key violation in {table} row {rowid:?}, parent {parent}");
        return Err(bad("В базе нарушены внешние связи; резервная копия остановлена. Исходные данные не изменены"));
    }
    for(i,t)in m.tables.iter().enumerate(){
        // Images' metadata is bounded separately; large ordinary tables
        // (especially movements/audit) go directly to the ZIP row by row.
        if matches!(t.as_str(),"image"|"item_file"){
            let v=read_table(c,t,&now)?;
            if m.options.include_images{originals.extend(keys(&v,t=="item_file")?);}
            let encoded=json_bytes(&v)?;
            if encoded.len()>MAX_TABLE{return Err(bad("Метаданные изображений слишком велики"))}
            add(&mut z,&format!("data/{t}.json"),&encoded,&mut size)?;
        }else{
            write_table(c,t,&now,&mut z,&mut size,&mut ||report("database",i,total))?;
        }
        let seq=c.query_row("SELECT seq FROM sqlite_sequence WHERE name=?1",[t],|r|r.get::<_,i64>(0)).optional()?.unwrap_or(0);
        m.sequences.insert(t.clone(),seq);
        report("database",i+1,total)?;
    }
    if m.tables.len()+originals.len()+usize::from(m.options.include_config)+1>100000{return Err(bad("Слишком много файлов в архиве"))}
    Ok(PendingArchive{zip:z,manifest:m,size,originals})
}
pub(crate) fn finish_archive<W:Write+Seek>(pending:PendingArchive<W>,storage:Option<&media::ImageStore>,cfg:Value,report:&mut Report<'_>)->Result<(Manifest,W)>{
    let PendingArchive{zip:mut z,manifest:mut m,mut size,originals}=pending;
    let total=originals.len();report("images",0,total)?;
    if m.options.include_images&&!originals.is_empty(){
        let images=Originals::open(storage)?;
        for (k,h) in originals{
            add(&mut z,&k,&images.read(&k,&h)?,&mut size)?;
            m.image_count+=1;report("images",m.image_count,total)?;
        }
    }
    let count=usize::from(m.options.include_config);report("config",0,count)?;
    if m.options.include_config{
        let config=json_bytes(&redact(cfg,&m.options))?;
        if config.len()>1024*1024{return Err(bad("Слишком большая конфигурация"))}
        add(&mut z,"config.json",&config,&mut size)?;report("config",1,1)?;
    }
    report("archive",0,1)?;
    let manifest=json_bytes(&m)?;
    if manifest.len()>1024*1024{return Err(bad("Слишком большой манифест"))}
    add(&mut z,"manifest.json",&manifest,&mut size)?;
    let out=zip(z.finish())?;Ok((m,out))
}
pub(crate) fn validate_archive<R:Read+Seek>(input:R)->Result<()>{
    let mut z=zip(ZipArchive::new(input))?;
    validate(&mut z,false)?;Ok(())
}
fn entry<R:Read+Seek>(z:&mut ZipArchive<R>,name:&str,limit:usize)->Result<Vec<u8>>{
    let f=zip(z.by_name(name))?;if f.size()>limit as u64{return Err(bad("Слишком большой файл в архиве"))}
    let mut b=Vec::new();io(f.take(limit as u64+1).read_to_end(&mut b))?;
    if b.len()>limit{return Err(bad("Слишком большой файл в архиве"))}Ok(b)
}
fn from_json<T:for<'de>Deserialize<'de>>(b:&[u8])->Result<T>{serde_json::from_slice(b).map_err(|_|bad("Некорректный JSON архива"))}
struct Archive{manifest:Manifest,tables:BTreeMap<String,Table>,originals:BTreeMap<String,String>}
fn validate<R:Read+Seek>(z:&mut ZipArchive<R>,materialize:bool)->Result<Archive>{
    if z.len()>100000{return Err(bad("Слишком много файлов в архиве"))}
    let mut total=0u64;let mut actual=BTreeSet::new();
    for i in 0..z.len(){let f=zip(z.by_index(i))?;
        if f.is_dir()||f.unix_mode().is_some_and(|m|m&0o170000==0o120000)||!actual.insert(f.name().to_owned()){return Err(bad("Некорректные записи ZIP"))}
        total=total.saturating_add(f.size());if total>MAX_ARCHIVE as u64{return Err(bad("Распакованный архив превышает 4 ГБ"))}
    }
    let m:Manifest=from_json(&entry(z,"manifest.json",1024*1024)?)?;
    if m.format!="homestore-backup-v1"||!matches!(m.dialect.as_str(),"sqlite"|"postgres"){return Err(bad("Неизвестный формат архива"))}
    let mut expected=BTreeSet::from(["manifest.json".to_owned()]);let mut tables=BTreeMap::new();let mut data_size=0usize;
    for t in &m.tables{
        if !TABLES.contains(&t.as_str())||tables.contains_key(t){return Err(bad("Неизвестная или повторная таблица"))}
        let n=format!("data/{t}.json");expected.insert(n.clone());
        let v:Table=if materialize||matches!(t.as_str(),"image"|"item_file"){
            let bytes=entry(z,&n,MAX_TABLE)?;
            data_size=data_size.saturating_add(bytes.len());
            if materialize&&data_size>MAX_DATA{return Err(bad("Логические данные превышают 256 МБ для переноса в PostgreSQL"))}
            from_json(&bytes)?
        }else{
            Table{columns:scan_table(z,&n,|_|Ok(()))?,rows:Vec::new()}
        };
        let cols=v.columns.iter().collect::<BTreeSet<_>>();
        if cols.len()!=v.columns.len()||!v.columns.iter().any(|c|c=="id")||v.columns.iter().any(|c|!ident(c))||v.rows.iter().any(|r|r.len()!=v.columns.len()){return Err(bad("Некорректная структура таблицы архива"))}
        tables.insert(t.clone(),v);
    }
    for t in ["user","item","store","image","user_token"]{if !tables.contains_key(t){return Err(bad("Неполный архив"))}}
    if m.sequences.iter().any(|(t,n)|!tables.contains_key(t)||*n<0||*n==i64::MAX){return Err(bad("Некорректная последовательность ID"))}
    let mut originals=BTreeMap::new();
    if m.options.include_images{
        originals=keys(&tables["image"],false)?;
        if let Some(t)=tables.get("item_file"){originals.extend(keys(t,true)?);}
        if originals.len()!=m.image_count{return Err(bad("Количество изображений не совпадает"))}
        for(k,h)in &originals{expected.insert(k.clone());check_image(&entry(z,k,MAX_IMAGE)?,h)?;}
    }else if m.image_count!=0{return Err(bad("Некорректное количество изображений"))}
    if m.options.include_config{expected.insert("config.json".into());let _:Value=from_json(&entry(z,"config.json",1024*1024)?)?;}
    if actual!=expected{return Err(bad("Архив содержит лишние или отсутствующие файлы"))}
    Ok(Archive{manifest:m,tables,originals})
}
pub(crate) fn archived_config<R:Read+Seek>(input:R)->Result<Option<Value>>{
    let mut z=zip(ZipArchive::new(input))?;
    let m:Manifest=from_json(&entry(&mut z,"manifest.json",1024*1024)?)?;
    if m.format!="homestore-backup-v1"{return Err(bad("Неизвестный формат архива"))}
    if m.options.include_config{Ok(Some(from_json(&entry(&mut z,"config.json",1024*1024)?)?))}else{Ok(None)}
}
// Validate all ZIP entries, schema, account and hashes before restoring any
// original. Objects are immutable; if a later DB commit fails, only unused
// objects may remain. Database rows are replaced in a separate PG transaction.
// v1 archives predate the nullable login-block marker. Only that specific
// known additive missing columns are accepted, with the destination default.
pub(crate) fn compatible_columns(name:&str,source:BTreeSet<&str>,mut dest:BTreeSet<&str>)->bool{
    if source==dest{return true}
    let nullable=match name{"user"=>"blocked_at","access_grant"=>"parent_grant_id","inventory"=>"deleted_at","label_preset"=>"show_borders","option"=>"show_favorites","label_list_m2m_item"|"label_list_m2m_store"=>"copies",_=>return false};
    !source.contains(nullable)&&dest.remove(nullable)&&source==dest
}
pub(crate) fn pg_restore_tables<R:Read+Seek>(input:R,storage:Option<&media::ImageStore>,expected:&Value,admin:i64,require_password:bool)->Result<Vec<TransferTable>>{
    let mut z=zip(ZipArchive::new(input))?;
    let archive=validate(&mut z,false)?;
    let schema=expected.as_object().ok_or(ApiError::Internal)?;
    if !compatible_tables(&archive.tables.keys().map(String::as_str).collect(),&schema.keys().map(String::as_str).collect()){return Err(bad("Набор таблиц отличается от схемы PostgreSQL"))}
    for(t,table)in &archive.tables{
        let columns=schema[t].as_array().ok_or(ApiError::Internal)?.iter().filter_map(Value::as_str).collect::<BTreeSet<_>>();
        if !compatible_columns(t,table.columns.iter().map(String::as_str).collect(),columns){return Err(bad("Столбцы архива отличаются от схемы PostgreSQL"))}
    }
    let users=&archive.tables["user"];
    let col=|key:&str|users.columns.iter().position(|c|c==key).ok_or_else(||bad("Неполная таблица пользователей"));
    let(id,pw,deleted)=(col("id")?,col("password")?,col("deleted_at")?);
    let mut found=false;
    scan_table(&mut z,"data/user.json",|row|{
        if row.len()!=users.columns.len(){return Err(bad("Некорректная строка пользователя"))}
        if row[id].as_deref().and_then(|s|s.parse::<i64>().ok())==Some(admin)&&row[deleted].is_none()&&users.columns.iter().position(|c|c=="blocked_at").is_none_or(|i|row[i].is_none()){
            if require_password&&!row[pw].as_deref().is_some_and(crate::auth::valid_password_hash){return Err(bad("В архиве отсутствует пароль администратора"))}
            found=true;
        }
        Ok(())
    })?;
    if !found{return Err(bad("В архиве отсутствует действующий администратор"))}
    if !archive.originals.is_empty(){
        let images=Originals::open(storage)?;
        for(k,h)in &archive.originals{
            let bytes=entry(&mut z,k,MAX_IMAGE)?;check_image(&bytes,h)?;
            let document=crate::item_files::valid_key(k);
            let metadata=&archive.tables[if document{"item_file"}else{"image"}];
            let path=metadata.columns.iter().position(|s|s=="path").ok_or(ApiError::Internal)?;
            let mime=metadata.columns.iter().position(|s|s=="mime").ok_or(ApiError::Internal)?;
            let ty=metadata.rows.iter().find(|r|r[path].as_deref()==Some(k.as_str())).and_then(|r|r[mime].as_deref()).filter(|s|if document{crate::item_files::mime_allowed(s)}else{media::image_mime(s)}).ok_or_else(||bad("Некорректный MIME оригинала"))?;
            images.put(k,&bytes,ty)?;
        }
    }
    let mut tables=Vec::new();
    for(name,t)in archive.tables{
        let sequence=archive.manifest.sequences.get(&name).copied().unwrap_or(0);
        tables.push(TransferTable{name,columns:t.columns,rows:Vec::new(),sequence});
    }
    Ok(tables)
}
// Called from a blocking parser thread. Bounded channel applies backpressure
// from the PostgreSQL transaction; dropping the receiver cancels parsing.
pub(crate) fn stream_pg_rows(path:&Path,name:&str,columns:Vec<String>,sender:tokio::sync::mpsc::Sender<Vec<Option<String>>>)->Result<()>{
    let mut z=zip(ZipArchive::new(io(fs::File::open(path))?))?;
    let table=Table{columns,rows:Vec::new()};
    let now=chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let got=scan_table(&mut z,&format!("data/{name}.json"),|mut row|{
        if row.len()!=table.columns.len(){return Err(bad("Некорректная строка архива"))}
        if name=="user_token"{revoke(&table,&mut row,&now)?;}
        sender.blocking_send(row).map_err(|_|bad("Восстановление отменено"))
    })?;
    if got!=table.columns{return Err(bad("Столбцы архива изменились"))}
    Ok(())
}
#[cfg(test)]
pub(crate) fn restore<R:Read+Seek>(c:&mut Connection,root:Option<&Path>,input:R,admin:i64,require_password:bool)->Result<()>{
    let storage=root.map(|p|media::ImageStore::Local(p.to_owned()));
    restore_with_storage(c,storage.as_ref(),input,admin,require_password)
}
pub(crate) fn restore_with_storage<R:Read+Seek>(c:&mut Connection,storage:Option<&media::ImageStore>,input:R,admin:i64,require_password:bool)->Result<()>{
    let mut z=zip(ZipArchive::new(input))?;let archive=validate(&mut z,false)?;
    let dest=schema(c)?;
    if !compatible_tables(&archive.tables.keys().map(String::as_str).collect(),&dest.iter().map(String::as_str).collect()){return Err(bad("Набор таблиц отличается от текущей базы"))}
    // Check column compatibility before starting any replacement.
    for t in &dest{
        let cols=columns(c,t)?;
        let Some(table)=archive.tables.get(t)else{continue};
        if !compatible_columns(t,table.columns.iter().map(String::as_str).collect(),cols.iter().map(|(n,_)|n.as_str()).collect()){return Err(bad("Столбцы архива отличаются от текущей базы"))}
    }
    let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch("PRAGMA defer_foreign_keys=ON; DELETE FROM image_upload;")?;
    for t in dest.iter().rev(){tx.execute(&format!("DELETE FROM {}",qi(t)),[])?;}
    let now:String=tx.query_row("SELECT datetime('now')",[],|r|r.get(0))?;
    for t in &dest{
        let Some(table)=archive.tables.get(t)else{continue};let types=columns(&tx,t)?.into_iter().collect::<BTreeMap<_,_>>();
        let names=table.columns.iter().map(|n|qi(n)).collect::<Vec<_>>().join(",");
        let placeholders=(1..=table.columns.len()).map(|i|format!("?{i}")).collect::<Vec<_>>().join(",");
        let mut stmt=tx.prepare(&format!("INSERT INTO {}({names}) VALUES({placeholders})",qi(t)))?;
        let mut insert=|mut row:Vec<Option<String>>|->Result<()>{
            if row.len()!=table.columns.len(){return Err(bad("Некорректная строка архива"))}
            if t=="user_token"{revoke(table,&mut row,&now)?;}
            for (i,v) in row.iter_mut().enumerate(){
                if types[&table.columns[i]].eq_ignore_ascii_case("boolean"){
                    if let Some(s)=v.as_mut(){match s.as_str(){"true"|"t"|"1"=>*s="1".into(),"false"|"f"|"0"=>*s="0".into(),_=>return Err(bad("Некорректное логическое значение"))}}
                }
            }
            stmt.execute(rusqlite::params_from_iter(row.iter())).map_err(|e|{eprintln!("restore table {t}: {e}");bad("Данные архива несовместимы со схемой")})?;
            Ok(())
        };
        if t=="image"{
            for row in &table.rows{insert(row.clone())?;}
        }else{
            let got=scan_table(&mut z,&format!("data/{t}.json"),insert)?;
            if got!=table.columns{return Err(bad("Столбцы архива изменились"))}
        }
        drop(stmt);
        if let Some(seq)=archive.manifest.sequences.get(t){
            tx.execute("UPDATE sqlite_sequence SET seq=max(seq,?1) WHERE name=?2",params![seq,t])?;
            tx.execute("INSERT INTO sqlite_sequence(name,seq) SELECT ?1,?2 WHERE ?2>0 AND NOT EXISTS(SELECT 1 FROM sqlite_sequence WHERE name=?1)",params![t,seq])?;
        }
    }
    tx.execute_batch(include_str!("../migrations/pt-sans-narrow-bold.sql"))?;
    tx.execute_batch(include_str!("../migrations/label-70x42-4-system.sql"))?;
    if tx.query_row("PRAGMA foreign_key_check",[],|_|Ok(false)).optional()?.is_some(){return Err(bad("Архив содержит нарушенные связи"))}
    if admin>0{
        let hash=tx.query_row("SELECT password FROM \"user\" WHERE id=?1 AND deleted_at IS NULL AND blocked_at IS NULL",[admin],|r|r.get::<_,Option<String>>(0)).optional()?.ok_or_else(||bad("В архиве отсутствует действующий администратор"))?;
        if require_password&&!hash.as_deref().is_some_and(crate::auth::valid_password_hash){return Err(bad("В архиве отсутствует пароль администратора"))}
    }
    // Images are immutable content-addressed objects. A failed restore can
    // leave unused files, but will not overwrite a different existing image.
    if !archive.originals.is_empty(){
        let images=Originals::open(storage)?;
        for(k,h)in &archive.originals{
            let bytes=entry(&mut z,k,MAX_IMAGE)?;check_image(&bytes,h)?;
            let document=crate::item_files::valid_key(k);
            let mime:String=tx.query_row(if document{"SELECT mime FROM item_file WHERE path=?1 LIMIT 1"}else{"SELECT mime FROM image WHERE path=?1"},[k],|r|r.get(0))?;
            if !(if document{crate::item_files::mime_allowed(&mime)}else{media::image_mime(&mime)}){return Err(bad("Некорректный MIME оригинала"))}
            images.put(k,&bytes,&mime)?;
        }
    }
    tx.commit()?;Ok(())
}
#[cfg(test)]
#[path="tests/backup.rs"]
mod tests;
