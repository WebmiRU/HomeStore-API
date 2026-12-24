#![cfg_attr(all(windows,feature="desktop",not(debug_assertions)),windows_subsystem="windows")]
// Capture the same diagnostic messages in the native desktop console and stdout/stderr.
mod consolelog {
    use std::{collections::VecDeque, fmt, sync::{Mutex, OnceLock}, time::{SystemTime, UNIX_EPOCH}};
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) enum Level { Info, Warn, Error }
    #[derive(Default)]
    struct Buffer { lines: VecDeque<(Level, String)>, bytes: usize, revision: u64 }
    static LOG: OnceLock<Mutex<Buffer>> = OnceLock::new();
    static COLORS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    pub(crate) fn colors() -> bool { COLORS.load(std::sync::atomic::Ordering::Relaxed) }
    pub(crate) fn set_colors(enabled:bool) {
        if COLORS.swap(enabled,std::sync::atomic::Ordering::Relaxed)!=enabled {
            if let Some(log)=LOG.get(){if let Ok(mut b)=log.lock(){b.revision=b.revision.wrapping_add(1);}}
        }
    }
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) fn enable() { LOG.get_or_init(|| Mutex::new(Buffer::default())); }
    pub(crate) fn write(level: Level, args: fmt::Arguments<'_>) {
        let message = args.to_string();
        // Keep redirected output plain (CI and logs); use color in a terminal.
        use std::io::{IsTerminal, Write};
        let (tag, color) = match level {
            Level::Info => ("INFO", "\x1b[32m"),
            Level::Warn => ("WARN", "\x1b[33m"),
            Level::Error => ("ERROR", "\x1b[31m"),
        };
        let plain = !colors() || std::env::var_os("NO_COLOR").is_some();
        if level == Level::Info {
            let mut out = std::io::stdout().lock();
            if !plain && out.is_terminal() { let _ = writeln!(out, "{color}[{tag}]\x1b[0m {message}"); }
            else { let _ = writeln!(out, "[{tag}] {message}"); }
        } else {
            let mut out = std::io::stderr().lock();
            if !plain && out.is_terminal() { let _ = writeln!(out, "{color}[{tag}]\x1b[0m {message}"); }
            else { let _ = writeln!(out, "[{tag}] {message}"); }
        }
        if let Some(log) = LOG.get() {
            if let Ok(mut b) = log.lock() {
                let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                // Display elapsed UTC time-of-day; never retain an unbounded line.
                let seconds = elapsed.as_secs() % 86400;
                let prefix = format!("{:02}:{:02}:{:02} UTC [{tag}] ", seconds / 3600, seconds / 60 % 60, seconds % 60);
                for line in message.lines().take(256) {
                    let line = format!("{prefix}{}", line.chars().take(4096).collect::<String>().replace('\0', "�"));
                    b.bytes += line.len();
                    b.lines.push_back((level, line));
                }
                while b.bytes > 128 * 1024 || b.lines.len() > 2000 {
                    if let Some((_, line)) = b.lines.pop_front() { b.bytes -= line.len(); }
                }
                b.revision = b.revision.wrapping_add(1);
            }
        }
    }
    #[cfg(all(windows, feature = "desktop"))]
    pub(crate) fn snapshot(previous: u64) -> Option<(u64, Vec<(Level, String)>)> {
        let b = LOG.get()?.lock().ok()?;
        if b.revision == previous { return None; }
        Some((b.revision, b.lines.iter().cloned().collect()))
    }
}
macro_rules! println { ($($arg:tt)*) => { crate::consolelog::write(crate::consolelog::Level::Info, format_args!($($arg)*)) }; }
macro_rules! eprintln { ($($arg:tt)*) => { crate::consolelog::write(crate::consolelog::Level::Error, format_args!($($arg)*)) }; }
macro_rules! warnln { ($($arg:tt)*) => { crate::consolelog::write(crate::consolelog::Level::Warn, format_args!($($arg)*)) }; }
mod catalog;
mod web;
mod media;
mod properties;
mod auth;
mod writes;
mod item_write;
mod operations;
mod entities;
mod journal;
mod norms;
mod contents;
mod inventory;
mod image_write;
mod item_files;
mod thumbnails;
mod labels;
mod codes;
mod label_pdf;
mod migrations;
mod options;
mod favorites;
mod audit;
mod backup;
mod system;
mod setup;
mod s3;
mod pg;
mod users;
mod access;
mod data_packs;
mod item_pack;
mod item_pack_remote;
mod item_pack_pending;
mod trash;
#[cfg(all(windows,feature="desktop"))]
mod desktop;

use axum::{
    extract::{Path, Query, Request},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use clap::Parser;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize,Serialize};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path as FsPath, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Parser)]
