//! Native catalog resources for PostgreSQL, initially owner-scoped.
//! Static PostgreSQL SQL, no SQLite compatibility functions at runtime.
use super::{Result,access_pg};
use crate::{ApiError,catalog,properties};
use serde_json::{json,Value};
use std::collections::{HashMap,HashSet};
use tokio_postgres::{GenericClient,types::ToSql};
fn db_error(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL catalog SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));
    ApiError::Internal
}
async fn many(c:&impl GenericClient,sql:&str,args:&[&(dyn ToSql+Sync)])->Result<Vec<Value>>{
    let q=format!("SELECT resource::text FROM ({sql}) AS data(resource)");
    let rows=c.query(&q,args).await.map_err(db_error)?;
    rows.into_iter().map(|r|crate::parse_json(r.get(0))).collect()
}
async fn one(c:&impl GenericClient,sql:&str,args:&[&(dyn ToSql+Sync)])->Result<Option<Value>>{
    let q=format!("SELECT resource::text FROM ({sql}) AS data(resource)");
    c.query_opt(&q,args).await.map_err(db_error)?.map(|r|crate::parse_json(r.get(0))).transpose()
}
const STORES:&str=r#"SELECT jsonb_build_object('id',id,'user_id',user_id,'title',title,'title_print',title_print,'parent_id',parent_id,'warehouse_id',warehouse_id,'warehouse_root_id',warehouse_root_id,'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT),'deleted_at',CAST(deleted_at AS TEXT)) FROM public.store WHERE user_id=$1 ORDER BY id"#;
const WAREHOUSES:&str=r#"SELECT jsonb_build_object('id',id,'user_id',user_id,'title',title,'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT),'deleted_at',CAST(deleted_at AS TEXT)) FROM public.warehouse WHERE user_id=$1 ORDER BY id"#;
const CATEGORIES:&str=r#"WITH RECURSIVE tree(root_id,id) AS (
    SELECT id,id FROM public.category WHERE user_id=$1 AND deleted_at IS NULL
    UNION
    SELECT t.root_id,x.id FROM tree t JOIN public.category x ON x.parent_id=t.id WHERE x.user_id=$1 AND x.deleted_at IS NULL
), totals AS (
    SELECT t.root_id,count(DISTINCT i.id) AS n FROM tree t JOIN public.item i ON i.category_id=t.id WHERE i.user_id=$1 AND i.deleted_at IS NULL GROUP BY t.root_id
) SELECT jsonb_build_object('id',x.id,'user_id',x.user_id,'title',x.title,'parent_id',x.parent_id,'created_at',CAST(x.created_at AS TEXT),'updated_at',CAST(x.updated_at AS TEXT),'items_count',(SELECT count(*) FROM public.item i WHERE i.user_id=x.user_id AND i.category_id=x.id AND i.deleted_at IS NULL),'items_total',COALESCE((SELECT n FROM totals WHERE root_id=x.id),0),'parent',(SELECT jsonb_build_object('id',p.id,'title',p.title,'deleted',(CASE WHEN p.deleted_at IS NULL THEN false ELSE true END)) FROM public.category p WHERE p.id=x.parent_id AND p.user_id=x.user_id),'images','[]'::jsonb) FROM public.category x WHERE x.user_id=$1 AND x.deleted_at IS NULL ORDER BY x.id"#;
const VENDORS:&str=r#"SELECT jsonb_build_object('id',v.id,'user_id',v.user_id,'title',v.title,'description',v.description,'logo_id',v.logo_id,'logo_url','/files/'||i.path,'logo_sha',i.sha256,'logo_width',i.width,'logo_height',i.height,'logo_thumbs',CASE WHEN i.mime IN('image/png','image/jpeg','image/webp','image/gif') AND i.width>0 AND i.height>0 THEN jsonb_build_object('cover',least(i.width,i.height),'contain',greatest(i.width,i.height)) ELSE NULL END,'created_at',CAST(v.created_at AS TEXT),'updated_at',CAST(v.updated_at AS TEXT)) FROM public.vendor v LEFT JOIN public.image i ON i.id=v.logo_id WHERE v.user_id=$1 AND v.deleted_at IS NULL ORDER BY v.id"#;
const UNITS:&str=r#"SELECT jsonb_build_object('id',id,'user_id',user_id,'title_short',title_short,'title_full',title_full,'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT)) FROM public.unit WHERE user_id=$1 AND deleted_at IS NULL ORDER BY id"#;
const GROUPS:&str=r#"SELECT jsonb_build_object('id',id,'user_id',user_id,'title',title,'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT),'properties_count',(SELECT count(*) FROM public.property p WHERE p.group_id=g.id AND p.user_id=g.user_id AND p.deleted_at IS NULL)) FROM public.property_group g WHERE user_id=$1 AND deleted_at IS NULL ORDER BY id"#;
const DICTS:&str=r#"SELECT jsonb_build_object('id',d.id,'user_id',d.user_id,'title',d.title,'created_at',CAST(d.created_at AS TEXT),'updated_at',CAST(d.updated_at AS TEXT),'values_count',(SELECT count(*) FROM public.dictionary_value v WHERE v.dictionary_id=d.id AND v.deleted_at IS NULL),'values',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',v.id,'dictionary_id',v.dictionary_id,'title',v.title,'created_at',CAST(v.created_at AS TEXT),'updated_at',CAST(v.updated_at AS TEXT))) FROM public.dictionary_value v WHERE v.dictionary_id=d.id AND v.deleted_at IS NULL),'[]'::jsonb)) FROM public.dictionary d WHERE d.user_id=$1 AND d.deleted_at IS NULL ORDER BY d.id"#;
const PROPERTIES:&str=r#"SELECT jsonb_build_object('id',p.id,'user_id',p.user_id,'title',p.title,'type',p.type,'type_label',p.type,'group_id',p.group_id,'unit_id',p.unit_id,'dictionary_id',p.dictionary_id,'created_at',CAST(p.created_at AS TEXT),'updated_at',CAST(p.updated_at AS TEXT),'unit',(SELECT jsonb_build_object('id',u.id,'title_short',u.title_short,'title_full',u.title_full) FROM public.unit u WHERE u.id=p.unit_id AND u.user_id=p.user_id AND u.deleted_at IS NULL),'group',(SELECT jsonb_build_object('id',g.id,'title',g.title) FROM public.property_group g WHERE g.id=p.group_id AND g.user_id=p.user_id AND g.deleted_at IS NULL),'dictionary',(SELECT jsonb_build_object('id',d.id,'title',d.title) FROM public.dictionary d WHERE d.id=p.dictionary_id AND d.user_id=p.user_id AND d.deleted_at IS NULL),'values_count',(SELECT count(*) FROM public.item_property ip JOIN public.item i ON i.id=ip.item_id WHERE ip.property_id=p.id AND i.user_id=p.user_id AND i.deleted_at IS NULL)) FROM public.property p WHERE p.user_id=$1 AND p.deleted_at IS NULL ORDER BY p.id"#;
const ITEM:&str=r#"SELECT jsonb_build_object(
 'id',i.id,'user_id',i.user_id,'title',i.title,'title_print',i.title_print,
 'store_id',i.store_id,'category_id',i.category_id,'vendor_id',i.vendor_id,
 'quantity',i.quantity,'release_code_on_writeoff',(CASE WHEN i.release_code_on_writeoff THEN true ELSE false END),
 'partial_writeoff',(CASE WHEN i.partial_writeoff THEN true ELSE false END),
 'created_at',CAST(i.created_at AS TEXT),'updated_at',CAST(i.updated_at AS TEXT),
 'deleted_at',NULL,'store_title',s.title,'category_title',cat.title,'vendor_title',v.title
 ) FROM public.item i
 LEFT JOIN public.store s ON s.id=i.store_id AND s.user_id=i.user_id AND s.deleted_at IS NULL
 LEFT JOIN public.category cat ON cat.id=i.category_id AND cat.user_id=i.user_id AND cat.deleted_at IS NULL
 LEFT JOIN public.vendor v ON v.id=i.vendor_id AND v.user_id=i.user_id AND v.deleted_at IS NULL
 WHERE i.user_id=$1 AND i.deleted_at IS NULL"#;
