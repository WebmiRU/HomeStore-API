//! PostgreSQL warehouse grants. Membership is derived from the live tree,
//! never from denormalized warehouse_root_id. Mutations remain owner-only
//! until stock and structural authorization are integrated.
use super::{Result,write_pg};
use crate::{ApiError,item_write::{number},writes};
use serde_json::{json,Value};
use tokio_postgres::{GenericClient,Transaction};
fn err(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL access SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));ApiError::Internal
}
fn bad(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
pub(super) const TREE:&str=r#"WITH RECURSIVE granted(owner_id,warehouse_id,rights) AS (
    SELECT g.owner_id,g.entity_id,g.rights FROM public.access_grant g
    JOIN public.warehouse w ON w.id=g.entity_id AND w.user_id=g.owner_id AND w.deleted_at IS NULL
    JOIN public."user" u ON u.id=g.owner_id AND u.deleted_at IS NULL
    WHERE g.user_id=$1 AND g.entity_type='warehouse' AND g.owner_id<>$1 AND (g.parent_grant_id IS NULL OR EXISTS(SELECT 1 FROM public.access_grant p JOIN public."user" d ON d.id=p.user_id AND d.deleted_at IS NULL AND d.blocked_at IS NULL WHERE p.id=g.parent_grant_id AND p.parent_grant_id IS NULL AND p.owner_id=g.owner_id AND p.entity_id=g.entity_id AND p.entity_type=g.entity_type AND p.user_id<>g.user_id AND p.user_id<>g.owner_id AND p.rights @> '["manage_access","view"]'::jsonb AND p.rights @> g.rights AND NOT (g.rights @> '["manage_access"]'::jsonb))) AND g.rights @> '["view"]'::jsonb
), shared_store(owner_id,id,rights) AS (
    SELECT s.user_id,s.id,g.rights FROM public.store s JOIN granted g ON g.owner_id=s.user_id AND g.warehouse_id=s.warehouse_id
       WHERE s.parent_id IS NULL AND s.deleted_at IS NULL
    UNION
    SELECT s.user_id,s.id,t.rights FROM public.store s JOIN shared_store t ON t.id=s.parent_id AND t.owner_id=s.user_id WHERE s.deleted_at IS NULL
) "#;
pub(super) fn predicate(kind:&str,a:&str)->String{
    let shared=match kind{
        "item"=>format!("EXISTS(SELECT 1 FROM shared_store ss WHERE ss.id={a}.store_id AND ss.owner_id={a}.user_id)"),
        "store"=>format!("EXISTS(SELECT 1 FROM shared_store ss WHERE ss.id={a}.id AND ss.owner_id={a}.user_id)"),
        "warehouse"=>format!("EXISTS(SELECT 1 FROM granted ss WHERE ss.warehouse_id={a}.id AND ss.owner_id={a}.user_id)"),
        _=>"false".into()
    };
    format!("({a}.user_id=$1 OR {shared}) AND {a}.deleted_at IS NULL")
}
pub(super) async fn owner(c:&impl GenericClient,actor:i64,k:&str,id:i64)->Result<i64>{
    if !matches!(k,"item"|"store"|"warehouse"){return Err(ApiError::Missing)}
    let actual=c.query_opt(&format!("SELECT user_id FROM public.{k} WHERE id=$1 AND deleted_at IS NULL"),&[&id]).await.map_err(err)?.and_then(|r|r.get::<_,Option<i64>>(0)).ok_or(ApiError::Missing)?;
    if actual==actor{return Ok(actual)}
    Ok(c.query_opt(&format!("{TREE} SELECT e.user_id FROM public.{k} e WHERE e.id=$2 AND {}",predicate(k,"e")),&[&actor,&id]).await.map_err(err)?.ok_or(ApiError::Missing)?.get(0))
}
pub(super) async fn authorize(c:&impl GenericClient,actor:i64,k:&str,id:i64,right:&str)->Result<i64>{
    let o=owner(c,actor,k,id).await?;
    if o==actor||right=="view"{return Ok(o)}
    if !matches!(right,"delete"|"create"|"modify"|"catalog"|"move")&&!crate::access::STOCK_RIGHTS.contains(&right){return Err(ApiError::Forbidden)}
    let tree=TREE.replace("g.rights @> '[\"view\"]'::jsonb","g.rights @> '[\"view\"]'::jsonb AND (g.rights @> jsonb_build_array($3::text) OR (g.rights @> '[\"edit\"]'::jsonb AND $3::text IN ('replenish','writeoff','correct','return')))");
    let sql=format!("{tree} SELECT EXISTS(SELECT 1 FROM public.{k} e WHERE e.id=$2 AND {})",predicate(k,"e"));
    if c.query_one(&sql,&[&actor,&id,&right]).await.map_err(err)?.get::<_,bool>(0){Ok(o)}else{Err(ApiError::Forbidden)}
}
async fn rename_snapshot(tx:&Transaction<'_>,o:i64,k:&str,id:i64)->Result<Value>{
    if k=="warehouse"{
        let row=tx.query_opt("SELECT jsonb_build_object('id',id,'title',title,'user_id',user_id)::text FROM public.warehouse WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL",&[&id,&o]).await.map_err(err)?.ok_or(ApiError::Missing)?;
        crate::parse_json(row.get(0))
    }else{super::catalog_pg::payload(tx,o,k,id).await}
}
pub(super) async fn rename(tx:&Transaction<'_>,actor:i64,k:&str,id:i64,body:&Value,agent:&str)->Result<Value>{
    let o=owner(tx,actor,k,id).await?;
    write_pg::catalog_lock(tx,o,true).await?;
    if authorize(tx,actor,k,id,if crate::access::movement_only(k,body){"move"}else{"modify"}).await?!=o{return Err(ApiError::Forbidden)}
    let before=rename_snapshot(tx,o,k,id).await?;
    let(title,print)=crate::access::metadata_fields(k,body,&before)?;
    let mut codes_changed=false;
    if k=="store"{
        let parent=number(body.get("parent_id").unwrap_or(&before["parent_id"]),"parent_id",1)?;
        let warehouse=number(body.get("warehouse_id").unwrap_or(&before["warehouse_id"]),"warehouse_id",1)?;
        if parent!=before["parent_id"].as_i64()||warehouse!=before["warehouse_id"].as_i64(){
            authorize(tx,actor,k,id,"move").await?;
            let(kind,dest)=crate::access::store_destination(parent,warehouse)?;
            if authorize(tx,actor,kind,dest,"move").await?!=o{return Err(ApiError::Forbidden)}
            if !crate::access::movement_only(k,body){authorize(tx,actor,kind,dest,"modify").await?;}
        }
        write_pg::save_store(tx,o,Some(id),body,&before).await?;
        codes_changed=body.get("code").is_some();
    }else if k=="warehouse"{
        if tx.query_one("SELECT EXISTS(SELECT 1 FROM public.warehouse WHERE user_id=$1 AND title=$2 AND id<>$3 AND deleted_at IS NULL)",&[&o,&title,&id]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("title","Такое название уже существует"))}
        tx.execute("UPDATE public.warehouse SET title=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2 AND user_id=$3 AND deleted_at IS NULL",&[&title,&id,&o]).await.map_err(err)?;
    }else if k=="item"{
        let store=if let Some(v)=body.get("store_id"){
            let dest=number(v,"store_id",1)?.ok_or(ApiError::Forbidden)?;
            if Some(dest)!=before["store_id"].as_i64(){
                authorize(tx,actor,k,id,"move").await?;
                if authorize(tx,actor,"store",dest,"move").await?!=o{return Err(ApiError::Forbidden)}
                if !crate::access::movement_only(k,body){authorize(tx,actor,"store",dest,"modify").await?;}
                if before["release_code_on_writeoff"]==true&&(body.get("code").is_some()||body.get("codes").is_some()){authorize(tx,actor,"store",dest,"correct").await?;}
            }
            Some(dest)
        }else{before["store_id"].as_i64()};
        tx.execute("UPDATE public.item SET title=$1,title_print=$2,store_id=$3,updated_at=CURRENT_TIMESTAMP WHERE id=$4 AND user_id=$5 AND deleted_at IS NULL",&[&title,&print,&store,&id,&o]).await.map_err(err)?;
        if body.get("codes").is_some()||body.get("code").is_some(){
            let coded=before["release_code_on_writeoff"]==true;
            if coded{authorize(tx,actor,"item",id,"correct").await?;}
            let single=json!([body["code"]]);
            super::item_pg::codes(tx,o,id,body.get("codes").unwrap_or(&single),coded).await?;
            if coded{
                let qty:i64=tx.query_one("SELECT count(*) FROM public.code WHERE item_id=$1",&[&id]).await.map_err(err)?.get(0);
                tx.execute("UPDATE public.item SET quantity=$1 WHERE id=$2 AND user_id=$3",&[&qty,&id,&o]).await.map_err(err)?;
                super::item_pg::movement(tx,actor,o,id,&title,before["quantity"].as_i64().unwrap_or(1),qty,"Изменение индивидуальных кодов").await?;
            }
            codes_changed=true;
        }
    }else{
        tx.execute(&format!("UPDATE public.{k} SET title=$1,title_print=$2,updated_at=CURRENT_TIMESTAMP WHERE id=$3 AND user_id=$4 AND deleted_at IS NULL"),&[&title,&print,&id,&o]).await.map_err(err)?;
    }
    let after=rename_snapshot(tx,o,k,id).await?;
    let mut changes=writes::changes(&before,&after);
    if codes_changed{changes["codes_changed"]=json!(true);}
    write_pg::audit_as(tx,k,actor,o,id,"updated",json!({"changes":changes}),agent).await?;
    if k=="item"{super::catalog_pg::item_detail(tx,actor,id).await}
    else{let mut v=super::catalog_pg::records(tx,o,k).await?.into_iter().find(|r|r["id"].as_i64()==Some(id)).ok_or(ApiError::Internal)?;capabilities(tx,actor,k,id,&mut v).await?;Ok(json!({"data":v}))}
}
pub(super) async fn catalog_update_owner(tx:&Transaction<'_>,actor:i64,id:i64,body:&Value)->Result<i64>{
    crate::access::catalog_update_fields(body)?;
    let o=owner(tx,actor,"item",id).await?;
    write_pg::catalog_lock(tx,o,true).await?;
    if authorize(tx,actor,"item",id,"modify").await?!=o{return Err(ApiError::Forbidden)}
    authorize(tx,actor,"item",id,"catalog").await?;
    let before=super::catalog_pg::payload(tx,o,"item",id).await?;
    let dest=if let Some(v)=body.get("store_id"){
        let dest=number(v,"store_id",1)?.ok_or(ApiError::Forbidden)?;
        if Some(dest)!=before["store_id"].as_i64(){
            authorize(tx,actor,"item",id,"move").await?;
            if authorize(tx,actor,"store",dest,"move").await?!=o{return Err(ApiError::Forbidden)}
            authorize(tx,actor,"store",dest,"modify").await?;
        }
        authorize(tx,actor,"store",dest,"catalog").await?;dest
    }else{before["store_id"].as_i64().ok_or(ApiError::Forbidden)?};
    if crate::access::needs_stock(body,&before){authorize(tx,actor,"item",id,"correct").await?;authorize(tx,actor,"store",dest,"correct").await?;}
    Ok(o)
}
pub(super) async fn catalog_choices(c:&impl GenericClient,actor:i64,id:i64)->Result<Value>{
    let o=authorize(c,actor,"store",id,"catalog").await?;
    let mut result=json!({});
    for(kind,key)in [("category","categories"),("vendor","vendors"),("property","properties"),("dictionary","dictionaries")]{
        result[key]=json!(crate::access::sanitize_catalog(kind,super::catalog_pg::records(c,o,kind).await?));
    }
    Ok(json!({"data":result}))
}
pub(super) async fn new_item_owner(tx:&Transaction<'_>,actor:i64,body:&Value)->Result<i64>{
    let target=number(&body["store_id"],"store_id",1)?;
    let actual=if let Some(id)=target{
        match owner(tx,actor,"store",id).await{Ok(o)=>o,Err(ApiError::Missing)=>actor,Err(e)=>return Err(e)}
    }else{actor};
    write_pg::catalog_lock(tx,actual,true).await?;
    if actual!=actor{
        if authorize(tx,actor,"store",target.ok_or(ApiError::Forbidden)?,"create").await?!=actual{return Err(ApiError::Forbidden)}
    }
    Ok(actual)
}
pub(super) async fn new_store_owner(tx:&Transaction<'_>,actor:i64,body:&Value)->Result<i64>{
    let parent=number(&body["parent_id"],"parent_id",1)?;
    let warehouse=number(&body["warehouse_id"],"warehouse_id",1)?;
    if parent.is_some()&&warehouse.is_some(){return Err(bad("parent_id","Выберите склад или родительское хранилище"))}
    let target=parent.map(|p|("store",p)).or_else(||warehouse.map(|w|("warehouse",w)));
    let o=if let Some((k,id))=target{match owner(tx,actor,k,id).await{Ok(o)=>o,Err(ApiError::Missing)=>actor,Err(e)=>return Err(e)}}else{actor};
    write_pg::catalog_lock(tx,o,true).await?;
    if o!=actor{let(k,id)=target.ok_or(ApiError::Forbidden)?;if authorize(tx,actor,k,id,"create").await?!=o{return Err(ApiError::Forbidden)}}
    Ok(o)
}
pub(super) async fn delete_owner(tx:&Transaction<'_>,actor:i64,k:&str,id:i64)->Result<i64>{
    let o=owner(tx,actor,k,id).await?;
    write_pg::catalog_lock(tx,o,true).await?;
    if authorize(tx,actor,k,id,"delete").await?!=o{return Err(ApiError::Forbidden)}
    Ok(o)
}
pub(super) async fn capabilities(c:&impl GenericClient,actor:i64,k:&str,id:i64,v:&mut Value)->Result<()>{
    crate::access::readonly(v);
    match authorize(c,actor,k,id,"delete").await{
        Ok(_)=>{v["rights"]=json!(["view","delete"]);v["can_delete"]=json!(true);},
        Err(ApiError::Forbidden)=>{},Err(e)=>return Err(e),
    }
    match authorize(c,actor,k,id,"modify").await{
        Ok(_)=>{v["can_edit"]=json!(true);v["rights"].as_array_mut().ok_or(ApiError::Internal)?.push(json!("modify"));},
        Err(ApiError::Forbidden)=>{},Err(e)=>return Err(e)
    }
    v["can_catalog"]=match authorize(c,actor,k,id,"catalog").await{Ok(_)=>json!(true),Err(ApiError::Forbidden)=>json!(false),Err(e)=>return Err(e)};
    match authorize(c,actor,k,id,"move").await{
        Ok(_)=>{v["can_move"]=json!(true);v["rights"].as_array_mut().ok_or(ApiError::Internal)?.push(json!("move"));},
        Err(ApiError::Forbidden)=>{},Err(e)=>return Err(e)
    }
    if v["can_catalog"]==true{v["rights"].as_array_mut().ok_or(ApiError::Internal)?.push(json!("catalog"));}
    {
        let mut flags=[false;4];
        for (index,right) in crate::access::STOCK_RIGHTS.into_iter().enumerate(){
            flags[index]=match authorize(c,actor,k,id,right).await{Ok(_)=>true,Err(ApiError::Forbidden)=>false,Err(e)=>return Err(e)};
        }
        crate::access::stock_flags(v,flags);
        for (right,allowed) in crate::access::STOCK_RIGHTS.into_iter().zip(flags){
            if allowed{v["rights"].as_array_mut().ok_or(ApiError::Internal)?.push(json!(right));}
        }
    }
    if matches!(k,"store"|"warehouse"){
        match authorize(c,actor,k,id,"create").await{
            Ok(_)=>{v["can_create"]=json!(true);v["rights"].as_array_mut().ok_or(ApiError::Internal)?.push(json!("create"));},
            Err(ApiError::Forbidden)=>{},Err(e)=>return Err(e)
        }
    }
    Ok(())
}
// Resolve owner, acquire the same shared owner lock used by stock writes;
// grants and structure changes take the exclusive lock. Recheck under lock.
pub(super) async fn stock_owner(tx:&Transaction<'_>,actor:i64,ids:&[i64],right:&str)->Result<i64>{
    if !crate::access::STOCK_RIGHTS.contains(&right){return Err(ApiError::Forbidden)}
    let mut common=None;
    for id in ids{
        let o=owner(tx,actor,"item",*id).await?;
        if common.is_some_and(|p|p!=o){return Err(bad("payload","Одна операция должна относиться к одному владельцу"))}
        common=Some(o);
    }
    let o=common.ok_or(ApiError::Missing)?;
    write_pg::catalog_lock(tx,o,false).await?;
    for id in ids{
        if authorize(tx,actor,"item",*id,right).await?!=o{return Err(ApiError::Forbidden)}
    }
    Ok(o)
}
pub(super) async fn image_read(c:&impl GenericClient,actor:i64,id:i64)->Result<bool>{
    for k in ["item","store","warehouse"]{
        if c.query_one(&format!("{TREE} SELECT EXISTS(SELECT 1 FROM public.image_m2m_{k} p JOIN public.{k} e ON e.id=p.{k}_id WHERE p.image_id=$2 AND {})",predicate(k,"e")),&[&actor,&id]).await.map_err(err)?.get::<_,bool>(0){return Ok(true)}
    }Ok(false)
}
const GRANTS:&str=r#"SELECT jsonb_build_object('id',g.id,'parent_grant_id',g.parent_grant_id,'entity_type',g.entity_type,'entity_id',g.entity_id,'warehouse',jsonb_build_object('id',w.id,'title',w.title),'user',jsonb_build_object('id',u.id,'name',u.name,'email',u.email),'rights',g.rights,'created_at',g.created_at::text,'updated_at',g.updated_at::text)::text FROM public.access_grant g JOIN public.warehouse w ON w.id=g.entity_id AND w.user_id=g.owner_id AND w.deleted_at IS NULL JOIN public."user" u ON u.id=g.user_id AND u.deleted_at IS NULL WHERE g.owner_id=$1 AND g.entity_type='warehouse'"#;
async fn grant(c:&impl GenericClient,o:i64,id:i64)->Result<Value>{
    let row=c.query_opt(&format!("{GRANTS} AND g.id=$2"),&[&o,&id]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    crate::access::canonical_grant(crate::parse_json(row.get(0))?)
}
pub(super) async fn listing(c:&impl GenericClient,o:i64,wh:Option<i64>)->Result<Value>{
    if let Some(id)=wh{write_pg::reference(c,o,"warehouse",Some(id)).await?}
    let rows=c.query(&format!("{GRANTS} AND ($2::bigint IS NULL OR g.entity_id=$2) ORDER BY g.id"),&[&o,&wh]).await.map_err(err)?;
    Ok(json!({"data":rows.into_iter().map(|r|crate::access::canonical_grant(crate::parse_json(r.get(0))?)).collect::<Result<Vec<_>>>()?}))
}
pub(super) async fn incoming(c:&impl GenericClient,actor:i64)->Result<Value>{
    let rows=c.query(r#"SELECT jsonb_build_object('id',g.id,'parent_grant_id',g.parent_grant_id,'warehouse',jsonb_build_object('id',w.id,'title',w.title),'owner',jsonb_build_object('id',u.id,'name',u.name),'rights',g.rights,'created_at',g.created_at::text,'updated_at',g.updated_at::text)::text FROM public.access_grant g JOIN public.warehouse w ON w.id=g.entity_id AND w.user_id=g.owner_id AND w.deleted_at IS NULL JOIN public."user" u ON u.id=g.owner_id AND u.deleted_at IS NULL WHERE g.user_id=$1 AND g.owner_id<>$1 AND g.entity_type='warehouse' AND (g.parent_grant_id IS NULL OR EXISTS(SELECT 1 FROM public.access_grant p JOIN public."user" d ON d.id=p.user_id AND d.deleted_at IS NULL AND d.blocked_at IS NULL WHERE p.id=g.parent_grant_id AND p.parent_grant_id IS NULL AND p.owner_id=g.owner_id AND p.entity_id=g.entity_id AND p.entity_type=g.entity_type AND p.user_id<>g.user_id AND p.user_id<>g.owner_id AND p.rights @> '["manage_access","view"]'::jsonb AND p.rights @> g.rights AND NOT (g.rights @> '["manage_access"]'::jsonb))) AND g.rights @> '["view"]'::jsonb ORDER BY w.title,g.id"#,&[&actor]).await.map_err(err)?;
    Ok(json!({"data":rows.into_iter().map(|r|crate::access::canonical_grant(crate::parse_json(r.get(0))?)).collect::<Result<Vec<_>>>()?}))
}
pub(super) async fn history(c:&impl GenericClient,actor:i64,page:u32,limit:u32)->Result<Value>{
    let page=page.max(1);let limit=limit.clamp(1,100);
    let scope=r#"a.action IN('access_grant.created','access_grant.updated','access_grant.deleted') AND (a.owner_id=$1 OR a.actor_id=$1 OR a.payload#>>'{snapshot,user,id}'=$1::bigint::text)"#;
    let total:i64=c.query_one(&format!("SELECT count(*) FROM public.audit_log a WHERE {scope}"),&[&actor]).await.map_err(err)?.get(0);
    let sql=format!(r#"SELECT jsonb_build_object('id',a.id,'action',a.action,'grant_id',COALESCE(a.payload->>'entity_id',a.access_grant_id::text),'owner',o.name,'actor',u.name,'warehouse',a.payload#>>'{{snapshot,warehouse,title}}','recipient',a.payload#>>'{{snapshot,user,name}}','rights',a.payload#>'{{snapshot,rights}}','reason',a.payload->>'reason','created_at',a.created_at::text)::text FROM public.audit_log a LEFT JOIN public."user" o ON o.id=a.owner_id LEFT JOIN public."user" u ON u.id=a.actor_id WHERE {scope} ORDER BY a.id DESC LIMIT {limit} OFFSET $2"#);
    let rows=c.query(&sql,&[&actor,&(i64::from(page-1)*i64::from(limit))]).await.map_err(err)?;
    let data=rows.into_iter().map(|r|crate::access::history_row(crate::parse_json(r.get(0))?)).collect::<Result<Vec<_>>>()?;
    Ok(crate::catalog::pagination(data,page,limit,total))
}
pub(super) async fn delegate(c:&Transaction<'_>,actor:i64,parent:i64,v:Value,agent:&str)->Result<Value>{
    let o:i64=c.query_opt("SELECT owner_id FROM public.access_grant WHERE id=$1 AND user_id=$2 AND parent_grant_id IS NULL",&[&parent,&actor]).await.map_err(err)?.ok_or(ApiError::Forbidden)?.get(0);
    write_pg::catalog_lock(c,o,true).await?;
    let row=c.query_opt("SELECT g.entity_id,g.rights::text FROM public.access_grant g JOIN public.warehouse w ON w.id=g.entity_id AND w.user_id=g.owner_id AND w.deleted_at IS NULL JOIN public.\"user\" u ON u.id=g.owner_id AND u.deleted_at IS NULL WHERE g.id=$1 AND g.user_id=$2 AND g.parent_grant_id IS NULL AND g.entity_type='warehouse' AND g.owner_id=$3",&[&parent,&actor,&o]).await.map_err(err)?.ok_or(ApiError::Forbidden)?;
    let warehouse:i64=row.get(0);let raw:String=row.get(1);
    let user=number(&v["user_id"],"user_id",1)?.filter(|u|*u!=o&&*u!=actor).ok_or(ApiError::Forbidden)?;
    if c.query_opt("SELECT id FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL AND blocked_at IS NULL FOR SHARE",&[&user]).await.map_err(err)?.is_none(){return Err(ApiError::Forbidden)}
    let rights=crate::access::delegation_rights(&v["rights"],&crate::parse_json(raw)?)?;
    if c.query_one("SELECT EXISTS(SELECT 1 FROM public.access_grant WHERE owner_id=$1 AND entity_type='warehouse' AND entity_id=$2 AND user_id=$3)",&[&o,&warehouse,&user]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("user_id","Доступ уже выдан"))}
    let id:i64=c.query_one("INSERT INTO public.access_grant(owner_id,user_id,entity_type,entity_id,rights,parent_grant_id,created_at,updated_at) VALUES($1,$2,'warehouse',$3,$4::text::jsonb,$5,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&user,&warehouse,&rights,&parent]).await.map_err(err)?.get(0);
    let after=grant(c,o,id).await?;
    write_pg::audit_as(c,"access_grant",actor,o,id,"created",json!({"snapshot":after}),agent).await?;
    Ok(json!({"data":after}))
}
pub(super) async fn revoke_delegate(c:&Transaction<'_>,actor:i64,id:i64,agent:&str)->Result<()>{
    let sql="SELECT g.owner_id FROM public.access_grant g JOIN public.access_grant p ON p.id=g.parent_grant_id WHERE g.id=$1 AND p.user_id=$2 AND p.parent_grant_id IS NULL";
    let o:i64=c.query_opt(sql,&[&id,&actor]).await.map_err(err)?.ok_or(ApiError::Forbidden)?.get(0);
    write_pg::catalog_lock(c,o,true).await?;
    if c.query_opt(sql,&[&id,&actor]).await.map_err(err)?.is_none(){return Err(ApiError::Forbidden)}
    let v=grant(c,o,id).await?;
    let payload=json!({"entity_type":"access_grant","entity_id":id,"snapshot":v}).to_string();
    c.execute("INSERT INTO public.audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES($1,$2,'access_grant.deleted',$3::text::jsonb,'127.0.0.1',$4,CURRENT_TIMESTAMP)",&[&actor,&o,&payload,&agent]).await.map_err(err)?;
    c.execute("DELETE FROM public.access_grant WHERE id=$1 AND owner_id=$2",&[&id,&o]).await.map_err(err)?;Ok(())
}
pub(super) async fn delegated(c:&impl GenericClient,actor:i64)->Result<Value>{
    let sql=GRANTS.replace("WHERE g.owner_id=$1","WHERE EXISTS(SELECT 1 FROM public.access_grant p WHERE p.id=g.parent_grant_id AND p.user_id=$1 AND p.parent_grant_id IS NULL)");
    let rows=c.query(&format!("{sql} ORDER BY g.id"),&[&actor]).await.map_err(err)?;
    Ok(json!({"data":rows.into_iter().map(|r|crate::access::canonical_grant(crate::parse_json(r.get(0))?)).collect::<Result<Vec<_>>>()?}))
}
async fn revoke_children(c:&Transaction<'_>,o:i64,parent:i64,next:Option<&str>,agent:&str)->Result<()>{
    let rows=c.query(r#"SELECT jsonb_build_object('id',g.id,'parent_grant_id',g.parent_grant_id,'warehouse',jsonb_build_object('id',g.entity_id,'title',w.title),'user',jsonb_build_object('id',g.user_id,'name',u.name),'rights',g.rights)::text FROM public.access_grant g LEFT JOIN public.warehouse w ON w.id=g.entity_id LEFT JOIN public."user" u ON u.id=g.user_id WHERE g.owner_id=$1 AND g.parent_grant_id=$2 AND ($3::text IS NULL OR NOT ($3::text::jsonb @> '["manage_access"]'::jsonb) OR NOT ($3::text::jsonb @> g.rights))"#,&[&o,&parent,&next]).await.map_err(err)?;
    for row in rows{
        let v=crate::parse_json(row.get(0))?;let id=v["id"].as_i64().ok_or(ApiError::Internal)?;
        let payload=json!({"entity_type":"access_grant","entity_id":id,"snapshot":v,"reason":"parent_revoked"}).to_string();
        c.execute("INSERT INTO public.audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES($1,$1,'access_grant.deleted',$2::text::jsonb,'127.0.0.1',$3,CURRENT_TIMESTAMP)",&[&o,&payload,&agent]).await.map_err(err)?;
        c.execute("DELETE FROM public.access_grant WHERE id=$1 AND owner_id=$2",&[&id,&o]).await.map_err(err)?;
    }Ok(())
}
pub(super) async fn save(c:&Transaction<'_>,o:i64,id:Option<i64>,v:Value,agent:&str)->Result<Value>{
    let rights=crate::access::rights(&v["rights"])?;
    let before=if let Some(id)=id{grant(c,o,id).await?}else{Value::Null};
    let id=if let Some(id)=id{
        if !before["parent_grant_id"].is_null(){return Err(bad("rights","Отзовите делегированное разрешение и выдайте прямое"))}
        c.execute("UPDATE public.access_grant SET rights=$1::text::jsonb,updated_at=CURRENT_TIMESTAMP WHERE owner_id=$2 AND id=$3",&[&rights,&o,&id]).await.map_err(err)?;
        revoke_children(c,o,id,Some(&rights),agent).await?;id
    }else{
        let warehouse=number(&v["warehouse_id"],"warehouse_id",1)?.ok_or_else(||bad("warehouse_id","Выберите склад"))?;
        let user=number(&v["user_id"],"user_id",1)?.filter(|u|*u!=o).ok_or_else(||bad("user_id","Выберите другого пользователя"))?;
        write_pg::reference(c,o,"warehouse",Some(warehouse)).await?;
        if c.query_opt("SELECT id FROM public.\"user\" WHERE id=$1 AND deleted_at IS NULL FOR SHARE",&[&user]).await.map_err(err)?.is_none(){return Err(bad("user_id","Пользователь не найден"))}
        if c.query_one("SELECT EXISTS(SELECT 1 FROM public.access_grant WHERE owner_id=$1 AND entity_type='warehouse' AND entity_id=$2 AND user_id=$3)",&[&o,&warehouse,&user]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("user_id","Доступ уже выдан"))}
        c.query_one("INSERT INTO public.access_grant(owner_id,user_id,entity_type,entity_id,rights,created_at,updated_at) VALUES($1,$2,'warehouse',$3,$4::text::jsonb,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&user,&warehouse,&rights]).await.map_err(err)?.get(0)
    };
    let after=grant(c,o,id).await?;
    write_pg::audit(c,"access_grant",o,id,if before.is_null(){"created"}else{"updated"},if before.is_null(){json!({"snapshot":after})}else{json!({"changes":writes::changes(&before,&after),"snapshot":after})},agent).await?;
    Ok(json!({"data":after}))
}
pub(super) async fn remove(c:&Transaction<'_>,o:i64,id:i64,agent:&str)->Result<()>{
    let v=grant(c,o,id).await?;
    let payload=json!({"entity_type":"access_grant","entity_id":id,"snapshot":v}).to_string();
    c.execute("INSERT INTO public.audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES($1,$1,'access_grant.deleted',$2::text::jsonb,'127.0.0.1',$3,CURRENT_TIMESTAMP)",&[&o,&payload,&agent]).await.map_err(err)?;
    revoke_children(c,o,id,None,agent).await?;
    c.execute("DELETE FROM public.access_grant WHERE id=$1 AND owner_id=$2",&[&id,&o]).await.map_err(err)?;Ok(())
}
