//! Native PostgreSQL HTTP router. It deliberately has no SQLite fallback.
use super::{config,tls,require_version,Driver,Result,native,session,catalog_pg,journal};
use crate::{ApiError,auth,item_write,operations};
#[path="pg_inventory.rs"] mod inventory_pg;
use axum::{Router,Json,extract::{State,Path,Query,Multipart,DefaultBodyLimit},http::{HeaderMap,StatusCode,header},response::{Response,IntoResponse},routing::{get,post}};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{sync::{Arc,Mutex},time::Duration};
use tokio::sync::{Semaphore,OwnedSemaphorePermit};
use tokio_postgres::{Client,Transaction};
#[derive(Clone)]
struct PgState{profile:Arc<Value>,owner:i64,admin:i64,limit:Arc<Mutex<auth::LoginLimit>>,connections:Arc<Semaphore>,storage:Option<crate::media::ImageStore>,runtime:Option<crate::system::Runtime>}
struct Connection{client:Client,_driver:Driver,_permit:OwnedSemaphorePermit}
impl PgState{
    async fn connect(&self)->Result<Connection>{
        let permit=tokio::time::timeout(Duration::from_secs(8),self.connections.clone().acquire_owned()).await.map_err(|_|ApiError::RateLimited)?.map_err(|_|ApiError::Internal)?;
        let mut c=config(&self.profile)?;
        c.application_name("HomeStore PostgreSQL").options("-c default_transaction_read_only=off -c statement_timeout=30000 -c lock_timeout=5000 -c timezone=UTC -c search_path=pg_catalog,public");
        let tls=tokio::task::spawn_blocking(tls).await.map_err(|_|ApiError::Internal)??;
        let(client,driver)=tokio::time::timeout(Duration::from_secs(12),c.connect(tls)).await.map_err(|_|ApiError::Internal)?.map_err(|_|ApiError::Internal)?;
        let driver=Driver(tokio::spawn(async move{let _=driver.await;}));
        require_version(&client).await?;
        Ok(Connection{client,_driver:driver,_permit:permit})
    }
    async fn scoped(&self,h:&HeaderMap)->Result<(Connection,i64,Option<String>)>{
        self.scoped_impl(h,false).await
    }
    async fn scoped_impl(&self,h:&HeaderMap,media:bool)->Result<(Connection,i64,Option<String>)>{
        let mut c=self.connect().await?;
        let (id,token)=if self.owner>0{(self.owner,None)}else{
            let t=auth::token(h,media).ok_or(ApiError::Unauthorized)?;
            let id=session::authenticated(&c.client,&t).await?;(id,Some(t))
        };
        // Even single-user mode must have an active user.
        let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;
        session::check_actor(&tx,id,token.as_deref()).await?;
        tx.commit().await.map_err(|_|ApiError::Internal)?;
        Ok((c,id,token))
    }
}
async fn read<'a>(c:&'a mut Client,id:i64,t:Option<&str>)->Result<Transaction<'a>>{
    let tx=c.build_transaction().isolation_level(tokio_postgres::IsolationLevel::RepeatableRead).start().await.map_err(|_|ApiError::Internal)?;
    session::check_actor(&tx,id,t).await?;Ok(tx)
}
#[derive(Deserialize)]struct Credentials{email:String,password:String}
async fn login(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Credentials>)->Result<Response>{
    if s.owner>0{return Err(ApiError::Forbidden)}
    if !s.limit.lock().map_err(|_|ApiError::Internal)?.allow(){return Err(ApiError::RateLimited)}
    let mut c=s.connect().await?;
    let v=session::issue(&mut c.client,&v.email,&v.password,&auth::agent(&h)).await?;
    let t=v["token"].as_str().ok_or(ApiError::Internal)?;
    let cookie=format!("homestore_rust_media={t}; HttpOnly; SameSite=Strict; Path=/files/images/src/; Max-Age=604800");
    Ok(([(header::SET_COOKIE,cookie)],Json(v)).into_response())
}
async fn logout(State(s):State<PgState>,h:HeaderMap)->Result<Response>{
    let(mut c,id,t)=s.scoped(&h).await?;let t=t.ok_or(ApiError::Unauthorized)?;
    session::logout(&mut c.client,id,&t,&auth::agent(&h)).await?;
    Ok((StatusCode::NO_CONTENT,[(header::SET_COOKIE,"homestore_rust_media=; HttpOnly; SameSite=Strict; Path=/files/images/src/; Max-Age=0")]).into_response())
}
async fn health(State(s):State<PgState>)->Result<Json<Value>>{
    let _c=s.connect().await?;Ok(Json(json!({"status":"ok","version":env!("HOMESTORE_VERSION"),"commit":env!("HOMESTORE_COMMIT"),"backend":"rust","database":"postgres","read_only":false})))
}
async fn session_info(State(s):State<PgState>)->Result<Json<Value>>{
    if s.owner==0{return Ok(Json(json!({"single_user_mode":false,"read_only":false,"catalog_write":true,"stock_write":true,"admin_available":false,"thumbnails_available":s.storage.is_some(),"thumbnail_prefix":"/files/images/src/thumb"})))}
    let mut c=s.connect().await?;let tx=read(&mut c.client,s.owner,None).await?;
    let u=session::profile(&tx,s.owner).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(json!({"single_user_mode":true,"user":u,"read_only":false,"catalog_write":true,"stock_write":true,"admin_available":s.admin==s.owner,"thumbnails_available":s.storage.is_some(),"thumbnail_prefix":"/files/images/src/thumb"})))
}
#[derive(Deserialize)]struct Page{page:Option<u32>,per_page:Option<u32>,category_id:Option<i64>,vendor_id:Option<i64>,store_id:Option<i64>}
#[derive(Deserialize)]struct Search{q:String}
async fn items(State(s):State<PgState>,h:HeaderMap,Query(f):Query<Page>)->Result<Json<Value>>{
    let(mut c,id,t)=s.scoped(&h).await?;let tx=read(&mut c.client,id,t.as_deref()).await?;
    let v=catalog_pg::items(&tx,id,f.page.unwrap_or(1),f.per_page.unwrap_or(10),f.category_id,f.vendor_id,f.store_id).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn item(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::item_detail(&tx,o,id).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn search(State(s):State<PgState>,h:HeaderMap,Query(f):Query<Search>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::search(&tx,o,&f.q).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn favorites(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::favorites(&tx,o).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn favorite_get(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::favorite_get(&tx,o,id).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn favorite_put(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(v):Json<crate::favorites::FavoriteUpdate>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;
    session::check_actor(&tx,o,t.as_deref()).await?;
    let v=catalog_pg::favorite_put(&tx,o,id,v,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn all(State(s):State<PgState>,h:HeaderMap,Path(kind):Path<String>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::visible_records(&tx,o,&kind).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(json!({"data":v})))
}
async fn listing(State(s):State<PgState>,h:HeaderMap,Path(kind):Path<String>,Query(f):Query<Page>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let rows=catalog_pg::visible_records(&tx,o,&kind).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;
    let page=f.page.unwrap_or(1).max(1);let limit=f.per_page.unwrap_or(10).clamp(1,100);let total=rows.len() as i64;
    let out=rows.into_iter().skip((u64::from(page-1)*u64::from(limit)) as usize).take(limit as usize).collect();
    Ok(Json(crate::catalog::pagination(out,page,limit,total)))
}
async fn detail(State(s):State<PgState>,h:HeaderMap,Path((kind,id)):Path<(String,i64)>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let mut v=catalog_pg::visible_records(&tx,o,&kind).await?.into_iter().find(|r|r["id"].as_i64()==Some(id)).ok_or(ApiError::Missing)?;
    if kind=="property" && v["user_id"].as_i64()==Some(o) { v["usage"]=json!(catalog_pg::property_usage(&tx,o,id).await?); }
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(json!({"data":v})))
}
// Category packs share the same strict format and path planner with SQLite.
async fn locations_pack_rows(tx:&Transaction<'_>,o:i64)->Result<crate::data_packs::LocationIndex>{
    let ws=tx.query("SELECT id,title FROM public.warehouse WHERE user_id=$1 AND deleted_at IS NULL",&[&o]).await.map_err(|_|ApiError::Internal)?.into_iter().map(|r|(r.get(0),r.get(1))).collect();
    let ss=tx.query("SELECT id,parent_id,warehouse_id,warehouse_root_id,title,title_print FROM public.store WHERE user_id=$1 AND deleted_at IS NULL",&[&o]).await.map_err(|_|ApiError::Internal)?.into_iter().map(|r|(r.get(0),r.get(1),r.get(2),r.get(3),r.get(4),r.get(5))).collect();
    crate::data_packs::locations_index(ws,ss)
}
async fn locations_pack_export(State(s):State<PgState>,h:HeaderMap)->Result<Response>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let rows=locations_pack_rows(&tx,o).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    crate::data_packs::locations_download(rows)
}
async fn locations_pack_preview(State(s):State<PgState>,h:HeaderMap,body:axum::body::Bytes)->Result<Json<Value>>{
    let rows=crate::data_packs::locations_decode(&body)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let plan=crate::data_packs::locations_plan(&rows,&locations_pack_rows(&tx,o).await?);
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(plan))
}
async fn locations_pack_import(State(s):State<PgState>,h:HeaderMap,body:axum::body::Bytes)->Result<Json<Value>>{
    let rows=crate::data_packs::locations_decode(&body)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::write_pg::catalog_lock(&tx,o,true).await?;
    let plan=locations_pack_apply(&tx,o,rows,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(plan))
}
async fn locations_pack_apply(tx:&Transaction<'_>,o:i64,rows:Vec<crate::data_packs::LocationRow>,agent:&str)->Result<Value>{
    use crate::data_packs::{locations_plan,location_parent};
    let mut existing=locations_pack_rows(tx,o).await?;
    let plan=locations_plan(&rows,&existing);
    if plan["conflict"]!=0{return Err(ApiError::Validation("pack".into(),"Location conflicts: existing records would change".into()))}
    for x in rows{
        if existing.contains_key(&x.key()){continue}
        let(table,id)=if x.path.is_empty(){
            let id:i64=tx.query_one("INSERT INTO public.warehouse(user_id,title,created_at,updated_at) VALUES($1,$2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&x.warehouse]).await.map_err(|_|ApiError::Internal)?.get(0);
            ("warehouse",id)
        }else{
            let(parent,warehouse,_)=location_parent(&x,&existing)?;
            let id=super::write_pg::save_store(tx,o,None,&json!({"title":x.path.last(),"title_print":x.print_title,"parent_id":parent,"warehouse_id":warehouse}),&Value::Null).await?;
            ("store",id)
        };
        super::write_pg::audit(tx,table,o,id,"created",json!({"snapshot":{"id":id,"record":x},"source":"location-pack"}),agent).await?;
        existing.insert(x.key(),(id,x));
    }
    Ok(plan)
}
async fn catalog_pack_rows(tx:&Transaction<'_>,o:i64)->Result<crate::data_packs::CatalogIndex>{
    use crate::data_packs::{CatalogRow,catalog_sql,catalog_index};
    let rows=tx.query(&catalog_sql(true),&[&o]).await.map_err(|_|ApiError::Internal)?.into_iter().map(|r|(r.get(0),CatalogRow{kind:r.get(1),name:r.get(2),detail:r.get(3),group:r.get(4),unit:r.get(5),dictionary:r.get(6)})).collect();
    catalog_index(rows)
}
async fn catalog_pack_export(State(s):State<PgState>,h:HeaderMap)->Result<Response>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let rows=catalog_pack_rows(&tx,o).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    crate::data_packs::catalog_download(rows)
}
async fn catalog_pack_preview(State(s):State<PgState>,h:HeaderMap,body:axum::body::Bytes)->Result<Json<Value>>{
    let rows=crate::data_packs::catalog_decode(&body)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let plan=crate::data_packs::catalog_plan(&rows,&catalog_pack_rows(&tx,o).await?);
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(plan))
}
async fn catalog_pack_import(State(s):State<PgState>,h:HeaderMap,body:axum::body::Bytes)->Result<Json<Value>>{
    let rows=crate::data_packs::catalog_decode(&body)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::write_pg::catalog_lock(&tx,o,true).await?;
    let plan=catalog_pack_apply(&tx,o,rows,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(plan))
}
async fn catalog_pack_apply(tx:&Transaction<'_>,o:i64,rows:Vec<crate::data_packs::CatalogRow>,agent:&str)->Result<Value>{
    use crate::data_packs::{catalog_plan,catalog_ref};
    let mut existing=catalog_pack_rows(tx,o).await?;
    let plan=catalog_plan(&rows,&existing);
    if plan["conflict"]!=0{return Err(ApiError::Validation("pack".into(),"Catalog conflicts: existing records would change".into()))}
    for x in rows{
        if existing.contains_key(&x.key()){continue}
        let group=catalog_ref(&existing,"property_group",&x.group)?;
        let unit=catalog_ref(&existing,"unit",&x.unit)?;
        let dict=catalog_ref(&existing,"dictionary",&x.dictionary)?;
        let row=match x.kind.as_str(){
            "unit"=>tx.query_one("INSERT INTO public.unit(user_id,title_short,title_full,created_at,updated_at) VALUES($1,$2,$3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&x.name,&x.detail]).await,
            "vendor"=>tx.query_one("INSERT INTO public.vendor(user_id,title,description,created_at,updated_at) VALUES($1,$2,$3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&x.name,&x.detail]).await,
            "property_group"|"dictionary"=>tx.query_one(&format!("INSERT INTO public.{}(user_id,title,created_at,updated_at) VALUES($1,$2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",x.kind),&[&o,&x.name]).await,
            "dictionary_value"=>tx.query_one("INSERT INTO public.dictionary_value(dictionary_id,title,created_at,updated_at) VALUES($1,$2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&dict,&x.name]).await,
            "property"=>tx.query_one("INSERT INTO public.property(user_id,title,type,group_id,unit_id,dictionary_id,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&x.name,&x.detail,&group,&unit,&dict]).await,
            _=>return Err(ApiError::Internal),
        }.map_err(|_|ApiError::Internal)?;
        let id:i64=row.get(0);
        super::write_pg::audit(tx,&x.kind,o,id,"created",json!({"snapshot":{"id":id,"record":x},"source":"catalog-pack"}),agent).await?;
        existing.insert(x.key(),(id,x));
    }
    Ok(plan)
}
// Portable item ZIP exchange; same validated format and plan as SQLite.
async fn item_pack_export(State(s):State<PgState>,h:HeaderMap,Json(p):Json<crate::item_pack::Export>)->Result<Response>{
    use crate::item_pack::{source_item,Source};
    p.check()?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let cats=crate::data_packs::index(pack_rows(&tx,o).await?)?;let catalog=catalog_pack_rows(&tx,o).await?;
    let mut items=Vec::new();let mut keys=std::collections::BTreeMap::new();
    for id in p.ids{
        let detail=super::catalog_pg::item_detail(&tx,o,id).await?;
        if detail["data"]["is_owner"]!=true{return Err(ApiError::Forbidden)}
        let rows=if p.options.files{tx.query("SELECT path,sha256,original_name,description FROM public.item_file WHERE item_id=$1 ORDER BY id",&[&id]).await.map_err(file_sql_error)?.into_iter().map(|r|(r.get(0),r.get(1),r.get(2),r.get(3))).collect()}else{Vec::new()};
        let mut item=source_item(detail,&cats,&catalog,&p.options,rows,&mut keys)?;
        if p.options.vendor&&p.options.images{if let Some(v)=&item.vendor{
            let vid=crate::data_packs::catalog_ref(&catalog,"vendor",&Some(v.clone()))?.ok_or(ApiError::Internal)?;
            if let Some(r)=tx.query_opt("SELECT i.path,i.sha256,i.original_name FROM public.vendor v JOIN public.image i ON i.id=v.logo_id WHERE v.id=$1 AND v.user_id=$2",&[&vid,&o]).await.map_err(file_sql_error)?{
                item.vendor_logo=Some(crate::item_pack::logo_asset(r.get(0),r.get(1),r.get(2),&mut keys)?);
            }
        }}
        items.push(item);
    }
    let source=Source{items,keys,catalog:catalog.into_values().map(|(_,r)|r).collect()};
    tx.commit().await.map_err(file_sql_error)?;
    tokio::task::spawn_blocking(move||crate::item_pack::download(source,s.storage)).await.map_err(|_|ApiError::Internal)?
}
async fn item_pack_preview(State(s):State<PgState>,h:HeaderMap,body:axum::body::Bytes)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let pack=crate::item_pack::decode(body).await?;
    let tx=read(&mut c.client,o,t.as_deref()).await?;
    let catalog=catalog_pack_rows(&tx,o).await?;
    let mut result=crate::item_pack::preview(&pack,&crate::data_packs::index(pack_rows(&tx,o).await?)?,&catalog);
    let saved:crate::item_pack::SavedMatches=tx.query("SELECT kind,source_key,target_id FROM public.import_catalog_match WHERE user_id=$1",&[&o]).await.map_err(file_sql_error)?.into_iter().map(|r|((r.get(0),r.get(1)),r.get(2))).collect();
    result["saved_matches"]=crate::item_pack::saved_suggestions(&pack,&catalog,&saved);
    let titles=tx.query("SELECT id,title FROM public.item WHERE user_id=$1 AND deleted_at IS NULL ORDER BY id",&[&o]).await.map_err(file_sql_error)?.into_iter().map(|r|(r.get(0),r.get(1))).collect();
    let internal=crate::item_pack::archive_duplicates(&pack);
    let mut duplicates=Vec::new();
    for (i,choices) in crate::item_pack::duplicate_shortlists(&pack,titles).into_iter().enumerate(){
        let mut candidates=internal[i].clone();
        for(id,score)in choices{let detail=super::catalog_pg::item_detail(&tx,o,id).await?;
            candidates.push(crate::item_pack::duplicate_candidate(&pack.items[i],id,score,&detail,&catalog,&pack.catalog));}
        candidates.sort_by_key(|c|(c["recommended"]!=true,std::cmp::Reverse(c["score"].as_u64().unwrap_or(0))));
        if !candidates.is_empty(){duplicates.push(json!({"index":i,"candidates":candidates}));}
    }
    result["duplicates"]=json!(duplicates);
    tx.commit().await.map_err(file_sql_error)?;Ok(Json(result))
}
async fn item_pack_progress(State(s):State<PgState>,h:HeaderMap,Path(id):Path<String>)->Result<Json<Value>>{
    Ok(Json(crate::item_pack_remote::status(s.owner,id,&h)?))
}
async fn item_pack_cancel(State(s):State<PgState>,h:HeaderMap,Path(id):Path<String>)->Result<Json<Value>>{
    Ok(Json(crate::item_pack_remote::cancel(s.owner,id,&h)?))
}
async fn item_pack_import(State(s):State<PgState>,h:HeaderMap,m:Multipart)->Result<Json<Value>>{
    let(c,o,token)=s.scoped(&h).await?;drop(c);
    let job=crate::item_pack_remote::Job::start(o,token,&h)?;
    let(mut pack,sel)=tokio::select!{
        biased;
        _=job.progress.cancelled()=>return Err(ApiError::Validation("pack".into(),"Import cancelled".into())),
        result=crate::item_pack::import_payload(m)=>result?,
    };
    let warnings=crate::item_pack_remote::prepare(&mut pack,&sel,&job.progress).await?;
    job.progress.check()?;
    job.progress.set("catalog",0,0,None);
    let(mut c,actor,t)=s.scoped(&h).await?;
    if actor!=o{return Err(ApiError::Unauthorized)}
    let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::write_pg::catalog_lock(&tx,o,true).await?;
    let agent=auth::agent(&h);
    let plan=crate::item_pack::plan(&pack,sel,&crate::data_packs::index(pack_rows(&tx,o).await?)?,&catalog_pack_rows(&tx,o).await?)?;
    job.progress.set("categories",0,0,None);
    pack_apply(&tx,o,plan.categories.clone(),&agent).await?;
    job.progress.check()?;
    job.progress.set("catalog",0,0,None);
    catalog_pack_apply(&tx,o,plan.catalog.clone(),&agent).await?;
    let cats=crate::data_packs::index(pack_rows(&tx,o).await?)?;let mut catalog=catalog_pack_rows(&tx,o).await?;
    crate::item_pack::alias_catalog(&mut catalog,&plan.aliases)?;
    let mut ids=Vec::new();let mut saved=std::collections::BTreeMap::new();let mut merged=0usize;
    for choice in &plan.choices{
        let x=&pack.items[choice.index];
        job.progress.check()?;
        job.progress.set("saving",ids.len(),plan.choices.len(),Some(&x.title));
        if plan.options.vendor{if let Some(vendor)=&x.vendor{
            let vid=crate::data_packs::catalog_ref(&catalog,"vendor",&Some(vendor.clone()))?.ok_or(ApiError::Internal)?;
            if let Some(detail)=pack.catalog.iter().find(|r|r.kind=="vendor"&&r.name==*vendor).and_then(|r|r.detail.as_ref()){
                let changed=tx.execute("UPDATE public.vendor SET description=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2 AND user_id=$3 AND (description IS NULL OR trim(description)='')",&[&detail,&vid,&o]).await.map_err(file_sql_error)?;
                if changed>0{super::write_pg::audit(&tx,"vendor",o,vid,"updated",json!({"source":"item-pack","changes":{"description":[Value::Null,detail]}}),&agent).await?;}
            }
            if plan.options.images{if let Some(a)=&x.vendor_logo{
                let missing:bool=tx.query_one("SELECT logo_id IS NULL FROM public.vendor WHERE id=$1 AND user_id=$2",&[&vid,&o]).await.map_err(file_sql_error)?.get(0);
                if missing{
                    job.progress.detail("logo",&a.name);
                    let img=super::media_pg::persist(&tx,o,s.storage.clone().ok_or(ApiError::Missing)?,a.name.clone(),pack.assets[&a.sha256].clone()).await?;
                    super::media_pg::logo(&tx,o,vid,Some(img["id"].as_i64().ok_or(ApiError::Internal)?),&agent).await?;
                }
            }}
        }}
        let body=crate::item_pack::item_body(x,choice,&plan.options,&cats,&catalog)?;
        let id=if let Some(&target)=plan.duplicates.get(&choice.index){
            let id=crate::item_pack::resolve_duplicate(target,&saved)?;
            // Owner-scoped row lock before re-reading the selected card.
            tx.query_opt("SELECT id FROM public.item WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL FOR UPDATE",&[&id,&o]).await.map_err(file_sql_error)?.ok_or(ApiError::Missing)?;
            let detail=super::catalog_pg::item_detail(&tx,o,id).await?;
            if target>0{crate::item_pack::validate_duplicate(x,&detail)?;}else if detail["data"]["is_owner"]!=true{return Err(ApiError::Forbidden)}
            let missing=crate::item_pack::merge_missing_properties(&body,&detail,&catalog,x);
            let replacements=crate::item_pack::replacement_properties(&body,&detail,&catalog,x,plan.conflict_values.get(&choice.index))?;
            for (pid,row) in &replacements{
                if tx.query_one("SELECT EXISTS(SELECT 1 FROM public.item_partial_property WHERE item_id=$1 AND property_id=$2)",&[&id,pid]).await.map_err(file_sql_error)?.get::<_,bool>(0){return Err(ApiError::Validation("pack".into(),"Stock accounting property cannot be replaced during import".into()))}
                tx.execute("DELETE FROM public.item_property WHERE item_id=$1 AND property_id=$2",&[&id,pid]).await.map_err(file_sql_error)?;
                super::item_pg::append_missing_properties(&tx,o,id,&json!([row])).await?;
            }
            super::item_pg::append_missing_properties(&tx,o,id,&missing).await?;
            if detail["data"]["payload"]["vendor_id"].is_null(){if let Some(v)=body["vendor_id"].as_i64(){
                tx.execute("UPDATE public.item SET vendor_id=$1 WHERE id=$2 AND user_id=$3 AND vendor_id IS NULL",&[&v,&id,&o]).await.map_err(file_sql_error)?;
            }}
            tx.execute("UPDATE public.item SET updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND user_id=$2",&[&id,&o]).await.map_err(file_sql_error)?;
            super::write_pg::audit(&tx,"item",o,id,"updated",json!({"source":"item-pack","changes":{"properties_added":missing,"properties_replaced":replacements,"previous_values":plan.conflict_values.get(&choice.index),"merged":true}}),&agent).await?;
            merged+=1;id
        }else{
            let result=super::item_pg::save(&tx,o,None,body,&agent).await?;
            result["data"]["payload"]["id"].as_i64().ok_or(ApiError::Internal)?
        };
        if plan.options.images{for a in &x.images{
            job.progress.check()?;
            job.progress.detail("image",&a.name);
            let img=super::media_pg::persist(&tx,o,s.storage.clone().ok_or(ApiError::Missing)?,a.name.clone(),pack.assets[&a.sha256].clone()).await?;
            super::write_pg::attach_input_as(&tx,o,o,"item",id,&json!([{"id":img["id"],"alt":a.description}]),&agent).await?;
        }}
        if plan.options.files{for a in &x.files{
            job.progress.check()?;
            job.progress.detail("file",&a.name);
            let u=crate::item_files::prepare(a.name.clone(),pack.assets[&a.sha256].clone())?;
            let(v,attached)=file_persist(&tx,o,id,s.storage.clone().ok_or(ApiError::Missing)?,u,&agent).await?;
            let fid=v["id"].as_i64().ok_or(ApiError::Internal)?;
            if attached{tx.execute("UPDATE public.item_file SET description=$1 WHERE id=$2 AND item_id=$3",&[&a.description,&fid,&id]).await.map_err(file_sql_error)?;}
        }}
        let vendor=crate::data_packs::catalog_ref(&catalog,"vendor",&if plan.options.vendor{x.vendor.clone()}else{None})?;
        for(i,v,kind,asset,key,reason)in crate::item_pack_pending::entries(id,vendor,choice.index,&warnings)?{
            if let Some(v)=v{if tx.query_one("SELECT logo_id IS NOT NULL FROM public.vendor WHERE id=$1 AND user_id=$2",&[&v,&o]).await.map_err(file_sql_error)?.get::<_,bool>(0){continue}}
            tx.execute("INSERT INTO public.import_pending_asset(user_id,item_id,vendor_id,kind,asset,source_key,reason) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING",&[&o,&i,&v,&kind,&asset,&key,&reason]).await.map_err(file_sql_error)?;
        }
        saved.insert(choice.index,id);
        ids.push(id);
        job.progress.set("saving",ids.len(),plan.choices.len(),Some(&x.title));
    }
    for(kind,key,target)in &plan.match_changes{
        if let Some(id)=target{
            tx.execute("INSERT INTO public.import_catalog_match(user_id,kind,source_key,target_id) VALUES($1,$2,$3,$4) ON CONFLICT(user_id,kind,source_key) DO UPDATE SET target_id=excluded.target_id",&[&o,kind,key,id]).await.map_err(file_sql_error)?;
        }else{
            tx.execute("DELETE FROM public.import_catalog_match WHERE user_id=$1 AND kind=$2 AND source_key=$3",&[&o,kind,key]).await.map_err(file_sql_error)?;
        }
    }
    job.progress.begin_commit()?;
    tx.commit().await.map_err(file_sql_error)?;Ok(Json(json!({"created":ids.len()-merged,"merged":merged,"ids":ids,"warnings":crate::item_pack_remote::warning_summary(&warnings)})))
}


const PENDING_SQL:&str="SELECT p.id,p.item_id,p.vendor_id,p.kind,p.asset,p.reason,COALESCE(i.title,v.title) FROM public.import_pending_asset p LEFT JOIN public.item i ON i.id=p.item_id AND i.user_id=p.user_id AND i.deleted_at IS NULL LEFT JOIN public.vendor v ON v.id=p.vendor_id AND v.user_id=p.user_id AND v.deleted_at IS NULL WHERE p.user_id=$1 AND (i.id IS NOT NULL OR v.id IS NOT NULL)";
fn pending_row(r:tokio_postgres::Row)->Result<crate::item_pack_pending::Pending>{
    crate::item_pack_pending::parse_row(r.get(0),r.get(1),r.get(2),r.get(3),r.get(4),r.get(5),r.get(6))
}
async fn pending_one(tx:&Transaction<'_>,o:i64,id:i64)->Result<Option<crate::item_pack_pending::Pending>>{
    tx.query_opt(&format!("{PENDING_SQL} AND p.id=$2"),&[&o,&id]).await.map_err(file_sql_error)?.map(pending_row).transpose()
}
async fn item_pack_pending(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let rows=tx.query(&format!("{PENDING_SQL} ORDER BY p.id LIMIT {}",crate::item_pack_pending::LIMIT),&[&o]).await.map_err(file_sql_error)?.into_iter().map(pending_row).collect::<Result<Vec<_>>>()?;
    tx.commit().await.map_err(file_sql_error)?;Ok(Json(crate::item_pack_pending::summaries(&rows)))
}
async fn item_pack_dismiss(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    tx.execute("DELETE FROM public.import_pending_asset WHERE user_id=$1 AND id=$2",&[&o,&id]).await.map_err(file_sql_error)?;
    tx.commit().await.map_err(file_sql_error)?;Ok(Json(json!({"ok":true})))
}
async fn item_pack_retry(State(s):State<PgState>,h:HeaderMap,Json(req):Json<crate::item_pack_pending::Retry>)->Result<Json<Value>>{
    use crate::item_pack_pending as pending;
    req.check()?;
    let storage=s.storage.clone().ok_or(ApiError::Missing)?;
    let(mut c,o,t)=s.scoped(&h).await?;
    let job=crate::item_pack_remote::Job::start(o,t.clone(),&h)?;
    let tx=read(&mut c.client,o,t.as_deref()).await?;
    let mut rows=Vec::new();for id in req.ids{rows.push(pending_one(&tx,o,id).await?.ok_or(ApiError::Missing)?);}
    tx.commit().await.map_err(file_sql_error)?;drop(c);
    let(pack,failed)=pending::download(&rows,&job.progress).await?;
    let(mut c,actor,t)=s.scoped(&h).await?;if actor!=o{return Err(ApiError::Unauthorized)}
    let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::write_pg::catalog_lock(&tx,o,true).await?;
    let agent=auth::agent(&h);let mut completed=0;let mut remaining=0;let mut skipped=0;
    for(index,r)in rows.iter().enumerate(){
        job.progress.check()?;job.progress.set("saving",index,rows.len(),Some(&r.asset.name));
        let Some(current)=pending_one(&tx,o,r.id).await?else{skipped+=1;continue};
        if current.item_id!=r.item_id||current.vendor_id!=r.vendor_id||current.kind!=r.kind||current.asset.url!=r.asset.url||current.asset.sha256!=r.asset.sha256{skipped+=1;continue}
        let already=if let Some(v)=r.vendor_id{tx.query_one("SELECT logo_id IS NOT NULL FROM public.vendor WHERE id=$1 AND user_id=$2",&[&v,&o]).await.map_err(file_sql_error)?.get::<_,bool>(0)}else{false};
        if !already{
            if let Some(reason)=failed.get(&index){tx.execute("UPDATE public.import_pending_asset SET reason=$1 WHERE user_id=$2 AND id=$3",&[reason,&o,&r.id]).await.map_err(file_sql_error)?;remaining+=1;continue}
            let(a,b)=pending::downloaded(&pack,index,&r.kind)?;
            match r.kind.as_str(){
                "file"=>{
                    let id=r.item_id.ok_or(ApiError::Internal)?;
                    let(v,attached)=file_persist(&tx,o,id,storage.clone(),crate::item_files::prepare(a.name.clone(),b.to_vec())?,&agent).await?;
                    if attached{tx.execute("UPDATE public.item_file SET description=$1 WHERE id=$2 AND item_id=$3",&[&a.description,&v["id"].as_i64().ok_or(ApiError::Internal)?,&id]).await.map_err(file_sql_error)?;}
                },
                "image"=>{
                    let id=r.item_id.ok_or(ApiError::Internal)?;
                    let img=super::media_pg::persist(&tx,o,storage.clone(),a.name.clone(),b.to_vec()).await?;
                    super::write_pg::attach_input_as(&tx,o,o,"item",id,&json!([{"id":img["id"],"alt":a.description}]),&agent).await?;
                },
                "vendor_logo"=>{
                    let id=r.vendor_id.ok_or(ApiError::Internal)?;
                    let img=super::media_pg::persist(&tx,o,storage.clone(),a.name.clone(),b.to_vec()).await?;
                    super::media_pg::logo(&tx,o,id,Some(img["id"].as_i64().ok_or(ApiError::Internal)?),&agent).await?;
                },_=>return Err(ApiError::Internal),
            }
        }
        tx.execute("DELETE FROM public.import_pending_asset WHERE user_id=$1 AND id=$2",&[&o,&r.id]).await.map_err(file_sql_error)?;completed+=1;
    }
    job.progress.begin_commit()?;tx.commit().await.map_err(file_sql_error)?;
    Ok(Json(json!({"completed":completed,"remaining":remaining,"skipped":skipped})))
}

async fn pack_rows(tx:&Transaction<'_>,o:i64)->Result<crate::data_packs::Rows>{
    Ok(tx.query("SELECT id,parent_id,title FROM public.category WHERE user_id=$1 AND deleted_at IS NULL ORDER BY id",&[&o]).await.map_err(|_|ApiError::Internal)?.into_iter().map(|r|(r.get(0),r.get(1),r.get(2))).collect())
}
async fn pack_export(State(s):State<PgState>,h:HeaderMap)->Result<Response>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let rows=pack_rows(&tx,o).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    crate::data_packs::download(rows)
}
async fn pack_preview(State(s):State<PgState>,h:HeaderMap,body:axum::body::Bytes)->Result<Json<Value>>{
    let paths=crate::data_packs::decode(&body)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let plan=crate::data_packs::preview(&paths,&crate::data_packs::index(pack_rows(&tx,o).await?)?);
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(plan))
}
async fn pack_import(State(s):State<PgState>,h:HeaderMap,body:axum::body::Bytes)->Result<Json<Value>>{
    let paths=crate::data_packs::decode(&body)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::write_pg::catalog_lock(&tx,o,true).await?;
    let plan=pack_apply(&tx,o,paths,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(plan))
}
async fn pack_apply(tx:&Transaction<'_>,o:i64,paths:crate::data_packs::Paths,agent:&str)->Result<Value>{
    
    let mut existing=crate::data_packs::index(pack_rows(tx,o).await?)?;
    let plan=crate::data_packs::preview(&paths,&existing);
    for path in paths{
        if existing.contains_key(&path){continue}
        let parent=if path.len()==1{None}else{Some(*existing.get(&path[..path.len()-1]).ok_or(ApiError::Internal)?)};
        let title=path.last().ok_or(ApiError::Internal)?;
        let id:i64=tx.query_one("INSERT INTO public.category(user_id,title,parent_id,created_at,updated_at) VALUES($1,$2,$3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&title,&parent]).await.map_err(|_|ApiError::Internal)?.get(0);
        super::write_pg::audit(tx,"category",o,id,"created",json!({"snapshot":{"id":id,"user_id":o,"title":title,"parent_id":parent},"source":"data-pack"}),agent).await?;
        existing.insert(path,id);
    }
    Ok(plan)
}
async fn demo_pack(State(s):State<PgState>,h:HeaderMap,Path(kind):Path<String>)->Result<Response>{
    let(_c,_o,_t)=s.scoped(&h).await?;crate::data_packs::demo_download(&kind)
}
async fn bundle_pack_export(State(s):State<PgState>,h:HeaderMap,Query(p):Query<crate::data_packs::BundleSelection>)->Result<Response>{
    p.check()?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let category_images=if p.category_images{
        let storage=s.storage.clone().ok_or(ApiError::Missing)?;let mut rows=Vec::new();let mut size=0usize;
        for(path,id)in crate::data_packs::index(pack_rows(&tx,o).await?)?{
            for v in super::catalog_pg::images(&tx,o,"category",id).await?{
                let storage=storage.clone();let path=path.clone();
                let r=tokio::task::spawn_blocking(move||crate::data_packs::pack_image(path,&v,&storage)).await.map_err(|_|ApiError::Internal)??;
                size+=r.data.len();if size>crate::data_packs::MAX_BYTES{return Err(ApiError::Validation("pack".into(),"Pack too large".into()))}rows.push(r);
            }
        }Some(rows)
    }else{None};
    let location_images=if p.location_images{
        let storage=s.storage.clone().ok_or(ApiError::Missing)?;let mut rows=Vec::new();let mut size=0usize;
        for(path,(id,row))in locations_pack_rows(&tx,o).await?{
            for v in super::catalog_pg::images(&tx,o,crate::data_packs::location_image_kind(&row),id).await?{
                let storage=storage.clone();let path=path.clone();
                let r=tokio::task::spawn_blocking(move||crate::data_packs::pack_image(path,&v,&storage)).await.map_err(|_|ApiError::Internal)??;
                size+=r.data.len();if size>crate::data_packs::MAX_BYTES{return Err(ApiError::Validation("pack".into(),"Pack too large".into()))}rows.push(r);
            }
        }Some(rows)
    }else{None};
    let b=crate::data_packs::Bundle{category_images,location_images,
        categories:if p.categories{Some(crate::data_packs::index(pack_rows(&tx,o).await?)?.into_keys().collect())}else{None},
        catalog:if p.catalog{Some(catalog_pack_rows(&tx,o).await?.into_values().map(|(_,r)|r).collect())}else{None},
        locations:if p.locations{Some(locations_pack_rows(&tx,o).await?.into_values().map(|(_,r)|r).collect())}else{None},
    };
    tx.commit().await.map_err(|_|ApiError::Internal)?;crate::data_packs::bundle_download(b)
}
async fn pg_pack_image_index(tx:&Transaction<'_>,o:i64)->Result<std::collections::BTreeMap<(Vec<String>,String),Option<String>>>{
    let mut out=std::collections::BTreeMap::new();
    for(path,id)in crate::data_packs::index(pack_rows(tx,o).await?)?{for v in super::catalog_pg::images(tx,o,"category",id).await?{
        let hash=v["sha256"].as_str().ok_or(ApiError::Internal)?.to_owned();out.insert((path.clone(),hash),crate::image_write::alt(&v["alt"])?);
    }}Ok(out)
}
async fn pg_location_image_index(tx:&Transaction<'_>,o:i64)->Result<std::collections::BTreeMap<(Vec<String>,String),Option<String>>>{
    let mut out=std::collections::BTreeMap::new();
    for(path,(id,row))in locations_pack_rows(tx,o).await?{for v in super::catalog_pg::images(tx,o,crate::data_packs::location_image_kind(&row),id).await?{
        let hash=v["sha256"].as_str().ok_or(ApiError::Internal)?.to_owned();out.insert((path.clone(),hash),crate::image_write::alt(&v["alt"])?);
    }}Ok(out)
}
async fn bundle_pack_plan(tx:&Transaction<'_>,o:i64,b:&crate::data_packs::Bundle)->Result<Value>{
    use crate::data_packs::{bundle_plan,preview,index,catalog_plan,locations_plan};
    let mut plans=Vec::new();
    if let Some(p)=&b.categories{plans.push(("categories",preview(p,&index(pack_rows(tx,o).await?)?)));}
    if let Some(p)=&b.catalog{plans.push(("catalog",catalog_plan(p,&catalog_pack_rows(tx,o).await?)));}
    if let Some(p)=&b.locations{plans.push(("locations",locations_plan(p,&locations_pack_rows(tx,o).await?)));}
    if let Some(p)=&b.category_images{plans.push(("category_images",crate::data_packs::image_plan(p,&pg_pack_image_index(tx,o).await?)));}
    if let Some(p)=&b.location_images{plans.push(("location_images",crate::data_packs::image_plan(p,&pg_location_image_index(tx,o).await?)));}
    Ok(bundle_plan(plans))
}
async fn bundle_pack_preview(State(s):State<PgState>,h:HeaderMap,body:axum::body::Bytes)->Result<Json<Value>>{
    let b=crate::data_packs::bundle_decode(&body)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let plan=bundle_pack_plan(&tx,o,&b).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(plan))
}
async fn bundle_pack_import(State(s):State<PgState>,h:HeaderMap,body:axum::body::Bytes)->Result<Json<Value>>{
    let b=crate::data_packs::bundle_decode(&body)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::write_pg::catalog_lock(&tx,o,true).await?;
    let plan=bundle_pack_plan(&tx,o,&b).await?;
    if plan["conflict"]!=0{return Err(ApiError::Validation("pack".into(),"Bundle conflicts: existing records would change".into()))}
    let agent=auth::agent(&h);
    if let Some(rows)=b.categories{pack_apply(&tx,o,rows,&agent).await?;}
    if let Some(rows)=b.catalog{catalog_pack_apply(&tx,o,rows,&agent).await?;}
    if let Some(rows)=b.locations{locations_pack_apply(&tx,o,rows,&agent).await?;}
    if let Some(rows)=b.category_images{
        let storage=s.storage.clone().ok_or(ApiError::Missing)?;let ids=crate::data_packs::index(pack_rows(&tx,o).await?)?;let existing=pg_pack_image_index(&tx,o).await?;
        for r in rows{if existing.contains_key(&(r.path.clone(),r.hash.clone())){continue}
            let id=*ids.get(&r.path).ok_or(ApiError::Internal)?;let data=crate::data_packs::hex_bytes(&r.data)?;
            let image=super::media_pg::persist(&tx,o,storage.clone(),r.name,data).await?;
            let iid=image["id"].as_i64().ok_or(ApiError::Internal)?;
            super::write_pg::attach_as(&tx,o,o,"category",id,iid,r.alt,&agent).await?;
        }
    }
    if let Some(rows)=b.location_images{
        let storage=s.storage.clone().ok_or(ApiError::Missing)?;let ids=locations_pack_rows(&tx,o).await?;let existing=pg_location_image_index(&tx,o).await?;
        for r in rows{if existing.contains_key(&(r.path.clone(),r.hash.clone())){continue}
            let (id,row)=ids.get(&r.path).ok_or(ApiError::Internal)?;let data=crate::data_packs::hex_bytes(&r.data)?;
            let image=super::media_pg::persist(&tx,o,storage.clone(),r.name,data).await?;
            let iid=image["id"].as_i64().ok_or(ApiError::Internal)?;
            super::write_pg::attach_as(&tx,o,o,crate::data_packs::location_image_kind(row),*id,iid,r.alt,&agent).await?;
        }
    }
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(plan))
}
async fn grants(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::access_pg::listing(&tx,o,None).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn access_history(State(s):State<PgState>,h:HeaderMap,Query(p):Query<crate::access::HistoryQuery>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::access_pg::history(&tx,o,p.page.unwrap_or(1),p.per_page.unwrap_or(10)).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn delegated_grants(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::access_pg::delegated(&tx,o).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn delegate_grant(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(v):Json<Value>)->Result<(StatusCode,Json<Value>)>{
    let(mut c,o,t)=s.scoped(&h).await?;
    let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::access_pg::delegate(&tx,o,id,v,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok((StatusCode::CREATED,Json(v)))
}
async fn revoke_delegated_grant(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<StatusCode>{
    let(mut c,o,t)=s.scoped(&h).await?;
    let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::access_pg::revoke_delegate(&tx,o,id,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(StatusCode::NO_CONTENT)
}
async fn incoming_grants(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::access_pg::incoming(&tx,o).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn catalog_choices(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::access_pg::catalog_choices(&tx,o,id).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn warehouse_grants(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::access_pg::listing(&tx,o,Some(id)).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn grant_save(s:PgState,h:HeaderMap,id:Option<i64>,v:Value)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::access_pg::save(&tx,o,id,v,&auth::agent(&h)).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn create_grant(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<(StatusCode,Json<Value>)>{Ok((StatusCode::CREATED,grant_save(s,h,None,v).await?))}
async fn update_grant(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(v):Json<Value>)->Result<Json<Value>>{grant_save(s,h,Some(id),v).await}
async fn delete_grant(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<StatusCode>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::access_pg::remove(&tx,o,id,&auth::agent(&h)).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(StatusCode::NO_CONTENT)
}
async fn stock_list(State(s):State<PgState>,h:HeaderMap,Query(f):Query<crate::journal::Filters>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=journal::listing(&tx,o,&f).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn stock_summary(State(s):State<PgState>,h:HeaderMap,Query(f):Query<crate::journal::Filters>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=journal::summarize(&tx,o,&f).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn stock_detail(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=journal::visible_detail(&tx,o,id).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(json!({"data":v})))
}
async fn movements(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Query(f):Query<crate::journal::Filters>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=journal::item_history(&tx,o,id,f).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
fn invalid(s:&str)->ApiError{ApiError::Validation("payload".into(),s.into())}
fn comment(v:&Value)->Result<Option<&str>>{
    if v.is_null(){return Ok(None)}
    let v=v.as_str().filter(|v|v.chars().count()<=1000).ok_or_else(||invalid("Invalid comment"))?.trim();
    Ok((!v.is_empty()).then_some(v))
}
async fn apply(State(s):State<PgState>,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>>{
    let writeoff=match body["type"].as_str(){Some("operation.writeoff")=>true,Some("operation.replenish")=>false,_=>return Err(invalid("Invalid operation"))};
    let comment=comment(&body["comment"])?;
    let input=body["payload"].as_array().filter(|v|!v.is_empty()&&v.len()<=1000).ok_or_else(||invalid("Invalid payload"))?;
    let mut lines=Vec::new();
    for r in input{
        let code=r["code"].as_str().ok_or_else(||invalid("Invalid code"))?.trim().to_owned();
        let id=item_write::number(&r["item_id"],"item_id",1)?.unwrap_or(0);
        let change=if let Some(parts)=r.get("parts"){
            let parts=parts.as_array().filter(|p|!p.is_empty()&&p.len()<=20).ok_or_else(||invalid("Invalid parts"))?;
            let mut out=Vec::new();for p in parts{
                let pid=p["property_id"].as_i64().filter(|n|*n>0).ok_or_else(||invalid("Invalid property id"))?;
                out.push((pid,operations::decimal(&p["amount"])?));
            }native::Change::Parts(out)
        }else{native::Change::Units(item_write::number(&r["quantity"],"quantity",1)?.unwrap_or(0))};
        lines.push(native::ScanLine{id,code,change});
    }
    let(mut c,o,t)=s.scoped(&h).await?;
    let mut op=native::scan_batch_as(&mut c.client,o,t.as_deref(),&lines,writeoff,comment,&auth::agent(&h),operations::request_id(&body)?.as_deref()).await?;
    let rows=op.as_object_mut().and_then(|v|v.remove("scan_rows")).ok_or(ApiError::Internal)?;
    Ok(Json(json!({"type":body["type"],"comment":comment,"operation":op,"payload":input,"rows":rows})))
}
async fn correct(State(s):State<PgState>,h:HeaderMap,Json(body):Json<Value>)->Result<(StatusCode,Json<Value>)>{
    let input=body["payload"].as_array().filter(|v|!v.is_empty()&&v.len()<=50).ok_or_else(||invalid("Invalid correction payload"))?;
    let mut lines=Vec::new();
    for r in input{
        let id=item_write::number(&r["item_id"],"item_id",1)?.ok_or_else(||invalid("Invalid item id"))?;
        let quantity=item_write::number(&r["quantity"],"quantity",0)?;
        let mut actual=Vec::new();
        if !r["properties"].is_null(){
            for p in r["properties"].as_array().filter(|v|v.len()<=100).ok_or_else(||invalid("Invalid properties"))?{
                let pid=p["property_id"].as_i64().filter(|n|*n>0).ok_or_else(||invalid("Invalid property id"))?;
                actual.push((pid,operations::decimal(&p["actual"])?));
            }
        }
        lines.push(native::Correction{id,quantity,actual});
    }
    let(mut c,o,t)=s.scoped(&h).await?;
    let v=native::correct_as(&mut c.client,o,t.as_deref(),&lines,comment(&body["comment"])?,&auth::agent(&h),operations::request_id(&body)?.as_deref()).await?;
    Ok((StatusCode::CREATED,Json(json!({"data":v}))))
}
async fn reverse(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(body):Json<Value>)->Result<(StatusCode,Json<Value>)>{
    let input=body["rows"].as_array().filter(|v|!v.is_empty()&&v.len()<=1000).ok_or_else(||invalid("Invalid rows"))?;
    let mut lines=Vec::new();
    for r in input{
        let row_id=r["row_id"].as_i64().ok_or_else(||invalid("Invalid row id"))?;
        let quantity=item_write::number(&r["quantity"],"quantity",1)?.ok_or_else(||invalid("Invalid quantity"))?;
        let amount=if r["amount"].is_null(){None}else{Some(operations::decimal(&r["amount"])?)};lines.push(native::ReturnLine{row_id,quantity,amount});
    }
    let(mut c,o,t)=s.scoped(&h).await?;
    let v=native::reverse_as(&mut c.client,o,t.as_deref(),id,&lines,comment(&body["comment"])?,&auth::agent(&h),operations::request_id(&body)?.as_deref()).await?;
    Ok((StatusCode::CREATED,Json(json!({"data":v}))))
}
async fn lookup(State(s):State<PgState>,h:HeaderMap, Query(f):Query<Search>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::lookup(&tx,o,&f.q).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(v))
}
async fn category_properties(State(s):State<PgState>,h:HeaderMap, Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::category_properties(&tx,o,id).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(v))
}
async fn dictionary_values(State(s):State<PgState>,h:HeaderMap, Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::dictionary_values(&tx,o,id).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(v))
}
async fn store_contents(State(s):State<PgState>,h:HeaderMap, Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::contents_pg::contents(&tx,o,id,false).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(v))
}
async fn warehouse_contents(State(s):State<PgState>,h:HeaderMap, Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::contents_pg::contents(&tx,o,id,true).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(v))
}
async fn store_items(State(s):State<PgState>,h:HeaderMap, Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::contents_pg::all_items(&tx,o,id).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(v))
}
async fn orphans(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::orphans(&tx,o).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(v))
}
async fn conflicts(State(s):State<PgState>,h:HeaderMap, Query(f):Query<Page>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::conflicts(&tx,o,f.page.unwrap_or(1),f.per_page.unwrap_or(10)).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(v))
}
async fn regenerate_codes(State(s):State<PgState>,h:HeaderMap,Json(r):Json<crate::codes::Regenerate>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::regenerate(&tx,o,r,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn fonts(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=catalog_pg::fonts(&tx).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(v))
}
async fn option_get(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::options_pg::load(&tx,o).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(json!({"data":v})))
}
async fn uuid(State(s):State<PgState>,h:HeaderMap)->Result<String>{let _=s.scoped(&h).await?;item_write::fresh_code()}
#[derive(Deserialize)]struct Age{older_than_days:Option<i64>}
async fn delete_orphans(State(s):State<PgState>,h:HeaderMap,Query(f):Query<Age>)->Result<Json<Value>>{
    let days=crate::codes::age(f.older_than_days)?;
    let(mut c,o,t)=s.scoped(&h).await?;
    let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;
    session::check_actor(&tx,o,t.as_deref()).await?;
    let v=catalog_pg::remove_orphans(&tx,o,days).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn option_put(State(s):State<PgState>,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;
    let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;
    session::check_actor(&tx,o,t.as_deref()).await?;
    let v=super::options_pg::save(&tx,o,body,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn create_store_series(State(s):State<PgState>,h:HeaderMap,Json(body):Json<Value>)->Result<(StatusCode,Json<Value>)>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;
    super::session::check_actor(&tx,o,t.as_deref()).await?;
    let v=super::write_pg::create_series(&tx,o,body,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok((StatusCode::CREATED,Json(v)))
}
async fn create_entity(State(s):State<PgState>,h:HeaderMap,Path(kind):Path<String>,Json(body):Json<Value>)->Result<(StatusCode,Json<Value>)>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;super::session::check_actor(&tx,o,t.as_deref()).await?;
    let v=super::write_pg::save(&tx,o,&kind,None,body,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok((StatusCode::CREATED,Json(v)))
}
async fn update_entity(State(s):State<PgState>,h:HeaderMap,Path((kind,id)):Path<(String,i64)>,Json(body):Json<Value>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;super::session::check_actor(&tx,o,t.as_deref()).await?;
    let v=super::write_pg::save(&tx,o,&kind,Some(id),body,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn delete_entity(State(s):State<PgState>,h:HeaderMap,Path((kind,id)):Path<(String,i64)>)->Result<StatusCode>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;super::session::check_actor(&tx,o,t.as_deref()).await?;
    super::write_pg::delete(&tx,o,&kind,id,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(StatusCode::NO_CONTENT)
}
async fn create_value(State(s):State<PgState>,h:HeaderMap,Path(dict):Path<i64>,Json(body):Json<Value>)->Result<(StatusCode,Json<Value>)>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::write_pg::dictionary_value(&tx,o,dict,None,&body,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok((StatusCode::CREATED,Json(v)))
}
async fn update_value(State(s):State<PgState>,h:HeaderMap,Path((dict,id)):Path<(i64,i64)>,Json(body):Json<Value>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::write_pg::dictionary_value(&tx,o,dict,Some(id),&body,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn delete_value(State(s):State<PgState>,h:HeaderMap,Path((dict,id)):Path<(i64,i64)>)->Result<StatusCode>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::write_pg::delete_value(&tx,o,dict,id,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(StatusCode::NO_CONTENT)
}
async fn create_item(State(s):State<PgState>,h:HeaderMap,Json(body):Json<Value>)->Result<(StatusCode,Json<Value>)>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;super::session::check_actor(&tx,o,t.as_deref()).await?;
    let v=super::item_pg::save(&tx,o,None,body,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok((StatusCode::CREATED,Json(v)))
}
async fn update_item(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(body):Json<Value>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;super::session::check_actor(&tx,o,t.as_deref()).await?;
    let v=super::item_pg::save(&tx,o,Some(id),body,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn place_items(State(s):State<PgState>,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;super::session::check_actor(&tx,o,t.as_deref()).await?;
    let v=super::item_pg::place(&tx,o,body,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn delete_item(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<StatusCode>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;super::session::check_actor(&tx,o,t.as_deref()).await?;
    super::item_pg::delete(&tx,o,id,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(StatusCode::NO_CONTENT)
}
// Item attachment handlers (native PostgreSQL).
fn file_sql_error(e:tokio_postgres::Error)->ApiError{eprintln!("PostgreSQL attachment: {}",e.code().map(|c|c.code()).unwrap_or("unknown"));ApiError::Internal}
const FILE_ROW:&str="SELECT jsonb_build_object('id',id,'original_name',original_name,'mime',mime,'size',size,'description',description,'sha256',sha256,'created_at',created_at::text)::text FROM public.item_file WHERE item_id=$1";
async fn file_row(tx:&Transaction<'_>,item:i64,id:i64)->Result<Value>{
    let row=tx.query_opt(&format!("{FILE_ROW} AND id=$2"),&[&item,&id]).await.map_err(file_sql_error)?.ok_or(ApiError::Missing)?;
    crate::parse_json(row.get::<_,String>(0))
}
async fn file_owner(tx:&Transaction<'_>,actor:i64,item:i64)->Result<i64>{
    let owner=super::access_pg::owner(tx,actor,"item",item).await?;
    super::write_pg::catalog_lock(tx,owner,true).await?;
    if super::access_pg::authorize(tx,actor,"item",item,"modify").await?!=owner{return Err(ApiError::Forbidden)}
    Ok(owner)
}
async fn files_list(State(s):State<PgState>,h:HeaderMap,Path(item):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    super::access_pg::authorize(&tx,o,"item",item,"view").await?;
    let data=tx.query(&format!("{FILE_ROW} ORDER BY id"),&[&item]).await.map_err(file_sql_error)?.into_iter().map(|r|crate::parse_json(r.get::<_,String>(0))).collect::<Result<Vec<_>>>()?;
    tx.commit().await.map_err(file_sql_error)?;Ok(Json(json!({"data":data})))
}
async fn file_persist(tx:&Transaction<'_>,actor:i64,item:i64,storage:crate::media::ImageStore,u:crate::item_files::Upload,agent:&str)->Result<(Value,bool)>{
    let owner=file_owner(tx,actor,item).await?;
    let crate::item_files::Upload{name,bytes,hash,key,mime}=u;
    let size=bytes.len() as i64;let k=key.clone();
    tokio::task::spawn_blocking(move||storage.put(&k,&bytes,mime)).await.map_err(|_|ApiError::Internal)??;
    let changed=tx.execute("INSERT INTO public.item_file(item_id,path,sha256,mime,original_name,size) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(item_id,sha256) DO NOTHING",&[&item,&key,&hash,&mime,&name,&size]).await.map_err(file_sql_error)?;
    let id:i64=tx.query_one("SELECT id FROM public.item_file WHERE item_id=$1 AND sha256=$2",&[&item,&hash]).await.map_err(file_sql_error)?.get(0);
    if changed>0{super::media_pg::audit_as(tx,actor,owner,"item",item,"file.attached",json!({"file_id":id}),agent).await?;}
    Ok((file_row(tx,item,id).await?,changed>0))
}
async fn files_upload(State(s):State<PgState>,h:HeaderMap,Path(item):Path<i64>,m:Multipart)->Result<(StatusCode,Json<Value>)>{
    let storage=s.storage.clone().ok_or(ApiError::Missing)?;
    let(mut c,actor,t)=s.scoped(&h).await?;let u=crate::item_files::multipart(m).await?;
    let tx=c.client.transaction().await.map_err(file_sql_error)?;session::check_actor(&tx,actor,t.as_deref()).await?;
    let (v,attached)=file_persist(&tx,actor,item,storage,u,&auth::agent(&h)).await?;
    tx.commit().await.map_err(file_sql_error)?;
    Ok((if attached{StatusCode::CREATED}else{StatusCode::OK},Json(json!({"data":v,"attached":attached}))))
}
async fn create_item_with_files(State(s):State<PgState>,h:HeaderMap,m:Multipart)->Result<(StatusCode,Json<Value>)>{
    let(mut c,actor,t)=s.scoped(&h).await?;
    let (body,uploads)=crate::item_files::create_payload(m).await?;
    let tx=c.client.transaction().await.map_err(file_sql_error)?;session::check_actor(&tx,actor,t.as_deref()).await?;
    let agent=auth::agent(&h);
    let result=super::item_pg::save(&tx,actor,None,body,&agent).await?;
    let item=result["data"]["payload"]["id"].as_i64().ok_or(ApiError::Internal)?;
    for u in uploads{
        file_persist(&tx,actor,item,s.storage.clone().ok_or(ApiError::Missing)?,u,&agent).await?;
    }
    tx.commit().await.map_err(file_sql_error)?;
    Ok((StatusCode::CREATED,Json(result)))
}
async fn files_download(State(s):State<PgState>,h:HeaderMap,Path((item,id)):Path<(i64,i64)>)->Result<Response>{
    let storage=s.storage.clone().ok_or(ApiError::Missing)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    super::access_pg::authorize(&tx,o,"item",item,"view").await?;
    let key:String=tx.query_opt("SELECT path FROM public.item_file WHERE item_id=$1 AND id=$2",&[&item,&id]).await.map_err(file_sql_error)?.ok_or(ApiError::Missing)?.get(0);
    if !crate::item_files::valid_key(&key){return Err(ApiError::Missing)}
    tx.commit().await.map_err(file_sql_error)?;
    tokio::task::spawn_blocking(move||crate::item_files::response(&key,storage.read(&key)?)).await.map_err(|_|ApiError::Internal)?
}
async fn files_edit(State(s):State<PgState>,h:HeaderMap,Path((item,id)):Path<(i64,i64)>,Json(v):Json<Value>)->Result<Json<Value>>{
    let d=crate::item_files::description(v.get("description").ok_or(ApiError::Bad("Требуется описание файла"))?)?;
    let(mut c,actor,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(file_sql_error)?;session::check_actor(&tx,actor,t.as_deref()).await?;
    let owner=file_owner(&tx,actor,item).await?;
    if tx.execute("UPDATE public.item_file SET description=$1,updated_at=CURRENT_TIMESTAMP WHERE item_id=$2 AND id=$3",&[&d,&item,&id]).await.map_err(file_sql_error)?==0{return Err(ApiError::Missing)}
    super::media_pg::audit_as(&tx,actor,owner,"item",item,"file.updated",json!({"file_id":id}),&auth::agent(&h)).await?;
    let v=file_row(&tx,item,id).await?;tx.commit().await.map_err(file_sql_error)?;Ok(Json(json!({"data":v})))
}
async fn files_remove(State(s):State<PgState>,h:HeaderMap,Path((item,id)):Path<(i64,i64)>)->Result<StatusCode>{
    let(mut c,actor,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(file_sql_error)?;session::check_actor(&tx,actor,t.as_deref()).await?;
    let owner=file_owner(&tx,actor,item).await?;
    if tx.execute("DELETE FROM public.item_file WHERE item_id=$1 AND id=$2",&[&item,&id]).await.map_err(file_sql_error)?==0{return Err(ApiError::Missing)}
    super::media_pg::audit_as(&tx,actor,owner,"item",item,"file.detached",json!({"file_id":id}),&auth::agent(&h)).await?;
    tx.commit().await.map_err(file_sql_error)?;Ok(StatusCode::NO_CONTENT)
}

async fn upload_body(s:PgState,h:HeaderMap,m:Multipart,entity:Option<(String,i64)>)->Result<(StatusCode,Json<Value>)>{
    let storage=s.storage.clone().ok_or(ApiError::Missing)?;
    let(mut c,o,t)=s.scoped(&h).await?;let(name,b)=super::media_pg::multipart(m).await?;
    let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;super::session::check_actor(&tx,o,t.as_deref()).await?;
    let v=super::media_pg::upload(&tx,o,storage,name,b,entity.as_ref().map(|(k,id)|(k.as_str(),*id)),&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok((if v["attached"]==false{StatusCode::OK}else{StatusCode::CREATED},Json(v)))
}
async fn upload(State(s):State<PgState>,h:HeaderMap,m:Multipart)->Result<(StatusCode,Json<Value>)>{upload_body(s,h,m,None).await}
async fn upload_link(State(s):State<PgState>,Path((k,id)):Path<(String,i64)>,h:HeaderMap,m:Multipart)->Result<(StatusCode,Json<Value>)>{upload_body(s,h,m,Some((k,id))).await}
async fn image_edit(State(s):State<PgState>,Path((k,id,img)):Path<(String,i64,i64)>,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;super::session::check_actor(&tx,o,t.as_deref()).await?;
    let v=super::media_pg::edit(&tx,o,&k,id,img,body,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn image_remove(State(s):State<PgState>,Path((k,id,img)):Path<(String,i64,i64)>,h:HeaderMap)->Result<StatusCode>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;super::session::check_actor(&tx,o,t.as_deref()).await?;
    super::media_pg::remove(&tx,o,&k,id,img,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(StatusCode::NO_CONTENT)
}
async fn image_reorder(State(s):State<PgState>,Path((k,id)):Path<(String,i64)>,h:HeaderMap,Json(body):Json<Value>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;super::session::check_actor(&tx,o,t.as_deref()).await?;
    let v=super::media_pg::reorder(&tx,o,&k,id,body,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn vendor_logo(State(s):State<PgState>,Path(id):Path<i64>,h:HeaderMap,m:Multipart)->Result<Json<Value>>{
    let storage=s.storage.clone().ok_or(ApiError::Missing)?;
    let(mut c,o,t)=s.scoped(&h).await?;let(name,b)=super::media_pg::multipart(m).await?;
    let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::write_pg::reference(&tx,o,"vendor",Some(id)).await?;
    let img=super::media_pg::persist(&tx,o,storage,name,b).await?;
    let v=super::media_pg::logo(&tx,o,id,Some(img["id"].as_i64().ok_or(ApiError::Internal)?),&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn vendor_logo_remove(State(s):State<PgState>,Path(id):Path<i64>,h:HeaderMap)->Result<StatusCode>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::media_pg::logo(&tx,o,id,None,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(StatusCode::NO_CONTENT)
}
async fn original(State(s):State<PgState>,Path(filename):Path<String>,h:HeaderMap)->Result<Response>{
    let storage=s.storage.clone().ok_or(ApiError::Missing)?;
    let(mut c,o,t)=s.scoped_impl(&h,true).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let mime=super::media_pg::original_mime(&tx,o,&filename).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;drop(c);
    super::media_pg::original(storage,filename,mime).await
}
async fn thumb(State(s):State<PgState>,Path((key,hash)):Path<(String,String)>,h:HeaderMap)->Result<Response>{
    let storage=s.storage.clone().ok_or(ApiError::Missing)?;
    let(mut c,o,t)=s.scoped_impl(&h,true).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::media_pg::thumb_info(&tx,o,&key,&hash).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;drop(c);
    crate::thumbnails::preview(storage,key,hash,v).await
}
// Native label catalog. All mutations share the per-owner transaction lock.

async fn label_choices(State(s):State<PgState>,h:HeaderMap,Query(q):Query<crate::labels::ChoicesQuery>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::labels_pg::choices(&tx,o,q).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn label_listing(s:PgState,h:HeaderMap,presets:bool,page:Option<u32>,limit:u32)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::labels_pg::listing(&tx,o,presets,page,limit).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn presets(State(s):State<PgState>,h:HeaderMap,Query(f):Query<Page>)->Result<Json<Value>>{label_listing(s,h,true,Some(f.page.unwrap_or(1)),f.per_page.unwrap_or(10)).await}
async fn sets(State(s):State<PgState>,h:HeaderMap,Query(f):Query<Page>)->Result<Json<Value>>{label_listing(s,h,false,Some(f.page.unwrap_or(1)),f.per_page.unwrap_or(10)).await}
async fn all_sets(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{label_listing(s,h,false,None,10).await}
async fn label_detail(s:PgState,h:HeaderMap,id:i64,presets:bool)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let mut v=if presets{super::labels_pg::preset(&tx,o,id,false).await?}else{super::labels_pg::set(&tx,o,id).await?};
    if presets{v["style_can_edit_global"]=json!(o==s.admin);}
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(json!({"data":v})))
}
async fn get_preset(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{label_detail(s,h,id,true).await}
async fn get_set(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{label_detail(s,h,id,false).await}
async fn save_label(s:PgState,h:HeaderMap,id:Option<i64>,presets:bool,body:Value)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let agent=auth::agent(&h);
    let v=if presets{super::labels_pg::save_preset(&tx,o,id,body,&agent).await?}else{super::labels_pg::save_set(&tx,o,id,body,&agent).await?};
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn create_preset(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<(StatusCode,Json<Value>)>{Ok((StatusCode::CREATED,save_label(s,h,None,true,v).await?))}
async fn update_preset(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(v):Json<Value>)->Result<Json<Value>>{save_label(s,h,Some(id),true,v).await}
async fn update_style(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(edit):Json<crate::labels::StyleEdit>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::labels_pg::edit_style(&tx,o,id,o==s.admin,edit,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn create_set(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<(StatusCode,Json<Value>)>{Ok((StatusCode::CREATED,save_label(s,h,None,false,v).await?))}
async fn update_set(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(v):Json<Value>)->Result<Json<Value>>{save_label(s,h,Some(id),false,v).await}
async fn delete_label(s:PgState,h:HeaderMap,id:i64,presets:bool)->Result<StatusCode>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let agent=auth::agent(&h);
    if presets{super::labels_pg::remove_preset(&tx,o,id,&agent).await?}else{super::labels_pg::remove_set(&tx,o,id,&agent).await?}
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(StatusCode::NO_CONTENT)
}
async fn delete_preset(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<StatusCode>{delete_label(s,h,id,true).await}
async fn delete_set(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<StatusCode>{delete_label(s,h,id,false).await}
async fn create_blank(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<(StatusCode,Json<Value>)>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::labels_pg::blank(&tx,o,v,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok((StatusCode::CREATED,Json(v)))
}
async fn label_link(s:PgState,h:HeaderMap,id:i64,k:String,target:i64,attach:bool)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::labels_pg::link(&tx,o,id,&k,target,attach).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn attach_label_batch(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(v):Json<Value>)->Result<Json<Value>>{
    let targets=crate::labels::batch_targets(&v)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    for(k,target)in &targets{super::labels_pg::link(&tx,o,id,k,*target,true).await?;}
    tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(Json(json!({"attached":targets.len()})))
}
async fn attach_label(State(s):State<PgState>,h:HeaderMap,Path((id,k,target)):Path<(i64,String,i64)>)->Result<Json<Value>>{label_link(s,h,id,k,target,true).await}
async fn detach_label(State(s):State<PgState>,h:HeaderMap,Path((id,k,target)):Path<(i64,String,i64)>)->Result<Json<Value>>{label_link(s,h,id,k,target,false).await}


async fn generate_labels(State(s):State<PgState>,h:HeaderMap,Json(body):Json<Value>)->Result<Response>{
    let(mut c,o,t)=s.scoped(&h).await?;
    let count=body["labels"].as_array().map(Vec::len).unwrap_or(0);
    let bytes=crate::label_pdf::build(body).await?;
    let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::labels_pg::print_audit(&tx,o,count,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;
    Ok(crate::label_pdf::response(bytes,"labels.pdf"))
}
async fn shared_label_sets(State(s):State<PgState>,h:HeaderMap,Query(f):Query<Page>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::labels_pg::shared_sets(&tx,o,f.page.unwrap_or(1),f.per_page.unwrap_or(10)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn shared_label_collisions(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let owner=super::labels_pg::shared_set_owner(&tx,o,id).await?;
    let has_collisions=catalog_pg::label_conflicts(&tx,owner,id).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(json!({"has_collisions":has_collisions})))
}
async fn generate_shared_set(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Query(format):Query<crate::label_pdf::PrintFormat>)->Result<Response>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let owner=super::labels_pg::shared_set_owner(&tx,o,id).await?;
    super::write_pg::catalog_lock(&tx,owner,true).await?;
    if super::labels_pg::shared_set_owner(&tx,o,id).await?!=owner{return Err(ApiError::Forbidden)}
    // Serialize the print snapshot with set links and code mutations, too.
    tx.batch_execute("LOCK TABLE public.label_list,public.label_preset,public.label_list_m2m_item,public.label_list_m2m_store,public.code IN SHARE MODE").await.map_err(|_|ApiError::Internal)?;
    if super::labels_pg::shared_set_owner(&tx,o,id).await?!=owner{return Err(ApiError::Forbidden)}
    let body=super::labels_pg::print_job_for_actor(&tx,owner,o,id).await?;
    super::write_pg::audit_as(&tx,"label_list",o,owner,id,"generated",json!({"count":body["labels"].as_array().map(Vec::len).unwrap_or(0),"shared":true}),&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;drop(c);
    crate::label_pdf::print_response(body,format).await
}
async fn generate_set(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Query(format):Query<crate::label_pdf::PrintFormat>)->Result<Response>{
    let(mut c,o,t)=s.scoped(&h).await?;
    let tx=read(&mut c.client,o,t.as_deref()).await?;
    let body=super::labels_pg::print_job(&tx,o,id).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;drop(c);
    crate::label_pdf::print_response(body,format).await
}
async fn orphan_preview(State(s):State<PgState>,h:HeaderMap,Query(f):Query<Age>)->Result<Response>{
    let(mut c,o,t)=s.scoped(&h).await?;
    let tx=read(&mut c.client,o,t.as_deref()).await?;
    let body=super::labels_pg::orphan_print_job(&tx,o,f.older_than_days.unwrap_or(0)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;drop(c);
    let total=body["total"].as_i64().unwrap_or(0);
    let rendered=body["labels"].as_array().map(Vec::len).unwrap_or(0);
    let mut res=crate::label_pdf::response(crate::label_pdf::build(body).await?,"orphaned-codes.pdf");
    res.headers_mut().insert("x-codes-total",total.to_string().parse().map_err(|_|ApiError::Internal)?);
    res.headers_mut().insert("x-codes-rendered",rendered.to_string().parse().map_err(|_|ApiError::Internal)?);
    Ok(res)
}

async fn trash_counts(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::trash_pg::counts(&tx,o,o==s.admin).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn trash_list(State(s):State<PgState>,h:HeaderMap,Path(k):Path<String>,Query(f):Query<Page>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::trash_pg::listing(&tx,o,o==s.admin,&k,f.page.unwrap_or(1),f.per_page.unwrap_or(10)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn trash_restore(State(s):State<PgState>,h:HeaderMap,Path(k):Path<String>,Json(v):Json<Value>)->Result<Json<Value>>{
    let ids=crate::trash::ids(&v)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::trash_pg::restore(&tx,o,o==s.admin,&k,ids,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn trash_purge(State(s):State<PgState>,h:HeaderMap,Path(k):Path<String>,Json(v):Json<Value>)->Result<Json<Value>>{
    let ids=crate::trash::ids(&v)?;
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::write_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::trash_pg::purge(&tx,o,&k,ids,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}

async fn user_listing(s:PgState,h:HeaderMap,page:Option<u32>,limit:u32)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::listing(&tx,page,limit).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn users(State(s):State<PgState>,h:HeaderMap,Query(f):Query<Page>)->Result<Json<Value>>{user_listing(s,h,Some(f.page.unwrap_or(1)),f.per_page.unwrap_or(10)).await}
async fn all_users(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{user_listing(s,h,None,10).await}
async fn user_detail(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=session::profile(&tx,id).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(json!({"data":v})))
}
async fn save_user(s:PgState,h:HeaderMap,id:Option<i64>,p:crate::users::Patch)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;
    super::users_pg::allowed(o,s.admin,id)?;
    if o==s.admin&&id==Some(o)&&p.password.as_ref().is_some_and(|v|!v.is_empty())&&!s.limit.lock().map_err(|_|ApiError::Internal)?.allow(){return Err(ApiError::RateLimited)}
    let encoded=super::users_pg::encoded(&p).await?;
    let tx=super::users_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::save(&tx,o,s.admin,id,p,encoded,t.as_deref(),&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn create_user(State(s):State<PgState>,h:HeaderMap,Json(p):Json<crate::users::Patch>)->Result<(StatusCode,Json<Value>)>{Ok((StatusCode::CREATED,save_user(s,h,None,p).await?))}
async fn update_user(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(p):Json<crate::users::Patch>)->Result<Json<Value>>{save_user(s,h,Some(id),p).await}
async fn delete_user(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<StatusCode>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::users_pg::begin(&mut c.client,o,t.as_deref()).await?;
    super::users_pg::remove(&tx,o,s.admin,id,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(StatusCode::NO_CONTENT)
}
async fn preview_ownership(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;if o!=s.admin{return Err(ApiError::Forbidden)}
    let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::ownership_preview(&tx,o,s.admin,id).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn preview_transfer(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(p):Json<crate::users::TransferTarget>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;if o!=s.admin{return Err(ApiError::Forbidden)}
    let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::transfer_preview(&tx,o,s.admin,id,p.target_id).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn apply_transfer(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(p):Json<crate::users::TransferConfirmation>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;if o!=s.admin{return Err(ApiError::Forbidden)}
    if !s.limit.lock().map_err(|_|ApiError::Internal)?.allow(){return Err(ApiError::RateLimited)}
    let tx=super::users_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::transfer(&tx,o,s.admin,id,p,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn list_objects(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Query(p):Query<crate::users::ObjectListQuery>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;if o!=s.admin{return Err(ApiError::Forbidden)}
    let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::object_list(&tx,o,s.admin,id,&p).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn preview_object(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(p):Json<crate::users::ObjectTarget>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;if o!=s.admin{return Err(ApiError::Forbidden)}
    let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::object_preview(&tx,o,s.admin,id,&p).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn apply_object(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(p):Json<crate::users::ObjectConfirmation>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;if o!=s.admin{return Err(ApiError::Forbidden)}
    if !s.limit.lock().map_err(|_|ApiError::Internal)?.allow(){return Err(ApiError::RateLimited)}
    let tx=super::users_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::object_apply(&tx,o,s.admin,id,p,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn recovery_users(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;if o!=s.admin{return Err(ApiError::Forbidden)}
    let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::recovery_rows(&tx).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn recover_user(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(confirmation):Json<crate::users::RecoveryConfirmation>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;if o!=s.admin||id==s.admin{return Err(ApiError::Forbidden)}
    if !s.limit.lock().map_err(|_|ApiError::Internal)?.allow(){return Err(ApiError::RateLimited)}
    let tx=super::users_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::recover(&tx,o,s.admin,id,&auth::agent(&h),confirmation).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn block_user(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(p):Json<crate::users::BlockPatch>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=super::users_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::set_blocked(&tx,o,s.admin,id,p.blocked,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn user_avatar(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,m:Multipart)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;
    super::users_pg::allowed(o,s.admin,Some(id))?;
    let storage=s.storage.clone().ok_or(ApiError::Missing)?;
    let(name,bytes)=super::media_pg::multipart(m).await?;
    let tx=super::users_pg::begin(&mut c.client,o,t.as_deref()).await?;
    let v=super::users_pg::avatar(&tx,o,s.admin,id,storage,name,bytes,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}

async fn audit_query(s:PgState,h:HeaderMap,f:crate::audit::Filter,mode:u8)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=match mode{
        0=>super::audit_pg::listing(&tx,o,&f).await?,
        1=>super::audit_pg::stats(&tx,o,&f).await?,
        2=>super::audit_pg::partial(&tx,o,&f).await?,
        _=>super::audit_pg::balance(&tx,o,&f).await?
    };
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn audit_list(State(s):State<PgState>,h:HeaderMap,Query(f):Query<crate::audit::Filter>)->Result<Json<Value>>{audit_query(s,h,f,0).await}
async fn audit_stats(State(s):State<PgState>,h:HeaderMap,Query(f):Query<crate::audit::Filter>)->Result<Json<Value>>{audit_query(s,h,f,1).await}
async fn audit_partial(State(s):State<PgState>,h:HeaderMap,Query(f):Query<crate::audit::Filter>)->Result<Json<Value>>{audit_query(s,h,f,2).await}
async fn audit_balance(State(s):State<PgState>,h:HeaderMap,Query(f):Query<crate::audit::Filter>)->Result<Json<Value>>{audit_query(s,h,f,3).await}
pub(super) fn router(profile:Value,owner:i64,admin:i64)->Router{router_with_storage(profile,owner,admin,None)}
pub(super) fn router_with_storage(profile:Value,owner:i64,admin:i64,storage:Option<crate::media::ImageStore>)->Router{
    build(profile,owner,admin,storage,None,None)
}
async fn admin_runtime(s:&PgState,h:&HeaderMap)->Result<crate::system::Runtime>{
    let(_c,o,_t)=s.scoped(h).await?;
    if o!=s.admin{return Err(ApiError::Forbidden)}
    s.runtime.clone().ok_or(ApiError::Missing)
}
async fn system_access(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(_c,o,_)=s.scoped(&h).await?;Ok(Json(json!({"allowed":o==s.admin&&s.runtime.is_some()})))
}
async fn settings(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{Ok(Json(admin_runtime(&s,&h).await?.pg_settings().await?))}
async fn save_settings(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>>{let(r,o,t)=admin_session(&s,&h).await?;Ok(Json(r.pg_save_settings(o,t,v).await?))}
async fn check_profile(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>>{let(r,o,t)=admin_session(&s,&h).await?;Ok(Json(r.pg_profile(o,t,v,false).await?))}
async fn save_profile(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>>{let(r,o,t)=admin_session(&s,&h).await?;Ok(Json(r.pg_profile(o,t,v,true).await?))}
async fn admin_session(s:&PgState,h:&HeaderMap)->Result<(crate::system::Runtime,i64,Option<String>)>{
    let(_c,actor,token)=s.scoped(h).await?;
    if actor!=s.admin{return Err(ApiError::Forbidden)}
    Ok((s.runtime.clone().ok_or(ApiError::Missing)?,actor,token))
}
async fn jobs_list(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    crate::system::list_jobs(admin_runtime(&s,&h).await?).await
}
async fn jobs_create(State(s):State<PgState>,h:HeaderMap,Json(opt):Json<crate::system::BackupJobRequest>)->Result<(StatusCode,Json<Value>)>{
    let(r,o,t)=admin_session(&s,&h).await?;crate::system::pg_start_job(r,o,t,Some(opt),None).await
}
async fn jobs_cancel(State(s):State<PgState>,h:HeaderMap,Path(id):Path<String>)->Result<Json<Value>>{
    crate::system::cancel_job(admin_runtime(&s,&h).await?,id).await
}
async fn jobs_retry(State(s):State<PgState>,h:HeaderMap,Path(id):Path<String>)->Result<(StatusCode,Json<Value>)>{
    let(r,o,t)=admin_session(&s,&h).await?;crate::system::pg_start_job(r,o,t,None,Some(id)).await
}
async fn jobs_download(State(s):State<PgState>,h:HeaderMap,Path(id):Path<String>)->Result<Response>{
    crate::system::download_job_archive(admin_runtime(&s,&h).await?,id).await
}
async fn jobs_reveal(State(s):State<PgState>,h:HeaderMap,Path(id):Path<String>,peer:Option<axum::Extension<axum::extract::ConnectInfo<crate::setup::PeerAddr>>>)->Result<Json<Value>>{
    crate::system::reveal_job_archive(admin_runtime(&s,&h).await?,id,peer.map(|axum::Extension(axum::extract::ConnectInfo(crate::setup::PeerAddr(addr)))|addr)).await
}
async fn backup_create(State(s):State<PgState>,h:HeaderMap,Json(opt):Json<crate::backup::Options>)->Result<Json<Value>>{
    let(r,o,t)=admin_session(&s,&h).await?;crate::system::pg_create_backup(r,o,t,opt).await
}
async fn backup_progress(State(s):State<PgState>,h:HeaderMap,Json(opt):Json<crate::backup::Options>)->Result<Response>{
    let(r,o,t)=admin_session(&s,&h).await?;Ok(crate::system::pg_backup_progress(r,o,t,opt))
}
async fn backup_restore(State(s):State<PgState>,h:HeaderMap,Query(q):Query<crate::system::Restore>,body:axum::body::Body)->Result<Json<Value>>{
    let(r,o,t)=admin_session(&s,&h).await?;crate::system::pg_restore(r,o,t,q,body).await
}
async fn export_pg(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<Response>{
    let(r,o,t)=admin_session(&s,&h).await?;crate::system::pg_export(r,o,t,v).await
}
async fn update_start(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>>{
    admin_runtime(&s,&h).await?;crate::system::update_download_start(v)
}
async fn update_job(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    admin_runtime(&s,&h).await?;crate::system::update_download_status()
}
async fn update_cancel(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    admin_runtime(&s,&h).await?;crate::system::update_download_cancel()
}
async fn inventory_preview(State(s):State<PgState>,h:HeaderMap,Path((kind,id)):Path<(String,i64)>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=json!(inventory_pg::snapshot(&tx,o,&kind,id).await?);
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn inventory_history(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=inventory_pg::history(&tx,o).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn inventory_detail(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=inventory_pg::detail(&tx,o,id).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn inventory_session(State(s):State<PgState>,h:HeaderMap,Path(key):Path<String>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=read(&mut c.client,o,t.as_deref()).await?;
    let v=inventory_pg::session_detail(&tx,o,&key).await?;tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn inventory_resolve(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>,Json(r):Json<crate::inventory::Resolution>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;
    session::check_actor(&tx,o,t.as_deref()).await?;
    let v=inventory_pg::resolve(&tx,o,id,r,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn inventory_remove(State(s):State<PgState>,h:HeaderMap,Path(id):Path<i64>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;
    session::check_actor(&tx,o,t.as_deref()).await?;
    let v=inventory_pg::remove(&tx,o,id,&auth::agent(&h)).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn inventory_action(State(s):State<PgState>,h:HeaderMap,Json(v):Json<crate::inventory::Action>)->Result<Json<Value>>{
    let(mut c,o,t)=s.scoped(&h).await?;
    // READ COMMITTED is intentional: the advisory lock must see the
    // preceding request's committed session even for simultaneous retries.
    let tx=c.client.transaction().await.map_err(|_|ApiError::Internal)?;
    session::check_actor(&tx,o,t.as_deref()).await?;
    let v=inventory_pg::apply(&tx,o,v).await?;
    tx.commit().await.map_err(|_|ApiError::Internal)?;Ok(Json(v))
}
async fn install_update(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>>{
    crate::system::update_install_start(admin_runtime(&s,&h).await?,v).await
}
async fn prepare_status(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    admin_runtime(&s,&h).await?;crate::system::update_prepare_status()
}
async fn prepare_release(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>>{
    admin_runtime(&s,&h).await?;crate::system::update_prepare_release(v)
}
async fn install_update_status(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    admin_runtime(&s,&h).await?;crate::system::update_install_status()
}
async fn update_status(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{
    crate::system::check_update(admin_runtime(&s,&h).await?).await
}
async fn update_preferences_get(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{crate::system::update_preferences(admin_runtime(&s,&h).await?).await}
async fn update_preferences_put(State(s):State<PgState>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>>{crate::system::update_preferences_save(admin_runtime(&s,&h).await?,v).await}
async fn update_notice_post(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{crate::system::update_notice(admin_runtime(&s,&h).await?).await}
async fn backup_list(State(s):State<PgState>,h:HeaderMap)->Result<Json<Value>>{crate::system::list_archives(admin_runtime(&s,&h).await?).await}
async fn backup_download(State(s):State<PgState>,h:HeaderMap,Path(name):Path<String>)->Result<Response>{crate::system::download_archive(admin_runtime(&s,&h).await?,name).await}
async fn check_s3(State(s):State<PgState>,h:HeaderMap,Path(id):Path<String>)->Result<Json<Value>>{crate::system::check_s3_profile(admin_runtime(&s,&h).await?,id).await}
pub(crate) fn production(profile:Value,owner:i64,admin:i64,runtime:crate::system::Runtime,frontend:Option<std::path::PathBuf>,port:u16)->Router{
    let storage=runtime.image_storage();
    build(profile,owner,admin,storage,Some(runtime),Some((frontend,port)))
}
fn build(profile:Value,owner:i64,admin:i64,storage:Option<crate::media::ImageStore>,runtime:Option<crate::system::Runtime>,production:Option<(Option<std::path::PathBuf>,u16)>)->Router{
    let lan=runtime.as_ref().and_then(|r|r.active_lan());
    let state=PgState{profile:Arc::new(profile),owner,admin,limit:Default::default(),connections:Arc::new(Semaphore::new(8)),storage,runtime};
    let api=Router::new().route("/health",get(health)).route("/version",get(crate::build_version)).route("/login",post(login)).route("/logout",post(logout))
        .route("/system/access",get(system_access)).route("/system/settings",get(settings).put(save_settings)).route("/system/update",get(update_status)).route("/system/update/preferences",get(update_preferences_get).put(update_preferences_put)).route("/system/update/notice",post(update_notice_post)).route("/system/update/download",get(update_job).post(update_start).delete(update_cancel)).route("/system/update/install",get(install_update_status).post(install_update)).route("/system/update/prepare",get(prepare_status).delete(prepare_release)).route("/system/postgres/check",post(check_profile)).route("/system/postgres/profile",post(save_profile)).route("/system/backups",get(backup_list).post(backup_create)).route("/system/backups/progress",post(backup_progress)).route("/system/backups/jobs",get(jobs_list).post(jobs_create)).route("/system/backups/jobs/{id}/cancel",post(jobs_cancel)).route("/system/backups/jobs/{id}/retry",post(jobs_retry)).route("/system/backups/jobs/{id}/archive",get(jobs_download)).route("/system/backups/jobs/{id}/reveal",post(jobs_reveal)).route("/system/backups/restore",post(backup_restore)).route("/system/backups/{name}",get(backup_download)).route("/system/postgres/export",post(export_pg)).route("/system/s3/{id}/check",post(check_s3))
        .route("/system/session",get(session_info)).route("/item",get(items).post(create_item)).route("/item/place-batch",post(place_items)).route("/item/{id}",get(item).put(update_item).delete(delete_item)).route("/search",get(search)).route("/favorites",get(favorites)).route("/favorites/{id}",get(favorite_get).put(favorite_put))
        .route("/operation",post(apply)).route("/operation/correction",post(correct)).route("/stock-operation/{id}/reverse",post(reverse))
        .route("/stock-operation",get(stock_list)).route("/stock-operation/summary",get(stock_summary)).route("/stock-operation/{id}",get(stock_detail))
        .route("/item/{id}/movements",get(movements))
        .route("/code/search",get(lookup)).route("/code",get(uuid)).route("/code/uuid",get(uuid))
        .route("/code/orphans",get(orphans).delete(delete_orphans)).route("/code/conflicts",get(conflicts)).route("/code/conflicts/regenerate",post(regenerate_codes))
        .route("/font/all",get(fonts)).route("/font",get(fonts))
        .route("/category/{id}/properties",get(category_properties)).route("/dictionary/{id}/values",get(dictionary_values).post(create_value))
        .route("/dictionary/{dict}/values/{id}",axum::routing::put(update_value).delete(delete_value))
        .route("/store/series",post(create_store_series))
        .route("/inventory",get(inventory_history).post(inventory_action)).route("/inventory/preview/{kind}/{id}",get(inventory_preview)).route("/inventory/session/{key}",get(inventory_session)).route("/inventory/{id}/resolve",post(inventory_resolve)).route("/inventory/{id}",get(inventory_detail).delete(inventory_remove))
        .route("/store/{id}/contents",get(store_contents)).route("/store/{id}/contents/items",get(store_items)).route("/warehouse/{id}/contents",get(warehouse_contents))
        .route("/item/with-files",post(create_item_with_files).layer(DefaultBodyLimit::max(crate::item_files::MAX_CREATE_BYTES+2*1024*1024)))
        .route("/item/{item}/files",get(files_list).post(files_upload).layer(DefaultBodyLimit::max(crate::item_files::MAX_FILE+1024*1024)))
        .route("/item/{item}/files/{id}",get(files_download).patch(files_edit).delete(files_remove))
        .route("/image",post(upload).layer(DefaultBodyLimit::max(21*1024*1024)))
        .route("/image/{kind}/{id}",post(upload_link).get(crate::thumbnails::legacy_redirect).layer(DefaultBodyLimit::max(21*1024*1024)))
        .route("/image/{kind}/{id}/image/{image}/alt",axum::routing::patch(image_edit))
        .route("/image/{kind}/{id}/image/{image}",axum::routing::delete(image_remove))
        .route("/image/{kind}/{id}/image/reorder",post(image_reorder))
        .route("/vendor/{id}/logo",post(vendor_logo).delete(vendor_logo_remove).layer(DefaultBodyLimit::max(21*1024*1024)))
        .route("/label-preset",get(presets).post(create_preset)).route("/label-preset/{id}",get(get_preset).put(update_preset).delete(delete_preset)).route("/label-preset/{id}/style",axum::routing::put(update_style))
        .route("/label-list",get(sets).post(create_set)).route("/label-list/all",get(all_sets)).route("/label-list/choices",get(label_choices)).route("/label-list/shared",get(shared_label_sets)).route("/label-list/shared/{id}/collisions",get(shared_label_collisions)).route("/label-list/blank",post(create_blank))
        .route("/label-list/{id}",get(get_set).put(update_set).delete(delete_set)).route("/label-list/{id}/attach-batch",post(attach_label_batch)).route("/label-list/{id}/{kind}/{target}",post(attach_label).delete(detach_label))
        .route("/label/generate",post(generate_labels)).route("/label-list/{id}/generate",get(generate_set)).route("/label-list/shared/{id}/generate",get(generate_shared_set)).route("/code/orphans/preview",get(orphan_preview))
        .route("/trash/counts",get(trash_counts)).route("/trash/{section}",get(trash_list)).route("/trash/{section}/restore",post(trash_restore)).route("/trash/{section}/purge",post(trash_purge))
        .route("/user",get(users).post(create_user)).route("/user/all",get(all_users)).route("/user/{id}",get(user_detail).put(update_user).delete(delete_user))
        .route("/user/recovery",get(recovery_users))
        .route("/user/{id}/ownership-preview",get(preview_ownership))
        .route("/user/{id}/transfer-preview",post(preview_transfer))
        .route("/user/{id}/transfer",post(apply_transfer))
        .route("/user/{id}/transfer-objects",get(list_objects))
        .route("/user/{id}/object-transfer-preview",post(preview_object))
        .route("/user/{id}/object-transfer",post(apply_object))
        .route("/user/{id}/recover",post(recover_user))
        .route("/user/{id}/blocked",axum::routing::put(block_user))
        .route("/user/{id}/avatar",post(user_avatar).layer(DefaultBodyLimit::max(21*1024*1024)))
        .route("/audit-log",get(audit_list)).route("/audit-log/stats",get(audit_stats)).route("/audit-log/partial-summary",get(audit_partial)).route("/audit-log/balance",get(audit_balance))
        .route("/item-packs/pending",get(item_pack_pending))
        .route("/item-packs/pending/{id}",axum::routing::delete(item_pack_dismiss))
        .route("/item-packs/retry",post(item_pack_retry))
        .route("/item-packs/export",post(item_pack_export))
        .route("/item-packs/progress/{id}",get(item_pack_progress))
        .route("/item-packs/cancel/{id}",post(item_pack_cancel))
        .route("/item-packs/preview",post(item_pack_preview).layer(DefaultBodyLimit::max(crate::item_pack::MAX_BYTES)))
        .route("/item-packs/import",post(item_pack_import).layer(DefaultBodyLimit::max(crate::item_pack::MAX_BYTES+5*1024*1024)))
        .route("/data-packs/categories",get(pack_export))
        .route("/data-packs/demo/{kind}",get(demo_pack))
        .route("/data-packs/bundle",get(bundle_pack_export))
        .route("/data-packs/bundle/preview",post(bundle_pack_preview).layer(DefaultBodyLimit::max(crate::data_packs::MAX_BYTES)))
        .route("/data-packs/bundle/import",post(bundle_pack_import).layer(DefaultBodyLimit::max(crate::data_packs::MAX_BYTES)))
        .route("/data-packs/locations",get(locations_pack_export))
        .route("/data-packs/locations/preview",post(locations_pack_preview).layer(DefaultBodyLimit::max(crate::data_packs::MAX_BYTES)))
        .route("/data-packs/locations/import",post(locations_pack_import).layer(DefaultBodyLimit::max(crate::data_packs::MAX_BYTES)))
        .route("/data-packs/catalog",get(catalog_pack_export))
        .route("/data-packs/catalog/preview",post(catalog_pack_preview).layer(DefaultBodyLimit::max(crate::data_packs::MAX_BYTES)))
        .route("/data-packs/catalog/import",post(catalog_pack_import).layer(DefaultBodyLimit::max(crate::data_packs::MAX_BYTES)))
        .route("/data-packs/preview",post(pack_preview).layer(DefaultBodyLimit::max(crate::data_packs::MAX_BYTES)))
        .route("/data-packs/import",post(pack_import).layer(DefaultBodyLimit::max(crate::data_packs::MAX_BYTES)))
        .route("/access",get(grants).post(create_grant)).route("/access/incoming",get(incoming_grants)).route("/access/delegated",get(delegated_grants)).route("/access/history",get(access_history)).route("/access/delegate/{id}",post(delegate_grant).delete(revoke_delegated_grant)).route("/access/warehouse/{id}",get(warehouse_grants)).route("/access/catalog/{id}",get(catalog_choices)).route("/access/{id}",axum::routing::put(update_grant).delete(delete_grant))
        .route("/option",get(option_get).put(option_put)).route("/{kind}/all",get(all)).route("/{kind}",get(listing).post(create_entity)).route("/{kind}/{id}",get(detail).put(update_entity).delete(delete_entity))
        .fallback(crate::web::not_implemented).method_not_allowed_fallback(crate::web::not_implemented)
        .with_state(state.clone());
    let mut root=Router::new().nest("/api",api).route("/files/images/src/{filename}",get(original)).route("/files/images/src/thumb/{key}/{hash}",get(thumb)).route("/health",get(health)).route("/image/{key}/{hash}",get(crate::thumbnails::legacy_redirect)).with_state(state);
    if let Some((frontend,port))=production{
        let has_frontend=frontend.is_some();
        let scanner=frontend.clone();
        let root_scanner=scanner.clone();
        root=root.route("/scanner",get(move||crate::web::scanner_at(scanner.clone())));
        if has_frontend{root=root.fallback(move|req:axum::extract::Request|crate::web::frontend_at(frontend.clone(),req));}
        else{root=root.route("/",get(move||crate::web::scanner_at(root_scanner.clone()))).fallback(crate::web::not_implemented);}
        root=root.layer(axum::middleware::from_fn(move|req:axum::extract::Request,next:axum::middleware::Next|crate::guard_network(port,has_frontend,lan,req,next)));
    }
    root
}