#[command(about = "HomeStore", version = env!("HOMESTORE_VERSION"))]
struct Args {
    #[arg(long)]
    config: Option<PathBuf>,
    #[arg(long)]
    db: Option<PathBuf>,
    #[arg(long)]
    owner: Option<i64>,
    #[arg(long)]
    port: Option<u16>,
    #[arg(long)]
    frontend: Option<PathBuf>,
    /// Keep a normal terminal instead of the Windows tray.
    #[arg(long, conflicts_with = "background")]
    console: bool,
    /// Start the tray without opening the browser.
    #[arg(long)]
    background: bool,
    /// Gracefully stop this installation.
    #[arg(long, conflicts_with_all = ["background","console"])]
    quit: bool,
    /// Internal controller handoff from the installed application.
    #[arg(long,hide=true,conflicts_with_all=["apply_update","recover_update","build_info","update_archive","update_version","update_sha256","config","db","owner","port","frontend","background","console","quit","write"])]
    update_handoff: Option<PathBuf>,
    /// Write compiled release identity to a new file without starting the server.
    #[arg(long, conflicts_with_all=["apply_update","recover_update","update_archive","update_version","update_sha256","config","db","owner","port","frontend","background","console","quit","write"])]
    build_info: Option<PathBuf>,
    /// Apply a verified release ZIP to a stopped installation from a separate controller copy.
    #[arg(long, requires_all=["update_archive","update_version","update_sha256"], conflicts_with_all=["recover_update","config","db","owner","port","frontend","background","console","quit","write"])]
    apply_update: Option<PathBuf>,
    /// Restore program files after an interrupted update, from a separate controller copy.
    #[arg(long, conflicts_with_all=["apply_update","update_archive","update_version","update_sha256","config","db","owner","port","frontend","background","console","quit","write"])]
    recover_update: Option<PathBuf>,
    #[arg(long, requires="apply_update")]
    update_archive: Option<PathBuf>,
    #[arg(long, requires="apply_update")]
    update_version: Option<String>,
    #[arg(long, requires="apply_update")]
    update_sha256: Option<String>,
    /// Legacy compatibility flag; writes are always enabled.
    #[arg(long, hide = true)]
    write: bool,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Config {
    single_user_mode: bool,
    #[serde(skip_serializing_if="Option::is_none")]
    console_colors: Option<bool>,
    admin_user_id: i64,
    listen: Option<String>,
    lan_ip: Option<String>,
    database: Database,
    images: ImageConfig,
    s3: Vec<Value>,
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct Database {
    driver: String,
    sqlite_path: PathBuf,
    #[serde(skip_serializing_if="Value::is_null")]
    postgres: Value,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            driver: "sqlite".into(),
            sqlite_path: "data/database.sqlite".into(),
            postgres: Value::Null,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct ImageConfig { #[serde(rename="type")] kind: String, path: PathBuf, s3_id:String }
impl Default for ImageConfig {
    fn default() -> Self { Self { kind:"local".into(),path:"data/files".into(),s3_id:String::new() } }
}

#[derive(Clone)]
struct App {
    db: Arc<Mutex<Connection>>,
    owner: i64,
    port: u16,
    frontend: Option<PathBuf>,
    image_root: Option<PathBuf>,
    request_token: Option<String>,
    login_limit: Arc<Mutex<auth::LoginLimit>>,
}

#[derive(Debug)]
enum ApiError {
    Bad(&'static str),
    Unauthorized,
    Forbidden,
    Validation(String, String),
    NormPrompt(Value),
    PropertyConversion(Value),
    RateLimited,
    Missing,
    NotImplemented,
    Internal,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let Self::NormPrompt(rows)=&self {
            return (StatusCode::UNPROCESSABLE_ENTITY,Json(json!({"message":"Выберите способ изменения нормы","errors":{"partial_norms":["Выберите способ изменения нормы"],"partial_norms_rows":rows}}))).into_response();
        }
        if let Self::PropertyConversion(rows)=&self {
            return (StatusCode::UNPROCESSABLE_ENTITY,Json(json!({"message":"Исправьте несовместимые значения свойства","errors":{"type":["Исправьте несовместимые значения свойства"],"property_conversion_rows":rows}}))).into_response();
        }
        if let Self::Validation(field,message)=&self {
            return (StatusCode::UNPROCESSABLE_ENTITY,Json(json!({"message":message,"errors":{(field):[message]}}))).into_response();
        }
        let (status, error) = match self {
            Self::Validation(_,_) | Self::NormPrompt(_) | Self::PropertyConversion(_) => unreachable!(),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "Необходима авторизация"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "Forbidden"),
            Self::RateLimited => (StatusCode::TOO_MANY_REQUESTS, "Too Many Attempts."),
            Self::Bad(s) => (StatusCode::BAD_REQUEST, s),
            Self::Missing => (StatusCode::NOT_FOUND, "Not found"),

            Self::NotImplemented => (StatusCode::NOT_IMPLEMENTED, "Rust endpoint not yet migrated"),
            Self::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "Server Error"),
        };
        (status, Json(json!({"error": error,"message":error}))).into_response()
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(e: rusqlite::Error) -> Self {
        eprintln!("SQLite request failed: {e}");
        Self::Internal
    }
}

type ApiResult = Result<Value, ApiError>;

impl App {
    async fn read<F>(&self, f: F) -> Result<Json<Value>, ApiError>
    where
        F: FnOnce(&Connection, i64) -> ApiResult + Send + 'static,
    {
        let db = self.db.clone();
        let owner = self.owner;
        let token = self.request_token.clone();
        tokio::task::spawn_blocking(move || {
            let conn = db.lock().map_err(|_| ApiError::Internal)?;
            let tx = conn.unchecked_transaction()?;
            auth::check_actor(&tx,owner,token.as_deref())?;
            let result = f(&tx, owner)?;
            tx.commit()?;
            Ok(Json(result))
        })
        .await
        .map_err(|_| ApiError::Internal)?
    }
}

fn open_db(path: &FsPath) -> rusqlite::Result<Connection> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE)?;
    c.busy_timeout(Duration::from_secs(3))?;
    c.execute_batch("PRAGMA foreign_keys=ON;")?;
    Ok(c)
}

// SQL identifiers are fixed by the implementation; all input values are bound.
const ITEM: &str = r#"SELECT json_object(
 'id',i.id,'user_id',i.user_id,'title',i.title,'title_print',i.title_print,
 'store_id',i.store_id,'category_id',i.category_id,'vendor_id',i.vendor_id,
 'quantity',i.quantity,'release_code_on_writeoff',json(CASE WHEN i.release_code_on_writeoff THEN 'true' ELSE 'false' END),
 'partial_writeoff',json(CASE WHEN i.partial_writeoff THEN 'true' ELSE 'false' END),
 'created_at',CAST(i.created_at AS TEXT),'updated_at',CAST(i.updated_at AS TEXT),
 'deleted_at',NULL,'store_title',s.title,'category_title',cat.title,'vendor_title',v.title
 ) FROM item i
 LEFT JOIN store s ON s.id=i.store_id AND s.user_id=i.user_id AND s.deleted_at IS NULL
 LEFT JOIN category cat ON cat.id=i.category_id AND cat.user_id=i.user_id AND cat.deleted_at IS NULL
 LEFT JOIN vendor v ON v.id=i.vendor_id AND v.user_id=i.user_id AND v.deleted_at IS NULL
 WHERE i.user_id=?1 AND i.deleted_at IS NULL"#;

