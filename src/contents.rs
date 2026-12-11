//! Contents tree compatible with the original Nuxt warehouse/store views.
use super::{App,ApiError,ApiResult,auth::Scoped,parse_json,media};
use axum::{extract::Path,routing::get,Json,Router};
use rusqlite::{Connection,OptionalExtension,params};
use serde::Serialize;
use serde_json::{json,Value};
use std::collections::{HashMap,HashSet};

#[derive(Serialize)]
struct Node{
    id:i64,title:String,kind:&'static str,deleted:bool,image:Value,
    items_count:i64,items:Vec<Value>,items_hidden:i64,items_total:i64,children:Vec<Node>,
}
impl Node{
    fn new(id:i64,title:String,kind:&'static str,deleted:bool,image:Value)->Self{
        Self{id,title,kind,deleted,image,items_count:0,items:Vec::new(),items_hidden:0,items_total:0,children:Vec::new()}
    }
}
const STORE_TREE:&str="WITH RECURSIVE tree(id) AS (SELECT id FROM store WHERE id=?2 AND user_id=?1 AND deleted_at IS NULL UNION SELECT s.id FROM store s JOIN tree t ON s.parent_id=t.id WHERE s.user_id=?1) ";
const WAREHOUSE_TREE:&str="WITH RECURSIVE tree(id) AS (SELECT id FROM store WHERE warehouse_id=?2 AND user_id=?1 AND deleted_at IS NULL UNION SELECT s.id FROM store s JOIN tree t ON s.parent_id=t.id WHERE s.user_id=?1) ";
fn images(c:&Connection,o:i64,kind:&str,selection:&str,id:i64)->Result<HashMap<i64,Value>,ApiError>{
    // Only the first image is needed; select it in a single query.
    if !matches!(kind,"store"|"item"){return Err(ApiError::Internal)}
    let key=format!("{kind}_id");
    let sql=format!("{selection}, ranked AS (SELECT p.*,row_number() OVER(PARTITION BY p.{key} ORDER BY p.weight,p.image_id) AS rn FROM image_m2m_{kind} p JOIN targets t ON t.id=p.{key}) SELECT p.{key},json_object('id',i.id,'url','/files/'||i.path,'sha256',i.sha256,'alt',p.alt,'original_name',i.original_name,'mime',i.mime,'width',i.width,'height',i.height,'thumbs',NULL) FROM ranked p JOIN image i ON i.id=p.image_id WHERE p.rn=1");
    let mut s=c.prepare(&sql)?;
    let rows=s.query_map(params![o,id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?)))?;
    let mut out=HashMap::new();for row in rows{let(k,v)=row?;out.insert(k,parse_json(v)?);}Ok(out)
}
fn title(c:&Connection,o:i64,id:i64,kind:&str)->Result<String,ApiError>{
    let sql=match kind{"store"=>"SELECT title FROM store WHERE user_id=?1 AND id=?2 AND deleted_at IS NULL","warehouse"=>"SELECT title FROM warehouse WHERE user_id=?1 AND id=?2 AND deleted_at IS NULL",_=>return Err(ApiError::Internal)};
    c.query_row(sql,params![o,id],|r|r.get(0)).optional()?.ok_or(ApiError::Missing)
}
fn all_items(c:&Connection,o:i64,id:i64)->ApiResult{
    title(c,o,id,"store")?;
    let mut pics=images(c,o,"item","WITH targets AS (SELECT id FROM item WHERE user_id=?1 AND store_id=?2 AND deleted_at IS NULL)",id)?;
    let mut s=c.prepare("SELECT id,title FROM item WHERE user_id=?1 AND store_id=?2 AND deleted_at IS NULL ORDER BY title,id")?;
    let rows=s.query_map(params![o,id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?)))?;
    let mut out=Vec::new();for row in rows{let(id,t)=row?;out.push(json!({"id":id,"title":t,"image":pics.remove(&id)}))}
    Ok(json!({"data":out}))
}
fn assemble(id:i64,nodes:&mut HashMap<i64,Node>,children:&HashMap<i64,Vec<i64>>,seen:&mut HashSet<i64>,depth:u32)->Result<Option<Node>,ApiError>{
    // Reject pathological depth rather than overflow the stack during JSON encoding.
    if depth>128{return Err(ApiError::Bad("Storage hierarchy too deep"))}
    if !seen.insert(id){return Ok(None)}
    let Some(mut n)=nodes.remove(&id)else{return Ok(None)};
    n.items_hidden=n.items_count-n.items.len() as i64;n.items_total=n.items_count;
    if let Some(ids)=children.get(&id){
        for child in ids{if let Some(c)=assemble(*child,nodes,children,seen,depth+1)?{n.items_total+=c.items_total;n.children.push(c)}}
    }
    Ok(Some(n))
}
fn contents(c:&Connection,o:i64,id:i64,warehouse:bool)->ApiResult{contents_scoped(c,o,id,warehouse,false)}
fn contents_scoped(c:&Connection,o:i64,id:i64,warehouse:bool,shared:bool)->ApiResult{
    let kind=if warehouse{"warehouse"}else{"store"};let name=title(c,o,id,kind)?;
    let source=if warehouse{WAREHOUSE_TREE}else{STORE_TREE};
    let filtered;if shared{filtered=source.replace("WHERE s.user_id=?1)","WHERE s.user_id=?1 AND s.deleted_at IS NULL)").replace("WHERE warehouse_id=?2 AND user_id=?1","WHERE warehouse_id=?2 AND parent_id IS NULL AND user_id=?1");}else{filtered=source.into();}let tree=filtered.as_str();
    let mut pics=images(c,o,"store",&format!("{}, targets AS (SELECT id FROM tree)",tree.trim_end()),id)?;
    let mut item_pics=images(c,o,"item",&format!("{}, targets AS (SELECT i.id FROM item i JOIN tree t ON t.id=i.store_id WHERE i.user_id=?1 AND i.deleted_at IS NULL)",tree.trim_end()),id)?;
    let mut s=c.prepare(&format!("{tree}SELECT s.id,s.title,s.parent_id,s.deleted_at IS NOT NULL FROM store s JOIN tree t ON t.id=s.id ORDER BY s.id"))?;
    let rows=s.query_map(params![o,id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<i64>>(2)?,r.get::<_,bool>(3)?)))?;
    let mut nodes=HashMap::new();let mut parents=HashMap::new();let mut ordered=Vec::new();
    for row in rows{let(n,t,p,deleted)=row?;ordered.push(n);parents.insert(n,p);nodes.insert(n,Node::new(n,t,"store",deleted,pics.remove(&n).unwrap_or(Value::Null)));}
    let mut s=c.prepare(&format!("{tree}SELECT i.id,i.title,i.store_id FROM item i JOIN tree t ON t.id=i.store_id WHERE i.user_id=?1 AND i.deleted_at IS NULL ORDER BY i.title,i.id"))?;
    let rows=s.query_map(params![o,id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?)))?;
    for row in rows{let(n,t,store)=row?;if let Some(node)=nodes.get_mut(&store){node.items_count+=1;if node.items.len()<20{node.items.push(json!({"id":n,"title":t,"image":item_pics.remove(&n)}));}}}
    let mut children:HashMap<i64,Vec<i64>>=HashMap::new();let mut roots=Vec::new();
    for n in &ordered{if let Some(p)=parents[n].filter(|p|nodes.contains_key(p)){children.entry(p).or_default().push(*n)}else{roots.push(*n)}}
    let mut seen=HashSet::new();
    let result=if warehouse{
        let mut root=Node::new(id,name,"warehouse",false,media::images(c,o,"warehouse",id)?.into_iter().next().unwrap_or(Value::Null));
        for n in roots.into_iter().chain(ordered){if let Some(child)=assemble(n,&mut nodes,&children,&mut seen,0)?{root.items_total+=child.items_total;root.children.push(child);}}
        root
    }else{assemble(id,&mut nodes,&children,&mut seen,0)?.ok_or(ApiError::Missing)?};
    Ok(json!({"data":result}))
}
async fn store(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,o|{let actual=crate::access::owner(c,o,"store",id)?;contents_scoped(c,actual,id,false,actual!=o)}).await}
async fn warehouse(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,o|{let actual=crate::access::owner(c,o,"warehouse",id)?;contents_scoped(c,actual,id,true,actual!=o)}).await}
async fn items(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,o|{let actual=crate::access::owner(c,o,"store",id)?;all_items(c,actual,id)}).await}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/store/{id}/contents",get(store)).route("/store/{id}/contents/items",get(items)).route("/warehouse/{id}/contents",get(warehouse))
}
#[cfg(test)]
#[path = "tests/contents.rs"]
mod tests;
