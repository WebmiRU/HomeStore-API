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

use axum::{
    extract::{Path, Query, Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
    Json, Router,
};
use clap::Parser;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path as FsPath, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Parser)]
#[command(about = "HomeStore Rust")]
struct Args {
    #[arg(long, default_value = "config.json")]
    config: PathBuf,
    #[arg(long)]
    db: Option<PathBuf>,
    #[arg(long)]
    owner: Option<i64>,
    #[arg(long, default_value_t = 8082)]
    port: u16,
    #[arg(long)]
    frontend: Option<PathBuf>,
    /// Legacy flag; writes are now enabled by default.
    #[arg(long, conflicts_with = "read_only")]
    write: bool,
    /// Open the database without allowing mutations.
    #[arg(long)]
    read_only: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Config {
    single_user_mode: bool,
    admin_user_id: i64,
    database: Database,
    images: ImageConfig,
}

#[derive(Deserialize)]
#[serde(default)]
struct Database {
    driver: String,
    sqlite_path: PathBuf,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            driver: "sqlite".into(),
            sqlite_path: "data/database.sqlite".into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default)]
struct ImageConfig { #[serde(rename="type")] kind: String, path: PathBuf }
impl Default for ImageConfig {
    fn default() -> Self { Self { kind:"local".into(),path:"data/files".into() } }
}

#[derive(Clone)]
struct App {
    db: Arc<Mutex<Connection>>,
    owner: i64,
    port: u16,
    frontend: Option<PathBuf>,
    image_root: Option<PathBuf>,
    writable: bool,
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
    RateLimited,
    Missing,
    NotImplemented,
    ReadOnly,
    Internal,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let Self::NormPrompt(rows)=&self {
            return (StatusCode::UNPROCESSABLE_ENTITY,Json(json!({"message":"Выберите способ изменения нормы","errors":{"partial_norms":["Выберите способ изменения нормы"],"partial_norms_rows":rows}}))).into_response();
        }
        if let Self::Validation(field,message)=&self {
            return (StatusCode::UNPROCESSABLE_ENTITY,Json(json!({"message":message,"errors":{(field):[message]}}))).into_response();
        }
        let (status, error) = match self {
            Self::Validation(_,_) | Self::NormPrompt(_) => unreachable!(),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "Необходима авторизация"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "Forbidden"),
            Self::RateLimited => (StatusCode::TOO_MANY_REQUESTS, "Too Many Attempts."),
            Self::Bad(s) => (StatusCode::BAD_REQUEST, s),
            Self::Missing => (StatusCode::NOT_FOUND, "Not found"),
            Self::ReadOnly => (StatusCode::FORBIDDEN, "База открыта только для чтения. Перезапустите HomeStore без --read-only."),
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

fn open_db(path: &FsPath, writable: bool) -> rusqlite::Result<Connection> {
    let c = Connection::open_with_flags(path, if writable {OpenFlags::SQLITE_OPEN_READ_WRITE} else {OpenFlags::SQLITE_OPEN_READ_ONLY})?;
    c.busy_timeout(Duration::from_secs(3))?;
    c.execute_batch("PRAGMA foreign_keys=ON;")?;
    if !writable {c.execute_batch("PRAGMA query_only=ON;")?;}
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
    let mut stmt = c.prepare_cached(
        r#"SELECT c.code,c.user_id,c.item_id,c.store_id,c.label_list_id,
        CAST((SELECT max(o.created_at) FROM stock_operation_item r JOIN stock_operation o ON o.id=r.operation_id
          WHERE r.item_id=c.item_id AND o.direction='replenish' AND o.reversed_at IS NULL) AS TEXT)
        FROM code c
        LEFT JOIN item i ON i.id=c.item_id
        LEFT JOIN store s ON s.id=c.store_id
        WHERE c.code IN (?2,?3,?4)
        AND ((i.user_id=?1 AND i.deleted_at IS NULL)
          OR (s.user_id=?1 AND s.deleted_at IS NULL)
          OR (c.item_id IS NULL AND c.store_id IS NULL AND c.user_id=?1))
        ORDER BY CASE WHEN c.user_id=?1 THEN 0 ELSE 1 END,c.id DESC"#,
    )?;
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
            let mut p=payload(c,owner,"store",id)?;
            p["images"]=json!(media::images(c,owner,"store",id)?);
            return Ok(json!({"data":{"code":matched,"user_id":user,"type":"store","payload":p}}));
        }
        if let Some(id) = item {
            if seen.insert(id) {
                let mut p=payload(c,owner,"item",id)?;
                p["images"]=json!(media::images(c,owner,"item",id)?);
                p["partial"]=json!(properties::partial(c,owner,id,p["quantity"].as_i64().unwrap_or(1))?);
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
    let total: i64 = c.query_row(&format!("SELECT count(*) FROM item i WHERE i.user_id=?1 AND i.deleted_at IS NULL{where_clause}"), params![owner,category,vendor,store], |r| r.get(0))?;
    let mut stmt = c.prepare(&format!("{ITEM}{where_clause} ORDER BY i.id DESC LIMIT ?5 OFFSET ?6"))?;
    let offset = i64::from(page - 1) * i64::from(limit);
    let rows = stmt.query_map(params![owner,category,vendor,store,limit,offset], |r| r.get::<_,String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(catalog::item_resource(c, owner, parse_json(row?)?)?);
    }
    Ok(catalog::pagination(out, page, limit, total))
}

fn search(c: &Connection, owner: i64, query: &str) -> ApiResult {
    let q = query.trim().to_lowercase();
    if q.chars().count() > 1000 { return Err(ApiError::Bad("Query too long")); }
    let words=q.split(|c:char|!c.is_alphanumeric()).filter(|w|!w.is_empty()).collect::<Vec<_>>();
    if words.is_empty() { return Ok(json!({"data":[]})); }
    let mut hits: Vec<(&str, i64, f64, f64)> = Vec::new();
    for kind in ["item","store"] {
        let sql=format!("SELECT id,title FROM {kind} WHERE user_id=?1 AND deleted_at IS NULL");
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
        let mut p=payload(c,owner,kind,id)?;
        p["images"]=json!(media::images(c,owner,kind,id)?);
        p["rights"]=json!(["view"]);p["is_owner"]=json!(true);p["can_edit"]=json!(false);p["can_delete"]=json!(false);
        let sql=format!("SELECT code FROM code WHERE {kind}_id=?1 ORDER BY sort,id LIMIT 1");
        p["code"]=json!(c.query_row(&sql,[id],|r|r.get::<_,String>(0)).optional()?);
        out.push(json!({"type":kind,"rank":rank,"sim":sim,"payload":p}));
    }
    Ok(json!({"data":out}))
}

async fn code_api(auth::Scoped(app): auth::Scoped, Query(q): Query<Search>) -> Result<Json<Value>, ApiError> {
    let writable=app.writable;
    app.read(move |c, owner| {let mut r=lookup(c,owner,&q.q)?;if writable {if r["data"]["payload"].is_object(){r["data"]["payload"]["rights"]=json!(["view","edit","delete"]);r["data"]["payload"]["can_edit"]=json!(true);r["data"]["payload"]["can_delete"]=json!(true);}if let Some(rows)=r["matches"].as_array_mut(){for v in rows{v["payload"]["rights"]=json!(["view","edit","delete"]);v["payload"]["can_edit"]=json!(true);v["payload"]["can_delete"]=json!(true);}}}Ok(r)}).await
}
async fn detail_api(auth::Scoped(app): auth::Scoped, Path(id): Path<i64>) -> Result<Json<Value>, ApiError> {
    let writable=app.writable;
    app.read(move |c, owner| {let mut r=item_detail(c, owner, id)?;item_write::capability(c,owner,&mut r["data"],writable)?;Ok(r)}).await
}
async fn list_api(auth::Scoped(app): auth::Scoped, Query(q): Query<Page>) -> Result<Json<Value>, ApiError> {
    let writable=app.writable;
    app.read(move |c, owner| {let mut r=items(c, owner, q.page.unwrap_or(1).max(1), q.per_page.unwrap_or(10).clamp(1,100), (q.category_id,q.vendor_id,q.store_id))?;if let Some(rows)=r["data"].as_array_mut(){for v in rows{item_write::capability(c,owner,v,writable)?;}}Ok(r)}).await
}
async fn search_api(auth::Scoped(app): auth::Scoped, Query(q): Query<Search>) -> Result<Json<Value>, ApiError> {
    let writable=app.writable;
    app.read(move |c, owner| {let mut r=search(c,owner,&q.q)?; if writable {if let Some(rows)=r["data"].as_array_mut(){for v in rows {v["payload"]["rights"]=json!(["view","edit","delete"]);v["payload"]["can_edit"]=json!(true);v["payload"]["can_delete"]=json!(true);}}}Ok(r)}).await
}
async fn health(State(a): State<App>) -> Json<Value> {
    Json(json!({"status":"ok","version":"0.1.0","backend":"rust","read_only":!a.writable}))
}

// No remote access, CORS or browser cross-origin embedding for this prototype.
async fn local_only(State(app): State<App>, req: Request, next: Next) -> Response {
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if host != format!("127.0.0.1:{}", app.port) && host != format!("localhost:{}", app.port) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(site) = req.headers().get("sec-fetch-site") {
        // A link opened from another website is a normal top-level navigation.
        // Allow only the static entry documents, never cross-origin API calls.
        let entry_navigation = req.method() == axum::http::Method::GET
            && matches!(req.uri().path(), "/" | "/scanner")
            && req.headers().get("sec-fetch-mode").is_some_and(|v| v == "navigate")
            && req.headers().get("sec-fetch-dest").is_some_and(|v| v == "document")
            && !req.headers().contains_key(header::ORIGIN);
        if site != "same-origin" && site != "none" && !entry_navigation {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    if req.headers().contains_key(header::ORIGIN) {
        let origin = req.headers()[header::ORIGIN].to_str().unwrap_or("");
        if origin != format!("http://{host}") { return StatusCode::FORBIDDEN.into_response(); }
    }
    let mut response = next.run(req).await;
    response.headers_mut().insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response.headers_mut().insert(header::X_FRAME_OPTIONS, "DENY".parse().unwrap());
    response
}

fn router(app: App) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/code/search", get(code_api))
        .route("/item", get(list_api).post(item_write::create))
        .route("/item/{id}", get(detail_api).put(item_write::update).delete(item_write::remove))
        .route("/search", get(search_api))
        .route("/operation", axum::routing::post(operations::apply))
        .route("/operation/correction", axum::routing::post(operations::correct))
        .route("/stock-operation/{id}/reverse", axum::routing::post(operations::reverse))
        .merge(catalog::routes())
        .merge(journal::routes())
        .merge(contents::routes())
        .merge(auth::routes())
        .fallback(web::not_implemented)
        .method_not_allowed_fallback(web::not_implemented);
    let mut root = Router::new().route("/scanner", get(|| async { Html(include_str!("scanner.html")) }))
        .route("/files/images/src/{filename}",get(media::original));
    if app.frontend.is_some() {
        root = root.route("/health", get(health)).fallback(web::frontend);
    } else {
        root = root.route("/", get(|| async { Html(include_str!("scanner.html")) })).merge(api.clone());
    }
    root.nest("/api", api)
        .layer(middleware::from_fn_with_state(app.clone(), local_only))
        .with_state(app)
}

fn bad_input(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let config: Config = match fs::read(&args.config) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound && args.db.is_some() && args.owner.is_some() => Config::default(),
        Err(e) => return Err(e.into()),
    };
    let owner = if let Some(id)=args.owner {
        if id<=0 {return Err(bad_input("Invalid owner").into())}
        id
    } else if config.single_user_mode {
        if config.admin_user_id<=0 {return Err(bad_input("Set admin_user_id or --owner").into())}
        config.admin_user_id
    } else {0};
    let path = match args.db {
        Some(p) => p,
        None if config.database.driver == "sqlite" => args.config.parent().unwrap_or(FsPath::new(".")).join(config.database.sqlite_path),
        None => return Err(bad_input("SQLite only; specify --db with a SQLite copy").into()),
    };
    let db = open_db(&path, !args.read_only)?;
    let exists: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM \"user\" WHERE id=?1 AND deleted_at IS NULL)", [owner], |r| r.get(0))?;
    if owner>0 && !exists { return Err(bad_input("Owner does not exist in this database").into()); }
    // Fail early on an incompatible schema rather than silently creating tables.
    db.prepare(&format!("{ITEM} LIMIT 0"))?;
    db.prepare("SELECT code,item_id,store_id,label_list_id FROM code LIMIT 0")?;
    if args.port == 0 { return Err(bad_input("Port must be nonzero").into()); }
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", args.port)).await?;
    println!("HomeStore Rust: http://127.0.0.1:{} (SQLite {}, {})", args.port, if !args.read_only {"read-write"}else{"read-only"},if owner>0{"local single-user"}else{"password login"});
    let frontend = web::find_frontend(args.frontend)?;
    if let Some(path) = &frontend { println!("Nuxt frontend: {}", path.display()); }
    else { println!("Nuxt not built; using built-in scanner"); }
    let image_root = if config.images.kind=="local" {
        args.config.parent().unwrap_or(FsPath::new(".")).join(config.images.path).canonicalize().ok()
    } else { None };
    let app = App { db: Arc::new(Mutex::new(db)), owner, port: args.port, frontend, image_root, writable:!args.read_only, request_token:None, login_limit:Default::default() };
    axum::serve(listener, router(app)).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(crate) fn fixture() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(r#"
        CREATE TABLE item(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,title_print TEXT,store_id INTEGER,category_id INTEGER,vendor_id INTEGER,quantity INTEGER,release_code_on_writeoff INTEGER DEFAULT 0,partial_writeoff INTEGER DEFAULT 0,created_at TEXT,updated_at TEXT,deleted_at TEXT);
        CREATE TABLE store(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,title_print TEXT,parent_id INTEGER,warehouse_id INTEGER,warehouse_root_id INTEGER,created_at TEXT,updated_at TEXT,deleted_at TEXT);
        CREATE TABLE category(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,parent_id INTEGER,created_at TEXT,updated_at TEXT,deleted_at TEXT);
        CREATE TABLE vendor(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,description TEXT,logo_id INTEGER,created_at TEXT,updated_at TEXT,deleted_at TEXT);
        CREATE TABLE warehouse(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,created_at TEXT,updated_at TEXT,deleted_at TEXT);
        CREATE TABLE "user"(id INTEGER PRIMARY KEY,name TEXT,email TEXT,password TEXT,created_at TEXT,updated_at TEXT,deleted_at TEXT);
        INSERT INTO "user"(id,name,email,password) VALUES(1,'Test','test@example.test','$2y$04$R7tl8Bm0T7a9qz18QX3OWOXFrM1bR37SAF2pAmL4ZZSksFrk.Tfk2'),(2,'Other','other@example.test',NULL);
        CREATE TABLE user_token(id INTEGER PRIMARY KEY,user_id INTEGER,name TEXT,token TEXT UNIQUE,expires_at TEXT,revoked_at TEXT,created_at TEXT,updated_at TEXT);
        CREATE TABLE audit_log(id INTEGER PRIMARY KEY,actor_id INTEGER,owner_id INTEGER,target_user_id INTEGER,unit_id INTEGER,vendor_id INTEGER,property_group_id INTEGER,item_id INTEGER,category_id INTEGER,dictionary_id INTEGER,warehouse_id INTEGER,store_id INTEGER,property_id INTEGER,dictionary_value_id INTEGER,action TEXT,payload TEXT,client_ip TEXT,user_agent TEXT,created_at TEXT);
        CREATE TABLE code(id INTEGER PRIMARY KEY,code TEXT,user_id INTEGER,item_id INTEGER,store_id INTEGER,label_list_id INTEGER,sort INTEGER DEFAULT 0,created_at TEXT,updated_at TEXT);
        CREATE TABLE image(id INTEGER PRIMARY KEY,path TEXT,sha256 TEXT,mime TEXT,width INTEGER,height INTEGER,original_name TEXT,size INTEGER,created_at TEXT);
        CREATE TABLE image_m2m_item(id INTEGER PRIMARY KEY,image_id INTEGER,item_id INTEGER,alt TEXT,weight INTEGER);
        CREATE TABLE image_m2m_store(id INTEGER PRIMARY KEY,image_id INTEGER,store_id INTEGER,alt TEXT,weight INTEGER);
        CREATE TABLE image_m2m_category(id INTEGER PRIMARY KEY,image_id INTEGER,category_id INTEGER,alt TEXT,weight INTEGER);
        CREATE TABLE image_m2m_warehouse(id INTEGER PRIMARY KEY,image_id INTEGER,warehouse_id INTEGER,alt TEXT,weight INTEGER);
        CREATE TABLE unit(id INTEGER PRIMARY KEY,user_id INTEGER,title_short TEXT,title_full TEXT,created_at TEXT,updated_at TEXT,deleted_at TEXT);
        CREATE TABLE property_group(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,created_at TEXT,updated_at TEXT,deleted_at TEXT);
        CREATE TABLE dictionary(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,created_at TEXT,updated_at TEXT,deleted_at TEXT);
        CREATE TABLE dictionary_value(id INTEGER PRIMARY KEY,dictionary_id INTEGER,title TEXT,created_at TEXT,updated_at TEXT,deleted_at TEXT);
        CREATE TABLE property(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,type TEXT,group_id INTEGER,unit_id INTEGER,dictionary_id INTEGER,created_at TEXT,updated_at TEXT,deleted_at TEXT);
        CREATE TABLE item_property(id INTEGER PRIMARY KEY,item_id INTEGER,property_id INTEGER,value TEXT,dictionary_value_id INTEGER,sort INTEGER DEFAULT 0,created_at TEXT,updated_at TEXT);
        CREATE TABLE item_partial_property(item_id INTEGER,property_id INTEGER,step REAL,is_full_reason INTEGER,sort INTEGER,created_at TEXT,updated_at TEXT,UNIQUE(item_id,property_id));
        CREATE TABLE item_partial_remaining(item_id INTEGER,property_id INTEGER,remaining REAL,created_at TEXT,updated_at TEXT,UNIQUE(item_id,property_id));
        CREATE TABLE stock_operation(id INTEGER PRIMARY KEY,user_id INTEGER,direction TEXT,comment TEXT,created_at TEXT,updated_at TEXT,reversed_at TEXT,reversed_operation_id INTEGER);
        CREATE TABLE stock_operation_item(id INTEGER PRIMARY KEY,operation_id INTEGER,item_id INTEGER,owner_id INTEGER,item_title TEXT,quantity INTEGER,before INTEGER,after INTEGER,released_code_id INTEGER,property_id INTEGER,property_title TEXT,amount REAL,property_before REAL,property_after REAL,created_at TEXT,updated_at TEXT,source_row_id INTEGER,reversed_quantity INTEGER NOT NULL DEFAULT 0,reversed_amount REAL NOT NULL DEFAULT 0);
        CREATE TABLE option(user_id INTEGER,menu_order TEXT,menu_hidden TEXT,locale TEXT,link_click TEXT,theme TEXT,accent TEXT);
        CREATE TABLE label_list(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,deleted_at TEXT);
        INSERT INTO store(id,user_id,title) VALUES(1,1,'Полка');
        INSERT INTO property(id,user_id,title,type) VALUES(1,1,'Объём','float');
        INSERT INTO item_property(id,item_id,property_id,value) VALUES(1,1,1,'10');
        INSERT INTO item_partial_property(item_id,property_id,step,is_full_reason,sort) VALUES(1,1,1.0,1,0);
        INSERT INTO item_partial_remaining(item_id,property_id,remaining) VALUES(1,1,3.0);
        INSERT INTO stock_operation(id,direction,created_at) VALUES(1,'replenish','2026-01-01');
        INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after) VALUES(1,1,1,'Болт М6',12,0,12);
        INSERT INTO item(id,user_id,title,store_id,quantity,deleted_at) VALUES
          (1,1,'Болт М6',1,12,NULL),(2,1,'Гайка',1,5,NULL),
          (3,2,'Private',NULL,2,NULL),(4,1,'Deleted',NULL,1,'2026-01-01');
        INSERT INTO code(id,code,user_id,item_id,store_id) VALUES
          (1,'0123456789012',1,1,NULL),(2,'0123456789012',1,1,NULL),
          (3,'duplicate',1,1,NULL),(4,'duplicate',1,2,NULL),
          (5,'private00',2,3,NULL),(6,'deleted00',1,4,NULL),
          (7,'abcdef12-3456-7890-abcd-ef1234567890',1,1,NULL),
          (8,'store000',1,NULL,1),(9,'blank000',1,NULL,NULL);
        "#).unwrap();
        c
    }
    #[test]
    fn scan_preserves_zeros_and_deduplicates() {
        let c=fixture();
        let result=lookup(&c,1," 0123456789012\r\n").unwrap();
        assert_eq!(result["data"]["payload"]["id"],1);
        assert_eq!(result["data"]["payload"]["quantity"],12);
        assert_eq!(result["data"]["payload"]["store_title"],"Полка");
        assert_eq!(result["data"]["payload"]["partial"][0]["total"],113.0);
    }
    #[test]
    fn ambiguity_uuid_storage_and_blank() {
        let c=fixture();
        assert_eq!(lookup(&c,1,"duplicate").unwrap()["matches"].as_array().unwrap().len(),2);
        assert_eq!(lookup(&c,1,"duplicate").unwrap()["matches"][0]["payload"]["id"],1);
        assert_eq!(lookup(&c,1,"ABCDEF1234567890ABCDEF1234567890").unwrap()["data"]["payload"]["id"],1);
        assert_eq!(lookup(&c,1,"store000").unwrap()["data"]["type"],"store");
        assert_eq!(lookup(&c,1,"blank000").unwrap()["blank"],true);
    }
    #[test]
    fn missing_deleted_private_and_injection() {
        let c=fixture();
        for code in ["private00","deleted00","unknown00","' OR 1=1 --"] {
            assert!(matches!(lookup(&c,1,code),Err(ApiError::Missing)));
        }
        assert!(matches!(lookup(&c,1,"123"),Err(ApiError::Bad(_))));
        assert!(matches!(item_detail(&c,1,3),Err(ApiError::Missing)));
    }
    #[tokio::test]
    async fn http_contract_and_readonly() {
        use tower::ServiceExt;
        use axum::{body::{Body,to_bytes},http::Request};
        let app=router(App{db:Arc::new(Mutex::new(fixture())),owner:1,port:8082,frontend:None,image_root:None,writable:false,request_token:None,login_limit:Default::default()});
        for (method,path,status) in [
            ("GET","/api/code/search?q=0123456789012",200),
            ("GET","/api/system/session",200),
            ("GET","/api/store/all",200),
            ("GET","/api/item/1",200),
            ("GET","/api/category/all",200),
            ("GET","/api/property/all",200),
            ("GET","/api/unknown",501),
            ("POST","/api/operation",415),
            ("PUT","/api/item/1",415),
            ("GET","/scanner",200),
        ] {
            let r=app.clone().oneshot(Request::builder().method(method).uri(path).header("host","127.0.0.1:8082").body(Body::empty()).unwrap()).await.unwrap();
            assert_eq!(r.status().as_u16(),status,"{method} {path}");
            if path=="/api/code/search?q=0123456789012"{
                let b=to_bytes(r.into_body(),1024*1024).await.unwrap();
                let v:Value=serde_json::from_slice(&b).unwrap();
                assert_eq!(v["data"]["payload"]["id"],1);
            }
        }
        let r=app.oneshot(Request::builder().uri("/api/item/1").header("host","evil.example").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(r.status(),StatusCode::FORBIDDEN);
    }
    #[tokio::test]
    async fn external_link_navigation_but_not_cross_origin_api() {
        use tower::ServiceExt;
        use axum::{body::Body,http::Request};
        let app=router(App{db:Arc::new(Mutex::new(fixture())),owner:1,port:8082,frontend:None,image_root:None,writable:false,request_token:None,login_limit:Default::default()});
        for (method,path,mode,dest,status) in [
            ("GET","/","navigate","document",200),
            ("GET","/scanner","navigate","document",200),
            ("GET","/","no-cors","iframe",403),
            ("GET","/api/item/1","navigate","document",403),
            ("GET","/api/item/1","cors","empty",403),
            ("POST","/","navigate","document",403),
            ("GET","/files/images/src/example.png","no-cors","image",403),
        ] {
            let r=app.clone().oneshot(Request::builder().method(method).uri(path)
                .header("host","127.0.0.1:8082").header("sec-fetch-site","cross-site")
                .header("sec-fetch-mode",mode).header("sec-fetch-dest",dest)
                .body(Body::empty()).unwrap()).await.unwrap();
            assert_eq!(r.status().as_u16(),status,"{method} {path} {mode} {dest}");
        }
        let r=app.oneshot(Request::builder().uri("/")
            .header("host","127.0.0.1:8082").header("sec-fetch-site","cross-site")
            .header("sec-fetch-mode","navigate").header("sec-fetch-dest","document")
            .header("origin","https://example.com").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(r.status(),StatusCode::FORBIDDEN);
    }
    #[tokio::test]
    async fn http_item_lifecycle_and_readonly_guard() {
        use tower::ServiceExt;
        use axum::{body::{Body,to_bytes},http::Request};
        let db=Arc::new(Mutex::new(fixture()));
        let mut state=App{db:db.clone(),owner:1,port:8082,frontend:None,image_root:None,writable:false,request_token:None,login_limit:Default::default()};
        async fn request(app:&Router,method:&str,path:&str,body:Value)->(u16,Value){
            let response=app.clone().oneshot(Request::builder().method(method).uri(path)
                .header("host","127.0.0.1:8082").header("content-type","application/json")
                .body(Body::from(body.to_string())).unwrap()).await.unwrap();
            let status=response.status().as_u16();
            let bytes=to_bytes(response.into_body(),1024*1024).await.unwrap();
            (status,serde_json::from_slice(&bytes).unwrap_or(Value::Null))
        }
        let input=json!({"title":"Тестовый товар","quantity":3,"codes":["http-test-001"],"properties":[],"partial_properties":[],"images":[]});
        let (status,v)=request(&router(state.clone()),"POST","/api/item",input.clone()).await;
        assert_eq!(status,403);assert!(v["message"].as_str().unwrap().contains("--read-only"));
        state.writable=true;
        let app=router(state.clone());
        let(status,v)=request(&app,"POST","/api/item",input).await;
        assert_eq!(status,201,"{v}");
        let id=v["data"]["payload"]["id"].as_i64().unwrap();
        let path=format!("/api/item/{id}");
        let(status,v)=request(&app,"GET",&path,Value::Null).await;
        assert_eq!(status,200);assert_eq!(v["data"]["can_edit"],true);assert_eq!(v["data"]["can_delete"],true);
        let(status,v)=request(&app,"PUT",&path,json!({"title":"Изменённый товар","quantity":5})).await;
        assert_eq!(status,200,"{v}");assert_eq!(v["data"]["payload"]["quantity"],5);
        let(status,v)=request(&app,"GET","/api/code/search?q=http-test-001",Value::Null).await;
        assert_eq!(status,200);assert_eq!(v["data"]["payload"]["title"],"Изменённый товар");
        state.owner=2;
        let(status,_)=request(&router(state),"DELETE",&path,Value::Null).await;
        assert_eq!(status,404);
        let(status,_)=request(&app,"DELETE",&path,Value::Null).await;
        assert_eq!(status,204);
        let(status,_)=request(&app,"GET",&path,Value::Null).await;
        assert_eq!(status,404);
        let(status,_)=request(&app,"GET","/api/code/search?q=http-test-001",Value::Null).await;
        assert_eq!(status,404);
    }
    #[test]
    fn cli_write_is_default() {
        assert!(!Args::try_parse_from(["homestore"]).unwrap().read_only);
        assert!(Args::try_parse_from(["homestore","--read-only"]).unwrap().read_only);
        assert!(!Args::try_parse_from(["homestore","--write"]).unwrap().read_only);
        assert!(Args::try_parse_from(["homestore","--write","--read-only"]).is_err());
    }
    #[test]
    fn detail_list_and_cyrillic_search() {
        let c=fixture();
        assert_eq!(item_detail(&c,1,1).unwrap()["data"]["codes"].as_array().unwrap().len(),4);
        assert_eq!(items(&c,1,1,1,(None,None,None)).unwrap()["meta"]["total"],2);
        assert_eq!(search(&c,1,"БОЛТ").unwrap()["data"][0]["payload"]["id"],1);
        assert_eq!(search(&c,1,"ПОЛКА").unwrap()["data"][0]["type"],"store");
    }
}