const STORE: &str = r#"SELECT json_object(
 'id',id,'user_id',user_id,'title',title,'title_print',title_print,
 'parent_id',parent_id,'warehouse_id',warehouse_id,'warehouse_root_id',warehouse_root_id,
 'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT),'deleted_at',NULL
 ) FROM store WHERE user_id=?1 AND deleted_at IS NULL AND id=?2"#;

fn parse_json(raw: String) -> Result<Value, ApiError> {
    serde_json::from_str(&raw).map_err(|_| ApiError::Internal)
}

fn payload(c: &Connection, owner: i64, kind: &str, id: i64) -> ApiResult {
    let sql = if kind == "item" {
        format!("{ITEM} AND i.id=?2")
    } else {
        STORE.to_string()
    };
    let raw: String = c
        .query_row(&sql, params![owner, id], |r| r.get(0))
        .optional()?
        .ok_or(ApiError::Missing)?;
    parse_json(raw)
}

fn candidates(code: &str) -> (String, String, String) {
    let original = code.trim().to_owned();
    let bare = original.replace('-', "");
    let shape = original.len() == 32
        || (original.len() == 36
            && [8, 13, 18, 23].iter().all(|&i| original.as_bytes()[i] == b'-'));
    if shape && bare.len() == 32 && bare.bytes().all(|b| b.is_ascii_hexdigit()) {
        let lower = bare.to_ascii_lowercase();
        let dashed = format!(
            "{}-{}-{}-{}-{}",
            &lower[..8], &lower[8..12], &lower[12..16], &lower[16..20], &lower[20..]
        );
        (original, lower, dashed)
    } else {
        (original.clone(), original.clone(), original)
    }
}

fn lookup(c: &Connection, owner: i64, code: &str) -> ApiResult {
    let code = code.trim();
    if !(8..=256).contains(&code.len()) {
        return Err(ApiError::Bad("Invalid code length"));
    }
    let (a, b, d) = candidates(code);
    let shared=access::has_shares(c,owner)?;let tree=if shared{access::TREE}else{""};
    let query=format!(r#"{tree}SELECT c.code,c.user_id,c.item_id,c.store_id,c.label_list_id,
        CAST((SELECT max(o.created_at) FROM stock_operation_item r JOIN stock_operation o ON o.id=r.operation_id
          WHERE r.item_id=c.item_id AND o.direction='replenish' AND o.reversed_at IS NULL) AS TEXT)
        FROM code c
        LEFT JOIN item i ON i.id=c.item_id
        LEFT JOIN store s ON s.id=c.store_id
        WHERE c.code IN (?2,?3,?4)
        AND (({item})
          OR ({store})
          OR (c.item_id IS NULL AND c.store_id IS NULL AND c.user_id=?1))
        ORDER BY CASE WHEN c.user_id=?1 THEN 0 ELSE 1 END,c.id DESC"#,tree=tree,item=access::scope(shared,"item","i"),store=access::scope(shared,"store","s"));
    let mut stmt=c.prepare_cached(&query)?;
    let rows = stmt.query_map(params![owner, a, b, d], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?,
            r.get::<_, Option<i64>>(2)?, r.get::<_, Option<i64>>(3)?,
            r.get::<_, Option<i64>>(4)?,r.get::<_,Option<String>>(5)?))
    })?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut matches = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut blank = None;
    for (matched, user, item, store, label, last_replenished) in rows {
        if let Some(id) = store {
            let actual=access::owner(c,owner,"store",id)?;
            let mut p=payload(c,actual,"store",id)?;
            p["images"]=json!(media::images(c,actual,"store",id)?);
            return Ok(json!({"data":{"code":matched,"user_id":user,"type":"store","payload":p}}));
        }
        if let Some(id) = item {
            if seen.insert(id) {
                let actual=access::owner(c,owner,"item",id)?;
                let mut p=payload(c,actual,"item",id)?;
                p["images"]=json!(media::images(c,actual,"item",id)?);
                p["partial"]=json!(properties::partial(c,actual,id,p["quantity"].as_i64().unwrap_or(1))?);
                matches.push((last_replenished,json!({"code":matched,"user_id":user,"type":"item","payload":p})));
            }
        } else if blank.is_none() {
            blank = Some(label);
        }
    }
    match matches.len() {
        1 => Ok(json!({"data": matches.remove(0).1})),
        n if n > 1 => {
            matches.sort_by(|a,b|b.0.cmp(&a.0));
            let matches=matches.into_iter().map(|(_,v)|v).collect::<Vec<_>>();
            Ok(json!({"code":code,"ambiguous":true,"matches":matches}))
        },
        _ => {
            if let Some(label_id) = blank {
                let label = if let Some(id) = label_id {
                    c.query_row("SELECT json_object('id',id,'title',title) FROM label_list WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL",
                        params![id,owner], |r| r.get::<_,String>(0))
                        .optional()?.map(parse_json).transpose()?
                } else { None };
                Ok(json!({"code":code,"blank":true,"label_set":label}))
            } else {
                Err(ApiError::Missing)
            }
        }
    }
}

