//! PostgreSQL connection preparation. A read-only probe never switches the
//! active database or runs migrations on a user-supplied server.
use crate::ApiError;
use serde_json::{json,Value};
use std::{collections::{BTreeMap,BTreeSet},time::Duration};
use tokio_postgres::{Config,config::SslMode};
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
        .options("-c default_transaction_read_only=on -c statement_timeout=10000 -c search_path=pg_catalog,public");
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
        result["read_only"]=json!(true);
        Ok(result)
    }).await;
    drop(client);driver.abort();
    result.map_err(|_|bad("Истекло время проверки PostgreSQL"))?
}
#[cfg(test)]
mod tests{
    use super::*;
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
        let p=profile();let mut setup=config(&p).unwrap();setup.options("-c default_transaction_read_only=off");
        let(c,connection)=setup.connect(tokio_postgres::NoTls).await.unwrap();
        let driver=tokio::spawn(async move{let _=connection.await;});
        // Only the disposable CI database. The probe itself never executes DDL.
        c.batch_execute("CREATE TABLE IF NOT EXISTS public.probe_fixture(id bigint PRIMARY KEY,title text)").await.unwrap();
        drop(c);driver.abort();
        let result=probe(p.clone(),json!({"probe_fixture":["id","title"]})).await.unwrap();
        assert_eq!(result["ok"],true);assert_eq!(result["columns_match"],true);assert_eq!(result["read_only"],true);
        let mut wrong=p.clone();wrong["password"]=json!("wrong-password");
        assert!(probe(wrong,json!({})).await.is_err());
        let result=probe(p,json!({"probe_fixture":["id","missing"]})).await.unwrap();
        assert_eq!(result["columns_match"],false);assert_eq!(result["missing_columns"],json!(["probe_fixture.missing"]));
    }
}
