//! PostgreSQL connection preparation. A read-only probe never switches the
//! active database or runs migrations on a user-supplied server.
use crate::ApiError;
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},time::Duration};
use tokio_postgres::{Config,config::SslMode};
// Native PostgreSQL implementation.
#[allow(dead_code)]
#[path="pg_native.rs"]
mod native;
#[allow(dead_code)]
#[path="pg_auth.rs"]
mod session;
#[allow(dead_code)]
#[path="pg_journal.rs"]
mod journal;
#[allow(dead_code)]
#[path="pg_catalog.rs"]
mod catalog_pg;
#[allow(dead_code)]
#[path="pg_http.rs"]
pub(crate) mod http;
#[allow(dead_code)]
#[path="pg_contents.rs"]
mod contents_pg;
#[allow(dead_code)]
#[path="pg_options.rs"]
mod options_pg;
#[allow(dead_code)]
#[path="pg_write.rs"]
mod write_pg;
#[allow(dead_code)]
#[path="pg_item.rs"]
mod item_pg;
#[allow(dead_code)]
#[path="pg_media.rs"]
mod media_pg;
#[allow(dead_code)]
#[path="pg_labels.rs"]
mod labels_pg;
#[allow(dead_code)]
#[path="pg_trash.rs"]
mod trash_pg;
#[allow(dead_code)]
#[path="pg_users.rs"]
mod users_pg;
#[allow(dead_code)]
#[path="pg_access.rs"]
mod access_pg;
#[allow(dead_code)]
#[path="pg_audit.rs"]
mod audit_pg;
type Result<T>=std::result::Result<T,ApiError>;
fn bad(s:&str)->ApiError{ApiError::Validation("database.postgres".into(),s.into())}
pub(crate) fn merge_profile(input:&Value,old:&Value)->Result<Value>{
    if !input.is_object(){return Err(bad("Некорректный профиль PostgreSQL"))}
    let text=|k:&str,limit:usize|->Result<&str>{
        input[k].as_str().filter(|s|!s.trim().is_empty()&&s.len()<=limit&&!s.chars().any(char::is_control))
            .ok_or_else(||bad("Укажите сервер, базу и пользователя PostgreSQL"))
    };
    let host=text("host",253)?.trim();
    // Exactly one TCP host, never libpq URI syntax or a Unix socket path.
    if host.contains([',','/','\\','@','?','#','[',']',' '])||
        !(host.parse::<std::net::IpAddr>().is_ok()||host.bytes().all(|b|b.is_ascii_alphanumeric()||b".-_".contains(&b))){
        return Err(bad("Некорректный адрес PostgreSQL"))
    }
    let port=input["port"].as_u64().filter(|p|(1..=65535).contains(p)).ok_or_else(||bad("Некорректный порт PostgreSQL"))?;
    let database=text("database",256)?;
    let user=text("user",256)?;
    let mode=text("ssl_mode",20)?;
    if !matches!(mode,"disable"|"allow"|"prefer"|"require"|"verify-ca"|"verify-full"){
        return Err(bad("Неизвестный режим SSL PostgreSQL"))
    }
    let mut password=input["password"].as_str().filter(|p|p.len()<=4096&&!p.contains('\0')).ok_or_else(||bad("Некорректный пароль PostgreSQL"))?;
    if password.is_empty()&&old["host"]==host&&old["port"]==port&&old["database"]==database&&old["user"]==user&&old["ssl_mode"]==mode{
        password=old["password"].as_str().unwrap_or("");
    }
    Ok(json!({"host":host,"port":port,"database":database,"user":user,"password":password,"ssl_mode":mode}))
}
// Target the stable PostgreSQL 19.x series. A future major must be tested
// explicitly before the compatibility contract is widened.
fn supported_version(n:i32)->bool{(190000..200000).contains(&n)}
async fn require_version(c:&impl tokio_postgres::GenericClient)->Result<i32>{
    let n:i32=c.query_one("SELECT current_setting('server_version_num')::integer",&[]).await
        .map_err(|_|bad("Не удалось определить версию PostgreSQL"))?.get(0);
    if !supported_version(n){return Err(bad("HomeStore требует PostgreSQL 19.x"))}
    Ok(n)
}
fn config(profile:&Value)->Result<Config>{
    let p=merge_profile(profile,&json!({}))?;
    let ssl=match p["ssl_mode"].as_str(){
        Some("disable")=>SslMode::Disable,
        Some("prefer")=>SslMode::Prefer,
        Some("require"|"verify-full")=>SslMode::Require,
        // Do not silently weaken or misrepresent the other libpq modes.
        _=>return Err(bad("Для проверки доступны disable, prefer, require и verify-full"))
    };
    let mut c=Config::new();
    c.host(p["host"].as_str().unwrap()).port(p["port"].as_u64().unwrap() as u16)
        .dbname(p["database"].as_str().unwrap()).user(p["user"].as_str().unwrap())
        .password(p["password"].as_str().unwrap()).ssl_mode(ssl)
        .application_name("HomeStore schema probe")
        .connect_timeout(Duration::from_secs(8))
        .options("-c default_transaction_read_only=on -c statement_timeout=10000 -c timezone=UTC -c search_path=pg_catalog,public");
    Ok(c)
}
fn tls()->Result<tokio_postgres_rustls::MakeRustlsConnect>{
    // Use the same crypto provider as reqwest, with public and platform CA
    // stores. Even "require" verifies the certificate and hostname here.
    let mut roots=rustls::RootCertStore{roots:webpki_roots::TLS_SERVER_ROOTS.to_vec()};
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    // Retain ring for the current lightweight distribution and its existing
    // TLS compatibility. rustls deprecates this provider because it lacks
    // post-quantum algorithms, not because certificate verification is disabled.
    // Revisit the provider separately; do not change TLS behavior for lint cleanup.
    #[allow(deprecated)]
    let provider=rustls::crypto::ring::default_provider();
    let cfg=rustls::ClientConfig::builder_with_provider(provider.into())
        .with_safe_default_protocol_versions().map_err(|_|bad("Не удалось настроить TLS PostgreSQL"))?
        .with_root_certificates(roots).with_no_client_auth();
    Ok(tokio_postgres_rustls::MakeRustlsConnect::new(cfg))
}
fn compare(expected:&Value,actual:&BTreeMap<String,BTreeSet<String>>)->Value{
    let mut missing_tables=Vec::new();let mut missing_columns=Vec::new();let mut extra_columns=Vec::new();
    if let Some(tables)=expected.as_object(){
        for(table,cols)in tables{
            if let Some(actual)=actual.get(table){
                let expected:BTreeSet<_>=cols.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                for col in &expected{if !actual.contains(*col){missing_columns.push(format!("{table}.{col}"));}}
                for col in actual{if !expected.contains(col.as_str()){extra_columns.push(format!("{table}.{col}"));}}
            }else{missing_tables.push(table.clone());}
        }
    }
    let compatible=missing_tables.is_empty()&&missing_columns.is_empty()&&extra_columns.is_empty();
    json!({"columns_match":compatible,"missing_tables":missing_tables,"missing_columns":missing_columns,"extra_columns":extra_columns})
}
pub(crate) async fn probe(profile:Value,expected:Value)->Result<Value>{
    let c=config(&profile)?;
    // Native CA loading may involve filesystem access; keep it off async workers.
    let tls=tokio::task::spawn_blocking(tls).await.map_err(|_|ApiError::Internal)??;
    let (client,connection)=tokio::time::timeout(Duration::from_secs(12),c.connect(tls)).await
        .map_err(|_|bad("Истекло время подключения к PostgreSQL"))?
        .map_err(|_|bad("Не удалось подключиться к PostgreSQL; проверьте адрес, пароль и TLS"))?;
    let driver=tokio::spawn(async move{let _=connection.await;});
    let result=tokio::time::timeout(Duration::from_secs(12),async{
        let server_version_num=require_version(&client).await?;
        let row=client.query_one("SELECT current_database()::text,current_setting('server_version')::text, current_setting('transaction_read_only')::text",&[]).await
            .map_err(|_|bad("Не удалось проверить PostgreSQL"))?;
        let database:String=row.get(0);let version:String=row.get(1);let readonly:String=row.get(2);
        if readonly!="on"{return Err(bad("Проверка требует режим только чтения"))}
        let mut actual=BTreeMap::<String,BTreeSet<String>>::new();
        for row in client.query("SELECT c.table_name::text,c.column_name::text FROM information_schema.columns c JOIN information_schema.tables t ON t.table_schema=c.table_schema AND t.table_name=c.table_name WHERE c.table_schema='public' AND t.table_type='BASE TABLE' AND c.is_generated='NEVER'",&[]).await.map_err(|_|bad("Не удалось прочитать схему PostgreSQL"))?{
            actual.entry(row.get(0)).or_default().insert(row.get(1));
        }
        let mut result=compare(&expected,&actual);
        result["ok"]=json!(true);result["database"]=json!(database);result["version"]=json!(version);
        result["read_only"]=json!(true);result["server_version_num"]=json!(server_version_num);
        Ok(result)
    }).await;
    drop(client);driver.abort();
    result.map_err(|_|bad("Истекло время проверки PostgreSQL"))?
}
// An explicit one-way transfer to an empty database. DDL, rows, deferred
// foreign keys and identity resets are one transaction; no existing tables
// are removed, and the active SQLite configuration is never changed.
pub(crate) const SCHEMA_VERSION:i64=14;
const FAVORITES:&str=include_str!("../migrations/postgres/014.sql");
const LABEL_COPIES:&str=include_str!("../migrations/postgres/013.sql");
const SCHEMA:&str=include_str!("../migrations/postgres/001.sql");
const INVENTORY_SCHEMA:&str=include_str!("../migrations/postgres/005.sql");
const INVENTORY_TRASH_SCHEMA:&str=include_str!("../migrations/postgres/006.sql");
const ITEM_FILE_SCHEMA:&str=include_str!("../migrations/postgres/007.sql");
const IMPORT_MATCH_SCHEMA:&str=include_str!("../migrations/postgres/008.sql");
const IMPORT_PENDING_SCHEMA:&str=include_str!("../migrations/postgres/009.sql");
const LABEL_BORDER_SCHEMA:&str=include_str!("../migrations/postgres/010.sql");
const PT_NARROW:&str=include_str!("../migrations/pt-sans-narrow-bold.sql");
const LABEL_STYLE_SCHEMA:&str=include_str!("../migrations/postgres/011.sql");
const LABEL_70_SYSTEM:&str=include_str!("../migrations/label-70x42-4-system.sql");
struct Driver(tokio::task::JoinHandle<()>);
impl Drop for Driver{fn drop(&mut self){self.0.abort();}}
fn qi(s:&str)->String{format!("\"{}\"",s.replace('"',"\"\""))}
fn pg_type(t:&str)->Result<&str>{
    match t{
        "bigint"|"integer"|"text"|"boolean"|"double precision"|"timestamp without time zone"|"jsonb"=>Ok(t),
        _=>Err(bad("Неподдерживаемый тип столбца для переноса"))
    }
}
async fn transfer_inner(client:&mut tokio_postgres::Client,tables:Vec<crate::backup::TransferTable>)->Result<Value>{
    require_version(client).await?;
    let tx=client.transaction().await.map_err(|_|bad("Не удалось начать транзакцию PostgreSQL"))?;
    tx.batch_execute("SET LOCAL lock_timeout='5s'; SET LOCAL statement_timeout='30s'").await.map_err(|_|bad("Не удалось настроить транзакцию PostgreSQL"))?;
    tx.query_one("SELECT pg_catalog.pg_advisory_xact_lock(70461217::bigint)",&[]).await.map_err(|_|bad("Другая операция подготовки PostgreSQL"))?;
    let count:i64=tx.query_one("SELECT count(*) FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public'",&[]).await.map_err(|_|bad("Не удалось проверить пустую схему PostgreSQL"))?.get(0);
    if count!=0{return Err(bad("Для переноса требуется пустая схема public; существующие данные не изменены"))}
    // pg_catalog remains implicitly searched before public; CREATE targets public.
    tx.batch_execute("SET LOCAL search_path=public").await.map_err(|_|bad("Не удалось выбрать схему public"))?;
    tx.batch_execute(SCHEMA).await.map_err(|e|{eprintln!("PostgreSQL schema initialization failed: {}",e.code().map(|c|c.code()).unwrap_or("unknown"));bad("Не удалось создать схему PostgreSQL")})?;
    tx.batch_execute(INVENTORY_SCHEMA).await.map_err(|_|bad("Не удалось создать таблицы инвентаризации"))?;
    tx.batch_execute(INVENTORY_TRASH_SCHEMA).await.map_err(|_|bad("Не удалось создать корзину инвентаризаций"))?;
    tx.batch_execute(ITEM_FILE_SCHEMA).await.map_err(|_|bad("Не удалось создать таблицу вложений"))?;
    tx.batch_execute(IMPORT_MATCH_SCHEMA).await.map_err(|_|bad("Не удалось создать таблицу сопоставлений импорта"))?;
    tx.batch_execute(IMPORT_PENDING_SCHEMA).await.map_err(|_|bad("Не удалось создать очередь вложений импорта"))?;
    tx.batch_execute(LABEL_BORDER_SCHEMA).await.map_err(|_|bad("Не удалось создать настройку рамок этикеток"))?;
    tx.batch_execute(LABEL_STYLE_SCHEMA).await.map_err(|_|bad("Не удалось создать настройки оформления этикеток"))?;
    tx.batch_execute(LABEL_COPIES).await.map_err(|_|ApiError::Internal)?;
    tx.batch_execute(FAVORITES).await.map_err(|_|ApiError::Internal)?;
    let mut result=load_tables(&tx,tables,false,None).await?;
    tx.batch_execute(PT_NARROW).await.map_err(|_|bad("Не удалось добавить PT Sans Narrow Bold"))?;
    tx.batch_execute(LABEL_70_SYSTEM).await.map_err(|_|bad("Не удалось создать системный шаблон этикеток"))?;
    tx.execute("INSERT INTO public.migrations(version) VALUES(1),(2),(3),(4),(5),(6),(7),(8),(9),(10),(11),(12),(13),(14)",&[]).await.map_err(|_|bad("Не удалось записать версию схемы"))?;
    tx.commit().await.map_err(|_|bad("Не удалось подтвердить перенос PostgreSQL"))?;
    result["active_driver"]=json!("sqlite");
    Ok(result)
}
async fn load_tables(tx:&tokio_postgres::Transaction<'_>,tables:Vec<crate::backup::TransferTable>,replace_existing:bool,archive:Option<&std::path::Path>)->Result<Value>{
    use tokio_postgres::types::ToSql;
    tx.batch_execute("SET CONSTRAINTS ALL DEFERRED").await.map_err(|_|bad("Не удалось отложить проверку связей PostgreSQL"))?;
    let mut types=BTreeMap::<String,BTreeMap<String,String>>::new();
    for row in tx.query("SELECT c.table_name::text,c.column_name::text,c.data_type::text FROM information_schema.columns c JOIN information_schema.tables t ON t.table_schema=c.table_schema AND t.table_name=c.table_name WHERE c.table_schema='public' AND t.table_type='BASE TABLE'",&[]).await.map_err(|_|bad("Не удалось проверить созданную схему PostgreSQL"))?{
        types.entry(row.get(0)).or_default().insert(row.get(1),row.get(2));
    }
    types.remove("image_upload");types.remove("migrations");
    let source=tables.iter().map(|t|t.name.as_str()).collect::<BTreeSet<_>>();
    let dest=types.keys().map(String::as_str).collect::<BTreeSet<_>>();
    if !crate::backup::compatible_tables(&source,&dest){return Err(bad("Набор таблиц отличается от схемы PostgreSQL; перенос отменён"))}
    for t in &tables{
        if !crate::backup::compatible_columns(&t.name,t.columns.iter().map(String::as_str).collect(),types[&t.name].keys().map(String::as_str).collect()){
            return Err(bad(&format!("Столбцы таблицы {} отличаются от схемы PostgreSQL",t.name)))
        }
    }

    if replace_existing{
        let names=types.keys().map(|t|format!("public.{}",qi(t))).chain(std::iter::once("public.image_upload".into())).collect::<Vec<_>>().join(",");
        tx.batch_execute(&format!("TRUNCATE {names} RESTART IDENTITY")).await.map_err(|_|bad("Не удалось заблокировать таблицы для восстановления PostgreSQL"))?;
    }
    let mut counts=serde_json::Map::new();let mut total=0usize;
    let mut identity_resets=Vec::new();
    for t in tables{
        let name=format!("public.{}",qi(&t.name));
        let columns=t.columns.iter().map(|c|qi(c)).collect::<Vec<_>>().join(",");
        let casts=t.columns.iter().map(|c|pg_type(&types[&t.name][c])).collect::<Result<Vec<_>>>()?;
        let n=casts.len();
        let id=t.columns.iter().position(|c|c=="id").ok_or_else(||bad("Отсутствует ID таблицы"))?;
        let mut max_id=t.sequence.max(0);
        let mut rows=t.rows.into_iter();
        let (mut receiver,reader)=if let Some(path)=archive{
            let path=path.to_owned();let name=t.name.clone();let columns=t.columns.clone();
            let (send,recv)=tokio::sync::mpsc::channel(2);
            let job=tokio::task::spawn_blocking(move||crate::backup::stream_pg_rows(&path,&name,columns,send));
            (Some(recv),Some(job))
        }else{(None,None)};
        let mut row_count=0usize;
        loop{
            let mut chunk=Vec::new();let mut bytes=0usize;
            while chunk.len()<128&&bytes<4*1024*1024{
                let next=if let Some(recv)=receiver.as_mut(){recv.recv().await}else{rows.next()};
                let Some(row)=next else{break};
                bytes=bytes.saturating_add(row.iter().flatten().map(String::len).sum::<usize>());
                chunk.push(row);
            }
            if chunk.is_empty(){break}
            row_count+=chunk.len();
            let mut values=Vec::new();
            for(i,row)in chunk.iter().enumerate(){
                if row.len()!=n{return Err(bad("Некорректная строка переноса"))}
                let id_value=row[id].as_deref().and_then(|v|v.parse::<i64>().ok()).ok_or_else(||bad("Некорректный ID строки"))?;
                max_id=max_id.max(id_value);
                values.push(format!("({})",casts.iter().enumerate().map(|(j,kind)|format!("{}{}::text::{kind}",'$',i*n+j+1)).collect::<Vec<_>>().join(",")));
            }
            let sql=format!("INSERT INTO {name}({columns}) VALUES {}",values.join(","));
            let params:Vec<&(dyn ToSql+Sync)>=chunk.iter().flatten().map(|v|v as &(dyn ToSql+Sync)).collect();
            let inserted=tx.execute(&sql,&params).await.map_err(|e|{
                eprintln!("PostgreSQL transfer table {}: SQLSTATE {}",t.name,e.code().map(|c|c.code()).unwrap_or("unknown"));
                bad(&format!("Не удалось перенести таблицу {}; данные назначения не изменены",t.name))
            })?;
            if inserted!=chunk.len() as u64{return Err(bad("Неполная запись таблицы PostgreSQL"))}
        }
        if let Some(job)=reader{job.await.map_err(|_|ApiError::Internal)??;}
        let count:i64=tx.query_one(&format!("SELECT count(*) FROM {name}"),&[]).await.map_err(|_|bad("Не удалось проверить число строк PostgreSQL"))?.get(0);
        if count!=row_count as i64{return Err(bad("Число строк после переноса отличается"))}
        let next=max_id.checked_add(1).ok_or_else(||bad("Исчерпан диапазон ID"))?;
        identity_resets.push(format!("ALTER TABLE {name} ALTER COLUMN id RESTART WITH {next}"));
        total+=row_count;counts.insert(t.name,json!(count));
    }
    // Drain deferred triggers before ALTER TABLE, which refuses pending trigger events.
    tx.batch_execute("SET CONSTRAINTS ALL IMMEDIATE").await.map_err(|_|bad("Нарушены связи PostgreSQL; перенос отменён"))?;
    for sql in identity_resets{tx.batch_execute(&sql).await.map_err(|_|bad("Не удалось установить следующее значение ID"))?;}

    Ok(json!({"ok":true,"rows":total,"tables":counts}))
}
pub(crate) async fn copy_to_empty(profile:Value,tables:Vec<crate::backup::TransferTable>)->Result<Value>{
    let mut c=config(&profile)?;
    c.options("-c default_transaction_read_only=off -c statement_timeout=30000 -c timezone=UTC -c search_path=pg_catalog,public");
    let tls=tokio::task::spawn_blocking(tls).await.map_err(|_|ApiError::Internal)??;
    let(mut client,connection)=tokio::time::timeout(Duration::from_secs(12),c.connect(tls)).await
        .map_err(|_|bad("Истекло время подключения к PostgreSQL"))?
        .map_err(|_|bad("Не удалось подключиться к PostgreSQL"))?;
    let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
    tokio::time::timeout(Duration::from_secs(1200),transfer_inner(&mut client,tables)).await
        .map_err(|_|bad("Истекло время переноса PostgreSQL"))?
}
// Read a consistent logical snapshot with PostgreSQL 19 native COPY JSON.
// Keep the portable v1 archive representation (string or null per cell).
// Sequence high-water marks may advance concurrently, which is safe on restore.
fn copy_json_row(line:&[u8],columns:&[String])->Result<Vec<Option<String>>>{
    let mut object: BTreeMap<String,Option<String>>=serde_json::from_slice(line)
        .map_err(|_|bad("Некорректная строка COPY JSON"))?;
    let row=columns.iter().map(|name|object.remove(name).ok_or_else(||bad("Отсутствует столбец COPY JSON"))).collect::<Result<Vec<_>>>()?;
    if !object.is_empty(){return Err(bad("Неожиданный столбец COPY JSON"))}
    Ok(row)
}
async fn export_inner<F:FnMut(crate::backup::PgEvent)->Result<()>>(client:&mut tokio_postgres::Client,expected:Value,actor:Option<(i64,Option<String>)>,streaming:bool,mut sink:F)->Result<Vec<crate::backup::TransferTable>>{
    use crate::backup::{TransferTable,MAX_TABLE,MAX_DATA};
    use futures_util::StreamExt;
    require_version(client).await?;
    let tx=client.build_transaction().isolation_level(tokio_postgres::IsolationLevel::RepeatableRead).read_only(true).start().await.map_err(|_|bad("Не удалось начать снимок PostgreSQL"))?;
    if let Some((id,token))=actor{
        if let Some(t)=token{if session::authenticated(&tx,&t).await?!=id{return Err(ApiError::Unauthorized)}}
        session::profile(&tx,id).await?;
    }
    let mut actual=BTreeMap::<String,BTreeSet<String>>::new();
    for row in tx.query("SELECT c.table_name::text,c.column_name::text FROM information_schema.columns c JOIN information_schema.tables t ON t.table_schema=c.table_schema AND t.table_name=c.table_name WHERE c.table_schema='public' AND t.table_type='BASE TABLE' AND c.is_generated='NEVER'",&[]).await.map_err(|_|bad("Не удалось прочитать схему PostgreSQL"))?{
        actual.entry(row.get(0)).or_default().insert(row.get(1));
    }
    actual.remove("image_upload");actual.remove("migrations");
    let schema=expected.as_object().ok_or_else(||bad("Некорректная ожидаемая схема"))?;
    if compare(&expected,&actual)["columns_match"]!=true||actual.keys().ne(schema.keys()){
        return Err(bad("Схема PostgreSQL отличается от SQLite; экспорт остановлен"))
    }
    let mut result=Vec::new();let mut total=0usize;
    for (name,cols) in schema{
        let columns=cols.as_array().ok_or_else(||bad("Некорректная схема"))?.iter().map(|c|c.as_str().map(str::to_owned).ok_or_else(||bad("Некорректный столбец"))).collect::<Result<Vec<_>>>()?;
        let id=columns.iter().position(|c|c=="id").ok_or_else(||bad("Нет столбца ID"))?;
        let table=format!("public.{}",qi(name));
        let select=columns.iter().map(|c|format!("{}::text AS {}",qi(c),qi(c))).collect::<Vec<_>>().join(",");
        let sql=format!("COPY (SELECT {select} FROM {table} ORDER BY id) TO STDOUT (FORMAT JSON)");
        let mut rows=Vec::new();let mut size=0usize;let mut seq=0i64;
        if streaming{sink(crate::backup::PgEvent::Start(name.clone(),columns.clone()))?;}
        {
            let mut stream=Box::pin(tx.copy_out(&sql).await.map_err(|_|bad("Не удалось начать COPY JSON PostgreSQL"))?);
            let mut line=Vec::new();
            while let Some(chunk)=stream.next().await{
                let chunk=chunk.map_err(|_|bad("Не удалось прочитать COPY JSON PostgreSQL"))?;
                for part in chunk.split_inclusive(|b|*b==b'\n'){
                    if line.len().saturating_add(part.len())>16*1024*1024{return Err(bad("Строка COPY JSON слишком велика"))}
                    line.extend_from_slice(part);
                    if !part.ends_with(b"\n"){continue}
                    let row=copy_json_row(&line,&columns)?;
                    line.clear();
                    let row_id=row[id].as_deref().and_then(|v|v.parse::<i64>().ok()).ok_or_else(||bad("Некорректный ID PostgreSQL"))?;
                    seq=seq.max(row_id);
                    if streaming{sink(crate::backup::PgEvent::Row(row))?;}else{
                        for v in &row{
                            let n=v.as_ref().map_or(8,|s|s.len().saturating_add(16));
                            size=size.saturating_add(n);total=total.saturating_add(n);
                            if size>MAX_TABLE||total>MAX_DATA{return Err(bad("Данные превышают лимит экспорта"))}
                        }
                        rows.push(row);
                    }
                }
            }
            if !line.is_empty(){return Err(bad("Незавершённая строка COPY JSON PostgreSQL"))}
        }
        if let Some(r)=tx.query_opt("SELECT n.nspname::text,c.relname::text FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE c.oid=pg_catalog.pg_get_serial_sequence($1,'id')::regclass AND c.relkind='S'",&[&table]).await.map_err(|_|bad("Не удалось определить последовательность ID"))?{
            let n:String=r.get(0);let s:String=r.get(1);
            let row=tx.query_one(&format!("SELECT last_value::bigint,is_called FROM {}.{}",qi(&n),qi(&s)),&[]).await.map_err(|_|bad("Нет доступа к последовательности ID PostgreSQL"))?;
            let last:i64=row.get(0);let called:bool=row.get(1);
            seq=seq.max(if called{last}else{last.saturating_sub(1)});
        }
        if streaming{sink(crate::backup::PgEvent::End(seq))?;}else{result.push(TransferTable{name:name.clone(),columns,rows,sequence:seq});}
    }
    tx.commit().await.map_err(|_|bad("Не удалось завершить снимок PostgreSQL"))?;
    Ok(result)
}
#[cfg(test)]
pub(crate) async fn export_snapshot(profile:Value,expected:Value)->Result<Vec<crate::backup::TransferTable>>{
    export_authorized(profile,expected,None).await
}
#[cfg(test)]
pub(crate) async fn export_authorized(profile:Value,expected:Value,actor:Option<(i64,Option<String>)>)->Result<Vec<crate::backup::TransferTable>>{
    export_to(profile,expected,actor,false,|_|Ok(())).await
}
async fn export_to<F:FnMut(crate::backup::PgEvent)->Result<()>>(profile:Value,expected:Value,actor:Option<(i64,Option<String>)>,streaming:bool,sink:F)->Result<Vec<crate::backup::TransferTable>>{
    let c=config(&profile)?;
    let tls=tokio::task::spawn_blocking(tls).await.map_err(|_|ApiError::Internal)??;
    let(mut client,connection)=tokio::time::timeout(Duration::from_secs(12),c.connect(tls)).await
        .map_err(|_|bad("Истекло время подключения к PostgreSQL"))?.map_err(|_|bad("Не удалось подключиться к PostgreSQL"))?;
    let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
    tokio::time::timeout(Duration::from_secs(1200),export_inner(&mut client,expected,actor,streaming,sink)).await.map_err(|_|bad("Истекло время экспорта PostgreSQL"))?
}
pub(crate) async fn export_archive<W:std::io::Write+std::io::Seek>(profile:Value,expected:Value,actor:Option<(i64,Option<String>)>,out:W,now:&str,opt:crate::backup::Options,report:&mut crate::backup::Report<'_>)->Result<crate::backup::PendingArchive<W>>{
    let total=expected.as_object().ok_or(ApiError::Internal)?.len();
    let mut writer=crate::backup::PgArchiveWriter::new(out,now,opt,total,report)?;
    export_to(profile,expected,actor,true,|event|writer.event(event)).await?;
    writer.finish()
}