fn item_detail(c: &Connection, owner: i64, id: i64) -> ApiResult {
    let item = payload(c, owner, "item", id)?;
    let mut stmt = c.prepare_cached("SELECT code FROM code WHERE item_id=?1 ORDER BY sort,id")?;
    let codes = stmt.query_map([id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut resource = catalog::item_resource(c, owner, item)?;
    resource["properties"] = json!(properties::item_properties(c, owner, id)?);
    resource["code"] = json!(codes.first());
    resource["codes"] = json!(codes);
    Ok(json!({"data":resource}))
}

#[derive(Deserialize)]
struct Search { q: String }

#[derive(Deserialize)]
struct Page { page: Option<u32>, per_page: Option<u32>, category_id: Option<i64>, vendor_id: Option<i64>, store_id: Option<i64> }

fn items(c: &Connection, owner: i64, page: u32, limit: u32, filters: (Option<i64>,Option<i64>,Option<i64>)) -> ApiResult {
    let (category,vendor,store) = filters;
    let where_clause = " AND (?2 IS NULL OR i.category_id IN (WITH RECURSIVE tree(id) AS (SELECT id FROM category WHERE id=?2 AND user_id=?1 AND deleted_at IS NULL UNION SELECT c.id FROM category c JOIN tree t ON c.parent_id=t.id WHERE c.user_id=?1 AND c.deleted_at IS NULL) SELECT id FROM tree)) AND (?3 IS NULL OR i.vendor_id=?3) AND (?4 IS NULL OR i.store_id=?4)";
    let shared=access::has_shares(c,owner)?;let tree=if shared{access::TREE}else{""};
    let visible=access::scope(shared,"item","i");
    let total: i64 = c.query_row(&format!("{}SELECT count(*) FROM item i WHERE {visible}{where_clause}",tree), params![owner,category,vendor,store], |r| r.get(0))?;
    let item_query=ITEM.replace("i.user_id=?1 AND i.deleted_at IS NULL",&visible);
    let mut stmt = c.prepare(&format!("{}{item_query}{where_clause} ORDER BY i.id DESC LIMIT ?5 OFFSET ?6",tree))?;
    let offset = i64::from(page - 1) * i64::from(limit);
    let rows = stmt.query_map(params![owner,category,vendor,store,limit,offset], |r| r.get::<_,String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        let p=parse_json(row?)?;let actual=p["user_id"].as_i64().ok_or(ApiError::Internal)?;
        let mut r=catalog::item_resource(c,actual,p)?;if actual!=owner{let id=r["payload"]["id"].as_i64().ok_or(ApiError::Internal)?;access::capabilities(c,owner,"item",id,&mut r);}out.push(r);
    }
    Ok(catalog::pagination(out, page, limit, total))
}

fn search(c: &Connection, owner: i64, query: &str) -> ApiResult {
    let q = query.trim().to_lowercase();
    if q.chars().count() > 1000 { return Err(ApiError::Bad("Query too long")); }
    let words=q.split(|c:char|!c.is_alphanumeric()).filter(|w|!w.is_empty()).collect::<Vec<_>>();
    if words.is_empty() { return Ok(json!({"data":[]})); }
    let mut hits: Vec<(&str, i64, f64, f64)> = Vec::new();
    let shared=access::has_shares(c,owner)?;let tree=if shared{access::TREE}else{""};
    for kind in ["item","store"] {
        let sql=format!("{}SELECT e.id,e.title FROM {kind} e WHERE {}",tree,access::scope(shared,kind,"e"));
        let mut stmt=c.prepare(&sql)?;
        let rows=stmt.query_map([owner],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?)))?;
        for row in rows {
            let (id,title)=row?;
            let title=title.to_lowercase();
            let count=words.iter().filter(|w|title.contains(**w)).count();
            if title==q {hits.push((kind,id,1.0,1.0));}
            else if count>0 {hits.push((kind,id,count as f64/words.len() as f64,0.0));}
        }
    }
    hits.sort_by(|a,b|b.2.total_cmp(&a.2).then(b.3.total_cmp(&a.3)).then(a.0.cmp(b.0)).then(a.1.cmp(&b.1)));
    let mut out=Vec::with_capacity(hits.len());
    for (kind,id,rank,sim) in hits {
        let actual=access::owner(c,owner,kind,id)?;let mut p=payload(c,actual,kind,id)?;
        p["images"]=json!(media::images(c,actual,kind,id)?);
        p["rights"]=json!(["view"]);p["is_owner"]=json!(true);p["can_edit"]=json!(false);p["can_delete"]=json!(false);
        let sql=format!("SELECT code FROM code WHERE {kind}_id=?1 ORDER BY sort,id LIMIT 1");
        p["code"]=json!(c.query_row(&sql,[id],|r|r.get::<_,String>(0)).optional()?);
        out.push(json!({"type":kind,"rank":rank,"sim":sim,"payload":p}));
    }
    Ok(json!({"data":out}))
}

