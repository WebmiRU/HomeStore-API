//! PostgreSQL label presets and lists. Uses the shared SQLite geometry and
//! field validators; authorization and mutations are native PostgreSQL.
use super::{Result,catalog_pg,write_pg};
use crate::{ApiError,labels::{NUM,boolean,num,layout},item_write::{number,text,fresh_code},writes};
use serde_json::{json,Value};
use tokio_postgres::{GenericClient,Transaction};

fn err(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL labels SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));
    ApiError::Internal
}
fn bad(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}

const PRESET:&str=r#"SELECT ((to_jsonb(p)-'deleted_at') || jsonb_build_object(
    'created_at',p.created_at::text,'updated_at',p.updated_at::text,'deleted',p.deleted_at IS NOT NULL,
    'font',CASE WHEN f.id IS NOT NULL THEN jsonb_build_object('id',f.id,'name',f.name,'key',f.key) END,
    'user',CASE WHEN u.id IS NOT NULL THEN jsonb_build_object('id',u.id,'name',u.name,'email',u.email) END))::text
    FROM public.label_preset p LEFT JOIN public.font f ON f.id=p.font_id
    LEFT JOIN public."user" u ON u.id=p.user_id AND u.deleted_at IS NULL
    WHERE (p.user_id=$1 OR p.is_system)"#;

pub(super) async fn preset(c:&impl GenericClient,o:i64,id:i64,deleted:bool)->Result<Value>{
    let sql=format!("{PRESET} AND p.id=$2 AND ($3::boolean OR p.deleted_at IS NULL)");
    let r=c.query_opt(&sql,&[&o,&id,&deleted]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    Ok(layout(crate::parse_json(r.get(0))?))
}
pub(super) async fn save_preset(c:&Transaction<'_>,o:i64,id:Option<i64>,body:Value,agent:&str)->Result<Value>{
    let m=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    let before=if let Some(id)=id{
        let p=preset(c,o,id,false).await?;
        if p["is_system"]==true{return Err(ApiError::Forbidden)}
        p
    }else{Value::Null};
    let get=|k:&str|m.get(k).or_else(||before.get(k)).unwrap_or(&Value::Null);
    let title=text(get("title"),"title",true)?.ok_or(ApiError::Internal)?;
    if c.query_one("SELECT EXISTS(SELECT 1 FROM public.label_preset WHERE title=$1 AND id<>$2 AND deleted_at IS NULL AND (user_id=$3 OR is_system))",&[&title,&id.unwrap_or(0),&o]).await.map_err(err)?.get::<_,bool>(0){
        return Err(bad("title","Название уже используется"))
    }
    let position=get("barcode_position").as_str().filter(|s|matches!(*s,"left"|"right"|"top"|"bottom")).ok_or_else(||bad("barcode_position","Некорректное положение кода"))?;
    let show=if get("show_text").is_null(){true}else{boolean(get("show_text"),"show_text")?};
    let font=number(get("font_id"),"font_id",1)?;
    if let Some(fid)=font{
        if !c.query_one("SELECT EXISTS(SELECT 1 FROM public.font WHERE id=$1)",&[&fid]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("font_id","Шрифт не найден"))}
    }
    let mut keys=vec!["title","barcode_position","show_text","font_id"];
    let mut v=json!({"title":title,"barcode_position":position,"show_text":show,"font_id":font});
    for &(k,min) in NUM{keys.push(k);v[k]=json!(num(get(k),k,min)?);}
    crate::label_pdf::checked_grid(&v)?;
    // Only the constant allowlist of column names enters SQL. Values are
    // validated above and sent as a single bound JSON parameter.
    let data=v.to_string();
    let next=if let Some(id)=id{
        let assigns=keys.iter().map(|k|format!("{k}=x.{k}")).collect::<Vec<_>>().join(",");
        let sql=format!("UPDATE public.label_preset p SET {assigns},updated_at=CURRENT_TIMESTAMP FROM jsonb_populate_record(NULL::public.label_preset,$1::text::jsonb) x WHERE p.id=$2 AND p.user_id=$3 AND NOT p.is_system AND p.deleted_at IS NULL");
        if c.execute(&sql,&[&data,&id,&o]).await.map_err(err)?!=1{return Err(ApiError::Missing)}
        id
    }else{
        let cols=keys.join(",");
        let vals=keys.iter().map(|k|format!("x.{k}")).collect::<Vec<_>>().join(",");
        let sql=format!("INSERT INTO public.label_preset({cols},user_id,is_system,created_at,updated_at) SELECT {vals},$2,false,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP FROM jsonb_populate_record(NULL::public.label_preset,$1::text::jsonb) x RETURNING id");
        c.query_one(&sql,&[&data,&o]).await.map_err(err)?.get::<_,i64>(0)
    };
    let after=preset(c,o,next,false).await?;
    write_pg::audit(c,"label_preset",o,next,if id.is_some(){"updated"}else{"created"},if id.is_some(){json!({"changes":writes::changes(&before,&after)})}else{json!({"snapshot":after})},agent).await?;
    Ok(json!({"data":after}))
}
pub(super) async fn remove_preset(c:&Transaction<'_>,o:i64,id:i64,agent:&str)->Result<()>{
    let p=preset(c,o,id,false).await?;
    if p["is_system"]==true{return Err(ApiError::Forbidden)}
    c.execute("UPDATE public.label_preset SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND user_id=$2 AND NOT is_system",&[&id,&o]).await.map_err(err)?;
    write_pg::audit(c,"label_preset",o,id,"deleted",json!({"snapshot":p}),agent).await
}
const SET:&str=r#"SELECT jsonb_build_object('id',l.id,'title',l.title,'user_id',l.user_id,
    'user',jsonb_build_object('id',u.id,'name',u.name,'email',u.email),
    'label_preset_id',l.label_preset_id,'print_all_codes',l.print_all_codes,
    'created_at',l.created_at::text,'updated_at',l.updated_at::text,
    'codes_count',(SELECT count(*) FROM public.code c WHERE c.user_id=$1 AND c.label_list_id=l.id))::text
    FROM public.label_list l JOIN public."user" u ON u.id=l.user_id
    WHERE l.user_id=$1 AND l.deleted_at IS NULL"#;
