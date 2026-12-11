//! Native PostgreSQL 19 repository primitives. Not exposed as HTTP routes
//! until the remaining authorization, partial/coded stock and resource
//! contracts are ported. All identifiers here are static and values bound.
use super::{require_version,bad,Result};
use crate::{ApiError,operations};
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet};
use tokio_postgres::{Client,GenericClient,Transaction};

fn db_error(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL repository SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));
    ApiError::Internal
}

// The same direct and unique recursive counts as the SQLite catalog.
pub(super) async fn category_counts(c:&impl GenericClient,owner:i64)->Result<Vec<Value>>{
    let rows=c.query(r#"
        WITH RECURSIVE tree(root_id,id) AS (
            SELECT id,id FROM public.category WHERE user_id=$1 AND deleted_at IS NULL
            UNION
            SELECT t.root_id,x.id FROM tree t JOIN public.category x ON x.parent_id=t.id
            WHERE x.user_id=$1 AND x.deleted_at IS NULL
        ), direct AS (
            SELECT category_id,count(*) AS n FROM public.item
            WHERE user_id=$1 AND deleted_at IS NULL GROUP BY category_id
        ), totals AS (
            SELECT t.root_id,count(DISTINCT i.id) AS n FROM tree t
            JOIN public.item i ON i.category_id=t.id
            WHERE i.user_id=$1 AND i.deleted_at IS NULL GROUP BY t.root_id
        )
        SELECT c.id,c.title,COALESCE(d.n,0),COALESCE(t.n,0)
        FROM public.category c LEFT JOIN direct d ON d.category_id=c.id
        LEFT JOIN totals t ON t.root_id=c.id
        WHERE c.user_id=$1 AND c.deleted_at IS NULL ORDER BY c.id
    "#,&[&owner]).await.map_err(db_error)?;
    Ok(rows.iter().map(|r|json!({"id":r.get::<_,i64>(0),"title":r.get::<_,String>(1),"items_count":r.get::<_,i64>(2),"items_total":r.get::<_,i64>(3)})).collect())
}

// PostgreSQL 19 returns the existing content-addressed image in the same
// statement; no UPDATE of metadata and no race between INSERT and SELECT.
// Caller must validate file content and finish storage/authorization in its
// transaction before granting visibility or attaching the image.
pub(super) async fn image_record(tx:&Transaction<'_>,path:&str,hash:&str,mime:&str,width:Option<i64>,height:Option<i64>,name:&str,size:i64)->Result<i64>{
    if hash.len()!=64||!hash.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))||
        !path.strip_prefix("images/src/").is_some_and(|s|s.starts_with(hash)&&crate::media::valid_filename(s))||size<=0||size>20*1024*1024{
        return Err(bad("Некорректное изображение"))
    }
    let row=tx.query_one("INSERT INTO public.image(path,sha256,mime,width,height,original_name,size,created_at,updated_at)
        VALUES($1,$2,$3,$4,$5,$6,$7,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)
        ON CONFLICT(sha256) DO SELECT FOR KEY SHARE RETURNING id,path,mime,size",
        &[&path,&hash,&mime,&width,&height,&name,&size]).await.map_err(db_error)?;
    if row.get::<_,Option<String>>(1).as_deref()!=Some(path)||row.get::<_,Option<String>>(2).as_deref()!=Some(mime)||row.get::<_,Option<i64>>(3)!=Some(size){
        return Err(bad("Метаданные существующего изображения не совпадают"))
    }
    Ok(row.get(0))
}

pub(super) struct OrdinaryLine{pub id:i64,pub code:String,pub quantity:i64}