fn scan_rights(c:&Connection,v:&mut Value,owner:i64,kind:&str){
    if !v.is_object(){return}
    if v["user_id"].as_i64()==Some(owner){
        if kind=="item"{access::stock_flags(v,[true;4]);}
        v["rights"]=json!(["view","modify","move","catalog","replenish","writeoff","correct","return","delete"]);v["can_edit"]=json!(true);v["can_move"]=json!(true);v["can_delete"]=json!(true);v["is_owner"]=json!(true);
    }else if let Some(id)=v["id"].as_i64(){access::capabilities(c,owner,kind,id,v)}else{access::readonly(v)}
}
async fn code_api(auth::Scoped(app): auth::Scoped, Query(q): Query<Search>) -> Result<Json<Value>, ApiError> {
    app.read(move |c, owner| {let mut r=lookup(c,owner,&q.q)?;if let Some(data)=r.get_mut("data"){let kind=data["type"].as_str().unwrap_or("").to_owned();if let Some(v)=data.get_mut("payload"){scan_rights(c,v,owner,&kind)}};if let Some(rows)=r["matches"].as_array_mut(){for v in rows{let kind=v["type"].as_str().unwrap_or("").to_owned();scan_rights(c,&mut v["payload"],owner,&kind)}}Ok(r)}).await
}
async fn detail_api(auth::Scoped(app): auth::Scoped, Path(id): Path<i64>) -> Result<Json<Value>, ApiError> {
    app.read(move |c, owner| {let actual=access::owner(c,owner,"item",id)?;let mut r=item_detail(c,actual,id)?;if actual==owner{item_write::capability(c,owner,&mut r["data"])?;}else{access::capabilities(c,owner,"item",id,&mut r["data"]);}Ok(r)}).await
}
async fn list_api(auth::Scoped(app): auth::Scoped, Query(q): Query<Page>) -> Result<Json<Value>, ApiError> {
    app.read(move |c, owner| {let mut r=items(c,owner,q.page.unwrap_or(1).max(1),q.per_page.unwrap_or(10).clamp(1,100),(q.category_id,q.vendor_id,q.store_id))?;if let Some(rows)=r["data"].as_array_mut(){for v in rows{if v["payload"]["user_id"].as_i64()==Some(owner){item_write::capability(c,owner,v)?;}else{let id=v["payload"]["id"].as_i64().ok_or(ApiError::Internal)?;access::capabilities(c,owner,"item",id,v)}}}Ok(r)}).await
}
async fn search_api(auth::Scoped(app): auth::Scoped, Query(q): Query<Search>) -> Result<Json<Value>, ApiError> {
    app.read(move |c, owner| {let mut r=search(c,owner,&q.q)?;if let Some(rows)=r["data"].as_array_mut(){for v in rows{let kind=v["type"].as_str().unwrap_or("").to_owned();scan_rights(c,&mut v["payload"],owner,&kind);}}Ok(r)}).await
}
// Build identity is immutable and does not depend on database availability.
pub(crate) async fn build_version() -> Json<Value> {
    Json(json!({"version":env!("HOMESTORE_VERSION"),"commit":env!("HOMESTORE_COMMIT")}))
}
async fn health() -> Json<Value> {
    Json(json!({"status":"ok","version":env!("HOMESTORE_VERSION"),"commit":env!("HOMESTORE_COMMIT"),"backend":"rust","read_only":false}))
}

// No remote access, CORS or browser cross-origin embedding for this prototype.
// Static UI pages must be reloadable irrespective of navigation provenance.
// Keep DNS-rebinding protection and reject cross-origin access to data/mutations.
pub(crate) async fn guard_local(port:u16,has_frontend:bool,req:Request,next:Next)->Response{
    guard_network(port,has_frontend,None,req,next).await
}
pub(crate) async fn guard_network(port:u16,has_frontend:bool,lan:Option<std::net::Ipv4Addr>,req:Request,next:Next)->Response{
    use axum::http::Method;
    let host=req.headers().get(header::HOST).and_then(|v|v.to_str().ok()).unwrap_or("");
    if !host.eq_ignore_ascii_case(&format!("127.0.0.1:{}",port)) &&
       !host.eq_ignore_ascii_case(&format!("localhost:{}",port)) &&
       !lan.is_some_and(|ip|{
           if !ip.is_unspecified(){return host==format!("{ip}:{port}")}
           // All interfaces: allow literal IPv4 hosts only, not arbitrary
           // DNS names (DNS-rebinding protection remains enabled).
           host.rsplit_once(':').is_some_and(|(address,p)|
               p.parse::<u16>().ok()==Some(port)&&address.parse::<std::net::Ipv4Addr>().is_ok())
       }) {
        return (StatusCode::FORBIDDEN,"HomeStore: invalid Host header; use a configured address").into_response();
    }
    let path=req.uri().path();
    let safe=matches!(*req.method(),Method::GET|Method::HEAD);
    // Without Nuxt, API aliases are also mounted at the root; do not exempt them.
    let ui= safe && (matches!(path,"/"|"/scanner") || (has_frontend
        && !["/api","/files","/image","/health"].iter().any(|p|path==*p || path.starts_with(&format!("{p}/")))));
    let embedded=req.headers().get("sec-fetch-dest").is_some_and(|v|v=="iframe"||v=="frame");
    if embedded {
        return (StatusCode::FORBIDDEN,"HomeStore: framing is disabled").into_response();
    }
    if !ui {
        if let Some(site)=req.headers().get("sec-fetch-site") {
            if site!="same-origin" && site!="none" {
                return (StatusCode::FORBIDDEN,"HomeStore: cross-origin data request rejected").into_response();
            }
        }
        if let Some(origin)=req.headers().get(header::ORIGIN) {
            if origin.to_str().ok()!=Some(format!("http://{host}").as_str()) {
                return (StatusCode::FORBIDDEN,"HomeStore: cross-origin request rejected").into_response();
            }
        }
    }
    let _mutation=match system::update_mutation_guard(path,req.method()){
        Ok(guard)=>guard,
        Err(_)=>return (StatusCode::LOCKED,Json(json!({"message":"HomeStore: подготовка обновления — запись данных временно запрещена"}))).into_response(),
    };
    let mut response=next.run(req).await;
    response.headers_mut().insert(header::CACHE_CONTROL,"no-store".parse().unwrap());
    response.headers_mut().insert(header::X_FRAME_OPTIONS,"DENY".parse().unwrap());
    response
}

