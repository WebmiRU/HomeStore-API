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
    let cfg=rustls::ClientConfig::builder_with_provider(rustls::crypto::ring::default_provider().into())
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
const SCHEMA:&str=include_str!("../migrations/postgres/001.sql");
struct Driver(tokio::task::JoinHandle<()>);
impl Drop for Driver{fn drop(&mut self){self.0.abort();}}
fn qi(s:&str)->String{format!("\"{}\"",s.replace('"',"\"\""))}
fn pg_type(t:&str)->Result<&str>{
    match t{
        "bigint"|"text"|"boolean"|"double precision"|"timestamp without time zone"|"jsonb"=>Ok(t),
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
    let mut result=load_tables(&tx,tables,false).await?;
    tx.execute("INSERT INTO public.homestore_rust_pg_migrations(version) VALUES(1)",&[]).await.map_err(|_|bad("Не удалось записать версию схемы"))?;
    tx.commit().await.map_err(|_|bad("Не удалось подтвердить перенос PostgreSQL"))?;
    result["active_driver"]=json!("sqlite");
    Ok(result)
}
async fn load_tables(tx:&tokio_postgres::Transaction<'_>,tables:Vec<crate::backup::TransferTable>,replace_existing:bool)->Result<Value>{
    use tokio_postgres::types::ToSql;
    tx.batch_execute("SET CONSTRAINTS ALL DEFERRED").await.map_err(|_|bad("Не удалось отложить проверку связей PostgreSQL"))?;
    let mut types=BTreeMap::<String,BTreeMap<String,String>>::new();
    for row in tx.query("SELECT c.table_name::text,c.column_name::text,c.data_type::text FROM information_schema.columns c JOIN information_schema.tables t ON t.table_schema=c.table_schema AND t.table_name=c.table_name WHERE c.table_schema='public' AND t.table_type='BASE TABLE'",&[]).await.map_err(|_|bad("Не удалось проверить созданную схему PostgreSQL"))?{
        types.entry(row.get(0)).or_default().insert(row.get(1),row.get(2));
    }
    types.remove("rust_image_upload");types.remove("homestore_rust_pg_migrations");
    let source=tables.iter().map(|t|t.name.as_str()).collect::<BTreeSet<_>>();
    let dest=types.keys().map(String::as_str).collect::<BTreeSet<_>>();
    if source!=dest{return Err(bad("Набор таблиц отличается от схемы PostgreSQL; перенос отменён"))}
    for t in &tables{
        if t.columns.iter().map(String::as_str).collect::<BTreeSet<_>>()!=types[&t.name].keys().map(String::as_str).collect(){
            return Err(bad(&format!("Столбцы таблицы {} отличаются от схемы PostgreSQL",t.name)))
        }
    }

    if replace_existing{
        // All relations are named explicitly; never CASCADE into unknown tables.
        // TRUNCATE, identity restart, deferred FK checks and inserts are atomic.
        let names=types.keys().map(|t|format!("public.{}",qi(t))).chain(std::iter::once("public.rust_image_upload".into())).collect::<Vec<_>>().join(",");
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
        for chunk in t.rows.chunks(128){
            let mut values=Vec::new();
            for(i,row)in chunk.iter().enumerate(){
                if row.len()!=n{return Err(bad("Некорректная строка переноса"))}
                let id_value=row[id].as_deref().and_then(|v|v.parse::<i64>().ok()).ok_or_else(||bad("Некорректный ID строки"))?;
                max_id=max_id.max(id_value);
                values.push(format!("({})",casts.iter().enumerate().map(|(j,kind)|format!("{}{}::text::{kind}",'(profile:Value,tables:Vec<crate::backup::TransferTable>)->Result<Value>{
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
async fn export_inner(client:&mut tokio_postgres::Client,expected:Value,actor:Option<(i64,Option<String>)>)->Result<Vec<crate::backup::TransferTable>>{
    use crate::backup::{TransferTable,MAX_TABLE,MAX_ARCHIVE};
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
    actual.remove("rust_image_upload");actual.remove("homestore_rust_pg_migrations");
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
        {
            let mut stream=Box::pin(tx.copy_out(&sql).await.map_err(|_|bad("Не удалось начать COPY JSON PostgreSQL"))?);
            let mut line=Vec::new();
            while let Some(chunk)=stream.next().await{
                let chunk=chunk.map_err(|_|bad("Не удалось прочитать COPY JSON PostgreSQL"))?;
                for part in chunk.split_inclusive(|b|*b==b'\n'){
                    if line.len().saturating_add(part.len())>MAX_TABLE{return Err(bad("Строка COPY JSON слишком велика"))}
                    line.extend_from_slice(part);
                    if !part.ends_with(b"\n"){continue}
                    let row=copy_json_row(&line,&columns)?;
                    line.clear();
                    let row_id=row[id].as_deref().and_then(|v|v.parse::<i64>().ok()).ok_or_else(||bad("Некорректный ID PostgreSQL"))?;
                    seq=seq.max(row_id);
                    for v in &row{
                        let n=v.as_ref().map_or(8,|s|s.len().saturating_add(16));
                        size=size.saturating_add(n);total=total.saturating_add(n);
                        if size>MAX_TABLE||total>MAX_ARCHIVE{return Err(bad("Данные превышают лимит экспорта"))}
                    }
                    rows.push(row);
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
        result.push(TransferTable{name:name.clone(),columns,rows,sequence:seq});
    }
    tx.commit().await.map_err(|_|bad("Не удалось завершить снимок PostgreSQL"))?;
    Ok(result)
}
pub(crate) async fn export_snapshot(profile:Value,expected:Value)->Result<Vec<crate::backup::TransferTable>>{
    export_authorized(profile,expected,None).await
}
pub(crate) async fn export_authorized(profile:Value,expected:Value,actor:Option<(i64,Option<String>)>)->Result<Vec<crate::backup::TransferTable>>{
    let c=config(&profile)?;
    let tls=tokio::task::spawn_blocking(tls).await.map_err(|_|ApiError::Internal)??;
    let(mut client,connection)=tokio::time::timeout(Duration::from_secs(12),c.connect(tls)).await
        .map_err(|_|bad("Истекло время подключения к PostgreSQL"))?.map_err(|_|bad("Не удалось подключиться к PostgreSQL"))?;
    let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
    tokio::time::timeout(Duration::from_secs(1200),export_inner(&mut client,expected,actor)).await.map_err(|_|bad("Истекло время экспорта PostgreSQL"))?
}

pub(crate) async fn restore_snapshot(profile:Value,tables:Vec<crate::backup::TransferTable>,admin:i64,owner:i64,actor:i64,token:Option<&str>)->Result<()>{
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
    let marker=tx.query_opt("SELECT version FROM public.homestore_rust_pg_migrations ORDER BY version DESC LIMIT 1",&[]).await.map_err(|_|ApiError::Internal)?;
    if marker.is_none_or(|r|r.get::<_,i64>(0)!=1){return Err(bad("Неподдерживаемая версия схемы PostgreSQL"))}
    load_tables(&tx,tables,true).await?;
    let row=tx.query_opt("SELECT password FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL",&[&admin]).await.map_err(|_|ApiError::Internal)?.ok_or_else(||bad("В архиве отсутствует администратор"))?;
    if owner==0&&!row.get::<_,Option<String>>(0).as_deref().is_some_and(crate::auth::valid_password_hash){return Err(bad("В архиве отсутствует пароль администратора"))}
    if owner>0&&owner!=admin&&tx.query_opt("SELECT id FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL",&[&owner]).await.map_err(|_|ApiError::Internal)?.is_none(){return Err(bad("В архиве отсутствует локальный пользователь"))}
    tx.commit().await.map_err(|_|bad("Не удалось подтвердить восстановление PostgreSQL"))?;Ok(())
}
fn sqlite_template()->Result<rusqlite::Connection>{
    let mut c=rusqlite::Connection::open_in_memory()?;
    c.execute_batch("PRAGMA foreign_keys=ON")?;
    crate::migrations::apply(&mut c).map_err(|_|ApiError::Internal)?;
    crate::image_write::init(&c)?;
    Ok(c)
}
pub(crate) fn expected_schema()->Result<Value>{crate::backup::compatibility_schema(&sqlite_template()?)}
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
    let marker=c.query_opt("SELECT version FROM public.homestore_rust_pg_migrations ORDER BY version DESC LIMIT 1",&[]).await.map_err(|_|bad("Схема PostgreSQL не принадлежит HomeStore; данные не изменены"))?;
    if marker.is_none_or(|r|r.get::<_,i64>(0)!=1){return Err(bad("Неподдерживаемая версия схемы PostgreSQL"))}
    let expected=tokio::task::spawn_blocking(expected_schema).await.map_err(|_|ApiError::Internal)??;
    if probe(profile,expected).await?["columns_match"]!=true{return Err(bad("Схема PostgreSQL не соответствует HomeStore"))}
    let row=c.query_opt("SELECT password FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL",&[&admin]).await.map_err(|_|ApiError::Internal)?.ok_or_else(||bad("В PostgreSQL отсутствует действующий администратор"))?;
    if owner==0&&!row.get::<_,Option<String>>(0).as_deref().is_some_and(crate::auth::valid_password_hash){return Err(bad("В PostgreSQL отсутствует пароль администратора"))}
    if owner>0&&owner!=admin&&c.query_opt("SELECT id FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL",&[&owner]).await.map_err(|_|ApiError::Internal)?.is_none(){return Err(bad("В PostgreSQL отсутствует выбранный пользователь"))}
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
        let(status,props)=req(&app,"GET","/api/category/30/properties",Some(token),Value::Null).await;
        assert_eq!(status,200,"{props}");assert_eq!(props["data"][0]["id"],61);
        let(status,opts)=req(&app,"PUT","/api/option",Some(token),json!({"theme":"dark","accent":"purple"})).await;
        assert_eq!(status,200,"{opts}");assert_eq!(opts["data"]["accent"],"purple");
        assert_eq!(req(&app,"GET","/api/option",Some(token),Value::Null).await.1["data"]["theme"],"dark");
        client.batch_execute("INSERT INTO public.warehouse(id,user_id,title) VALUES(300,1,'Warehouse');
            INSERT INTO public.store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(301,1,'Shelf',300,300);
            UPDATE public.item SET store_id=301 WHERE id=200").await.unwrap();
        let(status,tree)=req(&app,"GET","/api/warehouse/300/contents",Some(token),Value::Null).await;
        assert_eq!(status,200,"{tree}");assert_eq!(tree["data"]["items_total"],1);
        assert_eq!(req(&app,"GET","/api/store/301/contents/items",Some(token),Value::Null).await.1["data"][0]["id"],200);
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
        assert_eq!(req(&app,"PUT","/api/user/1",Some(other_token),json!({"name":"Denied"})).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/user/{uid}"),Some(other_token),json!({"name":"Own account"})).await.0,200);
        assert_eq!(req(&app,"PUT",&format!("/api/user/{uid}"),Some(token),json!({"password":"new-password"})).await.0,200);
        assert_eq!(req(&app,"GET","/api/user/all",Some(other_token),Value::Null).await.0,401);
        assert_eq!(req(&app,"DELETE","/api/user/1",Some(token),Value::Null).await.0,403);
        assert_eq!(req(&app,"DELETE",&format!("/api/user/{uid}"),Some(token),Value::Null).await.0,204);
        assert_eq!(req(&app,"GET",&format!("/api/user/{uid}"),Some(token),Value::Null).await.0,404);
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
,i*n+j+1)).collect::<Vec<_>>().join(",")));
            }
            let sql=format!("INSERT INTO {name}({columns}) VALUES {}",values.join(","));
            let params:Vec<&(dyn ToSql+Sync)>=chunk.iter().flatten().map(|v|v as &(dyn ToSql+Sync)).collect();
            let inserted=tx.execute(&sql,&params).await.map_err(|e|{
                eprintln!("PostgreSQL transfer table {}: SQLSTATE {}",t.name,e.code().map(|c|c.code()).unwrap_or("unknown"));
                bad(&format!("Не удалось перенести таблицу {}; данные назначения не изменены",t.name))
            })?;
            if inserted!=chunk.len() as u64{return Err(bad("Неполная запись таблицы PostgreSQL"))}
        }
        let count:i64=tx.query_one(&format!("SELECT count(*) FROM {name}"),&[]).await.map_err(|_|bad("Не удалось проверить число строк PostgreSQL"))?.get(0);
        if count!=t.rows.len() as i64{return Err(bad("Число строк после переноса отличается"))}
        let next=max_id.checked_add(1).ok_or_else(||bad("Исчерпан диапазон ID"))?;
        identity_resets.push(format!("ALTER TABLE {name} ALTER COLUMN id RESTART WITH {next}"));
        total+=t.rows.len();counts.insert(t.name,json!(count));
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
async fn export_inner(client:&mut tokio_postgres::Client,expected:Value)->Result<Vec<crate::backup::TransferTable>>{
    use crate::backup::{TransferTable,MAX_TABLE,MAX_ARCHIVE};
    use futures_util::StreamExt;
    require_version(client).await?;
    let tx=client.build_transaction().isolation_level(tokio_postgres::IsolationLevel::RepeatableRead).read_only(true).start().await.map_err(|_|bad("Не удалось начать снимок PostgreSQL"))?;
    let mut actual=BTreeMap::<String,BTreeSet<String>>::new();
    for row in tx.query("SELECT c.table_name::text,c.column_name::text FROM information_schema.columns c JOIN information_schema.tables t ON t.table_schema=c.table_schema AND t.table_name=c.table_name WHERE c.table_schema='public' AND t.table_type='BASE TABLE' AND c.is_generated='NEVER'",&[]).await.map_err(|_|bad("Не удалось прочитать схему PostgreSQL"))?{
        actual.entry(row.get(0)).or_default().insert(row.get(1));
    }
    actual.remove("rust_image_upload");actual.remove("homestore_rust_pg_migrations");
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
        {
            let mut stream=Box::pin(tx.copy_out(&sql).await.map_err(|_|bad("Не удалось начать COPY JSON PostgreSQL"))?);
            let mut line=Vec::new();
            while let Some(chunk)=stream.next().await{
                let chunk=chunk.map_err(|_|bad("Не удалось прочитать COPY JSON PostgreSQL"))?;
                for part in chunk.split_inclusive(|b|*b==b'\n'){
                    if line.len().saturating_add(part.len())>MAX_TABLE{return Err(bad("Строка COPY JSON слишком велика"))}
                    line.extend_from_slice(part);
                    if !part.ends_with(b"\n"){continue}
                    let row=copy_json_row(&line,&columns)?;
                    line.clear();
                    let row_id=row[id].as_deref().and_then(|v|v.parse::<i64>().ok()).ok_or_else(||bad("Некорректный ID PostgreSQL"))?;
                    seq=seq.max(row_id);
                    for v in &row{
                        let n=v.as_ref().map_or(8,|s|s.len().saturating_add(16));
                        size=size.saturating_add(n);total=total.saturating_add(n);
                        if size>MAX_TABLE||total>MAX_ARCHIVE{return Err(bad("Данные превышают лимит экспорта"))}
                    }
                    rows.push(row);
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
        result.push(TransferTable{name:name.clone(),columns,rows,sequence:seq});
    }
    tx.commit().await.map_err(|_|bad("Не удалось завершить снимок PostgreSQL"))?;
    Ok(result)
}
pub(crate) async fn export_snapshot(profile:Value,expected:Value)->Result<Vec<crate::backup::TransferTable>>{
    let c=config(&profile)?;
    let tls=tokio::task::spawn_blocking(tls).await.map_err(|_|ApiError::Internal)??;
    let(mut client,connection)=tokio::time::timeout(Duration::from_secs(12),c.connect(tls)).await
        .map_err(|_|bad("Истекло время подключения к PostgreSQL"))?.map_err(|_|bad("Не удалось подключиться к PostgreSQL"))?;
    let _driver=Driver(tokio::spawn(async move{let _=connection.await;}));
    tokio::time::timeout(Duration::from_secs(1200),export_inner(&mut client,expected)).await.map_err(|_|bad("Истекло время экспорта PostgreSQL"))?
}

fn sqlite_template()->Result<rusqlite::Connection>{
    let mut c=rusqlite::Connection::open_in_memory()?;
    c.execute_batch("PRAGMA foreign_keys=ON")?;
    crate::migrations::apply(&mut c).map_err(|_|ApiError::Internal)?;
    crate::image_write::init(&c)?;
    Ok(c)
}
pub(crate) fn expected_schema()->Result<Value>{crate::backup::compatibility_schema(&sqlite_template()?)}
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
    let marker=c.query_opt("SELECT version FROM public.homestore_rust_pg_migrations ORDER BY version DESC LIMIT 1",&[]).await.map_err(|_|bad("Схема PostgreSQL не принадлежит HomeStore; данные не изменены"))?;
    if marker.is_none_or(|r|r.get::<_,i64>(0)!=1){return Err(bad("Неподдерживаемая версия схемы PostgreSQL"))}
    let expected=tokio::task::spawn_blocking(expected_schema).await.map_err(|_|ApiError::Internal)??;
    if probe(profile,expected).await?["columns_match"]!=true{return Err(bad("Схема PostgreSQL не соответствует HomeStore"))}
    let row=c.query_opt("SELECT password FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL",&[&admin]).await.map_err(|_|ApiError::Internal)?.ok_or_else(||bad("В PostgreSQL отсутствует действующий администратор"))?;
    if owner==0&&!row.get::<_,Option<String>>(0).as_deref().is_some_and(crate::auth::valid_password_hash){return Err(bad("В PostgreSQL отсутствует пароль администратора"))}
    if owner>0&&owner!=admin&&c.query_opt("SELECT id FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL",&[&owner]).await.map_err(|_|ApiError::Internal)?.is_none(){return Err(bad("В PostgreSQL отсутствует выбранный пользователь"))}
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
        let(status,props)=req(&app,"GET","/api/category/30/properties",Some(token),Value::Null).await;
        assert_eq!(status,200,"{props}");assert_eq!(props["data"][0]["id"],61);
        let(status,opts)=req(&app,"PUT","/api/option",Some(token),json!({"theme":"dark","accent":"purple"})).await;
        assert_eq!(status,200,"{opts}");assert_eq!(opts["data"]["accent"],"purple");
        assert_eq!(req(&app,"GET","/api/option",Some(token),Value::Null).await.1["data"]["theme"],"dark");
        client.batch_execute("INSERT INTO public.warehouse(id,user_id,title) VALUES(300,1,'Warehouse');
            INSERT INTO public.store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(301,1,'Shelf',300,300);
            UPDATE public.item SET store_id=301 WHERE id=200").await.unwrap();
        let(status,tree)=req(&app,"GET","/api/warehouse/300/contents",Some(token),Value::Null).await;
        assert_eq!(status,200,"{tree}");assert_eq!(tree["data"]["items_total"],1);
        assert_eq!(req(&app,"GET","/api/store/301/contents/items",Some(token),Value::Null).await.1["data"][0]["id"],200);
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
        assert_eq!(req(&app,"PUT","/api/user/1",Some(other_token),json!({"name":"Denied"})).await.0,403);
        assert_eq!(req(&app,"PUT",&format!("/api/user/{uid}"),Some(other_token),json!({"name":"Own account"})).await.0,200);
        assert_eq!(req(&app,"PUT",&format!("/api/user/{uid}"),Some(token),json!({"password":"new-password"})).await.0,200);
        assert_eq!(req(&app,"GET","/api/user/all",Some(other_token),Value::Null).await.0,401);
        assert_eq!(req(&app,"DELETE","/api/user/1",Some(token),Value::Null).await.0,403);
        assert_eq!(req(&app,"DELETE",&format!("/api/user/{uid}"),Some(token),Value::Null).await.0,204);
        assert_eq!(req(&app,"GET",&format!("/api/user/{uid}"),Some(token),Value::Null).await.0,404);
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
