//! Native PostgreSQL trash lifecycle; owner scope and atomic purge.
use super::Result;
use crate::{ApiError,trash::{SECTIONS,table,title},catalog};
use serde_json::{json,Value,Map};
use tokio_postgres::{GenericClient,Transaction};

fn err(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL trash SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));ApiError::Internal
}
fn bad(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
fn condition(k:&str,admin:bool)->&'static str{
    match k{
        "user" if admin=>"x.id<>$1",
        "user"=>"x.id=$1",
        "dictionary-value"=>"x.dictionary_id IN(SELECT id FROM public.dictionary WHERE user_id=$1)",
        "label-preset"=>"x.user_id=$1 AND NOT x.is_system",
        _=>"x.user_id=$1"
    }
}
fn selection(k:&str,admin:bool)->Result<String>{Ok(format!("FROM public.{} x WHERE x.deleted_at IS NOT NULL AND {}",table(k)?,condition(k,admin)))}
fn shared_sql(k:&str)->(String,String){
    let tree=super::access_pg::TREE.replace("g.rights @> '[\"view\"]'::jsonb","g.rights @> '[\"view\",\"restore\"]'::jsonb");
    let from=format!("FROM public.{k} x WHERE x.user_id<>$1 AND x.deleted_at IS NOT NULL AND {}",crate::trash::shared_predicate(k));
    (tree,from)
}
async fn shared_count(c:&impl GenericClient,o:i64,k:&str)->Result<i64>{
    let(tree,from)=shared_sql(k);
    Ok(c.query_one(&format!("{tree} SELECT count(*) {from}"),&[&o]).await.map_err(err)?.get(0))
}
async fn shared_listing(c:&impl GenericClient,o:i64,k:&str,page:u32,limit:u32)->Result<Value>{
    let(tree,from)=shared_sql(k);
    let total=shared_count(c,o,k).await?;
    let sql=format!("{tree} SELECT x.id,{},x.deleted_at::text,to_char(x.deleted_at,'DD.MM.YYYY HH24:MI'),x.user_id,(SELECT name FROM public.\"user\" WHERE id=x.user_id) {from} ORDER BY x.deleted_at DESC,x.id DESC LIMIT {limit} OFFSET $2",title(k));
    let data=c.query(&sql,&[&o,&(i64::from(page-1)*i64::from(limit))]).await.map_err(err)?.into_iter().map(|r|json!({"id":r.get::<_,i64>(0),"title":r.get::<_,String>(1),"deleted_at":r.get::<_,String>(2),"deleted_date":r.get::<_,Option<String>>(3),"owner_id":r.get::<_,i64>(4),"owner_name":r.get::<_,Option<String>>(5)})).collect();
    let mut v=catalog::pagination(data,page,limit,total);v["can_purge"]=json!(false);Ok(v)
}
async fn shared_owner(c:&impl GenericClient,actor:i64,k:&str,id:i64)->Result<i64>{
    let(tree,from)=shared_sql(k);
    Ok(c.query_opt(&format!("{tree} SELECT x.user_id {from} AND x.id=$2"),&[&actor,&id]).await.map_err(err)?.ok_or(ApiError::Forbidden)?.get(0))
}
async fn shared_restore(c:&Transaction<'_>,actor:i64,k:&str,ids:Vec<i64>,agent:&str)->Result<Value>{
    let mut owners=Vec::new();
    for &id in &ids{owners.push(shared_owner(c,actor,k,id).await?)}
    let locks=owners.iter().copied().collect::<std::collections::BTreeSet<_>>();
    for owner in locks{super::write_pg::catalog_lock(c,owner,true).await?}
    let mut restored=0i64;let mut failed=Map::new();
    for(id,owner)in ids.into_iter().zip(owners){
        if shared_owner(c,actor,k,id).await?!=owner{return Err(ApiError::Forbidden)}
        let result=restore_as(c,actor,owner,false,k,vec![id],agent).await?;
        restored+=result["restored"].as_i64().unwrap_or(0);
        if let Some(errors)=result["failed"].as_object(){failed.extend(errors.clone());}
    }
    Ok(json!({"restored":restored,"failed":failed}))
}
pub(super) async fn counts(c:&impl GenericClient,o:i64,admin:bool)->Result<Value>{
    let sql=SECTIONS.iter().map(|(k,_)|Ok(format!("SELECT '{k}'::text,count(*) {}",selection(k,admin)?))).collect::<Result<Vec<_>>>()?.join(" UNION ALL ");
    let mut result=Map::new();
    for row in c.query(&sql,&[&o]).await.map_err(err)?{result.insert(row.get::<_,String>(0),json!(row.get::<_,i64>(1)));}
    for(k,table)in [("shared-item","item"),("shared-store","store")]{result.insert(k.into(),json!(shared_count(c,o,table).await?));}
    Ok(json!({"counts":result}))
}
pub(super) async fn listing(c:&impl GenericClient,o:i64,admin:bool,k:&str,page:u32,limit:u32)->Result<Value>{
    let page=page.max(1);let limit=limit.clamp(1,100);
    if let Some(k)=crate::trash::shared_kind(k){return shared_listing(c,o,k,page,limit).await}
    let from=selection(k,admin)?;
    let total=c.query_one(&format!("SELECT count(*) {from}"),&[&o]).await.map_err(err)?.get::<_,i64>(0);
    let sql=format!("SELECT x.id,{},x.deleted_at::text,to_char(x.deleted_at,'DD.MM.YYYY HH24:MI') {from} ORDER BY x.deleted_at DESC,x.id DESC LIMIT {limit} OFFSET $2",title(k));
    let rows=c.query(&sql,&[&o,&(i64::from(page-1)*i64::from(limit))]).await.map_err(err)?.into_iter().map(|r|json!({"id":r.get::<_,i64>(0),"title":r.get::<_,String>(1),"deleted_at":r.get::<_,String>(2),"deleted_date":r.get::<_,Option<String>>(3)})).collect();
    let mut v=catalog::pagination(rows,page,limit,total);v["can_purge"]=json!(!matches!(k,"user"|"inventory"));Ok(v)
}
async fn entry(c:&impl GenericClient,o:i64,admin:bool,k:&str,id:i64)->Result<Option<String>>{
    Ok(c.query_opt(&format!("SELECT {} {} AND x.id=$2",title(k),selection(k,admin)?),&[&o,&id]).await.map_err(err)?.map(|r|r.get(0)))
}
async fn exists(c:&impl GenericClient,q:&str,o:i64,id:i64)->Result<bool>{Ok(c.query_one(q,&[&o,&id]).await.map_err(err)?.get(0))}
async fn restore_guard(c:&impl GenericClient,o:i64,k:&str,id:i64)->Result<Option<&'static str>>{
    // A code of a deleted location can have been assigned elsewhere meanwhile.
    // Restoring it must not shadow a live item or another location in the scanner.
    if matches!(k,"store"|"item"){
        let field=if k=="store"{"store_id"}else{"item_id"};
        let sql=format!("SELECT code FROM public.code WHERE {field}=$1");
        for row in c.query(&sql,&[&id]).await.map_err(err)?{
            let code:String=row.get(0);
            let(a,b,d)=crate::candidates(&code);
            let collision=if k=="store"{
                c.query_one("SELECT EXISTS(SELECT 1 FROM public.code c JOIN public.item i ON i.id=c.item_id WHERE i.user_id=$1 AND i.deleted_at IS NULL AND c.code IN($2,$3,$4)) OR EXISTS(SELECT 1 FROM public.code c JOIN public.store s ON s.id=c.store_id WHERE s.user_id=$1 AND s.deleted_at IS NULL AND c.code IN($2,$3,$4))",&[&o,&a,&b,&d]).await.map_err(err)?.get::<_,bool>(0)
            }else{
                c.query_one("SELECT EXISTS(SELECT 1 FROM public.code c JOIN public.store s ON s.id=c.store_id WHERE s.user_id=$1 AND s.deleted_at IS NULL AND c.code IN($2,$3,$4))",&[&o,&a,&b,&d]).await.map_err(err)?.get::<_,bool>(0)
            };
            if collision{return Ok(Some("Код уже используется действующим предметом или хранилищем"))}
        }
    }
    // Require active ancestors before restoring a child. Do not silently detach it.
    let q=match k{
        "store"=>"SELECT EXISTS(SELECT 1 FROM store x WHERE x.id=$2 AND (x.parent_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM store p WHERE p.id=x.parent_id AND p.user_id=$1 AND p.deleted_at IS NULL) OR x.warehouse_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM warehouse w WHERE w.id=x.warehouse_id AND w.user_id=$1 AND w.deleted_at IS NULL)))",
        "category"=>"SELECT EXISTS(SELECT 1 FROM category x WHERE x.id=$2 AND x.parent_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM category p WHERE p.id=x.parent_id AND p.user_id=$1 AND p.deleted_at IS NULL))",
        "dictionary-value"=>"SELECT EXISTS(SELECT 1 FROM dictionary_value x WHERE x.id=$2 AND NOT EXISTS(SELECT 1 FROM dictionary d WHERE d.id=x.dictionary_id AND d.user_id=$1 AND d.deleted_at IS NULL))",
        "item"=>"SELECT EXISTS(SELECT 1 FROM item x WHERE x.id=$2 AND x.store_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM store s WHERE s.id=x.store_id AND s.user_id=$1 AND s.deleted_at IS NULL))",
        _=>return Ok(None)
    };
    Ok(if exists(c,q,o,id).await?{Some("Сначала восстановите родительскую запись")}else{None})
}