#[cfg(test)]
fn router(app: App) -> Router {router_network(app,None)}
fn router_network(app:App,lan:Option<std::net::Ipv4Addr>)->Router{
    let port=app.port;let has_frontend=app.frontend.is_some();
    let api = Router::new()
        .route("/store/series", axum::routing::post(entities::series))
        .route("/health", get(health))
        .route("/version", get(build_version))
        .route("/code/search", get(code_api))
        .route("/item", get(list_api).post(item_write::create))
        .route("/item/place-batch", axum::routing::post(item_write::place_batch))
        .route("/item/{id}", get(detail_api).put(item_write::update).delete(item_write::remove))
        .route("/search", get(search_api))
        .route("/operation", axum::routing::post(operations::apply))
        .route("/operation/correction", axum::routing::post(operations::correct))
        .route("/stock-operation/{id}/reverse", axum::routing::post(operations::reverse))
        .merge(catalog::routes())
        .merge(journal::routes())
        .merge(contents::routes())
        .merge(inventory::routes())
        .merge(image_write::routes())
        .merge(item_files::routes())
        .merge(labels::routes())
        .merge(codes::routes())
        .merge(options::routes())
        .merge(favorites::routes())
        .merge(audit::routes())
        .merge(system::routes())
        .merge(users::routes())
        .merge(access::routes())
        .merge(data_packs::routes())
        .merge(item_pack::routes())
        .merge(trash::routes())
        .merge(label_pdf::routes())
        .merge(auth::routes())
        .fallback(web::not_implemented)
        .method_not_allowed_fallback(web::not_implemented);
    let mut root = Router::new().route("/scanner", get(web::scanner))
        .route("/files/images/src/{filename}",get(media::original))
        .route("/files/images/src/thumb/{key}/{hash}",get(thumbnails::get));
    if app.frontend.is_some() {
        root = root.route("/health", get(health))
            .route("/image/{key}/{hash}",get(thumbnails::legacy_redirect))
            .fallback(web::frontend);
    } else {
        root = root.route("/", get(web::scanner)).merge(api.clone());
    }
    root.nest("/api", api)
        .layer(middleware::from_fn(move|req:Request,next:Next|guard_network(port,has_frontend,lan,req,next)))
        .with_state(app)
}

