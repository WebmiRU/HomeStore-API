//! Native storage tree with shared cycle/depth handling.
use super::{Result,catalog_pg};
use crate::{ApiError,contents::{Node,assemble}};
use serde_json::{json,Value};
use std::collections::{HashMap,HashSet};
use tokio_postgres::GenericClient;
fn err(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL contents SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));ApiError::Internal
}
const STORE_TREE:&str="WITH RECURSIVE tree(id) AS (SELECT id FROM public.store WHERE id=$2 AND user_id=$1 AND deleted_at IS NULL UNION SELECT s.id FROM public.store s JOIN tree t ON s.parent_id=t.id WHERE s.user_id=$1) ";
const WAREHOUSE_TREE:&str="WITH RECURSIVE tree(id) AS (SELECT id FROM public.store WHERE warehouse_id=$2 AND user_id=$1 AND deleted_at IS NULL UNION SELECT s.id FROM public.store s JOIN tree t ON s.parent_id=t.id WHERE s.user_id=$1) ";
async fn images(c:&impl GenericClient,o:i64,kind:&str,selection:&str,id:i64)->Result<HashMap<i64,Value>>{
    if !matches!(kind,"store"|"item"){return Err(ApiError::Internal)}
    let key=format!("{kind}_id");
    // DISTINCT ON selects a single ordered image per card on PostgreSQL.
    let sql=format!("{selection} SELECT DISTINCT ON(p.{key}) p.{key},jsonb_build_object('id',i.id,'url','/files/'||i.path,'sha256',i.sha256,'alt',p.alt,'original_name',i.original_name,'mime',i.mime,'width',i.width,'height',i.height,'thumbs',NULL)::text FROM public.image_m2m_{kind} p JOIN targets t ON t.id=p.{key} JOIN public.image i ON i.id=p.image_id ORDER BY p.{key},p.weight,p.image_id");
    let rows=c.query(&sql,&[&o,&id]).await.map_err(err)?;
    let mut out=HashMap::new();for row in rows{out.insert(row.get(0),crate::parse_json(row.get(1))?);}Ok(out)
}
async fn title(c:&impl GenericClient,o:i64,id:i64,kind:&str)->Result<String>{
    if !matches!(kind,"store"|"warehouse"){return Err(ApiError::Missing)}
    Ok(c.query_opt(&format!("SELECT title FROM public.{kind} WHERE user_id=$1 AND id=$2 AND deleted_at IS NULL"),&[&o,&id]).await.map_err(err)?.ok_or(ApiError::Missing)?.get(0))
}
pub(super) async fn all_items(c:&impl GenericClient,o:i64,id:i64)->Result<Value>{
    let o=super::access_pg::owner(c,o,"store",id).await?;
    title(c,o,id,"store").await?;
    let mut pics=images(c,o,"item","WITH targets AS (SELECT id FROM public.item WHERE user_id=$1 AND store_id=$2 AND deleted_at IS NULL)",id).await?;
    let rows=c.query("SELECT id,title FROM public.item WHERE user_id=$1 AND store_id=$2 AND deleted_at IS NULL ORDER BY title,id",&[&o,&id]).await.map_err(err)?;
    Ok(json!({"data":rows.into_iter().map(|r|{let id:i64=r.get(0);json!({"id":id,"title":r.get::<_,String>(1),"image":pics.remove(&id)})}).collect::<Vec<_>>() }))
}
pub(super) async fn contents(c:&impl GenericClient,o:i64,id:i64,warehouse:bool)->Result<Value>{
    let actor=o;
    let o=super::access_pg::owner(c,actor,if warehouse{"warehouse"}else{"store"},id).await?;
    let name=title(c,o,id,if warehouse{"warehouse"}else{"store"}).await?;
    let source=if warehouse{WAREHOUSE_TREE}else{STORE_TREE};
    let filtered;
    let tree=if actor!=o{
        filtered=source.replace("WHERE s.user_id=$1)","WHERE s.user_id=$1 AND s.deleted_at IS NULL)").replace("WHERE warehouse_id=$2 AND user_id=$1","WHERE warehouse_id=$2 AND parent_id IS NULL AND user_id=$1");
        filtered.as_str()
    }else{source};
    let mut pics=images(c,o,"store",&format!("{}, targets AS (SELECT id FROM tree)",tree.trim_end()),id).await?;
    let mut item_pics=images(c,o,"item",&format!("{}, targets AS (SELECT i.id FROM public.item i JOIN tree t ON t.id=i.store_id WHERE i.user_id=$1 AND i.deleted_at IS NULL)",tree.trim_end()),id).await?;
    let rows=c.query(&format!("{tree}SELECT s.id,s.title,s.parent_id,s.deleted_at IS NOT NULL FROM public.store s JOIN tree t ON t.id=s.id ORDER BY s.id"),&[&o,&id]).await.map_err(err)?;
    let mut nodes=HashMap::new();let mut parents=HashMap::<i64,Option<i64>>::new();let mut ordered=Vec::new();
    for row in rows{let n:i64=row.get(0);ordered.push(n);parents.insert(n,row.get(2));nodes.insert(n,Node::new(n,row.get(1),"store",row.get(3),pics.remove(&n).unwrap_or(Value::Null)));}
    // Limit preview rows at the server, keep the full per-store count.
    let rows=c.query(&format!("{tree}, item_rows AS (SELECT i.id,i.title,i.store_id,row_number() OVER(PARTITION BY i.store_id ORDER BY i.title,i.id) AS rn,count(*) OVER(PARTITION BY i.store_id) AS n FROM public.item i JOIN tree t ON t.id=i.store_id WHERE i.user_id=$1 AND i.deleted_at IS NULL) SELECT id,title,store_id,n FROM item_rows WHERE rn<=20 ORDER BY store_id,rn"),&[&o,&id]).await.map_err(err)?;
    for row in rows{let n:i64=row.get(0);let store:i64=row.get(2);if let Some(node)=nodes.get_mut(&store){node.items_count=row.get(3);node.items.push(json!({"id":n,"title":row.get::<_,String>(1),"image":item_pics.remove(&n)}));}}
    let mut children:HashMap<i64,Vec<i64>>=HashMap::new();let mut roots=Vec::new();
    for n in &ordered{if let Some(p)=parents[n].filter(|p|nodes.contains_key(p)){children.entry(p).or_default().push(*n)}else{roots.push(*n)}}
    let mut seen=HashSet::new();
    let result=if warehouse{
        let mut root=Node::new(id,name,"warehouse",false,catalog_pg::images(c,o,"warehouse",id).await?.into_iter().next().unwrap_or(Value::Null));
        for n in roots.into_iter().chain(ordered){if let Some(child)=assemble(n,&mut nodes,&children,&mut seen,0)?{root.items_total+=child.items_total;root.children.push(child);}}
        root
    }else{assemble(id,&mut nodes,&children,&mut seen,0)?.ok_or(ApiError::Missing)?};
    Ok(json!({"data":result}))
}