pub(super) async fn audit(c:&impl GenericClient,actor:i64,o:i64,k:&str,id:i64,title:&str,action:&str,agent:&str)->Result<()>{
    let kind=k.replace('-',"_");
    let payload=json!({"entity_type":kind,"entity_id":id,"snapshot":{"id":id,"title":title}}).to_string();
    c.execute("INSERT INTO public.audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES($1,$2,$3,$4::text::jsonb,'127.0.0.1',$5,CURRENT_TIMESTAMP)",&[&actor,&o,&format!("{kind}.{action}"),&payload,&agent]).await.map_err(err)?;Ok(())
}
pub(super) async fn restore(c:&Transaction<'_>,o:i64,admin:bool,k:&str,ids:Vec<i64>,agent:&str)->Result<Value>{
    if let Some(k)=crate::trash::shared_kind(k){return shared_restore(c,o,k,ids,agent).await}
    super::write_pg::catalog_lock(c,o,true).await?;
    restore_as(c,o,o,admin,k,ids,agent).await
}
async fn restore_as(c:&Transaction<'_>,actor:i64,o:i64,admin:bool,k:&str,ids:Vec<i64>,agent:&str)->Result<Value>{
    // Accounts must use the dedicated password-confirmed recovery endpoint.
    if k=="user"{return Err(ApiError::Forbidden)}
    let t=table(k)?;let scope=condition(k,admin);let mut restored=0;let mut failed=Map::new();
    let mut pending=ids;
    loop{
        let mut blocked=Vec::new();let mut progress=false;
        for id in pending{
            let Some(name)=entry(c,o,admin,k,id).await?else{continue};
            if let Some(reason)=restore_guard(c,o,k,id).await?{blocked.push((id,name,reason));continue}
            c.batch_execute("SAVEPOINT trash_row").await.map_err(err)?;
            match c.execute(&format!("UPDATE public.{t} AS x SET deleted_at=NULL,updated_at=CURRENT_TIMESTAMP WHERE x.id=$2 AND x.deleted_at IS NOT NULL AND {scope}"),&[&o,&id]).await{
                Ok(n)=>{if n>0{audit(c,actor,o,k,id,&name,"restored",agent).await?;restored+=1;progress=true;}c.batch_execute("RELEASE SAVEPOINT trash_row").await.map_err(err)?;},
                Err(e) if e.code().is_some_and(|s|s.code().starts_with("23"))=>{
                    c.batch_execute("ROLLBACK TO SAVEPOINT trash_row; RELEASE SAVEPOINT trash_row").await.map_err(err)?;
                    failed.insert(name,json!("Название уже занято или нарушены связи"));
                },
                Err(e)=>return Err(err(e))
            }
        }
        if blocked.is_empty(){break}
        if !progress{
            for(_,name,reason) in blocked{failed.insert(name,json!(reason));}
            break
        }
        pending=blocked.into_iter().map(|(id,_,_)|id).collect();
    }
    Ok(json!({"restored":restored,"failed":failed}))
}
async fn purge_guard(c:&impl GenericClient,o:i64,k:&str,id:i64)->Result<()>{
    let reject=||bad("ids","Запись связана с действующими или чужими данными; сначала удалите связи");
    if matches!(k,"store"|"category"){
        let t=table(k)?;
        let q=format!("WITH RECURSIVE tree(id) AS (SELECT $2::bigint UNION SELECT s.id FROM {t} s JOIN tree t ON s.parent_id=t.id) SELECT EXISTS(SELECT 1 FROM {t} s JOIN tree t ON t.id=s.id WHERE s.user_id IS DISTINCT FROM $1 OR s.deleted_at IS NULL)");
        if exists(c,&q,o,id).await?{return Err(reject())}
        // Store/category descendants are explicitly checked before any cascade.
        let field=if k=="store"{"store_id"}else{"category_id"};
        let q=format!("WITH RECURSIVE tree(id) AS (SELECT $2::bigint UNION SELECT s.id FROM {t} s JOIN tree t ON s.parent_id=t.id) SELECT EXISTS(SELECT 1 FROM item i JOIN tree t ON t.id=i.{field} WHERE i.user_id IS DISTINCT FROM $1 OR ($1=i.user_id AND '{k}'='store'))");
        if exists(c,&q,o,id).await?{return Err(reject())}
    }
    let checks:&[&str]=match k{
        "warehouse"=>&["SELECT EXISTS(SELECT 1 FROM store WHERE (warehouse_id=$2 OR warehouse_root_id=$2) AND $1::bigint>0)"],
        "vendor"=>&["SELECT EXISTS(SELECT 1 FROM item WHERE vendor_id=$2 AND user_id IS DISTINCT FROM $1)"],
        "unit"=>&["SELECT EXISTS(SELECT 1 FROM property WHERE unit_id=$2 AND user_id IS DISTINCT FROM $1)"],
        "property-group"=>&["SELECT EXISTS(SELECT 1 FROM property WHERE group_id=$2 AND user_id IS DISTINCT FROM $1)"],
        "property"=>&[
            "SELECT EXISTS(SELECT 1 FROM item_property ip JOIN item i ON i.id=ip.item_id WHERE ip.property_id=$2 AND i.user_id IS DISTINCT FROM $1)",
            "SELECT EXISTS(SELECT 1 FROM item_partial_property WHERE property_id=$2 AND $1::bigint>0)",
            "SELECT EXISTS(SELECT 1 FROM item_partial_remaining WHERE property_id=$2 AND $1::bigint>0)"],
        "dictionary"=>&[
            "SELECT EXISTS(SELECT 1 FROM property WHERE dictionary_id=$2 AND (user_id IS DISTINCT FROM $1 OR deleted_at IS NULL))",
            "SELECT EXISTS(SELECT 1 FROM dictionary_value WHERE dictionary_id=$2 AND deleted_at IS NULL AND $1::bigint>0)",
            "SELECT EXISTS(SELECT 1 FROM item_property ip JOIN item i ON i.id=ip.item_id JOIN dictionary_value dv ON dv.id=ip.dictionary_value_id WHERE dv.dictionary_id=$2 AND i.user_id IS DISTINCT FROM $1)"],
        "dictionary-value"=>&["SELECT EXISTS(SELECT 1 FROM item_property ip JOIN item i ON i.id=ip.item_id WHERE ip.dictionary_value_id=$2 AND i.user_id IS DISTINCT FROM $1)"],
        "label-preset"=>&["SELECT EXISTS(SELECT 1 FROM label_list WHERE label_preset_id=$2 AND user_id IS DISTINCT FROM $1)"],
        "label-list"=>&["SELECT EXISTS(SELECT 1 FROM code WHERE label_list_id=$2 AND user_id IS DISTINCT FROM $1)"],
        "item"=>&["SELECT EXISTS(SELECT 1 FROM code WHERE item_id=$2 AND user_id IS DISTINCT FROM $1)",
            "SELECT EXISTS(SELECT 1 FROM stock_operation_item WHERE item_id=$2 AND owner_id IS DISTINCT FROM $1)",
            "SELECT EXISTS(SELECT 1 FROM label_list_m2m_item m JOIN label_list l ON l.id=m.label_list_id WHERE m.item_id=$2 AND l.user_id IS DISTINCT FROM $1)"],
        _=>&[]
    };
    for q in checks{if exists(c,q,o,id).await?{return Err(reject())}}
    if k=="store"{
        for q in [
            "WITH RECURSIVE tree(id) AS(SELECT $2::bigint UNION SELECT s.id FROM store s JOIN tree t ON s.parent_id=t.id) SELECT EXISTS(SELECT 1 FROM code c JOIN tree t ON t.id=c.store_id WHERE c.user_id IS DISTINCT FROM $1)",
            "WITH RECURSIVE tree(id) AS(SELECT $2::bigint UNION SELECT s.id FROM store s JOIN tree t ON s.parent_id=t.id) SELECT EXISTS(SELECT 1 FROM label_list_m2m_store m JOIN tree t ON t.id=m.store_id JOIN label_list l ON l.id=m.label_list_id WHERE l.user_id IS DISTINCT FROM $1)"
        ]{if exists(c,q,o,id).await?{return Err(reject())}}
    }
    Ok(())
}