// Atomic owner-only ordinary stock batch. All items are locked in ascending
// ID order before reads/updates; no global SQLite-style database mutex.
// A caller cannot use this primitive for coded, partial or shared stock.
pub(super) async fn ordinary_batch(c:&mut Client,owner:i64,lines:&[OrdinaryLine],writeoff:bool,comment:Option<&str>,agent:&str)->Result<Value>{
    require_version(c).await?;
    if owner<=0||lines.is_empty()||lines.len()>1000||comment.is_some_and(|s|s.chars().count()>1000)||
        lines.iter().any(|l|l.id<=0||l.quantity<=0||!(8..=256).contains(&l.code.len())){return Err(bad("Некорректная операция"))}
    let tx=c.transaction().await.map_err(db_error)?;
    tx.batch_execute("SET LOCAL lock_timeout='5s'; SET LOCAL statement_timeout='30s'").await.map_err(db_error)?;
    if tx.query_opt("SELECT id FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL FOR KEY SHARE",&[&owner]).await.map_err(db_error)?.is_none(){return Err(ApiError::Forbidden)}
    let ids=lines.iter().map(|l|l.id).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>();
    let rows=tx.query("SELECT i.id,i.title,COALESCE(i.quantity,1),i.release_code_on_writeoff,i.partial_writeoff,
        EXISTS(SELECT 1 FROM public.item_partial_property p WHERE p.item_id=i.id)
        FROM public.item i WHERE i.user_id=$1 AND i.deleted_at IS NULL AND i.id=ANY($2)
        ORDER BY i.id FOR UPDATE OF i",&[&owner,&ids]).await.map_err(db_error)?;
    if rows.len()!=ids.len(){return Err(ApiError::Missing)}
    let mut stock=BTreeMap::new();
    for row in rows{
        if row.get::<_,bool>(3)||row.get::<_,bool>(4)||row.get::<_,bool>(5){return Err(bad("Требуется отдельная операция с расходуемыми свойствами или индивидуальными кодами"))}
        stock.insert(row.get::<_,i64>(0),(row.get::<_,String>(1),row.get::<_,i64>(2)));
    }
    let direction=if writeoff{"writeoff"}else{"replenish"};
    let op:i64=tx.query_one("INSERT INTO public.stock_operation(user_id,direction,comment,created_at,updated_at)
        VALUES($1,$2,$3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&owner,&direction,&comment]).await.map_err(db_error)?.get(0);
    let mut result=Vec::new();
    for l in lines{
        let (a,b,d)=crate::candidates(&l.code);
        if tx.query_opt("SELECT id FROM public.code WHERE item_id=$1 AND user_id=$2 AND code IN($3,$4,$5) ORDER BY sort,id DESC LIMIT 1 FOR KEY SHARE",&[&l.id,&owner,&a,&b,&d]).await.map_err(db_error)?.is_none(){return Err(bad("Код не принадлежит выбранному предмету"))}
        let (title,current)=stock.get_mut(&l.id).ok_or(ApiError::Internal)?;
        let before=*current;let after=operations::ordinary_after(before,l.quantity,writeoff)?;
        if tx.execute("UPDATE public.item SET quantity=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2 AND user_id=$3 AND deleted_at IS NULL",&[&after,&l.id,&owner]).await.map_err(db_error)?!=1{return Err(ApiError::Missing)}
        let title=title.as_str();
        let row_id:i64=tx.query_one("INSERT INTO public.stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after,created_at,updated_at)
            VALUES($1,$2,$3,$4,$5,$6,$7,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&op,&l.id,&owner,&title,&l.quantity,&before,&after]).await.map_err(db_error)?.get(0);
        let audit=json!({"code":l.code,"item_id":l.id,"title":title,"owner_id":owner,"before":before,"after":after,"delta":after-before,"released_code_id":null,"operation_id":op,"comment":comment,"entity_type":"item","entity_id":l.id}).to_string();
        let action=format!("operation.{direction}");
        tx.execute("INSERT INTO public.audit_log(actor_id,owner_id,item_id,action,payload,client_ip,user_agent,created_at)
            VALUES($1,$1,$2,$3,$4::text::jsonb,'127.0.0.1',$5,CURRENT_TIMESTAMP)",&[&owner,&l.id,&action,&audit,&agent]).await.map_err(db_error)?;
        *current=after;
        result.push(json!({"id":row_id,"item_id":l.id,"before":before,"after":after,"quantity":l.quantity}));
    }
    tx.commit().await.map_err(db_error)?;
    Ok(json!({"id":op,"direction":direction,"rows":result}))
}