fn bad_input(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[tokio::main]
async fn main() {
    // Keep old Go installer's -quit and -background switches compatible.
    let args=Args::parse_from(std::env::args_os().map(|arg|{
        if arg=="-quit"{std::ffi::OsString::from("--quit")}
        else if arg=="-background"{std::ffi::OsString::from("--background")}
        else{arg}
    }));
    #[cfg(all(windows,feature="desktop"))]
    let maintenance=args.apply_update.is_some()||args.recover_update.is_some()||args.build_info.is_some()||args.update_handoff.is_some();
    #[cfg(all(windows,feature="desktop"))]
    if args.console||args.quit||maintenance{desktop::attach_console();}
    #[cfg(all(windows,feature="desktop"))]
    if !args.console&&!args.quit&&!maintenance{consolelog::enable();}
    #[cfg(all(windows,feature="desktop"))]
    let dialog=!args.console&&!args.quit&&!maintenance;
    if let Err(e)=run(args).await{
        eprintln!("HomeStore: {e}");
        #[cfg(all(windows,feature="desktop"))]
        if dialog{desktop::show_error(&e.to_string());}
        std::process::exit(1);
    }
}
async fn run(args:Args) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(path)=args.update_handoff{
        system::run_update_handoff(path).await?;return Ok(())
    }
    if let Some(path)=args.build_info{
        use std::io::Write;
        let mut file=fs::OpenOptions::new().write(true).create_new(true).open(path)?;
        let bytes=serde_json::to_vec(&json!({"version":env!("HOMESTORE_VERSION"),"commit":env!("HOMESTORE_COMMIT"),
            "target_schema_sqlite":crate::migrations::VERSION,"target_schema_postgres":crate::pg::SCHEMA_VERSION,
            "distribution":env!("HOMESTORE_DISTRIBUTION")}))?;
        file.write_all(&bytes)?;file.sync_all()?;
        return Ok(())
    }
    if let Some(root)=args.recover_update{
        let recovered=system::local_update_recover(root).await?;
        println!("Update recovered; previous program restored. Recovery files: {}",web::display_path(&recovered));
        return Ok(())
    }
    if let Some(root)=args.apply_update{
        let retained=system::local_update_apply(root,args.update_archive.expect("clap requires archive"),
            args.update_sha256.expect("clap requires checksum"),args.update_version.expect("clap requires version")).await?;
        println!("Update installed; start HomeStore normally. Previous version and backup receipt: {}",web::display_path(&retained));
        return Ok(())
    }
    let auto_update_allowed=args.config.is_none()&&args.db.is_none()&&args.owner.is_none()&&args.port.is_none()&&args.frontend.is_none();
    let config_path=args.config.clone().unwrap_or_else(web::default_config_path);
    #[cfg(all(windows,feature="desktop"))]
    if args.quit{return desktop::quit(&config_path).map_err(Into::into)}
    #[cfg(not(all(windows,feature="desktop")))]
    if args.quit||args.background{return Err(bad_input("Desktop feature is not enabled").into())}
    #[cfg(all(windows,feature="desktop"))]
    let _instance=match desktop::acquire(&config_path,args.background)?{Some(i)=>i,None=>return Ok(())};
    system::guard_running_installation()?;
    println!("Loading configuration: {}",web::display_path(&config_path));
    let mut setup_listener=None;
    #[cfg(all(windows,feature="desktop"))]
    let mut desktop_control=None;
    if args.db.is_none()&&args.owner.is_none()&&fs::symlink_metadata(&config_path).is_err_and(|e|e.kind()==io::ErrorKind::NotFound){
        let port=match args.port{Some(p) if p>0=>p,Some(_)=>return Err(bad_input("Port must be nonzero").into()),None=>system::configured_port(&config_path,None)?};
        let frontend=web::find_frontend(args.frontend.clone())?;
        let wizard=setup::Listener::bind(port).await?;
        setup_listener=Some(wizard.clone());
        #[cfg(all(windows,feature="desktop"))]
        {
            if let Some(parent)=config_path.parent().filter(|p|!p.as_os_str().is_empty()){fs::create_dir_all(parent)?;}
            let mut control=desktop::start(&config_path,port,args.background,args.console)?;
            tokio::select!{
                result=setup::serve(wizard,config_path.clone(),frontend,port)=>{if let Some(l)=result?{setup_listener=Some(l);}},
                _=&mut control.1=>return Ok(()),
                _=tokio::signal::ctrl_c(), if args.console=>return Ok(()),
            }
            desktop_control=Some(control);
        }
        #[cfg(not(all(windows,feature="desktop")))]
        tokio::select!{
            result=setup::serve(wizard,config_path.clone(),frontend,port)=>{if let Some(l)=result?{setup_listener=Some(l);}},
            _=tokio::signal::ctrl_c()=>return Ok(()),
        }
    }
    if setup_listener.is_some()&&!config_path.is_file(){return Err(bad_input("Initial setup did not save configuration").into())}
    let (mut config,new_config) = match fs::read(&config_path) {
        Ok(bytes) => (serde_json::from_slice::<Config>(&bytes)?,false),
        Err(e) if e.kind()==io::ErrorKind::NotFound && args.db.is_none() =>
            (Config{single_user_mode:true,admin_user_id:1,..Config::default()},true),
        Err(e) if e.kind()==io::ErrorKind::NotFound && args.db.is_some() && args.owner.is_some() =>
            (Config::default(),false),
        Err(e) => return Err(e.into()),
    };
    consolelog::set_colors(config.console_colors.unwrap_or(true));
    let port=if setup_listener.is_some(){system::configured_port(&config_path,config.listen.as_deref())?}else{match args.port {Some(p) if p>0=>p,Some(_)=>return Err(bad_input("Port must be nonzero").into()),None=>system::configured_port(&config_path,config.listen.as_deref())?}};
    let postgres=args.db.is_none()&&config.database.driver=="postgres";
    // Bind before creating a database, so a failed second startup does not
    // modify the destination. PostgreSQL never opens the configured SQLite file.
    let lan=system::lan_address(config.lan_ip.as_deref()).map_err(|_|bad_input("Invalid LAN IPv4 address"))?;
    let mut listener=match setup_listener{Some(l) if l.port()?==port=>l,_=>setup::Listener::bind_for(port,lan).await?};
    // Normal single-user mode is independent of the listener. The CLI
    // owner override remains a local-only diagnostic/development option.
    if lan.is_some()&&args.owner.is_some(){
        return Err(bad_input("Disable lan_ip before using the --owner override").into())
    }
    if let Some(ip)=lan{listener.enable_lan(ip,port).await?;}
    let sqlite=if postgres{None}else{
    let path=match args.db.as_ref(){
        Some(p)=>p.clone(),
        None if config.database.driver=="sqlite"=>config_path.parent().unwrap_or(FsPath::new(".")).join(&config.database.sqlite_path),
        None=>return Err(bad_input("Unknown database driver").into()),
    };
    if let Some(parent)=path.parent().filter(|p|!p.as_os_str().is_empty()){fs::create_dir_all(parent)?;}
    let mut db=open_db(&path)?;
    migrations::apply(&mut db)?;
    println!("SQLite schema ready");
    image_write::init(&db)?;
    if new_config{
        let count:i64=db.query_row("SELECT count(*) FROM \"user\"",[],|r|r.get(0))?;
        if count>0 && args.owner.is_none(){return Err(bad_input("Existing database has users but config.json is missing; restore config.json or explicitly supply --owner").into())}
        config.admin_user_id=if let Some(id)=args.owner{id}else{migrations::seed_local(&mut db)?};
    }else if config.single_user_mode && args.owner.is_none(){
        let n:i64=db.query_row("SELECT count(*) FROM \"user\"",[],|r|r.get(0))?;
        if n==0{
            let id=migrations::seed_local(&mut db)?;
            if config.admin_user_id!=id{return Err(bad_input("New database created; set admin_user_id to the new local user ID").into())}
        }
    }

        Some((db,path))
    };
    let owner=if let Some(id)=args.owner{
        if id<=0{return Err(bad_input("Invalid owner").into())}id
    }else if config.single_user_mode{
        if config.admin_user_id<=0{return Err(bad_input("Set admin_user_id or --owner").into())}config.admin_user_id
    }else{0};

    if let Some((db,_))=&sqlite{
    let exists: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM \"user\" WHERE id=?1 AND deleted_at IS NULL AND blocked_at IS NULL)", [owner], |r| r.get(0))?;
    if owner>0 && !exists { return Err(bad_input("Owner does not exist in this database").into()); }
    if lan.is_some()&&owner==0&&!system::password_ready(db,config.admin_user_id).map_err(|_|bad_input("Cannot verify administrator password"))?{
        return Err(bad_input("LAN requires an active administrator with a password").into())
    }
    // Fail early on an incompatible schema rather than silently creating tables.
    db.prepare(&format!("{ITEM} LIMIT 0"))?;
    db.prepare("SELECT code,item_id,store_id,label_list_id FROM code LIMIT 0")?;

    }else{
        config.database.postgres=pg::merge_profile(&config.database.postgres,&json!({}))
            .map_err(|_|bad_input("Invalid PostgreSQL connection profile"))?;
        pg::prepare(config.database.postgres.clone(),config.admin_user_id,owner,true).await
            .map_err(|e|bad_input(&match e{ApiError::Validation(_,s)=>s,_=>"PostgreSQL startup validation failed".into()}))?;
        println!("PostgreSQL 19 schema ready");
    }
    println!("HomeStore Rust: http://127.0.0.1:{} ({} read-write, {})",port,if postgres{"PostgreSQL"}else{"SQLite"},if owner>0{"single-user, no login"}else{"password login"});
    if new_config{
        use std::io::Write;
        if let Some(parent)=config_path.parent().filter(|p|!p.as_os_str().is_empty()){fs::create_dir_all(parent)?;}
        let data=serde_json::to_vec_pretty(&system::initial_config(&config,port))?;
        // Publish only a fully written file, do not overwrite existing config.
        let temp=config_path.with_extension(format!("json.{}.tmp",std::process::id()));
        let mut file=fs::OpenOptions::new().create_new(true).write(true).open(&temp)?;
        file.write_all(&data)?;file.sync_all()?;drop(file);
        let result=fs::hard_link(&temp,&config_path);let _=fs::remove_file(&temp);result?;
        println!("Created config: {}",web::display_path(&config_path));
    }

    let frontend = web::find_frontend(args.frontend)?;
    if let Some(path) = &frontend { println!("Nuxt frontend: {}", web::display_path(path)); }
    else { warnln!("Nuxt not built; using external scanner.html if available"); }
    let mut remote_images=None;
    let image_root = if config.images.kind=="local" {
        let path=config_path.parent().unwrap_or(FsPath::new(".")).join(config.images.path);
        fs::create_dir_all(&path)?;
        Some(path.canonicalize()?)
    } else if config.images.kind=="s3" {
        let profile=system::selected_s3(&json!(config.s3),&config.images.s3_id)
            .map_err(|_|bad_input("Invalid image storage S3 profile"))?;
        let cache=config_path.parent().unwrap_or(FsPath::new(".")).join("data/s3-image-cache");
        fs::create_dir_all(&cache)?;
        remote_images=Some((profile,cache.canonicalize()?));
        None
    }else{return Err(bad_input("Unknown image storage type").into())};

    if let Some(ip)=lan{
        if frontend.is_none(){return Err(bad_input("LAN requires the built frontend").into())}
        if ip.is_unspecified(){
            println!("HomeStore LAN: all IPv4 interfaces (unencrypted HTTP; restrict access with firewall)");
            for addr in system::network_addresses(){println!("HomeStore LAN: http://{addr}:{port}/");}
        }else{println!("HomeStore LAN: http://{ip}:{port}/ (unencrypted HTTP; trusted local network only)");}
        if owner>0{warnln!("LAN single-user mode: any device able to reach the server has full access without a password.");}
    }
    let router=if let Some((db,path))=sqlite{
        let app=App{db:Arc::new(Mutex::new(db)),owner,port,frontend,image_root,request_token:None,login_limit:Default::default()};
        let mut runtime=system::Runtime::new(&config_path,&path,config.admin_user_id,owner,port,app.image_root.clone())?;
        if let Some((profile,cache))=remote_images{runtime.set_remote_images(profile,cache);}
        runtime.set_lan(lan);
        router_network(app,lan).layer(axum::Extension(runtime))
    }else{
        let mut runtime=system::Runtime::new_postgres(&config_path,config.database.postgres.clone(),config.admin_user_id,owner,port,image_root)?;
        if let Some((profile,cache))=remote_images{runtime.set_remote_images(profile,cache);}
        runtime.set_lan(lan);
        pg::http::production(config.database.postgres,owner,config.admin_user_id,runtime,frontend,port)
    };
    if config_path.is_file(){system::migrate_update_config(&config_path);}
    system::enable_update_controller(&config_path,port,args.console,auto_update_allowed);
    if auto_update_allowed{system::start_update_schedule(&config_path);}
    #[cfg(all(windows,feature="desktop"))]
    {
        // Console mode has only the hidden control window. It does not create
        // a tray icon, log window or launch a browser on startup.
        let (_control,stop)=match desktop_control{Some(c)=>{c.0.set_port(port);c},None=>desktop::start(&config_path,port,args.background,args.console)?};
        let console=args.console;
        axum::serve(listener,router.into_make_service_with_connect_info::<setup::PeerAddr>()).with_graceful_shutdown(async move{
            if console{tokio::select!{_ = stop => {}, _ = tokio::signal::ctrl_c() => {}, _ = system::update_shutdown() => {}}}
            else{tokio::select!{_ = stop => {}, _ = system::update_shutdown() => {}}}
        }).await?;
        println!("HomeStore stopped");
    }
    #[cfg(not(all(windows,feature="desktop")))]
    axum::serve(listener,router.into_make_service_with_connect_info::<setup::PeerAddr>()).with_graceful_shutdown(async { tokio::select!{_ = tokio::signal::ctrl_c()=>{},_ = system::update_shutdown()=>{}} }).await?;
    Ok(())
}

#[cfg(test)]
#[path = "tests/mod.rs"]
mod tests;