pub(super) async fn purge(c:&Transaction<'_>,o:i64,k:&str,ids:Vec<i64>,agent:&str)->Result<Value>{
    if crate::trash::shared_kind(k).is_some(){return Err(ApiError::Forbidden)}
    let t=table(k)?;if matches!(k,"user"|"inventory"){return Err(ApiError::Forbidden)}
    // Protect the cross-owner reference checks against concurrent inserts
    // and updates. Ordinary writes take ROW EXCLUSIVE on these same tables.
    // The short lock_timeout makes contention a safe transactional failure.
    c.batch_execute("LOCK TABLE public.access_grant, public.category, public.code, public.dictionary, public.dictionary_value, public.item, public.item_partial_property, public.item_partial_remaining, public.item_property, public.label_list, public.label_list_m2m_item, public.label_list_m2m_store, public.label_preset, public.property, public.property_group, public.stock_operation_item, public.store, public.unit, public.vendor, public.warehouse IN SHARE ROW EXCLUSIVE MODE").await.map_err(err)?;
    let mut titles=Vec::new();
    for id in ids{
        let Some(name)=entry(c,o,false,k,id).await?else{continue};
        purge_guard(c,o,k,id).await?;
        match k{
            "warehouse"=>{
                c.execute("UPDATE public.store SET warehouse_root_id=NULL WHERE warehouse_root_id=$1",&[&id]).await.map_err(err)?;
                c.execute("DELETE FROM public.access_grant WHERE entity_type='warehouse' AND entity_id=$1",&[&id]).await.map_err(err)?;
            },
            "label-list"=>{c.execute("UPDATE public.code SET label_list_id=NULL WHERE label_list_id=$1",&[&id]).await.map_err(err)?;},
            "item"=>{c.execute("UPDATE public.code SET item_id=NULL WHERE item_id=$1 AND label_list_id IS NOT NULL",&[&id]).await.map_err(err)?;},
            "store"=>{c.execute("WITH RECURSIVE tree(id) AS(SELECT $1::bigint UNION SELECT s.id FROM public.store s JOIN tree t ON s.parent_id=t.id) UPDATE public.code SET store_id=NULL WHERE label_list_id IS NOT NULL AND store_id IN(SELECT id FROM tree)",&[&id]).await.map_err(err)?;},
            _=>{}
        }
        let n=c.execute(&format!("DELETE FROM public.{t} AS x WHERE x.id=$2 AND x.deleted_at IS NOT NULL AND {}",condition(k,false)),&[&o,&id]).await.map_err(err)?;
        if n>0{audit(c,o,o,k,id,&name,"purged",agent).await?;titles.push(name)}
    }
    Ok(json!({"purged":titles.len(),"titles":titles}))
}