pub(crate) async fn restore_snapshot(profile:Value,tables:Vec<crate::backup::TransferTable>,archive:&std::path::Path,admin:i64,owner:i64,actor:i64,token:Option<&str>)->Result<()>{
    if actor!=admin{return Err(ApiError::Forbidden)}
    let mut cfg=config(&profile)?;
    cfg.options("-c default_transaction_read_only=off -c statement_timeout=30000 -c lock_timeout=5000 -c timezone=UTC -c search_path=pg_catalog,public");
    let tls=tokio::task::spawn_blocking(tls).await.map_err(|_|ApiError::Internal)??;
    let(mut c,connection)=tokio::time::timeout(Duration::from_secs(12),cfg.connect(tls)).await.map_err(|_|bad("Истекло время подключения PostgreSQL"))?.map_err(|_|bad("Не удалось подключиться к PostgreSQL"))?;
    let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
    require_version(&c).await?;
    let tx=c.transaction().await.map_err(|_|ApiError::Internal)?;
    tx.query_one("SELECT pg_catalog.pg_advisory_xact_lock(70461217::bigint)",&[]).await.map_err(|_|ApiError::Internal)?;
    session::check_actor(&tx,actor,token).await?;
    let marker=tx.query_opt("SELECT version FROM public.migrations ORDER BY version DESC LIMIT 1",&[]).await.map_err(|_|ApiError::Internal)?;
    if marker.is_none_or(|r|r.get::<_,i64>(0)!=SCHEMA_VERSION){return Err(bad("Неподдерживаемая версия схемы PostgreSQL"))}
    load_tables(&tx,tables,true,Some(archive)).await?;
    tx.batch_execute(PT_NARROW).await.map_err(|_|bad("Не удалось добавить PT Sans Narrow Bold"))?;
    tx.batch_execute(LABEL_70_SYSTEM).await.map_err(|_|bad("Не удалось восстановить системный шаблон этикеток"))?;
    let row=tx.query_opt("SELECT password FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL AND blocked_at IS NULL",&[&admin]).await.map_err(|_|ApiError::Internal)?.ok_or_else(||bad("В архиве отсутствует администратор"))?;
    if owner==0&&!row.get::<_,Option<String>>(0).as_deref().is_some_and(crate::auth::valid_password_hash){return Err(bad("В архиве отсутствует пароль администратора"))}
    if owner>0&&owner!=admin&&tx.query_opt("SELECT id FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL AND blocked_at IS NULL",&[&owner]).await.map_err(|_|ApiError::Internal)?.is_none(){return Err(bad("В архиве отсутствует локальный пользователь"))}
    tx.commit().await.map_err(|_|bad("Не удалось подтвердить восстановление PostgreSQL"))?;Ok(())
}
pub(crate) async fn check_active_actor(profile:Value,actor:i64,token:Option<&str>)->Result<()>{
    let cfg=config(&profile)?;
    let tls=tokio::task::spawn_blocking(tls).await.map_err(|_|ApiError::Internal)??;
    let(c,connection)=tokio::time::timeout(Duration::from_secs(12),cfg.connect(tls)).await.map_err(|_|ApiError::Internal)?.map_err(|_|ApiError::Internal)?;
    let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
    require_version(&c).await?;
    if let Some(t)=token{if session::authenticated(&c,t).await?!=actor{return Err(ApiError::Unauthorized)}}
    session::profile(&c,actor).await?;Ok(())
}
fn sqlite_template()->Result<rusqlite::Connection>{
    let mut c=rusqlite::Connection::open_in_memory()?;
    c.execute_batch("PRAGMA foreign_keys=ON")?;
    crate::migrations::apply(&mut c).map_err(|_|ApiError::Internal)?;
    crate::image_write::init(&c)?;
    Ok(c)
}
pub(crate) fn expected_schema()->Result<Value>{crate::backup::compatibility_schema(&sqlite_template()?)}
// Before setup, accept only an empty public schema. Recovery may recognize
// exclusively the marker committed in the interrupted setup transaction.
pub(crate) async fn setup_state(profile:Value,marker:Option<&str>)->Result<bool>{
    let cfg=config(&profile)?;
    let tls=tokio::task::spawn_blocking(tls).await.map_err(|_|ApiError::Internal)??;
    let(c,connection)=tokio::time::timeout(Duration::from_secs(12),cfg.connect(tls)).await.map_err(|_|bad("Истекло время подключения PostgreSQL"))?.map_err(|_|bad("Не удалось подключиться к PostgreSQL"))?;
    let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
    require_version(&c).await?;
    let count:i64=c.query_one("SELECT count(*) FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public'",&[]).await.map_err(|_|bad("Не удалось проверить схему PostgreSQL"))?.get(0);
    if count==0{return Ok(false)}
    let Some(id)=marker else{return Err(bad("Схема PostgreSQL не пуста; существующие данные не изменены"))};
    let row=c.query_one("SELECT EXISTS(SELECT 1 FROM public.audit_log WHERE action='system.setup' AND payload->>'setup_id'=$1)",&[&id]).await.map_err(|_|bad("Схема не принадлежит прерванной настройке HomeStore"))?;
    if !row.get::<_,bool>(0){return Err(bad("Схема не принадлежит прерванной настройке HomeStore"))}
    Ok(true)
}
async fn table_exists(c:&impl tokio_postgres::GenericClient,name:&str)->Result<bool>{
    let qualified=format!("public.{name}");
    Ok(c.query_one("SELECT to_regclass($1::text) IS NOT NULL",&[&qualified]).await.map_err(|_|ApiError::Internal)?.get(0))
}
async fn migration_tables(c:&impl tokio_postgres::GenericClient)->Result<(&'static str,bool)>{
    let new=table_exists(c,"migrations").await?;
    let old=table_exists(c,"homestore_rust_pg_migrations").await?;
    if new&&old{return Err(bad("Найдены две таблицы миграций PostgreSQL; данные не изменены"))}
    let ledger=if new{"migrations"}else if old{"homestore_rust_pg_migrations"}else{return Err(bad("Схема PostgreSQL не принадлежит HomeStore; данные не изменены"))};
    Ok((ledger,table_exists(c,"homestore_go_migrations").await?))
}
async fn migration_version(c:&impl tokio_postgres::GenericClient,ledger:&str)->Result<i64>{
    let sql=format!("SELECT version::bigint FROM public.{ledger} ORDER BY version");
    let rows=c.query(&sql,&[]).await.map_err(|_|bad("Некорректная таблица миграций PostgreSQL"))?;
    let versions=rows.iter().map(|r|r.get::<_,i64>(0)).collect::<Vec<_>>();
    let version=versions.len() as i64;
    if !(1..=SCHEMA_VERSION).contains(&version)||versions!=(1..=version).collect::<Vec<_>>(){return Err(bad("Неподдерживаемая версия схемы PostgreSQL"))}
    Ok(version)
}
// Only a dedicated empty public schema may be initialized. A transient
// SQLite schema supplies the same default rows, never user data or API fallback.
pub(crate) async fn prepare(profile:Value,admin:i64,owner:i64,initialize:bool)->Result<()>{
    if admin<=0{return Err(bad("Некорректный ID администратора"))}
    let mut cfg=config(&profile)?;
    cfg.options("-c default_transaction_read_only=on -c statement_timeout=10000 -c timezone=UTC -c search_path=pg_catalog,public");
    let tls=tokio::task::spawn_blocking(tls).await.map_err(|_|ApiError::Internal)??;
    let(c,connection)=tokio::time::timeout(Duration::from_secs(12),cfg.connect(tls)).await.map_err(|_|bad("Истекло время подключения PostgreSQL"))?.map_err(|_|bad("Не удалось подключиться к PostgreSQL"))?;
    let driver=Driver(tokio::spawn(async move{let _=connection.await;}));
    require_version(&c).await?;
    let count:i64=c.query_one("SELECT count(*) FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public'",&[]).await.map_err(|_|bad("Не удалось проверить схему PostgreSQL"))?.get(0);
    if count==0{
        if admin!=1||owner!=1{return Err(bad("Пустая PostgreSQL требует локальный режим и администратора ID 1"))}
        if initialize{
            drop(c);drop(driver);
            let tables=tokio::task::spawn_blocking(||->Result<_>{
                let mut db=sqlite_template()?;crate::migrations::seed_local(&mut db).map_err(|_|ApiError::Internal)?;
                crate::backup::transfer_snapshot(&db)
            }).await.map_err(|_|ApiError::Internal)??;
            copy_to_empty(profile,tables).await?;
        }
        return Ok(())
    }
    let (ledger,legacy_go)=migration_tables(&c).await?;
    let mut schema_version=migration_version(&c,ledger).await?;
    let mut expected=tokio::task::spawn_blocking(expected_schema).await.map_err(|_|ApiError::Internal)??;
    if schema_version<3{
        if schema_version==1{expected["user"].as_array_mut().ok_or(ApiError::Internal)?.retain(|c|c!="blocked_at");}
        expected["access_grant"].as_array_mut().ok_or(ApiError::Internal)?.retain(|c|c!="parent_grant_id");
    }
    if schema_version<5{
        for table in crate::backup::INVENTORY_TABLES{expected.as_object_mut().ok_or(ApiError::Internal)?.remove(*table);}
    }
    if schema_version<14{
        expected.as_object_mut().ok_or(ApiError::Internal)?.remove("item_favorite");
        expected["option"].as_array_mut().ok_or(ApiError::Internal)?.retain(|c|c!="show_favorites");
    }
    if schema_version<13{
        for name in ["label_list_m2m_item","label_list_m2m_store"]{
            expected[name].as_array_mut().ok_or(ApiError::Internal)?.retain(|c|c!="copies");
        }
    }
    if schema_version<11{expected.as_object_mut().ok_or(ApiError::Internal)?.remove("label_preset_style");}
    if schema_version<10{expected["label_preset"].as_array_mut().ok_or(ApiError::Internal)?.retain(|c|c!="show_borders");}
    if schema_version<9{expected.as_object_mut().ok_or(ApiError::Internal)?.remove("import_pending_asset");}
    if schema_version<8{expected.as_object_mut().ok_or(ApiError::Internal)?.remove("import_catalog_match");}
    if schema_version<7{expected.as_object_mut().ok_or(ApiError::Internal)?.remove("item_file");}
    if schema_version==5{expected["inventory"].as_array_mut().ok_or(ApiError::Internal)?.retain(|c|c!="deleted_at");}
    if schema_version<SCHEMA_VERSION||ledger!="migrations"||legacy_go{
        if probe(profile.clone(),expected.clone()).await?["columns_match"]!=true{return Err(bad("Старая схема PostgreSQL не соответствует HomeStore"))}
        if initialize{
            let mut cfg=config(&profile)?;
            cfg.options("-c default_transaction_read_only=off -c statement_timeout=30000 -c lock_timeout=5000 -c search_path=pg_catalog,public");
            let tls=tokio::task::spawn_blocking(crate::pg::tls).await.map_err(|_|ApiError::Internal)??;
            let(mut writer,connection)=cfg.connect(tls).await.map_err(|_|ApiError::Internal)?;
            let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
            let tx=writer.transaction().await.map_err(|_|ApiError::Internal)?;
            tx.query_one("SELECT pg_advisory_xact_lock(72019,-2)",&[]).await.map_err(|_|ApiError::Internal)?;
            let (ledger,legacy_go)=migration_tables(&tx).await?;
            let version=migration_version(&tx,ledger).await?;
            if ledger!="migrations"{
                tx.batch_execute("ALTER TABLE public.homestore_rust_pg_migrations RENAME TO migrations; ALTER TABLE public.migrations RENAME CONSTRAINT homestore_rust_pg_migrations_pkey TO migrations_pkey").await.map_err(|_|bad("Не удалось переименовать таблицу миграций PostgreSQL"))?;
            }
            if version==1{
                tx.batch_execute("ALTER TABLE public.\"user\" ADD COLUMN blocked_at TIMESTAMP; INSERT INTO public.migrations(version) VALUES(2)").await.map_err(|_|bad("Не удалось обновить схему аккаунтов PostgreSQL"))?;
            }
            if version<3{
                tx.batch_execute("ALTER TABLE public.access_grant ADD COLUMN parent_grant_id BIGINT REFERENCES public.access_grant(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED; CREATE INDEX access_grant_parent_idx ON public.access_grant(parent_grant_id); INSERT INTO public.migrations(version) VALUES(3)").await.map_err(|_|bad("Не удалось обновить схему разрешений PostgreSQL"))?;
            }
            if version<4{
                let old=table_exists(&tx,"rust_image_upload").await?;
                let new=table_exists(&tx,"image_upload").await?;
                if old&&new{return Err(bad("Найдены две таблицы разрешений изображений; данные не изменены"))}
                if old{
                    tx.batch_execute("ALTER TABLE public.rust_image_upload RENAME TO image_upload; ALTER TABLE public.image_upload RENAME CONSTRAINT rust_image_upload_pkey TO image_upload_pkey; ALTER TABLE public.image_upload RENAME CONSTRAINT rust_image_upload_user_id_fkey TO image_upload_user_id_fkey; ALTER TABLE public.image_upload RENAME CONSTRAINT rust_image_upload_image_id_fkey TO image_upload_image_id_fkey").await.map_err(|_|bad("Не удалось переименовать таблицу разрешений изображений"))?;
                }else if !new{return Err(bad("Отсутствует таблица разрешений изображений"))}
                tx.execute("INSERT INTO public.migrations(version) VALUES(4)",&[]).await.map_err(|_|ApiError::Internal)?;
            }
            if version<5{
                tx.batch_execute(INVENTORY_SCHEMA).await.map_err(|_|bad("Не удалось создать таблицы инвентаризации"))?;
                tx.execute("INSERT INTO public.migrations(version) VALUES(5)",&[]).await.map_err(|_|ApiError::Internal)?;
            }
            if version<6{
                tx.batch_execute(INVENTORY_TRASH_SCHEMA).await.map_err(|_|bad("Не удалось обновить корзину инвентаризаций"))?;
                tx.execute("INSERT INTO public.migrations(version) VALUES(6)",&[]).await.map_err(|_|ApiError::Internal)?;
            }
            if version<7{
                tx.batch_execute(ITEM_FILE_SCHEMA).await.map_err(|_|bad("Не удалось создать таблицу вложений"))?;
                tx.execute("INSERT INTO public.migrations(version) VALUES(7)",&[]).await.map_err(|_|ApiError::Internal)?;
            }
            if version<8{
                tx.batch_execute(IMPORT_MATCH_SCHEMA).await.map_err(|_|bad("Не удалось создать таблицу сопоставлений импорта"))?;
                tx.execute("INSERT INTO public.migrations(version) VALUES(8)",&[]).await.map_err(|_|ApiError::Internal)?;
            }
            if version<9{
                tx.batch_execute(IMPORT_PENDING_SCHEMA).await.map_err(|_|bad("Не удалось создать очередь вложений импорта"))?;
                tx.execute("INSERT INTO public.migrations(version) VALUES(9)",&[]).await.map_err(|_|ApiError::Internal)?;
            }
            if version<10{
                tx.batch_execute(LABEL_BORDER_SCHEMA).await.map_err(|_|bad("Не удалось обновить настройки рамок этикеток"))?;
                tx.batch_execute(LABEL_70_SYSTEM).await.map_err(|_|bad("Не удалось создать системный шаблон этикеток"))?;
                tx.execute("INSERT INTO public.migrations(version) VALUES(10)",&[]).await.map_err(|_|ApiError::Internal)?;
            }
            if version<11{
                tx.batch_execute(LABEL_STYLE_SCHEMA).await.map_err(|_|bad("Не удалось создать настройки оформления этикеток"))?;
                tx.execute("INSERT INTO public.migrations(version) VALUES(11)",&[]).await.map_err(|_|ApiError::Internal)?;
            }
            if version<12{
                tx.batch_execute(PT_NARROW).await.map_err(|_|bad("Не удалось добавить PT Sans Narrow Bold"))?;
                tx.execute("INSERT INTO public.migrations(version) VALUES(12)",&[]).await.map_err(|_|ApiError::Internal)?;
            }
            if version<13{
                tx.batch_execute(LABEL_COPIES).await.map_err(|_|ApiError::Internal)?;
                tx.execute("INSERT INTO public.migrations(version) VALUES(13)",&[]).await.map_err(|_|ApiError::Internal)?;
            }
            if version<14{
                tx.batch_execute(FAVORITES).await.map_err(|_|ApiError::Internal)?;
                tx.execute("INSERT INTO public.migrations(version) VALUES(14)",&[]).await.map_err(|_|ApiError::Internal)?;
            }
            if legacy_go{
                // A separate SQLite/Go ledger is not the PostgreSQL ledger.
                // Remove only recognized redundant metadata, never CASCADE.
                let cols=tx.query("SELECT column_name::text FROM information_schema.columns WHERE table_schema='public' AND table_name='homestore_go_migrations'",&[]).await.map_err(|_|ApiError::Internal)?.into_iter().map(|r|r.get::<_,String>(0)).collect::<BTreeSet<_>>();
                if cols!=BTreeSet::from(["version".to_owned(),"applied_at".to_owned()]){return Err(bad("Неизвестная структура старой таблицы миграций; данные не изменены"))}
                let row=tx.query_one("SELECT count(*)::bigint, count(DISTINCT version)::bigint, COALESCE(min(version),0)::bigint, COALESCE(max(version),0)::bigint FROM public.homestore_go_migrations",&[]).await.map_err(|_|ApiError::Internal)?;
                let n:i64=row.get(0);let distinct:i64=row.get(1);let min:i64=row.get(2);let max:i64=row.get(3);
                if n!=distinct||!(0..=19).contains(&n)||(n>0&&(min!=1||max!=n)){return Err(bad("Неизвестная история старых миграций; данные не изменены"))}
                tx.batch_execute("DROP TABLE public.homestore_go_migrations").await.map_err(|_|bad("Не удалось удалить избыточную таблицу старых миграций"))?;
            }
            tx.commit().await.map_err(|_|ApiError::Internal)?;
            schema_version=SCHEMA_VERSION;
            expected=tokio::task::spawn_blocking(expected_schema).await.map_err(|_|ApiError::Internal)??;
        }
    }
    if probe(profile,expected).await?["columns_match"]!=true{return Err(bad("Схема PostgreSQL не соответствует HomeStore"))}
    let active=if schema_version>=2{" AND blocked_at IS NULL"}else{""};
    let row=c.query_opt(&format!("SELECT password FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL{active}"),&[&admin]).await.map_err(|_|ApiError::Internal)?.ok_or_else(||bad("В PostgreSQL отсутствует действующий администратор"))?;
    if owner==0&&!row.get::<_,Option<String>>(0).as_deref().is_some_and(crate::auth::valid_password_hash){return Err(bad("В PostgreSQL отсутствует пароль администратора"))}
    if owner>0&&owner!=admin&&c.query_opt(&format!("SELECT id FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL{active}"),&[&owner]).await.map_err(|_|ApiError::Internal)?.is_none(){return Err(bad("В PostgreSQL отсутствует выбранный пользователь"))}
    Ok(())
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn version_and_json_copy_contract(){
        for n in [170000,180005,189999,200000]{assert!(!supported_version(n));}
        for n in [190000,190001,199999]{assert!(supported_version(n));}
        let cols=vec!["id".to_owned(),"title".to_owned(),"empty".to_owned()];
        let row=copy_json_row(r#"{"title":"Строка\n\"\\","id":"0001","empty":null}"#.as_bytes(),&cols).unwrap();
        assert_eq!(row,vec![Some("0001".into()),Some("Строка\n\"\\".into()),None]);
        assert!(copy_json_row(br#"{"id":1,"title":"x","empty":null}"#,&cols).is_err());
        assert!(copy_json_row(br#"{"id":"1","title":"x"}"#,&cols).is_err());
        assert!(copy_json_row(br#"{"id":"1","title":"x","empty":null,"extra":null}"#,&cols).is_err());
    }
    fn profile()->Value{json!({"host":"127.0.0.1","port":5432,"database":"homestore","user":"homestore","password":"probe-password","ssl_mode":"disable"})}
    #[test]
    fn password_is_destination_bound_and_schema_diff_is_explicit(){
        let old=profile();let mut edit=old.clone();edit["password"]=json!("");
        assert_eq!(merge_profile(&edit,&old).unwrap()["password"],"probe-password");
        for (k,v) in [("host",json!("localhost")),("port",json!(5433)),("database",json!("other")),("user",json!("other")),("ssl_mode",json!("require"))]{
            let mut changed=edit.clone();changed[k]=v;
            assert_eq!(merge_profile(&changed,&old).unwrap()["password"],"");
        }
        edit["host"]=json!("localhost,other");
        assert!(merge_profile(&edit,&old).is_err());
        let actual=BTreeMap::from([("item".into(),BTreeSet::from(["id".into(),"extra".into()]))]);
        let result=compare(&json!({"item":["id","title"],"user":["id"]}),&actual);
        assert_eq!(result["columns_match"],false);assert_eq!(result["missing_tables"],json!(["user"]));
        assert_eq!(result["missing_columns"],json!(["item.title"]));assert_eq!(result["extra_columns"],json!(["item.extra"]));
    }
    #[tokio::test]
    async fn probe_real_postgres_fixture(){
        if std::env::var("HOMESTORE_TEST_POSTGRES").as_deref()!=Ok("1"){return}
        let p=profile();let mut setup=config(&p).unwrap();setup.options("-c default_transaction_read_only=off -c timezone=UTC");
        let(c,connection)=setup.connect(tokio_postgres::NoTls).await.unwrap();
        let driver=tokio::spawn(async move{let _=connection.await;});
        // Only the disposable CI database. The probe itself never executes DDL.
        c.batch_execute("CREATE TABLE IF NOT EXISTS public.probe_fixture(id bigint PRIMARY KEY,title text)").await.unwrap();
        drop(c);driver.abort();
        let result=probe(p.clone(),json!({"probe_fixture":["id","title"]})).await.unwrap();
        assert_eq!(result["ok"],true);assert_eq!(result["columns_match"],true);assert_eq!(result["read_only"],true);assert!(supported_version(result["server_version_num"].as_i64().unwrap() as i32));
        let mut wrong=p.clone();wrong["password"]=json!("wrong-password");
        assert!(probe(wrong,json!({})).await.is_err());
        let result=probe(p,json!({"probe_fixture":["id","missing"]})).await.unwrap();
        assert_eq!(result["columns_match"],false);assert_eq!(result["missing_columns"],json!(["probe_fixture.missing"]));
    }

    #[tokio::test]
    async fn transfer_real_postgres_fixture(){
        if std::env::var("HOMESTORE_TEST_POSTGRES").as_deref()!=Ok("1"){return}
        let mut setup=config(&profile()).unwrap();setup.options("-c default_transaction_read_only=off -c timezone=UTC");
        let(admin,connection)=setup.connect(tokio_postgres::NoTls).await.unwrap();
        let _admin_driver=Driver(tokio::spawn(async move{let _=connection.await;}));
        // Dedicated CI-only database, not the probe fixture or a user's DB.
        admin.batch_execute("CREATE DATABASE homestore_transfer").await.unwrap();
        let mut p=profile();p["database"]=json!("homestore_transfer");
        let mut sqlite=rusqlite::Connection::open_in_memory().unwrap();
        sqlite.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        crate::migrations::apply(&mut sqlite).unwrap();
        crate::image_write::init(&sqlite).unwrap();
        crate::migrations::seed_local(&mut sqlite).unwrap();
        sqlite.execute_batch(r#"
            INSERT INTO category(id,user_id,title) VALUES(30,1,'Root');
            INSERT INTO category(id,user_id,title,parent_id) VALUES(31,1,'Child',30);
            INSERT INTO item(id,user_id,title,quantity,category_id,partial_writeoff) VALUES(41,1,'Болт М6',12,31,1);
            INSERT INTO code(id,user_id,item_id,code) VALUES(51,1,41,'0000123456789');
            INSERT INTO property(id,user_id,title,type) VALUES(61,1,'Объём','float');
            INSERT INTO item_property(item_id,property_id,value) VALUES(41,61,'0.3');
            INSERT INTO item_partial_property(item_id,property_id,step) VALUES(41,61,0.1);
            INSERT INTO item_partial_remaining(item_id,property_id,remaining) VALUES(41,61,0.2);
            INSERT INTO user_token(user_id,token) VALUES(1,'old-token');
            INSERT INTO stock_operation(id,user_id,direction) VALUES(71,1,'writeoff');
            INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after,property_id,amount,property_before,property_after) VALUES(71,41,1,'Болт М6',0,12,12,61,0.1,0.3,0.2);
            UPDATE sqlite_sequence SET seq=100 WHERE name='item';
        "#).unwrap();
        let tables=crate::backup::transfer_snapshot(&sqlite).unwrap();
        let mut broken=tables.clone();
        let t=broken.iter_mut().find(|t|t.name=="item").unwrap();
        let i=t.columns.iter().position(|c|c=="category_id").unwrap();t.rows[0][i]=Some("999999".into());
        assert!(copy_to_empty(p.clone(),broken).await.is_err());
        let result=copy_to_empty(p.clone(),tables.clone()).await.unwrap();
        assert_eq!(result["tables"]["item"],1);
        assert!(copy_to_empty(p.clone(),tables).await.is_err());
        let expected=crate::backup::compatibility_schema(&sqlite).unwrap();
        assert_eq!(probe(p.clone(),expected).await.unwrap()["columns_match"],true);
        let mut cfg=config(&p).unwrap();cfg.options("-c default_transaction_read_only=off -c timezone=UTC");
        let(client,connection)=cfg.connect(tokio_postgres::NoTls).await.unwrap();
        let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
        // Recreate the prior schema names and redundant old SQLite ledger.
        client.batch_execute("INSERT INTO public.image(id,path,sha256) VALUES(501,'fixture','migration-image'); INSERT INTO public.image_upload VALUES(1,501); DROP TABLE public.item_favorite; ALTER TABLE public.option DROP COLUMN show_favorites; ALTER TABLE public.label_list_m2m_item DROP COLUMN copies; ALTER TABLE public.label_list_m2m_store DROP COLUMN copies; ALTER TABLE public.label_preset DROP COLUMN show_borders; DROP TABLE public.label_preset_style; DROP TABLE public.import_pending_asset; DROP TABLE public.import_catalog_match; DROP TABLE public.item_file; DROP TABLE public.inventory_event; DROP TABLE public.inventory_entry; DROP TABLE public.inventory; DELETE FROM public.migrations WHERE version>=4; UPDATE public.migrations SET applied_at='2026-01-01' WHERE version=3; ALTER TABLE public.migrations RENAME CONSTRAINT migrations_pkey TO homestore_rust_pg_migrations_pkey; ALTER TABLE public.migrations RENAME TO homestore_rust_pg_migrations; ALTER TABLE public.image_upload RENAME CONSTRAINT image_upload_pkey TO rust_image_upload_pkey; ALTER TABLE public.image_upload RENAME CONSTRAINT image_upload_user_id_fkey TO rust_image_upload_user_id_fkey; ALTER TABLE public.image_upload RENAME CONSTRAINT image_upload_image_id_fkey TO rust_image_upload_image_id_fkey; ALTER TABLE public.image_upload RENAME TO rust_image_upload; CREATE TABLE public.homestore_go_migrations(version bigint PRIMARY KEY, applied_at timestamp DEFAULT CURRENT_TIMESTAMP); INSERT INTO public.homestore_go_migrations(version) SELECT generate_series(1,19)").await.unwrap();
        prepare(p.clone(),1,1,false).await.unwrap();
        assert!(table_exists(&client,"homestore_rust_pg_migrations").await.unwrap());
        prepare(p.clone(),1,1,true).await.unwrap();
        prepare(p.clone(),1,1,true).await.unwrap();
        assert_eq!(migration_version(&client,"migrations").await.unwrap(),SCHEMA_VERSION);
        assert_eq!(client.query_one("SELECT applied_at::text FROM public.migrations WHERE version=3",&[]).await.unwrap().get::<_,String>(0),"2026-01-01 00:00:00");
        assert_eq!(client.query_one("SELECT image_id FROM public.image_upload WHERE user_id=1",&[]).await.unwrap().get::<_,i64>(0),501);
        for name in ["homestore_go_migrations","homestore_rust_pg_migrations","rust_image_upload"]{assert!(!table_exists(&client,name).await.unwrap());}
        let names=client.query("SELECT relname::text FROM pg_class WHERE relnamespace='public'::regnamespace UNION SELECT conname::text FROM pg_constraint WHERE connamespace='public'::regnamespace",&[]).await.unwrap();
        for row in names{let name:String=row.get(0);assert!(!["homestore_","go_","rust_","php_","laravel_"].iter().any(|prefix|name.starts_with(*prefix)),"Unexpected schema object: {name}");}
        client.execute("DELETE FROM public.image WHERE id=501",&[]).await.unwrap();
        let row=client.query_one("SELECT title,quantity,partial_writeoff FROM public.item WHERE id=41",&[]).await.unwrap();
        assert_eq!(row.get::<_,String>(0),"Болт М6");assert_eq!(row.get::<_,i64>(1),12);assert!(row.get::<_,bool>(2));
        let row=client.query_one("SELECT code FROM public.code WHERE id=51",&[]).await.unwrap();
        assert_eq!(row.get::<_,String>(0),"0000123456789");
        let row=client.query_one("SELECT token,revoked_at IS NOT NULL FROM public.user_token",&[]).await.unwrap();
        assert_ne!(row.get::<_,String>(0),"old-token");assert!(row.get::<_,bool>(1));
        let row=client.query_one("SELECT remaining FROM public.item_partial_remaining WHERE item_id=41",&[]).await.unwrap();
        assert_eq!(row.get::<_,f64>(0),0.2);
        let id:i64=client.query_one("INSERT INTO public.item(user_id,title) VALUES(1,'Next') RETURNING id",&[]).await.unwrap().get(0);
        assert_eq!(id,101);
        // A deleted highest ID must never be reused after a round trip.
        client.execute("DELETE FROM public.item WHERE id=101",&[]).await.unwrap();
        let exported=export_snapshot(p.clone(),crate::backup::compatibility_schema(&sqlite).unwrap()).await.unwrap();
        assert_eq!(exported.iter().find(|t|t.name=="item").unwrap().sequence,101);
        let mut zip=std::io::Cursor::new(Vec::new());
        crate::backup::write_postgres_archive(exported,&mut zip,"2026-01-01T00:00:00Z").unwrap();
        crate::backup::restore(&mut sqlite,None,std::io::Cursor::new(zip.into_inner()),1,false).unwrap();
        let title:String=sqlite.query_row("SELECT title FROM item WHERE id=41",[],|r|r.get(0)).unwrap();
        assert_eq!(title,"Болт М6");
        let remain:f64=sqlite.query_row("SELECT remaining FROM item_partial_remaining WHERE item_id=41",[],|r|r.get(0)).unwrap();
        assert_eq!(remain,0.2);
        sqlite.execute("INSERT INTO item(user_id,title) VALUES(1,'Restored next')",[]).unwrap();
        assert_eq!(sqlite.last_insert_rowid(),102);

        let counts=native::category_counts(&client,1).await.unwrap();
        assert_eq!(counts.iter().find(|r|r["id"]==30).unwrap()["items_total"],1);
        assert_eq!(counts.iter().find(|r|r["id"]==30).unwrap()["items_count"],0);
        assert_eq!(counts.iter().find(|r|r["id"]==31).unwrap()["items_count"],1);
        assert!(native::category_counts(&client,999).await.unwrap().is_empty());

        let(mut client2,connection)=cfg.connect(tokio_postgres::NoTls).await.unwrap();
        let _driver2=Driver(tokio::spawn(async move{let _=connection.await;}));
        let tx=client2.transaction().await.unwrap();
        let hash="a".repeat(64);let path=format!("images/src/{hash}.png");
        let a=native::image_record(&tx,&path,&hash,"image/png",Some(10),Some(10),"original.png",100).await.unwrap();
        let b=native::image_record(&tx,&path,&hash,"image/png",Some(10),Some(10),"different.png",100).await.unwrap();
        assert_eq!(a,b);
        let name:String=tx.query_one("SELECT original_name FROM public.image WHERE id=$1",&[&a]).await.unwrap().get(0);
        assert_eq!(name,"original.png");
        tx.rollback().await.unwrap();

        // Separate native ordinary-stock fixture. Verify both rollback and
        // competing transactions: only one of two writeoffs can succeed.
        client.batch_execute("INSERT INTO public.item(id,user_id,title,quantity) VALUES(200,1,'Ordinary',5);
            INSERT INTO public.code(user_id,item_id,code) VALUES(1,200,'ordinary000')").await.unwrap();
        let mut client=client;
        let l=|quantity|native::OrdinaryLine{id:200,code:"ordinary000".into(),quantity};
        assert!(native::ordinary_batch(&mut client,1,&[l(2),l(4)],true,None,"test").await.is_err());
        assert_eq!(client.query_one("SELECT quantity FROM public.item WHERE id=200",&[]).await.unwrap().get::<_,i64>(0),5);
        assert_eq!(client.query_one("SELECT count(*) FROM public.stock_operation_item WHERE item_id=200",&[]).await.unwrap().get::<_,i64>(0),0);
        let left=[l(4)];let right=[l(4)];
        let (a,b)=tokio::join!(native::ordinary_batch(&mut client,1,&left,true,None,"test"),native::ordinary_batch(&mut client2,1,&right,true,None,"test"));
        assert_ne!(a.is_ok(),b.is_ok());
        assert_eq!(client.query_one("SELECT quantity FROM public.item WHERE id=200",&[]).await.unwrap().get::<_,i64>(0),1);
        assert_eq!(client.query_one("SELECT count(*) FROM public.stock_operation_item WHERE item_id=200",&[]).await.unwrap().get::<_,i64>(0),1);
        assert_eq!(client.query_one("SELECT count(*) FROM public.audit_log WHERE item_id=200",&[]).await.unwrap().get::<_,i64>(0),1);
        assert!(native::ordinary_batch(&mut client,999,&[l(1)],true,None,"test").await.is_err());
        let res=native::ordinary_batch(&mut client,1,&[l(3)],false,None,"test").await.unwrap();
        assert_eq!(res["rows"][0]["after"],4);
        assert!(native::ordinary_batch(&mut client,1,&[native::OrdinaryLine{id:41,code:"0000123456789".into(),quantity:1}],true,None,"test").await.is_err());
        let part=|n:&str|native::ScanLine{id:41,code:"0000123456789".into(),change:native::Change::Parts(vec![(61,crate::operations::dec(n).unwrap())])};
        let before:f64=client.query_one("SELECT remaining FROM public.item_partial_remaining WHERE item_id=41",&[]).await.unwrap().get(0);
        assert!(native::scan_batch(&mut client,1,&[part("0.3"),part("100")],true,None,"test").await.is_err());
        assert_eq!(client.query_one("SELECT remaining FROM public.item_partial_remaining WHERE item_id=41",&[]).await.unwrap().get::<_,f64>(0),before);
        let res=native::scan_batch(&mut client,1,&[part("0.3")],true,None,"test").await.unwrap();
        assert_eq!(res["rows"][0]["after"],11);
        assert_eq!(res["rows"][0]["amount"],0.3);
        assert_eq!(client.query_one("SELECT remaining FROM public.item_partial_remaining WHERE item_id=41",&[]).await.unwrap().get::<_,f64>(0),0.2);
        client.batch_execute("INSERT INTO public.item(id,user_id,title,quantity,release_code_on_writeoff) VALUES(201,1,'Coded',2,true);
            INSERT INTO public.code(user_id,item_id,code) VALUES(1,201,'coded0001'),(1,201,'coded0002')").await.unwrap();
        let coded=||native::ScanLine{id:201,code:"coded0001".into(),change:native::Change::Units(1)};
        assert!(native::scan_batch(&mut client,1,&[coded(),coded()],true,None,"test").await.is_err());
        assert_eq!(client.query_one("SELECT quantity FROM public.item WHERE id=201",&[]).await.unwrap().get::<_,i64>(0),2);
        let res=native::scan_batch(&mut client,1,&[coded()],true,None,"test").await.unwrap();
        assert_eq!(res["rows"][0]["after"],1);
        assert!(res["rows"][0]["released_code_id"].is_number());
        assert!(native::scan_batch(&mut client,1,&[coded()],true,None,"test").await.is_err());
        let op=res["id"].as_i64().unwrap();let rid=res["rows"][0]["id"].as_i64().unwrap();
        let ret=||native::ReturnLine{row_id:rid,quantity:1,amount:None};
        let returned=native::reverse(&mut client,1,op,&[ret()],None,"test").await.unwrap();
        assert_eq!(returned["rows"][0]["after"],2);
        assert!(native::reverse(&mut client,1,op,&[ret()],None,"test").await.is_err());
        assert_eq!(client.query_one("SELECT count(*) FROM public.code WHERE item_id=201",&[]).await.unwrap().get::<_,i64>(0),2);
        let correction=native::correct(&mut client,1,&[
            native::Correction{id:200,quantity:Some(8),actual:vec![]},
            native::Correction{id:41,quantity:None,actual:vec![(61,crate::operations::dec("2.9").unwrap())]}
        ],None,"test").await.unwrap();
        assert_eq!(correction["rows"][0]["after"],8);
        assert_eq!(correction["rows"][1]["after"],10);
        let op=correction["id"].as_i64().unwrap();
        let rid=correction["rows"][1]["id"].as_i64().unwrap();
        let ret=||native::ReturnLine{row_id:rid,quantity:1,amount:Some(crate::operations::dec("0.3").unwrap())};
        let left=[ret()];let right=[ret()];
        let (a,b)=tokio::join!(native::reverse(&mut client,1,op,&left,None,"test"),native::reverse(&mut client2,1,op,&right,None,"test"));
        assert_ne!(a.is_ok(),b.is_ok());
        assert_eq!(client.query_one("SELECT quantity FROM public.item WHERE id=41",&[]).await.unwrap().get::<_,i64>(0),11);
        assert_eq!(client.query_one("SELECT reversed_amount FROM public.stock_operation_item WHERE id=$1",&[&rid]).await.unwrap().get::<_,f64>(0),0.3);

        let hash=bcrypt::hash("test-password",4).unwrap();
        client.execute("UPDATE public.\"user\" SET email='pg-test@example.test',password=$1 WHERE id=1",&[&hash]).await.unwrap();
        assert!(session::issue(&mut client,"pg-test@example.test","wrong","test").await.is_err());
        let login=session::issue(&mut client,"pg-test@example.test","test-password","test").await.unwrap();
        let token=login["token"].as_str().unwrap();
        assert_eq!(token.len(),128);
        assert_eq!(login["user"]["id"],1);
        assert!(login["user"].get("password").is_none());
        assert_eq!(session::authenticated(&client,token).await.unwrap(),1);
        let tx=client.transaction().await.unwrap();
        session::check_actor(&tx,1,Some(token)).await.unwrap();
        assert!(session::check_actor(&tx,999,Some(token)).await.is_err());
        tx.commit().await.unwrap();
        session::logout(&mut client,1,token,"test").await.unwrap();
        assert!(session::authenticated(&client,token).await.is_err());
        let tx=client.transaction().await.unwrap();
        assert!(session::check_actor(&tx,1,Some(token)).await.is_err());
        tx.rollback().await.unwrap();
        let login=session::issue(&mut client,"pg-test@example.test","test-password","test").await.unwrap();
        let token=login["token"].as_str().unwrap();
        client.execute("UPDATE public.user_token SET expires_at=CURRENT_TIMESTAMP-interval '1 second' WHERE token=$1",&[&token]).await.unwrap();
        assert!(session::authenticated(&client,token).await.is_err());

        let mixed=journal::detail(&client,1,correction["id"].as_i64().unwrap()).await.unwrap();
        assert_eq!(mixed["rows"].as_array().unwrap().len(),2);
        assert!(mixed["is_reversed"]==true);
        assert_eq!(mixed["rows"][1]["remaining"],0.0);
        let summary=journal::summarize(&client,1,&crate::journal::Filters{comment:Some("Корректировка".into()),..Default::default()}).await.unwrap();
        assert_eq!(summary["writeoff"]["operations"],1);
        assert_eq!(summary["replenish"]["units"],4);
        assert!(journal::detail(&client,999,correction["id"].as_i64().unwrap()).await.is_err());
        let history=journal::item_history(&client,1,41,crate::journal::Filters::default()).await.unwrap();
        assert_eq!(history["partial_summary"][0]["writeoff"],0.7);
        assert_eq!(history["partial_summary"][0]["replenish"],0.3);
        assert!(history["data"].as_array().unwrap().iter().all(|op|op["rows"].as_array().unwrap().iter().all(|r|r["item_id"]==41)));

        // Compare native catalog resources to the original SQLite fixture.
        for kind in ["category","warehouse","store","vendor","unit","property-group","dictionary","property"]{
            let rows=catalog_pg::records(&client,1,kind).await.unwrap();
            if kind=="category"{assert_eq!(rows.iter().find(|r|r["id"]==30).unwrap()["items_total"],1);}
            assert!(catalog_pg::records(&client,999,kind).await.unwrap().is_empty());
        }
        let item=catalog_pg::item_detail(&client,1,41).await.unwrap();
        assert_eq!(item["data"]["payload"]["title"],"Болт М6");
        assert_eq!(item["data"]["codes"],json!(["0000123456789"]));
        assert_eq!(item["data"]["partial"][0]["total"],3.2);
        assert!(catalog_pg::item_detail(&client,999,41).await.is_err());
        let list=catalog_pg::items(&client,1,1,10,Some(30),None,None).await.unwrap();
        assert_eq!(list["meta"]["total"],1);
        let hits=catalog_pg::search(&client,1,"болт").await.unwrap();
        assert_eq!(hits["data"][0]["payload"]["id"],41);
        assert!(catalog_pg::search(&client,999,"болт").await.unwrap()["data"].as_array().unwrap().is_empty());
        use axum::{body::{Body,to_bytes},http::Request};
        use tower::ServiceExt;
        let media_root=std::env::temp_dir().join(format!("homestore-pg-media-{}",crate::item_write::fresh_code().unwrap()));
        std::fs::create_dir_all(&media_root).unwrap();
        let media_root=media_root.canonicalize().unwrap();
        let app=http::router_with_storage(p.clone(),0,1,Some(crate::media::ImageStore::Local(media_root.clone())));
        async fn req(app:&axum::Router,method:&str,path:&str,token:Option<&str>,body:Value)->(u16,Value){
            let mut req=Request::builder().method(method).uri(path).header("content-type","application/json");
            if let Some(t)=token{req=req.header("authorization",format!("Bearer {t}"));}
            let r=app.clone().oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
            let status=r.status().as_u16();
            let bytes=to_bytes(r.into_body(),1024*1024).await.unwrap();
            (status,serde_json::from_slice(&bytes).unwrap_or(Value::Null))
        }
        assert_eq!(req(&app,"GET","/api/item/41",None,Value::Null).await.0,401);
        let (status,login)=req(&app,"POST","/api/login",None,json!({"email":"pg-test@example.test","password":"test-password"})).await;
        assert_eq!(status,200,"{login}");
        let token=login["token"].as_str().unwrap();
        let response=app.clone().oneshot(Request::builder().uri("/api/data-packs/catalog").header("authorization",format!("Bearer {token}")).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(response.status().as_u16(),200);
        let pack=to_bytes(response.into_body(),crate::data_packs::MAX_BYTES).await.unwrap();
        let records=crate::data_packs::catalog_decode(&pack).unwrap();
        for path in ["preview","import"]{
            let response=app.clone().oneshot(Request::builder().method("POST").uri(format!("/api/data-packs/catalog/{path}")).header("authorization",format!("Bearer {token}")).body(Body::from(pack.clone())).unwrap()).await.unwrap();
            assert_eq!(response.status().as_u16(),200);
            let plan:Value=serde_json::from_slice(&to_bytes(response.into_body(),crate::data_packs::MAX_BYTES).await.unwrap()).unwrap();
            assert_eq!(plan["match"],records.len());assert_eq!(plan["create"],0);assert_eq!(plan["conflict"],0);
        }
        let response=app.clone().oneshot(Request::builder().uri("/api/data-packs/locations").header("authorization",format!("Bearer {token}")).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(response.status().as_u16(),200);
        let pack=to_bytes(response.into_body(),crate::data_packs::MAX_BYTES).await.unwrap();
        let locations=crate::data_packs::locations_decode(&pack).unwrap();
        for path in ["preview","import"]{
            let response=app.clone().oneshot(Request::builder().method("POST").uri(format!("/api/data-packs/locations/{path}")).header("authorization",format!("Bearer {token}")).body(Body::from(pack.clone())).unwrap()).await.unwrap();
            assert_eq!(response.status().as_u16(),200);
            let plan:Value=serde_json::from_slice(&to_bytes(response.into_body(),crate::data_packs::MAX_BYTES).await.unwrap()).unwrap();
            assert_eq!(plan["match"],locations.len());assert_eq!(plan["create"],0);assert_eq!(plan["conflict"],0);
        }
        let response=app.clone().oneshot(Request::builder().uri("/api/data-packs/bundle?categories=true&catalog=true&locations=true").header("authorization",format!("Bearer {token}")).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(response.status().as_u16(),200);
        let pack=to_bytes(response.into_body(),crate::data_packs::MAX_BYTES).await.unwrap();
        let bundle=crate::data_packs::bundle_decode(&pack).unwrap();
        assert!(bundle.categories.is_some()&&bundle.catalog.is_some()&&bundle.locations.is_some());
        for path in ["preview","import"]{
            let response=app.clone().oneshot(Request::builder().method("POST").uri(format!("/api/data-packs/bundle/{path}")).header("authorization",format!("Bearer {token}")).body(Body::from(pack.clone())).unwrap()).await.unwrap();
            assert_eq!(response.status().as_u16(),200);
            let plan:Value=serde_json::from_slice(&to_bytes(response.into_body(),crate::data_packs::MAX_BYTES).await.unwrap()).unwrap();
            assert_eq!(plan["match"],plan["total"]);assert_eq!(plan["create"],0);assert_eq!(plan["conflict"],0);
        }
        let (status,detail)=req(&app,"GET","/api/item/41",Some(token),Value::Null).await;
        assert_eq!(status,200,"{detail}");assert_eq!(detail["data"]["payload"]["title"],"Болт М6");
        let(status,result)=req(&app,"POST","/api/operation",Some(token),json!({"type":"operation.writeoff","payload":[{"code":"ordinary000","quantity":2}]})).await;
        assert_eq!(status,200,"{result}");assert_eq!(result["rows"][0]["after"],6);
        let op=result["operation"]["id"].as_i64().unwrap();let rid=result["operation"]["rows"][0]["id"].as_i64().unwrap();
        let(status,result)=req(&app,"POST",&format!("/api/stock-operation/{op}/reverse"),Some(token),json!({"rows":[{"row_id":rid,"quantity":2}]})).await;
        assert_eq!(status,201,"{result}");assert_eq!(result["data"]["rows"][0]["after"],8);
        assert_eq!(req(&app,"GET","/api/item/200/movements",Some(token),Value::Null).await.0,200);
        let (status,lookup)=req(&app,"GET","/api/code/search?q=ordinary000",Some(token),Value::Null).await;
        assert_eq!(status,200,"{lookup}");assert_eq!(lookup["data"]["payload"]["id"],200);
        assert_eq!(req(&app,"GET","/api/code/orphans",Some(token),Value::Null).await.0,200);
        assert_eq!(req(&app,"GET","/api/code/conflicts",Some(token),Value::Null).await.0,200);
        for endpoint in ["/api/item","/api/warehouse","/api/label-list","/api/label-preset","/api/user","/api/trash/item","/api/code/conflicts","/api/audit-log","/api/stock-operation","/api/access/history","/api/label-list/shared"]{
            for size in [5,10,25,50,100]{
                let path=format!("{endpoint}?page=1&per_page={size}");
                let(status,v)=req(&app,"GET",&path,Some(token),Value::Null).await;
                assert_eq!(status,200,"{path}: {v}");
                assert_eq!(v["meta"]["per_page"],size,"{path}");
                assert!(v["data"].as_array().unwrap().len()<=size as usize,"{path}");
            }
        }
        let(status,props)=req(&app,"GET","/api/category/30/properties",Some(token),Value::Null).await;
        assert_eq!(status,200,"{props}");assert_eq!(props["data"][0]["id"],61);
        let(status,opts)=req(&app,"PUT","/api/option",Some(token),json!({"theme":"dark","accent":"purple"})).await;
        assert_eq!(status,200,"{opts}");assert_eq!(opts["data"]["accent"],"purple");
        assert_eq!(req(&app,"GET","/api/option",Some(token),Value::Null).await.1["data"]["theme"],"dark");
        assert_eq!(opts["data"]["show_favorites"],true);
        assert_eq!(req(&app,"PUT","/api/option",Some(token),json!({"show_favorites":false})).await.1["data"]["show_favorites"],false);
        assert_eq!(req(&app,"GET","/api/favorites",Some(token),Value::Null).await.1["data"],json!([]));
        assert_eq!(req(&app,"PUT","/api/favorites/200",Some(token),json!({"favorite":true,"sort_order":0})).await.0,200);
        assert_eq!(req(&app,"PUT","/api/favorites/41",Some(token),json!({"favorite":true,"sort_order":-1})).await.0,200);
        assert_eq!(req(&app,"GET","/api/favorites",Some(token),Value::Null).await.1["data"][0]["payload"]["id"],41);
        assert_eq!(req(&app,"PUT","/api/favorites/41",Some(token),json!({"favorite":true,"sort_order":0})).await.0,200);
        assert_eq!(req(&app,"GET","/api/favorites",Some(token),Value::Null).await.1["data"][0]["payload"]["id"],200);
        assert_eq!(req(&app,"PUT","/api/favorites/41",Some(token),json!({"favorite":false,"sort_order":0})).await.0,200);
        assert_eq!(req(&app,"GET","/api/favorites/41",Some(token),Value::Null).await.1["data"]["favorite"],false);
        client.batch_execute("INSERT INTO public.warehouse(id,user_id,title) VALUES(300,1,'Warehouse');
            INSERT INTO public.store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(301,1,'Shelf',300,300);
            UPDATE public.item SET store_id=301 WHERE id=200").await.unwrap();
        let(status,tree)=req(&app,"GET","/api/warehouse/300/contents",Some(token),Value::Null).await;
        assert_eq!(status,200,"{tree}");assert_eq!(tree["data"]["items_total"],1);
        assert_eq!(req(&app,"GET","/api/store/301/contents/items",Some(token),Value::Null).await.1["data"][0]["id"],200);
        let(status,preview)=req(&app,"GET","/api/inventory/preview/store/301",Some(token),Value::Null).await;
        assert_eq!(status,200,"{preview}");assert_eq!(preview["entries"][0]["expected"],8);
        let first=json!({"session_key":"pg-inventory-check-0001","request_key":"pg-inventory-scan-0001","root_kind":"store","root_id":301,"action":"scan","mode":"presence","code":"ordinary000"});
        let(status,inv)=req(&app,"POST","/api/inventory",Some(token),first.clone()).await;
        assert_eq!(status,200,"{inv}");assert_eq!(inv["entries"][0]["actual"],8);
        let id=inv["id"].as_i64().unwrap();
        assert_eq!(req(&app,"POST","/api/inventory",Some(token),first).await.1["entries"][0]["actual"],8);
        assert_eq!(req(&app,"GET","/api/inventory/session/pg-inventory-check-0001",Some(token),Value::Null).await.1["id"],id);
        let(status,inv)=req(&app,"POST","/api/inventory",Some(token),json!({"session_key":"pg-inventory-check-0001","request_key":"pg-inventory-finish-0001","root_kind":"store","root_id":301,"action":"finish","mode":"presence"})).await;
        assert_eq!(status,200,"{inv}");assert!(inv["finished_at"].is_string());
        let inventory_path=format!("/api/inventory/{id}");
        assert_eq!(req(&app,"DELETE",&inventory_path,Some(token),Value::Null).await.0,200);
        assert_eq!(req(&app,"GET",&inventory_path,Some(token),Value::Null).await.0,404);
        assert_eq!(req(&app,"GET","/api/inventory/session/pg-inventory-check-0001",Some(token),Value::Null).await.0,422);
        let(status,trash)=req(&app,"GET","/api/trash/inventory",Some(token),Value::Null).await;
        assert_eq!(status,200,"{trash}");assert_eq!(trash["can_purge"],false);assert_eq!(trash["data"][0]["id"],id);
        assert_eq!(req(&app,"POST","/api/trash/inventory/purge",Some(token),json!({"ids":[id]})).await.0,403);
        let(status,restored)=req(&app,"POST","/api/trash/inventory/restore",Some(token),json!({"ids":[id]})).await;
        assert_eq!(status,200,"{restored}");assert_eq!(restored["restored"],1);
        assert_eq!(req(&app,"GET",&inventory_path,Some(token),Value::Null).await.1["entries"],inv["entries"]);
        assert_eq!(req(&app,"GET","/api/item/200",Some(token),Value::Null).await.1["data"]["payload"]["quantity"],8);
        let(status,cat)=req(&app,"POST","/api/category",Some(token),json!({"title":"New branch"})).await;
        assert_eq!(status,201,"{cat}");let cat=cat["data"]["id"].as_i64().unwrap();
        let(status,child)=req(&app,"POST","/api/category",Some(token),json!({"title":"New child","parent_id":cat})).await;
        assert_eq!(status,201,"{child}");let child=child["data"]["id"].as_i64().unwrap();
        assert_eq!(req(&app,"PUT",&format!("/api/category/{cat}"),Some(token),json!({"parent_id":child})).await.0,422);
        assert_eq!(req(&app,"DELETE",&format!("/api/category/{cat}"),Some(token),Value::Null).await.0,204);
        assert_eq!(req(&app,"GET",&format!("/api/category/{child}"),Some(token),Value::Null).await.0,404);
        let(status,wh)=req(&app,"POST","/api/warehouse",Some(token),json!({"title":"New warehouse"})).await;
        assert_eq!(status,201,"{wh}");let wh=wh["data"]["id"].as_i64().unwrap();
        let(status,store)=req(&app,"POST","/api/store",Some(token),json!({"title":"New store","warehouse_id":wh})).await;
        assert_eq!(status,201,"{store}");assert_eq!(store["data"]["warehouse_root_id"],wh);
        assert_eq!(req(&app,"DELETE",&format!("/api/warehouse/{wh}"),Some(token),Value::Null).await.0,422);
        let(status,dict)=req(&app,"POST","/api/dictionary",Some(token),json!({"title":"Colors","values":["Red","Blue"]})).await;
        assert_eq!(status,201,"{dict}");assert_eq!(dict["data"]["values_count"],2);let dict=dict["data"]["id"].as_i64().unwrap();
        assert_eq!(req(&app,"POST",&format!("/api/dictionary/{dict}/values"),Some(token),json!({"title":"Red"})).await.0,422);
        assert_eq!(req(&app,"POST",&format!("/api/dictionary/{dict}/values"),Some(token),json!({"title":"Green"})).await.0,201);
        assert_eq!(req(&app,"DELETE","/api/property/61",Some(token),Value::Null).await.0,422);
        let(status,created)=req(&app,"POST","/api/item",Some(token),json!({"title":"Fresh item","quantity":3,"codes":["fresh0001"],"category_id":30})).await;
        assert_eq!(status,201,"{created}");let fresh=created["data"]["payload"]["id"].as_i64().unwrap();
        assert_eq!(created["data"]["payload"]["quantity"],3);
        assert_eq!(req(&app,"PUT",&format!("/api/item/{fresh}"),Some(token),json!({"quantity":5})).await.1["data"]["payload"]["quantity"],5);
        assert_eq!(req(&app,"GET",&format!("/api/item/{fresh}/movements"),Some(token),Value::Null).await.1["summary"]["replenish"]["units"],5);
        let(status,partial)=req(&app,"POST","/api/item",Some(token),json!({"title":"Liquid","quantity":2,"properties":[{"property_id":61,"values":[{"value":"10"}]}],"partial_properties":[{"property_id":61,"step":1,"is_full_reason":true}]})).await;
        assert_eq!(status,201,"{partial}");let liquid=partial["data"]["payload"]["id"].as_i64().unwrap();
        assert_eq!(partial["data"]["partial"][0]["total"],20.0);
        let(status,prompt)=req(&app,"PUT",&format!("/api/item/{liquid}"),Some(token),json!({"properties":[{"property_id":61,"values":[{"value":"5"}]}]})).await;
        assert_eq!(status,422,"{prompt}");assert!(prompt["errors"]["partial_norms_rows"].is_array());
        let(status,changed)=req(&app,"PUT",&format!("/api/item/{liquid}"),Some(token),json!({"properties":[{"property_id":61,"values":[{"value":"5"}]}],"partial_norms":{"61":"recalculate"}})).await;
        assert_eq!(status,200,"{changed}");assert_eq!(changed["data"]["payload"]["quantity"],4);
        assert_eq!(changed["data"]["partial"][0]["total"],20.0);
        let(status,coded)=req(&app,"POST","/api/item",Some(token),json!({"title":"Individual","release_code_on_writeoff":true,"codes":["freshcoded1","freshcoded2"]})).await;
        assert_eq!(status,201,"{coded}");assert_eq!(coded["data"]["payload"]["quantity"],2);
        let svg=r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1 1L15 15"/></svg>"#;
        let payload=format!("--pgboundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"test.svg\"\r\nContent-Type: image/svg+xml\r\n\r\n{svg}\r\n--pgboundary--\r\n");
        let upload=||Request::builder().method("POST").uri(format!("/api/image/item/{fresh}")).header("authorization",format!("Bearer {token}")).header("content-type","multipart/form-data; boundary=pgboundary").body(Body::from(payload.clone())).unwrap();
        let res=app.clone().oneshot(upload()).await.unwrap();assert_eq!(res.status().as_u16(),201);
        let img:Value=serde_json::from_slice(&to_bytes(res.into_body(),1024*1024).await.unwrap()).unwrap();
        let iid=img["data"]["id"].as_i64().unwrap();let url=img["data"]["url"].as_str().unwrap();
        let res=app.clone().oneshot(upload()).await.unwrap();assert_eq!(res.status().as_u16(),200);
        let res=app.clone().oneshot(Request::builder().uri(url).header("cookie",format!("homestore_rust_media={token}")).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status().as_u16(),200);assert_eq!(&to_bytes(res.into_body(),1024*1024).await.unwrap()[..],svg.as_bytes());
        assert_eq!(req(&app,"GET",url,None,Value::Null).await.0,401);
        let(status,alt)=req(&app,"PATCH",&format!("/api/image/item/{fresh}/image/{iid}/alt"),Some(token),json!({"alt":"Icon"})).await;
        assert_eq!(status,200,"{alt}");assert_eq!(alt["data"]["alt"],"Icon");
        assert_eq!(req(&app,"DELETE",&format!("/api/image/item/{fresh}/image/{iid}"),Some(token),Value::Null).await.0,204);
        // PostgreSQL label catalog, shared geometry, owner scope and blank codes.
        let(status,presets)=req(&app,"GET","/api/label-preset",Some(token),Value::Null).await;
        assert_eq!(status,200,"{presets}");
        let mut template=presets["data"].as_array().unwrap().iter().find(|p|p["is_system"]==true).unwrap().clone();
        let sys=template["id"].as_i64().unwrap();
        assert_eq!(req(&app,"DELETE",&format!("/api/label-preset/{sys}"),Some(token),Value::Null).await.0,403);
        let style_path=format!("/api/label-preset/{sys}/style");
        let original=template["show_borders"].as_bool().unwrap();
        let(status,styled)=req(&app,"PUT",&style_path,Some(token),json!({"scope":"personal","changes":{"show_borders":!original}})).await;
        assert_eq!(status,200,"{styled}");assert_eq!(styled["data"]["show_borders"],!original);
        assert_eq!(styled["data"]["labels_per_sheet"],template["labels_per_sheet"]);
        assert_eq!(req(&app,"PUT",&style_path,Some(token),json!({"scope":"personal","changes":{"cell_width":100000}})).await.0,422);
        let(status,reset)=req(&app,"PUT",&style_path,Some(token),json!({"scope":"personal","changes":null})).await;
        assert_eq!(status,200,"{reset}");assert_eq!(reset["data"]["show_borders"],original);
        template["title"]=json!("PG label template");
        let mut invalid=template.clone();invalid["cell_width"]=json!(100000);
        assert_eq!(req(&app,"POST","/api/label-preset",Some(token),invalid).await.0,422);
        let(status,preset)=req(&app,"POST","/api/label-preset",Some(token),template).await;
        assert_eq!(status,201,"{preset}");
        let pid=preset["data"]["id"].as_i64().unwrap();let count=preset["data"]["labels_per_sheet"].as_i64().unwrap();
        assert!(count>0);assert!(labels_pg::preset(&client,999,pid,false).await.is_err());
        assert_eq!(req(&app,"PUT",&format!("/api/label-preset/{pid}"),Some(token),json!({"title":"Renamed PG template"})).await.0,200);
        let(status,list)=req(&app,"POST","/api/label-list",Some(token),json!({"title":"PG labels","label_preset_id":pid})).await;
        assert_eq!(status,201,"{list}");let lid=list["data"]["id"].as_i64().unwrap();
        assert!(labels_pg::set(&client,999,lid).await.is_err());
        let link=format!("/api/label-list/{lid}/item/{fresh}");
        assert_eq!(req(&app,"POST",&link,Some(token),Value::Null).await.0,200);
        assert_eq!(req(&app,"POST",&link,Some(token),Value::Null).await.0,200);
        let list=req(&app,"GET",&format!("/api/label-list/{lid}"),Some(token),Value::Null).await.1;
        assert_eq!(list["data"]["items"].as_array().unwrap().len(),1);
        assert_eq!(req(&app,"DELETE",&link,Some(token),Value::Null).await.0,200);
        let(status,blank)=req(&app,"POST","/api/label-list/blank",Some(token),json!({"label_preset_id":pid})).await;
        assert_eq!(status,201,"{blank}");assert_eq!(blank["data"]["codes_count"],count);
        let bid=blank["data"]["id"].as_i64().unwrap();
        let code:String=client.query_one("SELECT code FROM public.code WHERE label_list_id=$1 ORDER BY id LIMIT 1",&[&bid]).await.unwrap().get(0);
        assert_eq!(req(&app,"GET",&format!("/api/code/search?q={code}"),Some(token),Value::Null).await.0,200);
        assert_eq!(req(&app,"DELETE",&format!("/api/label-list/{lid}"),Some(token),Value::Null).await.0,204);
        assert_eq!(req(&app,"GET",&format!("/api/label-list/{lid}"),Some(token),Value::Null).await.0,404);
        assert_eq!(req(&app,"DELETE",&format!("/api/label-preset/{pid}"),Some(token),Value::Null).await.0,204);
        // PDF routes use the same Rust vector renderer as SQLite, with PG-native snapshots.
        let print=|path:String|Request::builder().uri(path).header("authorization",format!("Bearer {token}")).body(Body::empty()).unwrap();
        let res=app.clone().oneshot(print(format!("/api/label-list/{bid}/generate"))).await.unwrap();
        assert_eq!(res.status().as_u16(),200);
        assert!(to_bytes(res.into_body(),32*1024*1024).await.unwrap().starts_with(b"%PDF-"));
        let res=app.clone().oneshot(Request::builder().uri(format!("/api/label-list/{bid}/generate")).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status().as_u16(),401);
        let res=app.clone().oneshot(Request::builder().method("POST").uri("/api/label/generate").header("authorization",format!("Bearer {token}")).header("content-type","application/json").body(Body::from(json!({"labels":[{"code":"0000123456789","title":""}],"options":{"show_text":false}}).to_string())).unwrap()).await.unwrap();
        assert_eq!(res.status().as_u16(),200);
        assert!(to_bytes(res.into_body(),1024*1024).await.unwrap().starts_with(b"%PDF-"));
        client.execute("INSERT INTO public.code(user_id,code,created_at) VALUES(1,'pg-orphan-pdf',CURRENT_TIMESTAMP-interval '2 days')",&[]).await.unwrap();
        let res=app.clone().oneshot(print("/api/code/orphans/preview?older_than_days=1".into())).await.unwrap();
        assert_eq!(res.status().as_u16(),200);
        assert!(res.headers()["x-codes-total"].to_str().unwrap().parse::<i64>().unwrap()>=1);
        assert!(to_bytes(res.into_body(),32*1024*1024).await.unwrap().starts_with(b"%PDF-"));
        let saved=labels_pg::set(&client,1,bid).await.unwrap();
        assert_eq!(saved["label_preset"]["deleted"],true);
        std::fs::remove_dir_all(&media_root).unwrap();
        assert_eq!(req(&app,"DELETE",&format!("/api/item/{fresh}"),Some(token),Value::Null).await.0,204);
        assert_eq!(req(&app,"GET",&format!("/api/item/{fresh}"),Some(token),Value::Null).await.0,404);
        let(status,counts)=req(&app,"GET","/api/trash/counts",Some(token),Value::Null).await;
        assert_eq!(status,200,"{counts}");assert!(counts["counts"]["item"].as_i64().unwrap()>=1);
        let(status,list)=req(&app,"GET","/api/trash/item",Some(token),Value::Null).await;
        assert_eq!(status,200,"{list}");assert!(list["data"].as_array().unwrap().iter().any(|r|r["id"]==fresh));
        let(status,restored)=req(&app,"POST","/api/trash/item/restore",Some(token),json!({"ids":[fresh]})).await;
        assert_eq!(status,200,"{restored}");assert_eq!(restored["restored"],1);
        assert_eq!(req(&app,"GET",&format!("/api/item/{fresh}"),Some(token),Value::Null).await.0,200);
        assert_eq!(req(&app,"DELETE",&format!("/api/item/{fresh}"),Some(token),Value::Null).await.0,204);
        let(status,purged)=req(&app,"POST","/api/trash/item/purge",Some(token),json!({"ids":[fresh]})).await;
        assert_eq!(status,200,"{purged}");assert_eq!(purged["purged"],1);
        assert_eq!(client.query_one("SELECT count(*) FROM public.item WHERE id=$1",&[&fresh]).await.unwrap().get::<_,i64>(0),0);
        // Child-first restore must restore ancestors before descendants.
        let(status,restored)=req(&app,"POST","/api/trash/category/restore",Some(token),json!({"ids":[child,cat]})).await;
        assert_eq!(status,200,"{restored}");assert_eq!(restored["restored"],2);
        assert_eq!(req(&app,"DELETE",&format!("/api/category/{cat}"),Some(token),Value::Null).await.0,204);
        // Reject foreign descendants even when imported data bypassed the API.
        let other:i64=client.query_one("INSERT INTO public.\"user\"(name,email) VALUES('Other trash test','trash-other@example.test') RETURNING id",&[]).await.unwrap().get(0);
        let foreign:i64=client.query_one("INSERT INTO public.category(user_id,title,parent_id) VALUES($1,'Foreign',$2) RETURNING id",&[&other,&cat]).await.unwrap().get(0);
        assert_eq!(req(&app,"POST","/api/trash/category/purge",Some(token),json!({"ids":[cat]})).await.0,422);
        assert_eq!(client.query_one("SELECT count(*) FROM public.category WHERE id=$1",&[&foreign]).await.unwrap().get::<_,i64>(0),1);
        client.execute("DELETE FROM public.category WHERE id=$1",&[&foreign]).await.unwrap();
        let(status,purged)=req(&app,"POST","/api/trash/category/purge",Some(token),json!({"ids":[cat]})).await;
        assert_eq!(status,200,"{purged}");assert_eq!(purged["purged"],1);
        assert_eq!(req(&app,"POST","/api/trash/user/purge",Some(token),json!({"ids":[other]})).await.0,403);
        let(status,user)=req(&app,"POST","/api/user",Some(token),json!({"name":"PG account","email":"pg-account@example.test","password":"fixture-password"})).await;
        assert_eq!(status,201,"{user}");let uid=user["data"]["id"].as_i64().unwrap();
        assert!(user["data"].get("password").is_none());
        let(status,new_login)=req(&app,"POST","/api/login",None,json!({"email":"pg-account@example.test","password":"fixture-password"})).await;
        assert_eq!(status,200,"{new_login}");let other_token=new_login["token"].as_str().unwrap();
        let preview_path=format!("/api/user/{uid}/ownership-preview");
        assert_eq!(req(&app,"GET",&preview_path,Some(other_token),Value::Null).await.0,403);
        let(status,preview)=req(&app,"GET",&preview_path,Some(token),Value::Null).await;
        assert_eq!(status,200,"{preview}");assert_eq!(preview["data"]["warehouse"],0);
        assert!(preview["data"].get("password").is_none());
        assert_eq!(req(&app,"PUT","/api/user/1",Some(other_token),json!({"name":"Denied"})).await.0,403);
        assert_eq!(req(&app,"GET","/api/item/200",Some(other_token),Value::Null).await.0,404);
        let(status,grant)=req(&app,"POST","/api/access",Some(token),json!({"warehouse_id":300,"user_id":uid,"rights":["view"]})).await;
        let(incoming_status,incoming)=req(&app,"GET","/api/access/incoming",Some(other_token),Value::Null).await;
        assert_eq!(incoming_status,200,"{incoming}");
        assert_eq!(incoming["data"][0]["owner"]["id"],1);
        assert_eq!(incoming["data"][0]["warehouse"]["id"],300);
        assert_eq!(incoming["data"][0]["rights"],json!(["view"]));
        assert_eq!(status,201,"{grant}");let gid=grant["data"]["id"].as_i64().unwrap();
        let deleted=client.query_one("INSERT INTO public.item(user_id,title,store_id,deleted_at) SELECT 1,'Shared trash test',id,CURRENT_TIMESTAMP FROM public.store WHERE warehouse_id=300 AND deleted_at IS NULL ORDER BY id LIMIT 1 RETURNING id",&[]).await.unwrap().get::<_,i64>(0);
        let path="/api/trash/shared-item";
        assert_eq!(req(&app,"GET",path,Some(other_token),Value::Null).await.1["meta"]["total"],0);
        assert_eq!(req(&app,"POST","/api/trash/shared-item/restore",Some(other_token),json!({"ids":[deleted]})).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","restore"]})).await.0,200);
        assert_eq!(req(&app,"GET",path,Some(other_token),Value::Null).await.1["data"][0]["id"],deleted);
        assert_eq!(req(&app,"POST","/api/trash/shared-item/purge",Some(other_token),json!({"ids":[deleted]})).await.0,403);
        assert_eq!(req(&app,"POST","/api/trash/shared-item/restore",Some(other_token),json!({"ids":[deleted]})).await.1["restored"],1);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view"]})).await.0,200);
        client.execute("DELETE FROM public.item WHERE id=$1",&[&deleted]).await.unwrap();
        let preset_id=client.query_one("SELECT id FROM public.label_preset WHERE (user_id=1 OR is_system) AND deleted_at IS NULL ORDER BY id LIMIT 1",&[]).await.unwrap().get::<_,i64>(0);
        let shared_set=client.query_one("INSERT INTO public.label_list(user_id,title,label_preset_id) VALUES(1,'Shared print test',$1) RETURNING id",&[&preset_id]).await.unwrap().get::<_,i64>(0);
        client.execute("INSERT INTO public.label_list_m2m_item(label_list_id,item_id) VALUES($1,200)",&[&shared_set]).await.unwrap();
        let print_path=format!("/api/label-list/shared/{shared_set}/generate");
        let collision_path=format!("/api/label-list/shared/{shared_set}/collisions");
        assert_eq!(req(&app,"GET",&collision_path,Some(other_token),Value::Null).await.0,403);
        assert_eq!(req(&app,"GET","/api/label-list/shared",Some(other_token),Value::Null).await.1["meta"]["total"],0);
        assert_eq!(req(&app,"GET",&print_path,Some(other_token),Value::Null).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","labels"]})).await.0,200);
        let shared=req(&app,"GET","/api/label-list/shared",Some(other_token),Value::Null).await.1;
        assert_eq!(shared["data"][0]["id"],shared_set);
        let(status,collisions)=req(&app,"GET",&collision_path,Some(other_token),Value::Null).await;
        assert_eq!(status,200,"{collisions}");assert!(collisions["has_collisions"].is_boolean());
        let res=app.clone().oneshot(Request::builder().uri(&print_path).header("Authorization",format!("Bearer {other_token}")).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status().as_u16(),200);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view"]})).await.0,200);
        assert_eq!(req(&app,"GET",&print_path,Some(other_token),Value::Null).await.0,403);
        client.execute("DELETE FROM public.label_list WHERE id=$1",&[&shared_set]).await.unwrap();
        let(status,delegate_recipient)=req(&app,"POST","/api/user",Some(token),json!({"name":"Delegate recipient","email":"delegate-recipient@example.test","password":"fixture-password"})).await;
        assert_eq!(status,201,"{delegate_recipient}");let delegate_recipient=delegate_recipient["data"]["id"].as_i64().unwrap();
        let(status,dl)=req(&app,"POST","/api/login",None,json!({"email":"delegate-recipient@example.test","password":"fixture-password"})).await;
        assert_eq!(status,200,"{dl}");let dt=dl["token"].as_str().unwrap();
        let dp=format!("/api/access/delegate/{gid}");
        assert_eq!(req(&app,"POST",&dp,Some(other_token),json!({"user_id":delegate_recipient,"rights":["view"]})).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","writeoff","manage_access"]})).await.0,200);
        assert_eq!(req(&app,"POST",&dp,Some(other_token),json!({"user_id":delegate_recipient,"rights":["view","replenish"]})).await.0,403);
        assert_eq!(req(&app,"POST",&dp,Some(other_token),json!({"user_id":delegate_recipient,"rights":["view","manage_access"]})).await.0,403);
        let(status,dg)=req(&app,"POST",&dp,Some(other_token),json!({"user_id":delegate_recipient,"rights":["view","writeoff"]})).await;
        assert_eq!(status,201,"{dg}");let did=dg["data"]["id"].as_i64().unwrap();
        assert_eq!(req(&app,"GET","/api/warehouse/300",Some(dt),Value::Null).await.0,200);
        assert_eq!(req(&app,"DELETE",&format!("/api/access/delegate/{did}"),Some(dt),Value::Null).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view"]})).await.0,200);
        assert_eq!(req(&app,"GET","/api/warehouse/300",Some(dt),Value::Null).await.0,404);
        assert_eq!(req(&app,"GET","/api/access/incoming",Some(dt),Value::Null).await.1["data"],json!([]));
        let(status,history)=req(&app,"GET","/api/access/history",Some(dt),Value::Null).await;
        assert_eq!(status,200,"{history}");assert_eq!(history["meta"]["total"],2);
        assert_eq!(history["data"][0]["reason"],"parent_revoked");
        assert_eq!(req(&app,"GET","/api/access/warehouse/300",Some(token),Value::Null).await.1["data"].as_array().unwrap().len(),1);
        let(status,shared)=req(&app,"GET","/api/item/200",Some(other_token),Value::Null).await;
        assert_eq!(status,200,"{shared}");assert_eq!(shared["data"]["is_owner"],false);
        assert_eq!(shared["data"]["can_edit"],false);
        assert_eq!(req(&app,"GET","/api/item",Some(other_token),Value::Null).await.1["meta"]["total"],1);
        assert_eq!(req(&app,"GET","/api/item/41",Some(other_token),Value::Null).await.0,404);
        assert_eq!(req(&app,"GET","/api/warehouse/300/contents",Some(other_token),Value::Null).await.0,200);
        assert_eq!(req(&app,"GET","/api/store/301/contents/items",Some(other_token),Value::Null).await.0,200);
        assert_eq!(req(&app,"GET","/api/code/search?q=ordinary000",Some(other_token),Value::Null).await.1["data"]["payload"]["can_stock"],false);
        assert_eq!(req(&app,"GET","/api/warehouse/all",Some(other_token),Value::Null).await.1["data"][0]["is_owner"],false);
        assert_ne!(req(&app,"PUT","/api/item/200",Some(other_token),json!({"title":"Denied"})).await.0,200);
        assert_eq!(req(&app,"DELETE",&format!("/api/access/{gid}"),Some(other_token),Value::Null).await.0,404);
        let before=client.query_one("SELECT quantity FROM public.item WHERE id=200",&[]).await.unwrap().get::<_,i64>(0);
        let stock_body=json!({"type":"operation.writeoff","payload":[{"code":"ordinary000","item_id":200,"quantity":1}]});
        assert_eq!(req(&app,"POST","/api/operation",Some(other_token),stock_body.clone()).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","writeoff"]})).await.0,200);
        let flags=req(&app,"GET","/api/code/search?q=ordinary000",Some(other_token),Value::Null).await.1;
        assert_eq!(flags["data"]["payload"]["can_writeoff"],true);
        assert_eq!(flags["data"]["payload"]["can_replenish"],false);
        assert_eq!(flags["data"]["payload"]["can_correct"],false);
        assert_eq!(flags["data"]["payload"]["can_return"],false);
        let mut incoming=stock_body.clone();incoming["type"]=json!("operation.replenish");
        assert_eq!(req(&app,"POST","/api/operation",Some(other_token),incoming).await.0,403);
        assert_eq!(req(&app,"POST","/api/operation/correction",Some(other_token),json!({"payload":[{"item_id":200,"quantity":before+1}]})).await.0,403);
        // Keep the existing successful writeoff test under the granular grant.
        assert_eq!(req(&app,"GET","/api/code/search?q=ordinary000",Some(other_token),Value::Null).await.1["data"]["payload"]["can_stock"],true);
        let(status,op)=req(&app,"POST","/api/operation",Some(other_token),stock_body.clone()).await;
        assert_eq!(status,200,"{op}");assert_eq!(op["operation"]["user_id"],uid);
        let opid=op["operation"]["id"].as_i64().unwrap();let rid=op["operation"]["rows"][0]["id"].as_i64().unwrap();
        assert_eq!(client.query_one("SELECT owner_id FROM public.stock_operation_item WHERE id=$1",&[&rid]).await.unwrap().get::<_,i64>(0),1);
        assert_eq!(client.query_one("SELECT quantity FROM public.item WHERE id=200",&[]).await.unwrap().get::<_,i64>(0),before-1);
        assert_eq!(req(&app,"GET",&format!("/api/stock-operation/{opid}"),Some(other_token),Value::Null).await.0,200);
        assert_eq!(req(&app,"GET","/api/item/200/movements",Some(other_token),Value::Null).await.0,200);
        let reversal=json!({"rows":[{"row_id":rid,"quantity":1}]});
        assert_eq!(req(&app,"POST",&format!("/api/stock-operation/{opid}/reverse"),Some(other_token),reversal.clone()).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","return"]})).await.0,200);
        assert_eq!(req(&app,"POST","/api/operation",Some(other_token),stock_body.clone()).await.0,403);
        assert_eq!(req(&app,"POST",&format!("/api/stock-operation/{opid}/reverse"),Some(other_token),reversal).await.0,201);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","replenish","writeoff","correct","return"]})).await.0,200);
        assert_eq!(client.query_one("SELECT quantity FROM public.item WHERE id=200",&[]).await.unwrap().get::<_,i64>(0),before);
        assert_eq!(req(&app,"POST","/api/operation/correction",Some(other_token),json!({"payload":[{"item_id":200,"quantity":before+1}]})).await.0,201);
        assert_eq!(req(&app,"POST","/api/operation/correction",Some(token),json!({"payload":[{"item_id":200,"quantity":before}]})).await.0,201);
        let(status,disposable)=req(&app,"POST","/api/item",Some(token),json!({"title":"Shared disposable","store_id":301,"quantity":0})).await;
        assert_eq!(status,201,"{disposable}");let did=disposable["data"]["payload"]["id"].as_i64().unwrap();
        assert_eq!(req(&app,"DELETE",&format!("/api/item/{did}"),Some(other_token),Value::Null).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","delete"]})).await.0,200);
        let(status,visible)=req(&app,"GET",&format!("/api/item/{did}"),Some(other_token),Value::Null).await;
        assert_eq!(status,200,"{visible}");assert_eq!(visible["data"]["can_delete"],true);assert_eq!(visible["data"]["can_stock"],false);assert_eq!(visible["data"]["can_edit"],false);
        assert_eq!(req(&app,"DELETE","/api/store/301",Some(other_token),Value::Null).await.0,422);
        assert_eq!(req(&app,"DELETE",&format!("/api/item/{did}"),Some(other_token),Value::Null).await.0,204);
        let row=client.query_one("SELECT actor_id,owner_id FROM public.audit_log WHERE item_id=$1 AND action='item.deleted' ORDER BY id DESC LIMIT 1",&[&did]).await.unwrap();
        assert_eq!((row.get::<_,i64>(0),row.get::<_,i64>(1)),(uid,1));
        assert_eq!(req(&app,"POST","/api/item",Some(other_token),json!({"title":"Denied create","store_id":301})).await.0,403);
        assert_eq!(req(&app,"POST","/api/store",Some(other_token),json!({"title":"Denied child","parent_id":301})).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","create"]})).await.0,200);
        let(status,root)=req(&app,"POST","/api/store",Some(other_token),json!({"title":"Shared root","warehouse_id":300})).await;
        assert_eq!(status,201,"{root}");assert_eq!(root["data"]["user_id"],1);assert_eq!(root["data"]["can_create"],true);
        let root=root["data"]["id"].as_i64().unwrap();
        let(status,child)=req(&app,"POST","/api/store",Some(other_token),json!({"title":"Shared child","parent_id":root})).await;
        assert_eq!(status,201,"{child}");assert_eq!(child["data"]["user_id"],1);assert_eq!(child["data"]["warehouse_root_id"],300);
        let(status,created)=req(&app,"POST","/api/item",Some(other_token),json!({"title":"Shared creation","store_id":301,"quantity":2})).await;
        assert_eq!(status,201,"{created}");assert_eq!(created["data"]["payload"]["user_id"],1);assert_eq!(created["data"]["is_owner"],false);
        let new=created["data"]["payload"]["id"].as_i64().unwrap();
        let row=client.query_one("SELECT actor_id,owner_id FROM public.audit_log WHERE item_id=$1 AND action='item.created'",&[&new]).await.unwrap();
        assert_eq!((row.get::<_,i64>(0),row.get::<_,i64>(1)),(uid,1));
        assert_eq!(req(&app,"POST","/api/item",Some(other_token),json!({"title":"Private reference","store_id":301,"category_id":30})).await.0,422);
        assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),Some(other_token),json!({"title":"Denied rename"})).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","modify"]})).await.0,200);
        let(status,v)=req(&app,"PUT",&format!("/api/item/{new}"),Some(other_token),json!({"title":"Renamed shared"})).await;
        assert_eq!(status,200,"{v}");assert_eq!(v["data"]["payload"]["title"],"Renamed shared");assert_eq!(v["data"]["can_edit"],true);assert_eq!(v["data"]["can_stock"],false);
        let upload_shared=||Request::builder().method("POST").uri(format!("/api/image/item/{new}")).header("authorization",format!("Bearer {other_token}")).header("content-type","multipart/form-data; boundary=pgboundary").body(Body::from(payload.clone())).unwrap();
        let res=app.clone().oneshot(upload_shared()).await.unwrap();assert_eq!(res.status().as_u16(),201);
        let img:Value=serde_json::from_slice(&to_bytes(res.into_body(),1024*1024).await.unwrap()).unwrap();
        let photo=img["data"]["id"].as_i64().unwrap();
        let image_path=format!("/api/image/item/{new}/image/{photo}");
        assert_eq!(req(&app,"PATCH",&format!("{image_path}/alt"),Some(other_token),json!({"alt":"Shared image"})).await.0,200);
        assert_eq!(req(&app,"POST",&format!("/api/image/item/{new}/image/reorder"),Some(other_token),json!({"ids":[photo]})).await.0,200);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","replenish","writeoff","correct","return"]})).await.0,200);
        assert_eq!(req(&app,"DELETE",&image_path,Some(other_token),Value::Null).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","modify"]})).await.0,200);
        assert_eq!(req(&app,"DELETE",&image_path,Some(other_token),Value::Null).await.0,204);
        let row=client.query_one("SELECT actor_id,owner_id FROM public.audit_log WHERE item_id=$1 AND action='image.detached'",&[&new]).await.unwrap();
        assert_eq!((row.get::<_,i64>(0),row.get::<_,i64>(1)),(uid,1));
        assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),Some(other_token),json!({"quantity":999})).await.0,422);
        assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),Some(other_token),json!({"store_id":root})).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","move"]})).await.0,200);
        assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),Some(other_token),json!({"store_id":root,"title":"Denied rename"})).await.0,403);
        let(status,moved)=req(&app,"PUT",&format!("/api/item/{new}"),Some(other_token),json!({"store_id":root})).await;
        assert_eq!(status,200,"{moved}");assert_eq!(moved["data"]["payload"]["store_id"],root);assert_eq!(moved["data"]["payload"]["quantity"],2);
        assert_eq!(moved["data"]["can_move"],true);assert_eq!(moved["data"]["can_edit"],false);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","modify","move"]})).await.0,200);
        assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),Some(other_token),json!({"store_id":null})).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),Some(other_token),json!({"store_id":999999})).await.0,404);
        assert_eq!(client.query_one("SELECT quantity FROM public.item WHERE id=$1",&[&new]).await.unwrap().get::<_,i64>(0),2);
        assert_eq!(req(&app,"PUT",&format!("/api/store/{root}"),Some(other_token),json!({"title":"Renamed storage"})).await.0,200);
        assert_eq!(req(&app,"PUT","/api/warehouse/300",Some(other_token),json!({"title":"Renamed warehouse"})).await.0,200);
        assert_eq!(req(&app,"PUT",&format!("/api/store/{root}"),Some(other_token),json!({"warehouse_id":999})).await.0,404);
        let child=child["data"]["id"].as_i64().unwrap();
        let(status,v)=req(&app,"PUT",&format!("/api/store/{child}"),Some(other_token),json!({"warehouse_id":300,"parent_id":null,"code":"sharedstorecode01"})).await;
        assert_eq!(status,200,"{v}");assert_eq!(v["data"]["parent_id"],Value::Null);assert_eq!(v["data"]["warehouse_root_id"],300);
        assert_eq!(req(&app,"PUT",&format!("/api/store/{root}"),Some(other_token),json!({"warehouse_id":null,"parent_id":root})).await.0,422);
        let(status,v)=req(&app,"PUT",&format!("/api/item/{new}"),Some(other_token),json!({"codes":["shareditemcode01","shareditemcode02"]})).await;
        assert_eq!(status,200,"{v}");assert_eq!(v["data"]["payload"]["quantity"],2);assert_eq!(v["data"]["codes"],json!(["shareditemcode01","shareditemcode02"]));
        let row=client.query_one("SELECT actor_id,owner_id FROM public.audit_log WHERE item_id=$1 AND action='item.updated' ORDER BY id DESC LIMIT 1",&[&new]).await.unwrap();
        assert_eq!((row.get::<_,i64>(0),row.get::<_,i64>(1)),(uid,1));
        assert_eq!(req(&app,"GET",&format!("/api/access/catalog/{root}"),Some(other_token),Value::Null).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/access/{gid}"),Some(token),json!({"rights":["view","modify","create","catalog"]})).await.0,200);
        let(status,v)=req(&app,"GET",&format!("/api/access/catalog/{root}"),Some(other_token),Value::Null).await;
        assert_eq!(status,200,"{v}");assert!(v["data"]["categories"].as_array().unwrap().iter().any(|c|c["id"]==30&&c.get("items_count").is_none()));
        let(status,v)=req(&app,"PUT",&format!("/api/item/{new}"),Some(other_token),json!({"category_id":30,"properties":[{"property_id":61,"values":[{"value":"5"}]}]})).await;
        assert_eq!(status,200,"{v}");assert_eq!(v["data"]["payload"]["category_id"],30);assert_eq!(v["data"]["properties"][0]["property_id"],61);
        assert_eq!(req(&app,"PUT",&format!("/api/item/{new}"),Some(other_token),json!({"category_id":30,"quantity":999})).await.0,403);
        let(status,v)=req(&app,"POST","/api/item",Some(other_token),json!({"title":"Catalog item","store_id":root,"category_id":30,"quantity":1,"properties":[{"property_id":61,"values":[{"value":"5"}]}],"partial_properties":[{"property_id":61,"step":1}]})).await;
        assert_eq!(status,201,"{v}");assert_eq!(v["data"]["payload"]["category_id"],30);assert_eq!(v["data"]["partial"][0]["total"],5.0);
        let partial_id=v["data"]["payload"]["id"].as_i64().unwrap();
        let row=client.query_one("SELECT s.user_id,r.owner_id FROM public.stock_operation_item r JOIN public.stock_operation s ON s.id=r.operation_id WHERE r.item_id=$1 ORDER BY r.id DESC LIMIT 1",&[&partial_id]).await.unwrap();
        assert_eq!((row.get::<_,i64>(0),row.get::<_,i64>(1)),(uid,1));
        assert_eq!(req(&app,"DELETE",&format!("/api/access/{gid}"),Some(token),Value::Null).await.0,204);
        assert_eq!(req(&app,"GET",&format!("/api/access/catalog/{root}"),Some(other_token),Value::Null).await.0,404);
        assert_eq!(req(&app,"GET",&format!("/api/stock-operation/{opid}"),Some(other_token),Value::Null).await.0,404);
        assert_ne!(req(&app,"POST","/api/operation",Some(other_token),stock_body).await.0,200);
        assert_eq!(req(&app,"GET","/api/item/200",Some(other_token),Value::Null).await.0,404);
        assert_eq!(req(&app,"PUT",&format!("/api/user/{uid}"),Some(other_token),json!({"name":"Own account"})).await.0,200);
        assert_eq!(req(&app,"PUT",&format!("/api/user/{uid}"),Some(token),json!({"password":"new-password"})).await.0,200);
        assert_eq!(req(&app,"GET","/api/user/all",Some(other_token),Value::Null).await.0,401);
        assert_eq!(req(&app,"DELETE","/api/user/1",Some(token),Value::Null).await.0,403);
        assert_eq!(req(&app,"DELETE",&format!("/api/user/{uid}"),Some(token),Value::Null).await.0,204);
        assert_eq!(req(&app,"GET",&format!("/api/user/{uid}"),Some(token),Value::Null).await.0,404);
        assert_eq!(req(&app,"POST","/api/trash/user/restore",Some(token),json!({"ids":[uid]})).await.0,403);
        let recover_path=format!("/api/user/{uid}/recover");
        assert_eq!(req(&app,"POST",&recover_path,Some(token),json!({"password":"wrong","reason":"test recovery"})).await.0,422);
        let(status,recovered)=req(&app,"POST",&recover_path,Some(token),json!({"password":"test-password","reason":"test recovery"})).await;
        assert_eq!(status,200,"{recovered}");assert!(!recovered["data"]["blocked_at"].is_null());
        assert_eq!(req(&app,"PUT","/api/user/1",Some(token),json!({"password":"new-root-password"})).await.0,422);
        let(status,recipient)=req(&app,"POST","/api/user",Some(token),json!({"name":"Transfer recipient","email":"transfer-recipient@example.test","password":"fixture-password"})).await;
        assert_eq!(status,201,"{recipient}");let recipient=recipient["data"]["id"].as_i64().unwrap();
        let owned=client.query_one("INSERT INTO public.warehouse(user_id,title) VALUES($1,'Transfer test') RETURNING id",&[&uid]).await.unwrap().get::<_,i64>(0);
        let existing=client.query_one("INSERT INTO public.warehouse(user_id,title) VALUES($1,'Transfer test') RETURNING id",&[&recipient]).await.unwrap().get::<_,i64>(0);
        client.execute("INSERT INTO public.audit_log(actor_id,owner_id,warehouse_id,action,payload) VALUES($1,$1,$2,'warehouse.transfer_history','{}')",&[&uid,&owned]).await.unwrap();
        assert_eq!(req(&app,"DELETE",&format!("/api/user/{uid}"),Some(token),Value::Null).await.0,204);
        let(status,conflict)=req(&app,"POST",&format!("/api/user/{uid}/transfer-preview"),Some(token),json!({"target_id":recipient})).await;
        assert_eq!(status,200,"{conflict}");assert_eq!(conflict["allowed"],false);
        assert!(conflict["blockers"].as_array().unwrap().iter().any(|b|b=="conflict:warehouse"));
        client.execute("UPDATE public.warehouse SET title='Existing recipient warehouse' WHERE id=$1",&[&existing]).await.unwrap();
        let(status,plan)=req(&app,"POST",&format!("/api/user/{uid}/transfer-preview"),Some(token),json!({"target_id":recipient})).await;
        assert_eq!(status,200,"{plan}");assert_eq!(plan["allowed"],true,"{plan}");
        let(status,result)=req(&app,"POST",&format!("/api/user/{uid}/transfer"),Some(token),json!({"target_id":recipient,"expected":plan,"password":"test-password","reason":"transfer test","confirm_revoke":true})).await;
        assert_eq!(status,200,"{result}");
        assert_eq!(client.query_one("SELECT user_id FROM public.warehouse WHERE id=$1",&[&owned]).await.unwrap().get::<_,i64>(0),recipient);
        let(status,recipient_login)=req(&app,"POST","/api/login",None,json!({"email":"transfer-recipient@example.test","password":"fixture-password"})).await;
        assert_eq!(status,200,"{recipient_login}");
        let recipient_token=recipient_login["token"].as_str().unwrap();
        let(status,history)=req(&app,"GET",&format!("/api/audit-log?entity_type=warehouse&entity_id={owned}&action=warehouse.transfer_history"),Some(recipient_token),Value::Null).await;
        assert_eq!(status,200,"{history}");assert_eq!(history["meta"]["total"],1);
        assert_eq!(history["data"][0]["owner_id"],uid);
        assert_eq!(req(&app,"GET","/api/audit-log?action=warehouse.transfer_history",Some(recipient_token),Value::Null).await.1["meta"]["total"],0);
        let scoped=client.query_one("INSERT INTO public.warehouse(user_id,title) VALUES($1,'Scoped transfer') RETURNING id",&[&recipient]).await.unwrap().get::<_,i64>(0);
        let box_id=client.query_one("INSERT INTO public.store(user_id,title,warehouse_id,warehouse_root_id) VALUES($1,'Scoped box',$2,$2) RETURNING id",&[&recipient,&scoped]).await.unwrap().get::<_,i64>(0);
        let item_id=client.query_one("INSERT INTO public.item(user_id,title,store_id,quantity) VALUES($1,'Scoped item',$2,4) RETURNING id",&[&recipient,&box_id]).await.unwrap().get::<_,i64>(0);
        client.execute("INSERT INTO public.audit_log(actor_id,owner_id,item_id,action,payload) VALUES($1,$1,$2,'item.scoped_history','{}')",&[&recipient,&item_id]).await.unwrap();
        client.execute("INSERT INTO public.audit_log(actor_id,owner_id,item_id,action,payload) VALUES($1,$1,41,'item.unrelated_history','{}')",&[&recipient]).await.unwrap();
        let list_path=format!("/api/user/{recipient}/transfer-objects?kind=warehouse&q=Scoped%20transfer");
        assert_eq!(req(&app,"GET",&list_path,Some(recipient_token),Value::Null).await.0,403);
        let(status,options)=req(&app,"GET",&list_path,Some(token),Value::Null).await;
        assert_eq!(status,200,"{options}");assert_eq!(options["data"][0]["id"],scoped);
        let scoped_preview=format!("/api/user/{recipient}/object-transfer-preview");
        let body=json!({"kind":"warehouse","entity_id":scoped,"target_id":1});
        assert_eq!(req(&app,"POST",&scoped_preview,Some(recipient_token),body.clone()).await.0,403);
        let(status,plan)=req(&app,"POST",&scoped_preview,Some(token),body).await;
        assert_eq!(status,200,"{plan}");assert_eq!(plan["allowed"],true,"{plan}");
        let(status,moved)=req(&app,"POST",&format!("/api/user/{recipient}/object-transfer"),Some(token),json!({"kind":"warehouse","entity_id":scoped,"target_id":1,"expected":plan,"password":"test-password","reason":"scoped transfer","confirm_revoke":true})).await;
        assert_eq!(status,200,"{moved}");
        assert_eq!(client.query_one("SELECT user_id FROM public.item WHERE id=$1",&[&item_id]).await.unwrap().get::<_,i64>(0),1);
        assert_eq!(client.query_one("SELECT user_id FROM public.warehouse WHERE id=$1",&[&existing]).await.unwrap().get::<_,i64>(0),recipient);
        let(status,history)=req(&app,"GET",&format!("/api/audit-log?entity_type=item&entity_id={item_id}&action=item.scoped_history"),Some(token),Value::Null).await;
        assert_eq!(status,200,"{history}");assert_eq!(history["meta"]["total"],1);
        assert_eq!(req(&app,"GET","/api/audit-log?entity_type=item&entity_id=41&action=item.unrelated_history",Some(token),Value::Null).await.1["meta"]["total"],0);
        let payload=json!({"snapshot":{"password":"secret","title":"fixture"},"changes":{"token":["a","b"]}}).to_string();
        client.execute("INSERT INTO public.audit_log(owner_id,actor_id,item_id,action,payload,created_at) VALUES(1,1,41,'item.fixture',$1::text::jsonb,'2026-01-01 10:00:00')",&[&payload]).await.unwrap();
        let(status,log)=req(&app,"GET","/api/audit-log?entity_type=item&entity_id=41&action=item.fixture",Some(token),Value::Null).await;
        assert_eq!(status,200,"{log}");assert_eq!(log["meta"]["total"],1);
        assert_eq!(log["data"][0]["entity_id"],41);
        assert_eq!(log["data"][0]["payload"]["snapshot"]["title"],"fixture");
        assert!(log["data"][0]["payload"]["snapshot"].get("password").is_none());
        assert!(log["data"][0]["payload"]["changes"].get("token").is_none());
        let(status,stats)=req(&app,"GET","/api/audit-log/stats?group_by=day,action&action=item.fixture&date_from=2026-01-01&date_to=2026-01-02",Some(token),Value::Null).await;
        assert_eq!(status,200,"{stats}");assert_eq!(stats["data"][0]["count"],1);
        assert_eq!(req(&app,"GET","/api/audit-log?date_from=invalid",Some(token),Value::Null).await.0,422);
        let(status,summary)=req(&app,"GET","/api/audit-log/partial-summary?entity_type=item&entity_id=41",Some(token),Value::Null).await;
        assert_eq!(status,200,"{summary}");assert_eq!(summary["data"][0]["writeoff"],0.7);
        let(status,balance)=req(&app,"GET","/api/audit-log/balance?entity_type=item&entity_id=41",Some(token),Value::Null).await;
        assert_eq!(status,200,"{balance}");assert!(!balance["series"].as_array().unwrap().is_empty());
        assert_eq!(audit_pg::listing(&client,999,&crate::audit::Filter::default()).await.unwrap()["meta"]["total"],0);
        assert_eq!(req(&app,"POST","/api/logout",Some(token),Value::Null).await.0,204);
        assert_eq!(req(&app,"GET","/api/item/41",Some(token),Value::Null).await.0,401);
        assert_eq!(req(&app,"POST","/api/item",Some(token),json!({"title":"Unauthorized"})).await.0,401);
    }
}