const STORE:&str=r#"SELECT jsonb_build_object(
 'id',id,'user_id',user_id,'title',title,'title_print',title_print,
 'parent_id',parent_id,'warehouse_id',warehouse_id,'warehouse_root_id',warehouse_root_id,
 'created_at',CAST(created_at AS TEXT),'updated_at',CAST(updated_at AS TEXT),'deleted_at',NULL
 ) FROM public.store WHERE user_id=$1 AND deleted_at IS NULL AND id=$2"#;

pub(super) async fn images(c:&impl GenericClient,owner:i64,kind:&str,id:i64)->Result<Vec<Value>>{
    if !matches!(kind,"item"|"store"|"category"|"warehouse"){return Err(ApiError::Missing)}
    let sql=format!(r#"SELECT jsonb_build_object('id',i.id,'url','/files/'||i.path,'sha256',i.sha256,'mime',i.mime,'width',i.width,'height',i.height,'size',i.size,'original_name',i.original_name,'alt',p.alt,'weight',p.weight,'created_at',CAST(i.created_at AS TEXT),'thumbs',CASE WHEN i.mime IN('image/png','image/jpeg','image/webp','image/gif') AND i.width>0 AND i.height>0 THEN jsonb_build_object('cover',least(i.width,i.height),'contain',greatest(i.width,i.height)) ELSE NULL END) FROM public.image i JOIN public.image_m2m_{kind} p ON p.image_id=i.id JOIN public.{kind} e ON e.id=p.{kind}_id WHERE e.user_id=$1 AND e.id=$2 AND i.path IS NOT NULL ORDER BY p.weight,p.id"#);
    many(c,&sql,&[&owner,&id]).await
}
async fn primary_code(c:&impl GenericClient,kind:&str,id:i64)->Result<Option<String>>{
    if !matches!(kind,"item"|"store"){return Err(ApiError::Missing)}
    Ok(c.query_opt(&format!("SELECT code FROM public.code WHERE {kind}_id=$1 ORDER BY sort,id LIMIT 1"),&[&id]).await.map_err(db_error)?.map(|r|r.get(0)))
}
fn chain(map:&HashMap<i64,Value>,start:Option<i64>)->Vec<Value>{
    let mut id=start;let mut seen=HashSet::new();let mut out=Vec::new();
    while let Some(n)=id{
        if !seen.insert(n){break}
        let Some(v)=map.get(&n) else{break};
        out.push(v.clone());id=v["parent_id"].as_i64();
    }
    out
}
pub(super) async fn property_usage(c:&impl GenericClient,o:i64,id:i64)->Result<Vec<crate::properties::PropertyUsage>>{
    let rows=c.query("SELECT ip.id,i.id,i.title,i.deleted_at IS NOT NULL,ip.value,ip.dictionary_value_id,v.title FROM public.item_property ip JOIN public.item i ON i.id=ip.item_id LEFT JOIN public.dictionary_value v ON v.id=ip.dictionary_value_id WHERE ip.property_id=$1 AND i.user_id=$2 ORDER BY i.title,i.id,ip.sort,ip.id",&[&id,&o]).await.map_err(|_|ApiError::Internal)?;
    Ok(rows.into_iter().map(|r|crate::properties::PropertyUsage{id:r.get(0),item_id:r.get(1),title:r.get(2),deleted:r.get(3),raw:r.get(4),dictionary_value_id:r.get(5),dictionary_title:r.get(6)}).collect())
}
pub(super) async fn records(c:&impl GenericClient,o:i64,kind:&str)->Result<Vec<Value>>{
    let sql=match kind{"category"=>CATEGORIES,"vendor"=>VENDORS,"warehouse"=>WAREHOUSES,"store"=>STORES,"unit"=>UNITS,"property-group"=>GROUPS,"dictionary"=>DICTS,"property"=>PROPERTIES,_=>return Err(ApiError::NotImplemented)};
    let mut list=many(c,sql,&[&o]).await?;
    if kind=="store"{
        let map=list.iter().filter_map(|v|Some((v["id"].as_i64()?,v.clone()))).collect::<HashMap<_,_>>();
        let wh=many(c,WAREHOUSES,&[&o]).await?.into_iter().filter_map(|v|Some((v["id"].as_i64()?,v))).collect::<HashMap<_,_>>();
        list.retain(|v|v["deleted_at"].is_null());
        for v in &mut list{
            let id=v["id"].as_i64().ok_or(ApiError::Internal)?;
            v["parents"]=json!(chain(&map,v["parent_id"].as_i64()));
            let root=v["warehouse_root_id"].as_i64().or(v["warehouse_id"].as_i64());
            v["warehouse"]=root.and_then(|id|wh.get(&id).cloned()).unwrap_or(Value::Null);
            v["code"]=json!(primary_code(c,kind,id).await?);v["images"]=json!(images(c,o,kind,id).await?);
            v["is_owner"]=json!(true);catalog::entity_rights(v,kind);
        }
    }
    if kind=="warehouse"{list.retain(|v|v["deleted_at"].is_null());}
    if matches!(kind,"warehouse"|"category"){
        for v in &mut list{
            v["images"]=json!(images(c,o,kind,v["id"].as_i64().ok_or(ApiError::Internal)?).await?);
            if kind=="warehouse"{v["is_owner"]=json!(true);catalog::entity_rights(v,kind);}
        }
    }
    if kind=="property"{for v in &mut list{v["type_label"]=json!(properties::label(v["type"].as_str().unwrap_or("")));}}
    Ok(list)
}
// Owner-only records remain available to write-side helpers. Public lists
// add only the exact authorized IDs, not an entire foreign owner's catalog.
pub(super) async fn visible_records(c:&impl GenericClient,actor:i64,kind:&str)->Result<Vec<Value>>{
    let mut list=records(c,actor,kind).await?;
    if !matches!(kind,"store"|"warehouse"){return Ok(list)}
    let sql=format!("{} SELECT e.user_id,e.id FROM public.{kind} e WHERE e.user_id<>$1 AND {} ORDER BY e.user_id,e.id",access_pg::TREE,access_pg::predicate(kind,"e"));
    let rows=c.query(&sql,&[&actor]).await.map_err(db_error)?;
    let mut allowed=HashMap::<i64,HashSet<i64>>::new();
    for row in rows{allowed.entry(row.get(0)).or_default().insert(row.get(1));}
    for(owner,ids)in allowed{
        for mut v in records(c,owner,kind).await?{
            if !v["id"].as_i64().is_some_and(|id|ids.contains(&id)){continue}
            // A stale warehouse_root_id must never expose an ungranted warehouse.
            if let Some(id)=v["warehouse"]["id"].as_i64(){
                if access_pg::owner(c,actor,"warehouse",id).await.is_err(){v["warehouse"]=Value::Null}
            }
            if let Some(parents)=v["parents"].as_array_mut(){parents.retain(|p|p["id"].as_i64().is_some_and(|id|ids.contains(&id)));}
            let id=v["id"].as_i64().ok_or(ApiError::Internal)?;access_pg::capabilities(c,actor,kind,id,&mut v).await?;list.push(v);
        }
    }
    Ok(list)
}
async fn related(c:&impl GenericClient,o:i64,kind:&str,id:Option<i64>)->Result<Option<Value>>{
    let Some(id)=id else{return Ok(None)};
    if !matches!(kind,"category"|"vendor"){return Err(ApiError::Missing)}
    one(c,&format!("SELECT jsonb_build_object('id',id,'title',title,'deleted',deleted_at IS NOT NULL) FROM public.{kind} WHERE user_id=$1 AND id=$2"),&[&o,&id]).await
}
pub(super) async fn payload(c:&impl GenericClient,o:i64,kind:&str,id:i64)->Result<Value>{
    let sql=match kind{"item"=>format!("{ITEM} AND i.id=$2"),"store"=>STORE.to_owned(),_=>return Err(ApiError::Missing)};
    one(c,&sql,&[&o,&id]).await?.ok_or(ApiError::Missing)
}
async fn item_properties(c:&impl GenericClient,owner:i64,id:i64)->Result<Vec<Value>>{
    let mut out=many(c,r#"SELECT jsonb_build_object('id',ip.id,'item_id',ip.item_id,'property_id',ip.property_id,'value',ip.value,'dictionary_value_id',ip.dictionary_value_id,'sort',ip.sort,
    'property',CASE WHEN p.id IS NOT NULL THEN jsonb_build_object('id',p.id,'title',p.title,'type',p.type,'unit',CASE WHEN u.id IS NOT NULL THEN jsonb_build_object('id',u.id,'title_short',u.title_short,'title_full',u.title_full) END) END,
    'dictionary_value',CASE WHEN v.id IS NOT NULL THEN jsonb_build_object('id',v.id,'title',v.title) END)
    FROM public.item_property ip JOIN public.item i ON i.id=ip.item_id AND i.user_id=$1 AND i.deleted_at IS NULL
    LEFT JOIN public.property p ON p.id=ip.property_id AND p.user_id=$1 AND p.deleted_at IS NULL
    LEFT JOIN public.unit u ON u.id=p.unit_id AND u.user_id=p.user_id AND u.deleted_at IS NULL
    LEFT JOIN public.dictionary_value v ON v.id=ip.dictionary_value_id AND v.dictionary_id=p.dictionary_id AND v.deleted_at IS NULL
    WHERE ip.item_id=$2 ORDER BY ip.property_id,ip.sort,ip.id"#,&[&owner,&id]).await?;
    for v in &mut out{
        let kind=v["property"]["type"].as_str().unwrap_or("").to_owned();
        v["value"]=json!(v["value"].as_str().and_then(|raw|properties::typed(&kind,raw)));
        if v["property"].is_object(){v["property"]["type_label"]=json!(properties::label(&kind));}
    }
    Ok(out)
}
async fn partial(c:&impl GenericClient,owner:i64,id:i64,quantity:i64)->Result<Vec<Value>>{
    let rows=c.query(r#"SELECT sp.property_id,sp.step,sp.is_full_reason,sp.sort,p.title,u.title_short,u.title_full,
        (SELECT ip.value FROM public.item_property ip WHERE ip.item_id=sp.item_id AND ip.property_id=sp.property_id ORDER BY ip.sort,ip.id LIMIT 1),r.remaining
        FROM public.item_partial_property sp JOIN public.item i ON i.id=sp.item_id AND i.user_id=$1 AND i.deleted_at IS NULL
        LEFT JOIN public.property p ON p.id=sp.property_id AND p.user_id=$1 AND p.deleted_at IS NULL
        LEFT JOIN public.unit u ON u.id=p.unit_id AND u.user_id=p.user_id AND u.deleted_at IS NULL
        LEFT JOIN public.item_partial_remaining r ON r.item_id=sp.item_id AND r.property_id=sp.property_id
        WHERE sp.item_id=$2 ORDER BY sp.sort,sp.property_id"#,&[&owner,&id]).await.map_err(db_error)?;
    let mut out=Vec::new();
    for row in rows{
        if let Some(v)=properties::partial_resource(quantity,row.get(0),row.get(1),row.get(2),row.get(3),row.get(4),row.get(5),row.get(6),row.get(7),row.get(8))?{out.push(v);}
    }
    Ok(out)
}
async fn item_resource(c:&impl GenericClient,o:i64,item:Value)->Result<Value>{
    let id=item["id"].as_i64().ok_or(ApiError::Internal)?;
    let code=primary_code(c,"item",id).await?;
    let parents=if let Some(start)=item["store_id"].as_i64(){
        let rows=many(c,r#"WITH RECURSIVE tree(id) AS (
            SELECT id FROM public.store WHERE id=$2 AND user_id=$1
            UNION SELECT s.parent_id FROM public.store s JOIN tree t ON t.id=s.id WHERE s.user_id=$1 AND s.parent_id IS NOT NULL
        ) SELECT jsonb_build_object('id',s.id,'title',s.title,'title_print',s.title_print,'user_id',s.user_id,
            'parent_id',s.parent_id,'warehouse_id',s.warehouse_id,'warehouse_root_id',s.warehouse_root_id,
            'created_at',s.created_at::text,'updated_at',s.updated_at::text,'deleted_at',s.deleted_at::text,'deleted',s.deleted_at IS NOT NULL)
        FROM public.store s JOIN tree t ON t.id=s.id WHERE s.user_id=$1"#,&[&o,&start]).await?;
        let map=rows.into_iter().filter_map(|v|Some((v["id"].as_i64()?,v))).collect::<HashMap<_,_>>();chain(&map,Some(start))
    }else{Vec::new()};
    let cat=related(c,o,"category",item["category_id"].as_i64()).await?;
    let vendor=related(c,o,"vendor",item["vendor_id"].as_i64()).await?;
    let img=images(c,o,"item",id).await?;
    let partial=partial(c,o,id,item["quantity"].as_i64().unwrap_or(1)).await?;
    Ok(json!({"type":"item","payload":item,"code":code,"store":if parents.is_empty(){Value::Null}else{json!(parents)},"category":cat,"vendor":vendor,"images":img,"partial":partial,"rights":["view","modify","move","catalog","replenish","writeoff","correct","return","delete"],"is_owner":true,"can_edit":true,"can_move":true,"can_delete":true,"can_create":false,"can_stock":true,"can_replenish":true,"can_writeoff":true,"can_correct":true,"can_return":true}))
}
pub(super) async fn item_detail(c:&impl GenericClient,o:i64,id:i64)->Result<Value>{
    let actor=o;
    let o=access_pg::owner(c,actor,"item",id).await?;
    let item=payload(c,o,"item",id).await?;
    let codes=c.query("SELECT code FROM public.code WHERE item_id=$1 ORDER BY sort,id",&[&id]).await.map_err(db_error)?.into_iter().map(|r|r.get::<_,String>(0)).collect::<Vec<_>>();
    let mut r=item_resource(c,o,item).await?;
    r["properties"]=json!(item_properties(c,o,id).await?);r["code"]=json!(codes.first());r["codes"]=json!(codes);
    if actor!=o{access_pg::capabilities(c,actor,"item",id,&mut r).await?;}
    Ok(json!({"data":r}))
}
pub(super) async fn items(c:&impl GenericClient,o:i64,page:u32,limit:u32,category:Option<i64>,vendor:Option<i64>,store:Option<i64>)->Result<Value>{
    let page=page.max(1);let limit=limit.clamp(1,100);
    let where_clause=" AND ($2::bigint IS NULL OR i.category_id IN (WITH RECURSIVE tree(id) AS (SELECT id FROM public.category WHERE id=$2 AND user_id=$1 AND deleted_at IS NULL UNION SELECT c.id FROM public.category c JOIN tree t ON c.parent_id=t.id WHERE c.user_id=$1 AND c.deleted_at IS NULL) SELECT id FROM tree)) AND ($3::bigint IS NULL OR i.vendor_id=$3) AND ($4::bigint IS NULL OR i.store_id=$4)";
    let predicate=access_pg::predicate("item","i");
    let total:i64=c.query_one(&format!("{} SELECT count(*) FROM public.item i WHERE {predicate}{where_clause}",access_pg::TREE),&[&o,&category,&vendor,&store]).await.map_err(db_error)?.get(0);
    let sql=ITEM.replace("i.user_id=$1 AND i.deleted_at IS NULL",&predicate);
    let rows=many(c,&format!("{} {sql}{where_clause} ORDER BY i.id DESC LIMIT $5 OFFSET $6",access_pg::TREE),&[&o,&category,&vendor,&store,&i64::from(limit),&(i64::from(page-1)*i64::from(limit))]).await?;
    let mut out=Vec::new();for row in rows{
        let owner=row["user_id"].as_i64().ok_or(ApiError::Internal)?;
        let mut v=item_resource(c,owner,row).await?;
        if owner!=o{let id=v["payload"]["id"].as_i64().ok_or(ApiError::Internal)?;access_pg::capabilities(c,o,"item",id,&mut v).await?;}
        out.push(v);
    }
    Ok(catalog::pagination(out,page,limit,total))
}
pub(super) async fn search(c:&impl GenericClient,o:i64,q:&str)->Result<Value>{
    let q=q.trim().to_lowercase();
    if q.chars().count()>1000{return Err(ApiError::Bad("Query too long"))}
    let words=q.split(|c:char|!c.is_alphanumeric()).filter(|w|!w.is_empty()).map(str::to_owned).collect::<Vec<_>>();
    if words.is_empty(){return Ok(json!({"data":[]}))}
    // Native server-side ranking. strpos implements the same substring match,
    // with no wildcard interpretation and no mandatory extension.
    let sql=format!(r#"{}, candidates AS (
        SELECT 'item' AS kind,i.id,i.title,i.user_id FROM public.item i WHERE {}
        UNION ALL SELECT 'store',s.id,s.title,s.user_id FROM public.store s WHERE {}
    ), ranked AS (
        SELECT kind,id,user_id,CASE WHEN lower(title)=$2 THEN 1.0::float8 ELSE
          (SELECT count(*)::float8/cardinality($3::text[]) FROM unnest($3::text[]) word WHERE strpos(lower(title),word)>0) END AS rank,
          CASE WHEN lower(title)=$2 THEN 1.0::float8 ELSE 0.0::float8 END AS sim FROM candidates
    ) SELECT kind,id,rank,sim,user_id FROM ranked WHERE rank>0 ORDER BY rank DESC,sim DESC,kind,id"#,access_pg::TREE.trim_end(),access_pg::predicate("item","i"),access_pg::predicate("store","s"));
    let rows=c.query(&sql,&[&o,&q,&words]).await.map_err(db_error)?;
    let mut out=Vec::new();
    for row in rows{
        let kind:String=row.get(0);let id:i64=row.get(1);
        let actual:i64=row.get(4);
        let mut p=payload(c,actual,&kind,id).await?;
        p["images"]=json!(images(c,actual,&kind,id).await?);p["code"]=json!(primary_code(c,&kind,id).await?);
        p["rights"]=json!(["view","modify","move","catalog","replenish","writeoff","correct","return","delete"]);p["is_owner"]=json!(true);p["can_edit"]=json!(true);p["can_move"]=json!(true);p["can_delete"]=json!(true);
        if kind=="item"{crate::access::stock_flags(&mut p,[true;4]);}
        if actual!=o{access_pg::capabilities(c,o,&kind,id,&mut p).await?;}
        out.push(json!({"type":kind,"rank":row.get::<_,f64>(2),"sim":row.get::<_,f64>(3),"payload":p}));
    }
    Ok(json!({"data":out}))
}

pub(super) async fn favorites(c:&impl GenericClient,o:i64)->Result<Value>{
    let sql=format!("{} SELECT i.id,i.user_id FROM public.item_favorite f JOIN public.item i ON i.id=f.item_id WHERE f.user_id=$1 AND ({}) ORDER BY f.sort_order,f.id",access_pg::TREE,access_pg::predicate("item","i"));
    let rows=c.query(&sql,&[&o]).await.map_err(db_error)?;
    let mut out=Vec::new();
    for row in rows{
        let id:i64=row.get(0);let owner:i64=row.get(1);
        let mut p=payload(c,owner,"item",id).await?;
        p["images"]=json!(images(c,owner,"item",id).await?);
        p["code"]=json!(primary_code(c,"item",id).await?);
        scan_rights(&mut p,"item");
        if owner!=o{access_pg::capabilities(c,o,"item",id,&mut p).await?;}
        out.push(json!({"type":"item","rank":1.0,"sim":1.0,"payload":p}));
    }
    Ok(json!({"data":out}))
}
pub(super) async fn favorite_get(c:&impl GenericClient,o:i64,id:i64)->Result<Value>{
    access_pg::owner(c,o,"item",id).await?;
    let order=c.query_opt("SELECT sort_order FROM public.item_favorite WHERE user_id=$1 AND item_id=$2",&[&o,&id]).await.map_err(db_error)?.map(|r|r.get::<_,i32>(0));
    Ok(json!({"data":crate::favorites::state(order)}))
}
pub(super) async fn favorite_put(tx:&tokio_postgres::Transaction<'_>,o:i64,id:i64,v:crate::favorites::FavoriteUpdate,agent:&str)->Result<Value>{
    tx.query_one("SELECT pg_advisory_xact_lock($1)",&[&o]).await.map_err(db_error)?;
    let before=favorite_get(tx,o,id).await?;
    let next=if v.favorite{Some(v.sort_order)}else{None};
    let after=crate::favorites::state(next);
    if before["data"]!=after{
        if let Some(order)=next{
            tx.execute("INSERT INTO public.item_favorite(user_id,item_id,sort_order) VALUES($1,$2,$3) ON CONFLICT(user_id,item_id) DO UPDATE SET sort_order=excluded.sort_order",&[&o,&id,&order]).await.map_err(db_error)?;
        }else{
            tx.execute("DELETE FROM public.item_favorite WHERE user_id=$1 AND item_id=$2",&[&o,&id]).await.map_err(db_error)?;
        }
        tx.execute("INSERT INTO public.audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) VALUES($1,$1,$1,'item.favorite.updated',$2::text::jsonb,'127.0.0.1',$3,CURRENT_TIMESTAMP)",&[&o,&json!({"entity_type":"item","entity_id":id,"favorite":after["favorite"],"sort_order":after["sort_order"]}).to_string(),&agent]).await.map_err(db_error)?;
    }
    Ok(json!({"data":after}))
}

fn scan_rights(v:&mut Value,kind:&str){
    v["rights"]=json!(["view","modify","move","catalog","replenish","writeoff","correct","return","delete"]);v["is_owner"]=json!(true);v["can_edit"]=json!(true);v["can_move"]=json!(true);v["can_delete"]=json!(true);
    if kind=="item"{crate::access::stock_flags(v,[true;4]);}
}
pub(super) async fn lookup(c:&impl GenericClient,owner:i64,code:&str)->Result<Value>{
    let code=code.trim();if !(8..=256).contains(&code.len()){return Err(ApiError::Bad("Invalid code length"))}
    let(a,b,d)=crate::candidates(code);
    let sql=format!(r#"{} SELECT c.code,c.user_id,c.item_id,c.store_id,c.label_list_id,
        (SELECT max(o.created_at)::text FROM public.stock_operation_item r JOIN public.stock_operation o ON o.id=r.operation_id
          WHERE r.item_id=c.item_id AND o.direction='replenish' AND o.reversed_at IS NULL)
        FROM public.code c LEFT JOIN public.item i ON i.id=c.item_id LEFT JOIN public.store s ON s.id=c.store_id
        WHERE c.code IN($2,$3,$4) AND (({}) OR ({})
          OR (c.item_id IS NULL AND c.store_id IS NULL AND c.user_id=$1))
        ORDER BY CASE WHEN c.user_id=$1 THEN 0 ELSE 1 END,c.id DESC"#,access_pg::TREE,access_pg::predicate("item","i"),access_pg::predicate("store","s"));
    let rows=c.query(&sql,&[&owner,&a,&b,&d]).await.map_err(db_error)?;
    let mut matches=Vec::new();let mut seen=HashSet::new();let mut blank=None;
    for r in rows{
        let matched:String=r.get(0);let user:Option<i64>=r.get(1);
        let item:Option<i64>=r.get(2);let store:Option<i64>=r.get(3);let label:Option<i64>=r.get(4);let last:Option<String>=r.get(5);
        if let Some(id)=store{
            let actual=access_pg::owner(c,owner,"store",id).await?;
            let mut p=payload(c,actual,"store",id).await?;
            p["images"]=json!(images(c,actual,"store",id).await?);scan_rights(&mut p,"store");
            if actual!=owner{access_pg::capabilities(c,owner,"store",id,&mut p).await?;}
            return Ok(json!({"data":{"code":matched,"user_id":user,"type":"store","payload":p}}))
        }
        if let Some(id)=item{
            if seen.insert(id){
                let actual=access_pg::owner(c,owner,"item",id).await?;
                let mut p=payload(c,actual,"item",id).await?;
                p["images"]=json!(images(c,actual,"item",id).await?);
                p["partial"]=json!(partial(c,actual,id,p["quantity"].as_i64().unwrap_or(1)).await?);
                scan_rights(&mut p,"item");
                if actual!=owner{access_pg::capabilities(c,owner,"item",id,&mut p).await?;}
                matches.push((last,json!({"code":matched,"user_id":user,"type":"item","payload":p})));
            }
        }else if blank.is_none(){blank=Some(label);}
    }
    match matches.len(){
        1=>Ok(json!({"data":matches.remove(0).1})),
        n if n>1=>{matches.sort_by(|a,b|b.0.cmp(&a.0));Ok(json!({"code":code,"ambiguous":true,"matches":matches.into_iter().map(|(_,v)|v).collect::<Vec<_>>()}))},
        _=>if let Some(label_id)=blank{
            let label=if let Some(id)=label_id{
                one(c,"SELECT jsonb_build_object('id',id,'title',title) FROM public.label_list WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL",&[&id,&owner]).await?
            }else{None};
            Ok(json!({"code":code,"blank":true,"label_set":label}))
        }else{Err(ApiError::Missing)}
    }
}
pub(super) async fn category_properties(c:&impl GenericClient,o:i64,id:i64)->Result<Value>{
    related(c,o,"category",Some(id)).await?.filter(|v|v["deleted"]==false).ok_or(ApiError::Missing)?;
    let rows=c.query("WITH RECURSIVE tree(id) AS (SELECT id FROM public.category WHERE id=$2 AND user_id=$1 AND deleted_at IS NULL
        UNION SELECT x.id FROM public.category x JOIN tree t ON x.parent_id=t.id WHERE x.user_id=$1 AND x.deleted_at IS NULL)
        SELECT DISTINCT ip.property_id FROM public.item_property ip JOIN public.item i ON i.id=ip.item_id JOIN tree t ON i.category_id=t.id WHERE i.user_id=$1 AND i.deleted_at IS NULL",&[&o,&id]).await.map_err(db_error)?;
    let ids=rows.into_iter().map(|r|r.get::<_,i64>(0)).collect::<HashSet<_>>();
    Ok(json!({"data":records(c,o,"property").await?.into_iter().filter(|v|v["id"].as_i64().is_some_and(|id|ids.contains(&id))).collect::<Vec<_>>() }))
}
pub(super) async fn dictionary_values(c:&impl GenericClient,o:i64,id:i64)->Result<Value>{
    let d=records(c,o,"dictionary").await?.into_iter().find(|v|v["id"].as_i64()==Some(id)).ok_or(ApiError::Missing)?;
    Ok(json!({"data":d["values"]}))
}
const ORPHANS:&str="user_id=$1 AND item_id IS NULL AND store_id IS NULL AND label_list_id IS NULL";
pub(super) async fn orphans(c:&impl GenericClient,o:i64)->Result<Value>{
    let row=c.query_one(&format!("SELECT count(*),min(created_at)::text,max(created_at)::text FROM public.code WHERE {ORPHANS}"),&[&o]).await.map_err(db_error)?;
    let total:i64=row.get(0);let old:Option<String>=row.get(1);let new:Option<String>=row.get(2);
    let mut buckets=Vec::new();
    for d in [7i64,30,90,365]{
        let n:i64=c.query_one(&format!("SELECT count(*) FROM public.code WHERE {ORPHANS} AND created_at<CURRENT_TIMESTAMP-($2::bigint*interval '1 day')"),&[&o,&d]).await.map_err(db_error)?.get(0);
        buckets.push(json!({"days":d,"count":n,"label":format!("старше {d} дн.")}));
    }
    buckets.push(json!({"days":0,"count":total,"label":"все, независимо от возраста"}));
    Ok(json!({"total":total,"oldest":old,"newest":new,"buckets":buckets}))
}
pub(super) async fn remove_orphans(c:&impl GenericClient,o:i64,d:i64)->Result<Value>{
    let n=c.execute(&format!("DELETE FROM public.code WHERE {ORPHANS} AND ($2::bigint=0 OR created_at<CURRENT_TIMESTAMP-($2*interval '1 day'))"),&[&o,&d]).await.map_err(db_error)?;
    Ok(json!({"deleted":n}))
}
async fn conflict_rows(c:&impl GenericClient,o:i64)->Result<Vec<crate::codes::ConflictRow>>{
    Ok(c.query(&crate::codes::rows_sql(true),&[&o]).await.map_err(db_error)?.into_iter().map(|r|(r.get(0),r.get(1),r.get(2),r.get(3))).collect())
}
pub(super) async fn conflicts(c:&impl GenericClient,o:i64,page:u32,limit:u32)->Result<Value>{
    Ok(crate::codes::page_rows(&conflict_rows(c,o).await?,page,limit))
}
pub(super) async fn regenerate(c:&tokio_postgres::Transaction<'_>,o:i64,r:crate::codes::Regenerate,agent:&str)->Result<Value>{
    use std::collections::{BTreeMap,BTreeSet};
    let rows=crate::codes::selected_rows(conflict_rows(c,o).await?,r)?;
    let mut used=c.query("SELECT code FROM public.code WHERE user_id=$1",&[&o]).await.map_err(db_error)?.into_iter().map(|r|crate::candidates(&r.get::<_,String>(0)).2).collect::<HashSet<_>>();
    let groups=rows.iter().map(|(_,code,_,_)|crate::candidates(code).2).collect::<BTreeSet<_>>().len();
    let mut changed=BTreeMap::<i64,Vec<Value>>::new();
    for(id,old,item,_)in rows{
        let new=crate::codes::unique_code(&mut used)?;
        if c.execute("UPDATE public.code SET code=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2 AND item_id=$3",&[&new,&id,&item]).await.map_err(db_error)?!=1{return Err(ApiError::Internal)}
        changed.entry(item).or_default().push(json!({"old":old,"new":new}));
    }
    let count=changed.values().map(Vec::len).sum::<usize>();
    for(item,changes)in &changed{
        c.execute("UPDATE public.item SET updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND user_id=$2",&[item,&o]).await.map_err(db_error)?;
        super::write_pg::audit(c,"item",o,*item,"updated",json!({"code_regeneration":changes}),agent).await?;
    }
    Ok(json!({"regenerated":count,"items":changed.len(),"groups":groups}))
}
pub(super) async fn label_conflicts(c:&impl GenericClient,o:i64,id:i64)->Result<bool>{
    Ok(c.query_one(&crate::codes::label_conflict_sql(true),&[&o,&id]).await.map_err(db_error)?.get(0))
}
pub(super) async fn fonts(c:&impl GenericClient)->Result<Value>{
    let rows=c.query("SELECT id,name,key FROM public.font ORDER BY name,id",&[]).await.map_err(db_error)?;
    Ok(json!({"data":rows.iter().map(|r|json!({"id":r.get::<_,i64>(0),"name":r.get::<_,String>(1),"key":r.get::<_,String>(2)})).collect::<Vec<_>>() }))
}