pub(super) async fn set_base(c:&impl GenericClient,o:i64,id:i64)->Result<Value>{
    let r=c.query_opt(&format!("{SET} AND l.id=$2"),&[&o,&id]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    crate::parse_json(r.get(0))
}
pub(super) async fn linked(c:&impl GenericClient,o:i64,id:i64,k:&str)->Result<Vec<i64>>{
    if !matches!(k,"item"|"store"){return Err(ApiError::Missing)}
    let sql=format!("SELECT DISTINCT e.id FROM public.label_list_m2m_{k} p JOIN public.{k} e ON e.id=p.{k}_id WHERE p.label_list_id=$1 AND e.user_id=$2 AND e.deleted_at IS NULL ORDER BY e.id");
    Ok(c.query(&sql,&[&id,&o]).await.map_err(err)?.into_iter().map(|r|r.get(0)).collect())
}
async fn hydrate(c:&impl GenericClient,o:i64,mut v:Value)->Result<Value>{
    let id=v["id"].as_i64().ok_or(ApiError::Internal)?;
    v["label_preset"]=if let Some(pid)=v["label_preset_id"].as_i64(){
        match preset(c,o,pid,true).await{Ok(p)=>p,Err(ApiError::Missing)=>Value::Null,Err(e)=>return Err(e)}
    }else{Value::Null};
    let mut items=Vec::new();
    for n in linked(c,o,id,"item").await?{items.push(catalog_pg::item_detail(c,o,n).await?["data"].clone());}
    let wanted=linked(c,o,id,"store").await?;
    let stores=if wanted.is_empty(){Vec::new()}else{catalog_pg::records(c,o,"store").await?.into_iter().filter(|r|r["id"].as_i64().is_some_and(|id|wanted.contains(&id))).collect()};
    v["items"]=json!(items);v["stores"]=json!(stores);v["has_collisions"]=json!(catalog_pg::label_conflicts(c,o,id).await?);
    Ok(v)
}
pub(super) async fn set(c:&impl GenericClient,o:i64,id:i64)->Result<Value>{
    hydrate(c,o,set_base(c,o,id).await?).await
}
pub(super) async fn save_set(c:&Transaction<'_>,o:i64,id:Option<i64>,body:Value,agent:&str)->Result<Value>{
    let m=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    let before=if let Some(id)=id{set_base(c,o,id).await?}else{Value::Null};
    let get=|k:&str|m.get(k).or_else(||before.get(k)).unwrap_or(&Value::Null);
    let title=text(get("title"),"title",true)?.ok_or(ApiError::Internal)?;
    let p=number(get("label_preset_id"),"label_preset_id",1)?.ok_or_else(||bad("label_preset_id","Выберите шаблон"))?;
    if id.is_none()||m.contains_key("label_preset_id"){preset(c,o,p,false).await?;}
    let all=if get("print_all_codes").is_null(){false}else{boolean(get("print_all_codes"),"print_all_codes")?};
    if c.query_one("SELECT EXISTS(SELECT 1 FROM public.label_list WHERE user_id=$1 AND title=$2 AND id<>$3 AND deleted_at IS NULL)",&[&o,&title,&id.unwrap_or(0)]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("title","Название уже используется"))}
    let next=if let Some(id)=id{
        c.execute("UPDATE public.label_list SET title=$1,label_preset_id=$2,print_all_codes=$3,updated_at=CURRENT_TIMESTAMP WHERE id=$4 AND user_id=$5 AND deleted_at IS NULL",&[&title,&p,&all,&id,&o]).await.map_err(err)?;id
    }else{
        c.query_one("INSERT INTO public.label_list(user_id,title,label_preset_id,print_all_codes,created_at,updated_at) VALUES($1,$2,$3,$4,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&title,&p,&all]).await.map_err(err)?.get(0)
    };
    let after=set_base(c,o,next).await?;
    write_pg::audit(c,"label_list",o,next,if id.is_some(){"updated"}else{"created"},if id.is_some(){json!({"changes":writes::changes(&before,&after)})}else{json!({"snapshot":after})},agent).await?;
    Ok(json!({"data":hydrate(c,o,after).await?}))
}
pub(super) async fn blank(c:&Transaction<'_>,o:i64,body:Value,agent:&str)->Result<Value>{
    let p=number(&body["label_preset_id"],"label_preset_id",1)?.ok_or_else(||bad("label_preset_id","Выберите шаблон"))?;
    let n=preset(c,o,p,false).await?["labels_per_sheet"].as_i64().filter(|n|(1..=10000).contains(n)).ok_or_else(||bad("label_preset_id","Слишком много этикеток на листе"))?;
    let id:i64=c.query_one("INSERT INTO public.label_list(user_id,title,label_preset_id,print_all_codes,created_at,updated_at) VALUES($1,$2,$3,false,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&fresh_code()?,&p]).await.map_err(err)?.get(0);
    c.execute("UPDATE public.label_list SET title=$1 WHERE id=$2",&[&format!("Безымянные этикетки {id}"),&id]).await.map_err(err)?;
    let codes=(0..n).map(|_|fresh_code().map(|s|s.replace('-',""))).collect::<Result<Vec<_>>>()?;
    c.execute("INSERT INTO public.code(code,user_id,label_list_id,created_at,updated_at) SELECT x,$1,$2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP FROM unnest($3::text[]) x",&[&o,&id,&codes]).await.map_err(err)?;
    let v=set_base(c,o,id).await?;
    write_pg::audit(c,"label_list",o,id,"created",json!({"snapshot":v}),agent).await?;
    Ok(json!({"data":hydrate(c,o,v).await?}))
}
pub(super) async fn remove_set(c:&Transaction<'_>,o:i64,id:i64,agent:&str)->Result<()>{
    let v=set_base(c,o,id).await?;
    c.execute("UPDATE public.label_list SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND user_id=$2",&[&id,&o]).await.map_err(err)?;
    write_pg::audit(c,"label_list",o,id,"deleted",json!({"snapshot":v}),agent).await
}
pub(super) async fn link(c:&Transaction<'_>,o:i64,id:i64,k:&str,target:i64,attach:bool)->Result<Value>{
    set_base(c,o,id).await?;
    if !matches!(k,"item"|"store"){return Err(ApiError::Missing)}
    if !c.query_one(&format!("SELECT EXISTS(SELECT 1 FROM public.{k} WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL)"),&[&target,&o]).await.map_err(err)?.get::<_,bool>(0){return Err(ApiError::Missing)}
    if attach{
        c.execute(&format!("INSERT INTO public.label_list_m2m_{k}(label_list_id,{k}_id,created_at,updated_at) VALUES($1,$2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) ON CONFLICT(label_list_id,{k}_id) DO NOTHING"),&[&id,&target]).await.map_err(err)?;
    }else{
        c.execute(&format!("DELETE FROM public.label_list_m2m_{k} WHERE label_list_id=$1 AND {k}_id=$2"),&[&id,&target]).await.map_err(err)?;
    }
    Ok(if attach{json!({"attached":true})}else{json!({"detached":true})})
}

pub(super) async fn attach_created(c:&Transaction<'_>,actor:i64,o:i64,k:&str,id:i64,v:&Value)->Result<()>{
    let ids=crate::labels::creation_ids(v)?;
    if !ids.is_empty()&&actor!=o{return Err(ApiError::Forbidden)}
    for list in ids{link(c,o,list,k,id,true).await?;}
    Ok(())
}
pub(super) async fn choices(c:&impl GenericClient,o:i64,q:crate::labels::ChoicesQuery)->Result<Value>{
    let k=q.kind.as_str();
    if !matches!(k,"item"|"store"){return Err(ApiError::Missing)}
    if let Some(id)=q.target{
        if !c.query_one(&format!("SELECT EXISTS(SELECT 1 FROM public.{k} WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL)"),&[&id,&o]).await.map_err(err)?.get::<_,bool>(0){return Err(ApiError::Missing)}
    }
    let sql=format!("SELECT l.id,l.title,EXISTS(SELECT 1 FROM public.label_list_m2m_{k} m WHERE m.label_list_id=l.id AND m.{k}_id=$2) FROM public.label_list l WHERE l.user_id=$1 AND l.deleted_at IS NULL ORDER BY l.title,l.id");
    let rows=c.query(&sql,&[&o,&q.target]).await.map_err(err)?.into_iter().map(|r|json!({"id":r.get::<_,i64>(0),"title":r.get::<_,String>(1),"selected":r.get::<_,bool>(2)})).collect::<Vec<_>>();
    Ok(json!({"data":rows}))
}
pub(super) async fn listing(c:&impl GenericClient,o:i64,presets:bool,page:Option<u32>)->Result<Value>{
    let (query,count)=if presets{
        (format!("{PRESET} AND p.deleted_at IS NULL ORDER BY p.id DESC"),"SELECT count(*) FROM public.label_preset WHERE deleted_at IS NULL AND (user_id=$1 OR is_system)")
    }else{(format!("{SET} ORDER BY l.id DESC"),"SELECT count(*) FROM public.label_list WHERE user_id=$1 AND deleted_at IS NULL")};
    let rows=if let Some(p)=page{
        c.query(&format!("{query} LIMIT 15 OFFSET $2"),&[&o,&(i64::from(p.max(1)-1)*15)]).await.map_err(err)?
    }else{c.query(&query,&[&o]).await.map_err(err)?};
    let mut out=Vec::new();
    for r in rows{
        let v=crate::parse_json(r.get(0))?;
        out.push(if presets{layout(v)}else{hydrate(c,o,v).await?});
    }
    if let Some(p)=page{
        let total=c.query_one(count,&[&o]).await.map_err(err)?.get::<_,i64>(0);
        Ok(crate::catalog::pagination(out,p.max(1),15,total))
    }else{Ok(json!({"data":out}))}
}

fn shared_scope()->(String,String){
    let(_,from)=crate::labels::shared_scope(true);
    let tree=super::access_pg::TREE.replace("g.rights @> '[\"view\"]'::jsonb","g.rights @> '[\"view\",\"labels\"]'::jsonb");
    (tree,from)
}
pub(super) async fn shared_set_owner(c:&impl GenericClient,actor:i64,id:i64)->Result<i64>{
    let(tree,from)=shared_scope();
    Ok(c.query_opt(&format!("{tree} SELECT l.user_id {from} AND l.id=$2"),&[&actor,&id]).await.map_err(err)?.ok_or(ApiError::Forbidden)?.get(0))
}
pub(super) async fn shared_sets(c:&impl GenericClient,actor:i64,page:u32)->Result<Value>{
    let page=page.max(1);
    let(tree,from)=shared_scope();
    let total=c.query_one(&format!("{tree} SELECT count(*) {from}"),&[&actor]).await.map_err(err)?.get::<_,i64>(0);
    let data=c.query(&format!("{tree} SELECT l.id,l.title,u.name,p.title {from} ORDER BY l.id DESC LIMIT 50 OFFSET $2"),&[&actor,&(i64::from(page-1)*50)]).await.map_err(err)?.into_iter().map(|r|json!({"id":r.get::<_,i64>(0),"title":r.get::<_,String>(1),"owner_name":r.get::<_,String>(2),"preset_title":r.get::<_,String>(3)})).collect();
    Ok(crate::catalog::pagination(data,page,50,total))
}
pub(super) async fn print_job(c:&impl GenericClient,o:i64,id:i64)->Result<Value>{
    let set=set_base(c,o,id).await?;
    let p=set["label_preset_id"].as_i64().ok_or_else(||bad("options","Шаблон не указан"))?;
    if catalog_pg::label_conflicts(c,o,id).await?{return Err(bad("codes","Набор содержит конфликтующие штрихкоды. Устраните коллизии перед печатью."))}
    let options=preset(c,o,p,true).await?;
    let mut q=String::from("SELECT c.code,COALESCE(NULLIF(i.title_print,''),i.title) FROM public.item i JOIN public.label_list_m2m_item t ON t.item_id=i.id JOIN public.code c ON c.item_id=i.id WHERE t.label_list_id=$2 AND i.user_id=$1 AND i.deleted_at IS NULL");
    if set["print_all_codes"]!=true{q.push_str(" AND c.id=(SELECT id FROM public.code WHERE item_id=i.id ORDER BY sort,id LIMIT 1)")}
    q.push_str(" ORDER BY i.id,c.sort,c.id LIMIT 10001");
    let mut labels=Vec::new();
    for sql in [q,
        "SELECT c.code,COALESCE(NULLIF(s.title_print,''),s.title) FROM public.store s JOIN public.label_list_m2m_store t ON t.store_id=s.id JOIN public.code c ON c.id=(SELECT id FROM public.code WHERE store_id=s.id ORDER BY sort,id LIMIT 1) WHERE t.label_list_id=$2 AND s.user_id=$1 AND s.deleted_at IS NULL ORDER BY s.id LIMIT 10001".into(),
        "SELECT code,'' FROM public.code WHERE user_id=$1 AND label_list_id=$2 ORDER BY id LIMIT 10001".into()]{
        for r in c.query(&sql,&[&o,&id]).await.map_err(err)?{
            labels.push(json!({"code":r.get::<_,String>(0),"title":r.get::<_,String>(1)}));
            if labels.len()>10000{return Err(bad("options","Слишком много этикеток"))}
        }
    }
    Ok(json!({"labels":labels,"options":options}))
}
pub(super) async fn orphan_print_job(c:&impl GenericClient,o:i64,days:i64)->Result<Value>{
    if !(0..=36500).contains(&days){return Err(bad("options","Некорректный возраст кодов"))}
    let cond="user_id=$1 AND item_id IS NULL AND store_id IS NULL AND label_list_id IS NULL AND ($2::bigint=0 OR created_at<CURRENT_TIMESTAMP-($2*interval '1 day'))";
    let total=c.query_one(&format!("SELECT count(*) FROM public.code WHERE {cond}"),&[&o,&days]).await.map_err(err)?.get::<_,i64>(0);
    let labels=c.query(&format!("SELECT code FROM public.code WHERE {cond} ORDER BY id LIMIT 2000"),&[&o,&days]).await.map_err(err)?.into_iter().map(|r|json!({"code":r.get::<_,String>(0),"title":""})).collect::<Vec<_>>();
    Ok(json!({"total":total,"labels":labels,"options":{"cell_width":16,"cell_height":16,"cell_pad_top":3,"cell_pad_right":3,"cell_pad_bottom":3,"cell_pad_left":3,"barcode_size":10,"barcode_text_gap":0,"show_text":false}}))
}
pub(super) async fn print_audit(c:&impl GenericClient,o:i64,count:usize,agent:&str)->Result<()>{
    c.execute("INSERT INTO public.audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES($1,$1,'label.generate',$2::text::jsonb,'127.0.0.1',$3,CURRENT_TIMESTAMP)",&[&o,&json!({"count":count}).to_string(),&agent]).await.map_err(err)?;
    Ok(())
}
