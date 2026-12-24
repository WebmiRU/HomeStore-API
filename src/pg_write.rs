//! Native catalog mutations. The per-owner advisory lock serializes
//! structure changes while allowing independent stock transactions in parallel.
use super::{Result,catalog_pg,session};
use crate::{ApiError,writes,item_write::{number,text,fresh_code}};
use serde_json::{json,Value};
use tokio_postgres::{Client,Transaction,GenericClient,types::ToSql};
fn err(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL write SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));ApiError::Internal
}
fn bad(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
pub(super) async fn catalog_lock(tx:&Transaction<'_>,o:i64,exclusive:bool)->Result<()>{
    let sql=if exclusive{"SELECT pg_advisory_xact_lock(72019,hashtext($1::bigint::text))"}else{"SELECT pg_advisory_xact_lock_shared(72019,hashtext($1::bigint::text))"};
    tx.query_one(sql,&[&o]).await.map_err(err)?;Ok(())
}
pub(super) async fn begin<'a>(c:&'a mut Client,o:i64,token:Option<&str>)->Result<Transaction<'a>>{
    let tx=c.transaction().await.map_err(err)?;
    session::check_actor(&tx,o,token).await?;catalog_lock(&tx,o,true).await?;Ok(tx)
}
pub(super) async fn reference(c:&impl GenericClient,o:i64,t:&str,id:Option<i64>)->Result<()>{
    if !matches!(t,"item"|"store"|"category"|"warehouse"|"vendor"|"unit"|"property"|"property_group"|"dictionary"){return Err(ApiError::Internal)}
    if let Some(id)=id{
        if c.query_opt(&format!("SELECT id FROM public.{t} WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL"),&[&id,&o]).await.map_err(err)?.is_none(){return Err(bad(&format!("{t}_id"),"Invalid reference"))}
    }Ok(())
}
pub(super) async fn audit(c:&impl GenericClient,t:&str,o:i64,id:i64,action:&str,data:Value,agent:&str)->Result<()>{audit_as(c,t,o,o,id,action,data,agent).await}
pub(super) async fn audit_as(c:&impl GenericClient,t:&str,actor:i64,o:i64,id:i64,action:&str,mut data:Value,agent:&str)->Result<()>{
    if !matches!(t,"item"|"store"|"category"|"warehouse"|"vendor"|"unit"|"property"|"property_group"|"dictionary"|"dictionary_value"|"label_list"|"label_preset"|"access_grant"){return Err(ApiError::Internal)}
    data["entity_type"]=json!(t);data["entity_id"]=json!(id);
    c.execute(&format!("INSERT INTO public.audit_log(actor_id,owner_id,{t}_id,action,payload,client_ip,user_agent,created_at) VALUES($1,$2,$3,$4,$5::text::jsonb,'127.0.0.1',$6,CURRENT_TIMESTAMP)"),&[&actor,&o,&id,&format!("{t}.{action}"),&data.to_string(),&agent]).await.map_err(err)?;
    Ok(())
}
async fn snapshot(c:&impl GenericClient,t:&str,o:i64,id:i64)->Result<Value>{
    let columns=writes::fields(t).iter().map(|(k,_,_)|format!(",'{k}',{k}")).collect::<String>();
    let extra=match t{"category"=>",'parent_id',parent_id","vendor"=>",'logo_id',logo_id","store"=>",'title_print',title_print,'parent_id',parent_id,'warehouse_id',warehouse_id,'warehouse_root_id',warehouse_root_id","property"=>",'type',type,'group_id',group_id,'unit_id',unit_id,'dictionary_id',dictionary_id",_=>""};
    let row=c.query_opt(&format!("SELECT jsonb_build_object('id',id,'user_id',user_id,'created_at',created_at::text,'updated_at',updated_at::text,'deleted_at',deleted_at::text{columns}{extra})::text FROM public.{t} WHERE user_id=$1 AND id=$2"),&[&o,&id]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    crate::parse_json(row.get(0))
}
pub(super) async fn image_visible(c:&impl GenericClient,o:i64,id:i64)->Result<bool>{
    let sql=r#"SELECT EXISTS(SELECT 1 FROM public.image_upload WHERE user_id=$1 AND image_id=$2)
        OR EXISTS(SELECT 1 FROM public."user" WHERE id=$1 AND avatar_id=$2 AND deleted_at IS NULL)
        OR EXISTS(SELECT 1 FROM public.vendor WHERE user_id=$1 AND logo_id=$2 AND deleted_at IS NULL)"#;
    if c.query_one(sql,&[&o,&id]).await.map_err(err)?.get::<_,bool>(0){return Ok(true)}
    for k in ["item","store","category","warehouse"]{
        if c.query_one(&format!("SELECT EXISTS(SELECT 1 FROM public.image_m2m_{k} p JOIN public.{k} e ON e.id=p.{k}_id WHERE p.image_id=$2 AND e.user_id=$1 AND e.deleted_at IS NULL)"),&[&o,&id]).await.map_err(err)?.get::<_,bool>(0){return Ok(true)}
    }
    Ok(false)
}
pub(super) async fn attach(c:&Transaction<'_>,o:i64,k:&str,id:i64,img:i64,alt:Option<String>,agent:&str)->Result<bool>{attach_as(c,o,o,k,id,img,alt,agent).await}
pub(super) async fn attach_as(c:&Transaction<'_>,actor:i64,o:i64,k:&str,id:i64,img:i64,alt:Option<String>,agent:&str)->Result<bool>{
    if !matches!(k,"item"|"store"|"category"|"warehouse"){return Err(ApiError::Missing)}
    reference(c,o,k,Some(id)).await?;
    if !image_visible(c,actor,img).await?{return Err(bad("images","Изображение недоступно"))}
    if c.query_one(&format!("SELECT EXISTS(SELECT 1 FROM public.image_m2m_{k} WHERE {k}_id=$1 AND image_id=$2)"),&[&id,&img]).await.map_err(err)?.get::<_,bool>(0){return Ok(false)}
    c.execute(&format!("INSERT INTO public.image_m2m_{k}({k}_id,image_id,alt,weight,created_at,updated_at) VALUES($1,$2,$3,(SELECT COALESCE(max(weight),-1)+1 FROM public.image_m2m_{k} WHERE {k}_id=$1),CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)"),&[&id,&img,&alt]).await.map_err(err)?;
    super::media_pg::audit_as(c,actor,o,k,id,"image.attached",json!({"image_id":img}),agent).await?;Ok(true)
}
pub(super) async fn attach_input(c:&Transaction<'_>,o:i64,k:&str,id:i64,v:&Value,agent:&str)->Result<()>{attach_input_as(c,o,o,k,id,v,agent).await}
pub(super) async fn attach_input_as(c:&Transaction<'_>,actor:i64,o:i64,k:&str,id:i64,v:&Value,agent:&str)->Result<()>{
    if v.is_null(){return Ok(())}
    let rows=v.as_array().filter(|r|r.len()<=1000).ok_or_else(||bad("images","Некорректный список изображений"))?;
    let mut seen=std::collections::BTreeSet::new();
    for row in rows{
        let img=row["id"].as_i64().filter(|n|*n>0).ok_or_else(||bad("images","Некорректный ID изображения"))?;
        if seen.insert(img){attach_as(c,actor,o,k,id,img,crate::image_write::alt(&row["alt"])?,agent).await?;}
    }Ok(())
}
async fn bind_store(c:&Transaction<'_>,o:i64,id:i64,code:&str)->Result<()>{
    let code=code.trim();if !(8..=256).contains(&code.len()){return Err(bad("code","Invalid code length"))}
    let(a,b,d)=crate::candidates(code);
    let collision:bool=c.query_one("SELECT EXISTS(SELECT 1 FROM public.code x LEFT JOIN public.item i ON i.id=x.item_id LEFT JOIN public.store s ON s.id=x.store_id WHERE x.code IN($2,$3,$4) AND ((i.user_id=$1 AND i.deleted_at IS NULL) OR (s.user_id=$1 AND s.id<>$5 AND s.deleted_at IS NULL) OR (x.user_id=$1 AND x.item_id IS NOT NULL)))",&[&o,&a,&b,&d,&id]).await.map_err(err)?.get(0);
    if collision{return Err(bad("code","Код уже используется"))}
    let existing=c.query_opt("SELECT id FROM public.code WHERE store_id=$1 AND code IN($2,$3,$4) ORDER BY CASE WHEN code=$2 THEN 0 ELSE 1 END,id LIMIT 1 FOR UPDATE",&[&id,&a,&b,&d]).await.map_err(err)?;
    let keep:i64=if let Some(row)=existing{row.get(0)}else if let Some(row)=c.query_opt("SELECT id FROM public.code WHERE user_id=$1 AND code IN($2,$3,$4) AND item_id IS NULL AND store_id IS NULL ORDER BY CASE WHEN code=$2 THEN 0 ELSE 1 END,id DESC LIMIT 1 FOR UPDATE",&[&o,&a,&b,&d]).await.map_err(err)?{
        let cid:i64=row.get(0);
        c.execute("UPDATE public.code SET store_id=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2",&[&id,&cid]).await.map_err(err)?;cid
    }else{
        c.query_one("INSERT INTO public.code(code,user_id,store_id,sort,created_at,updated_at) VALUES($1,$2,$3,0,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&d,&o,&id]).await.map_err(err)?.get(0)
    };
    c.execute("UPDATE public.code SET store_id=NULL,updated_at=CURRENT_TIMESTAMP WHERE store_id=$1 AND id<>$2 AND label_list_id IS NOT NULL",&[&id,&keep]).await.map_err(err)?;
    c.execute("DELETE FROM public.code WHERE store_id=$1 AND id<>$2",&[&id,&keep]).await.map_err(err)?;
    Ok(())
}
pub(super) async fn save_store(c:&Transaction<'_>,o:i64,id:Option<i64>,body:&Value,before:&Value)->Result<i64>{
    let field=|k:&str|body.get(k).or_else(||before.get(k)).unwrap_or(&Value::Null);
    let title=text(field("title"),"title",true)?.ok_or(ApiError::Internal)?;
    let print=text(field("title_print"),"title_print",false)?;
    let parent=number(field("parent_id"),"parent_id",1)?;
    let warehouse=number(field("warehouse_id"),"warehouse_id",1)?;
    if parent.is_some()&&warehouse.is_some(){return Err(bad("parent_id","Выберите склад или родительское хранилище"))}
    reference(c,o,"store",parent).await?;reference(c,o,"warehouse",warehouse).await?;
    let mut descendants=Vec::new();
    if let Some(id)=id{
        let rows=c.query("WITH RECURSIVE tree(id) AS (SELECT $1::bigint UNION SELECT x.id FROM public.store x JOIN tree t ON t.id=x.parent_id) SELECT s.id,s.user_id FROM public.store s JOIN tree t ON t.id=s.id",&[&id]).await.map_err(err)?;
        for row in rows{if row.get::<_,Option<i64>>(1)!=Some(o){return Err(ApiError::Forbidden)}descendants.push(row.get::<_,i64>(0));}
        if parent.is_some_and(|p|descendants.contains(&p)){return Err(bad("parent_id","Цикл хранилищ"))}
    }
    let root=if let Some(p)=parent{c.query_one("SELECT COALESCE(warehouse_root_id,warehouse_id) FROM public.store WHERE id=$1",&[&p]).await.map_err(err)?.get(0)}else{warehouse};
    reference(c,o,"warehouse",root).await?;
    let next=if let Some(id)=id{
        c.execute("UPDATE public.store SET title=$1,title_print=$2,parent_id=$3,warehouse_id=$4,warehouse_root_id=$5,updated_at=CURRENT_TIMESTAMP WHERE id=$6 AND user_id=$7",&[&title,&print,&parent,&warehouse,&root,&id,&o]).await.map_err(err)?;
        c.execute("UPDATE public.store SET warehouse_root_id=$1 WHERE id=ANY($2) AND user_id=$3",&[&root,&descendants,&o]).await.map_err(err)?;id
    }else{
        c.query_one("INSERT INTO public.store(user_id,title,title_print,parent_id,warehouse_id,warehouse_root_id,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&title,&print,&parent,&warehouse,&root]).await.map_err(err)?.get(0)
    };
    if id.is_none()&&body.get("code").is_none_or(|v|v.is_null()||v.as_str().is_some_and(|s|s.trim().is_empty())){bind_store(c,o,next,&fresh_code()?).await?}
    else if let Some(v)=body.get("code"){
        if v.is_null()||v.as_str()==Some(""){
            c.execute("UPDATE public.code SET store_id=NULL,updated_at=CURRENT_TIMESTAMP WHERE store_id=$1 AND label_list_id IS NOT NULL",&[&next]).await.map_err(err)?;
            c.execute("DELETE FROM public.code WHERE store_id=$1",&[&next]).await.map_err(err)?;
        }else{bind_store(c,o,next,v.as_str().ok_or_else(||bad("code","Invalid code"))?).await?}
    }
    Ok(next)
}
async fn save_property(c:&Transaction<'_>,o:i64,id:Option<i64>,body:&Value,before:&Value,agent:&str)->Result<i64>{
    let field=|k:&str|body.get(k).or_else(||before.get(k)).unwrap_or(&Value::Null);
    let title=text(field("title"),"title",true)?.ok_or(ApiError::Internal)?;
    let kind=field("type").as_str().filter(|k|matches!(*k,"string"|"int"|"float"|"bool"|"dictionary")).ok_or_else(||bad("type","Invalid property type"))?;
    let group=number(field("group_id"),"group_id",1)?;let mut unit=number(field("unit_id"),"unit_id",1)?;let mut dictionary=number(field("dictionary_id"),"dictionary_id",1)?;
    if kind=="dictionary"{unit=None;if dictionary.is_none(){return Err(bad("dictionary_id","Выберите справочник"))}}else{dictionary=None}
    reference(c,o,"property_group",group).await?;reference(c,o,"unit",unit).await?;reference(c,o,"dictionary",dictionary).await?;
    if c.query_one("SELECT EXISTS(SELECT 1 FROM public.property WHERE user_id=$1 AND title=$2 AND id<>$3 AND deleted_at IS NULL)",&[&o,&title,&id.unwrap_or(0)]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("title","Такое свойство уже существует"))}
    if let Some(id)=id{
        if (before["type"]!=kind||before["unit_id"].as_i64()!=unit||before["dictionary_id"].as_i64()!=dictionary||body.get("conversion_values").is_some())&&c.query_one("SELECT EXISTS(SELECT 1 FROM public.item_partial_property WHERE property_id=$1)",&[&id]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("type","Свойство используется для частичного списания"))}
        if before["type"]!=kind || before["dictionary_id"].as_i64()!=dictionary || body.get("conversion_values").is_some(){
            if c.query_one("SELECT EXISTS(SELECT 1 FROM public.item_property ip JOIN public.item i ON i.id=ip.item_id WHERE ip.property_id=$1 AND i.user_id IS DISTINCT FROM $2)",&[&id,&o]).await.map_err(err)?.get::<_,bool>(0){return Err(ApiError::Forbidden)}
            let rows=catalog_pg::property_usage(c,o,id).await?;
            let dict=if let Some(d)=dictionary {
                c.query("SELECT id,title FROM public.dictionary_value WHERE dictionary_id=$1 AND deleted_at IS NULL",&[&d]).await.map_err(err)?.into_iter().map(|r|(r.get::<_,i64>(0),r.get::<_,String>(1))).collect()
            } else {Vec::new()};
            let plan=crate::properties::plan_conversion(&rows,kind,&dict,body.get("conversion_values"))?;
            let mut changes=Vec::new();
            for (row,value,did) in plan{
                let old=rows.iter().find(|r|r.id==row).ok_or(ApiError::Internal)?;
                if old.raw==value && old.dictionary_value_id==did {continue;}
                changes.push(json!({"old":old,"new_value":value,"new_dictionary_value_id":did}));
                c.execute("UPDATE public.item_property SET value=$1,dictionary_value_id=$2,updated_at=CURRENT_TIMESTAMP WHERE id=$3 AND property_id=$4",&[&value,&did,&row,&id]).await.map_err(err)?;
            }
            if !changes.is_empty(){audit(c,"property",o,id,"updated",json!({"converted_values":changes}),agent).await?;}
        }
        c.execute("UPDATE public.property SET title=$1,type=$2,group_id=$3,unit_id=$4,dictionary_id=$5,updated_at=CURRENT_TIMESTAMP WHERE id=$6 AND user_id=$7",&[&title,&kind,&group,&unit,&dictionary,&id,&o]).await.map_err(err)?;Ok(id)
    }else{
        Ok(c.query_one("INSERT INTO public.property(user_id,title,type,group_id,unit_id,dictionary_id,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&title,&kind,&group,&unit,&dictionary]).await.map_err(err)?.get(0))
    }
}
async fn save_simple(c:&Transaction<'_>,o:i64,t:&str,id:Option<i64>,body:&Value,before:&Value)->Result<i64>{
    let mut values=Vec::<Option<String>>::new();let mut names=Vec::new();
    for &(key,max,nullable) in writes::fields(t){
        let v=body.get(key).or_else(||before.get(key)).unwrap_or(&Value::Null);
        let value=if v.is_null()&&nullable{None}else{
            let s=v.as_str().ok_or_else(||bad(key,"Expected a string"))?.trim();
            if s.is_empty()&&!nullable{return Err(bad(key,"The field is required"))}
            if s.chars().count()>max{return Err(bad(key,"Value too long"))}
            if nullable&&s.is_empty(){None}else{Some(s.to_owned())}
        };
        names.push(key);values.push(value);
    }
    let parent=if t=="category"{
        let p=number(body.get("parent_id").unwrap_or(&before["parent_id"]),"parent_id",1)?;
        reference(c,o,"category",p).await?;
        if let(Some(id),Some(p))=(id,p){
            if c.query_one("WITH RECURSIVE tree(id) AS (SELECT $1::bigint UNION SELECT x.parent_id FROM public.category x JOIN tree t ON t.id=x.id WHERE x.user_id=$2 AND x.parent_id IS NOT NULL) SELECT EXISTS(SELECT 1 FROM tree WHERE id=$3)",&[&p,&o,&id]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("parent_id","Нельзя создать цикл категорий"))}
        }Some(p)
    }else{None};
    if t=="dictionary"&&id.is_some()&&body.get("values").is_some(){return Err(bad("values","Редактируйте значения отдельными запросами"))}
    let key=names[0];let old_id=id.unwrap_or(0);
    let duplicate=if let Some(p)=parent{
        c.query_one("SELECT EXISTS(SELECT 1 FROM public.category WHERE user_id=$1 AND title=$2 AND id<>$3 AND deleted_at IS NULL AND parent_id IS NOT DISTINCT FROM $4)",&[&o,&values[0],&old_id,&p]).await.map_err(err)?.get::<_,bool>(0)
    }else{c.query_one(&format!("SELECT EXISTS(SELECT 1 FROM public.{t} WHERE user_id=$1 AND {key}=$2 AND id<>$3 AND deleted_at IS NULL)"),&[&o,&values[0],&old_id]).await.map_err(err)?.get::<_,bool>(0)};
    if duplicate{return Err(bad(key,"Такое название уже существует"))}
    let mut args:Vec<&(dyn ToSql+Sync)>=values.iter().map(|v|v as &(dyn ToSql+Sync)).collect();
    if let Some(ref p)=parent{names.push("parent_id");args.push(p);}
    let n=args.len();args.push(&o);
    let next=if let Some(ref id)=id{
        args.push(id);let assign=names.iter().enumerate().map(|(i,k)|format!("{k}=${}",i+1)).collect::<Vec<_>>().join(",");
        let sql=format!("UPDATE public.{t} SET {assign},updated_at=CURRENT_TIMESTAMP WHERE user_id=${} AND id=${} AND deleted_at IS NULL",n+1,n+2);
        if c.execute(&sql,&args).await.map_err(err)?!=1{return Err(ApiError::Missing)}*id
    }else{
        let bind=(1..=n+1).map(|i|format!("${i}")).collect::<Vec<_>>().join(",");
        c.query_one(&format!("INSERT INTO public.{t}({},user_id,created_at,updated_at) VALUES({bind},CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",names.join(",")),&args).await.map_err(err)?.get(0)
    };
    Ok(next)
}
pub(super) async fn save(c:&Transaction<'_>,actor:i64,kind:&str,id:Option<i64>,body:Value,agent:&str)->Result<Value>{
    let t=writes::table(kind)?;body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    if matches!(t,"store"|"warehouse"){
        if let Some(id)=id{
            if super::access_pg::owner(c,actor,t,id).await?!=actor{return super::access_pg::rename(c,actor,t,id,&body,agent).await}
        }
    }
    let o=if t=="store"&&id.is_none(){super::access_pg::new_store_owner(c,actor,&body).await?}else{catalog_lock(c,actor,true).await?;actor};
    let before=if let Some(id)=id{let x=snapshot(c,t,o,id).await?;if !x["deleted_at"].is_null(){return Err(ApiError::Missing)}x}else{Value::Null};
    let next=match t{"store"=>save_store(c,o,id,&body,&before).await?,"property"=>save_property(c,o,id,&body,&before,agent).await?,_=>save_simple(c,o,t,id,&body,&before).await?};
    if let Some(v)=body.get("images"){attach_input_as(c,actor,o,t,next,v,agent).await?;}
    if let Some(v)=body.get("label_list_ids"){if t!="store"||id.is_some(){return Err(ApiError::Bad("Label list IDs require store creation"))}super::labels_pg::attach_created(c,actor,o,t,next,v).await?;}
    let after=snapshot(c,t,o,next).await?;
    audit_as(c,t,actor,o,next,if id.is_some(){"updated"}else{"created"},if id.is_some(){json!({"changes":writes::changes(&before,&after)})}else{json!({"snapshot":after})},agent).await?;
    if t=="dictionary"{if let Some(values)=body.get("values"){
        let rows=values.as_array().filter(|v|v.len()<=1000).ok_or_else(||bad("values","Invalid values"))?;
        for v in rows{dictionary_value(c,o,next,None,&json!({"title":v}),agent).await?;}
    }}
    let mut result=catalog_pg::records(c,o,kind).await?.into_iter().find(|x|x["id"].as_i64()==Some(next)).ok_or(ApiError::Internal)?;
    if actor!=o{super::access_pg::capabilities(c,actor,t,next,&mut result).await?;}
    Ok(json!({"data":result}))
}
pub(super) async fn create_series(c:&Transaction<'_>,actor:i64,body:Value,agent:&str)->Result<Value>{
    let (rows,preset,title)=crate::entities::series_plan(&body)?;
    let o=super::access_pg::new_store_owner(c,actor,&rows[0]).await?;
    let label=if let Some(p)=preset{
        if o!=actor{return Err(bad("label_preset_id","Список этикеток общей серии создаёт владелец хранилища"))}
        crate::entities::check_series_sheet(rows.len(),&super::labels_pg::preset(c,o,p,false).await?)?;
        Some(super::labels_pg::save_set(c,o,None,json!({"title":title,"label_preset_id":p}),agent).await?["data"]["id"].as_i64().ok_or(ApiError::Internal)?)
    }else{None};
    let mut ids=Vec::new();
    for row in rows{
        let id=save_store(c,o,None,&row,&Value::Null).await?;
        if let Some(v)=row.get("images"){attach_input_as(c,actor,o,"store",id,v,agent).await?;}
        if let Some(v)=row.get("label_list_ids"){super::labels_pg::attach_created(c,actor,o,"store",id,v).await?;}
        let after=snapshot(c,"store",o,id).await?;
        audit_as(c,"store",actor,o,id,"created",json!({"snapshot":after}),agent).await?;
        if let Some(l)=label{super::labels_pg::link(c,o,l,"store",id,true).await?;}
        ids.push(id);
    }
    Ok(json!({"data":{"store_ids":ids,"label_list_id":label}}))
}
async fn value_row(c:&impl GenericClient,o:i64,dict:i64,id:i64)->Result<Value>{
    let r=c.query_opt("SELECT jsonb_build_object('id',v.id,'dictionary_id',v.dictionary_id,'title',v.title,'created_at',v.created_at::text,'updated_at',v.updated_at::text)::text FROM public.dictionary_value v JOIN public.dictionary d ON d.id=v.dictionary_id WHERE d.user_id=$1 AND d.id=$2 AND v.id=$3 AND d.deleted_at IS NULL AND v.deleted_at IS NULL",&[&o,&dict,&id]).await.map_err(err)?.ok_or(ApiError::Missing)?;
    crate::parse_json(r.get(0))
}
pub(super) async fn dictionary_value(c:&Transaction<'_>,o:i64,dict:i64,id:Option<i64>,body:&Value,agent:&str)->Result<Value>{
    reference(c,o,"dictionary",Some(dict)).await?;
    let before=if let Some(id)=id{value_row(c,o,dict,id).await?}else{Value::Null};
    let title=text(body.get("title").unwrap_or(&before["title"]),"title",true)?.ok_or(ApiError::Internal)?;
    if c.query_one("SELECT EXISTS(SELECT 1 FROM public.dictionary_value WHERE dictionary_id=$1 AND title=$2 AND id<>$3 AND deleted_at IS NULL)",&[&dict,&title,&id.unwrap_or(0)]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("title","Такое значение уже существует"))}
    let next=if let Some(id)=id{c.execute("UPDATE public.dictionary_value SET title=$1,updated_at=CURRENT_TIMESTAMP WHERE dictionary_id=$2 AND id=$3",&[&title,&dict,&id]).await.map_err(err)?;id}
    else{c.query_one("INSERT INTO public.dictionary_value(dictionary_id,title,created_at,updated_at) VALUES($1,$2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&dict,&title]).await.map_err(err)?.get(0)};
    let after=value_row(c,o,dict,next).await?;
    audit(c,"dictionary_value",o,next,if id.is_some(){"updated"}else{"created"},if id.is_some(){json!({"changes":writes::changes(&before,&after)})}else{json!({"snapshot":after})},agent).await?;
    Ok(json!({"data":after}))
}
pub(super) async fn delete_value(c:&Transaction<'_>,o:i64,dict:i64,id:i64,agent:&str)->Result<()>{
    let before=value_row(c,o,dict,id).await?;
    c.execute("UPDATE public.dictionary_value SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND dictionary_id=$2",&[&id,&dict]).await.map_err(err)?;
    audit(c,"dictionary_value",o,id,"deleted",json!({"snapshot":before}),agent).await
}
pub(super) async fn delete(c:&Transaction<'_>,actor:i64,kind:&str,id:i64,agent:&str)->Result<()>{
    let t=writes::table(kind)?;
    let o=if matches!(t,"store"|"warehouse"){super::access_pg::delete_owner(c,actor,t,id).await?}else{catalog_lock(c,actor,true).await?;actor};
    let before=snapshot(c,t,o,id).await?;
    if !before["deleted_at"].is_null(){return Err(ApiError::Missing)}
    if t=="dictionary"{
        let rows=c.query("SELECT id FROM public.dictionary_value WHERE dictionary_id=$1 AND deleted_at IS NULL",&[&id]).await.map_err(err)?;
        for row in rows{delete_value(c,o,id,row.get(0),agent).await?;}
    }
    if t=="category"{
        let rows=c.query("WITH RECURSIVE tree(id) AS (SELECT $1::bigint UNION SELECT x.id FROM public.category x JOIN tree t ON t.id=x.parent_id WHERE x.user_id=$2 AND x.deleted_at IS NULL) SELECT id FROM tree",&[&id,&o]).await.map_err(err)?;
        for row in rows{
            let child:i64=row.get(0);let before=snapshot(c,t,o,child).await?;
            c.execute("UPDATE public.category SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND user_id=$2",&[&child,&o]).await.map_err(err)?;
            audit(c,t,o,child,"deleted",json!({"snapshot":before}),agent).await?;
        }return Ok(())
    }
    let guard=match t{
        "warehouse"=>Some(("SELECT EXISTS(SELECT 1 FROM public.store WHERE (warehouse_id=$1 OR warehouse_root_id=$1) AND deleted_at IS NULL)","Сначала переместите хранилища")),
        "store"=>Some(("SELECT EXISTS(SELECT 1 FROM public.store WHERE parent_id=$1 AND deleted_at IS NULL) OR EXISTS(SELECT 1 FROM public.item WHERE store_id=$1 AND deleted_at IS NULL)","Сначала переместите содержимое хранилища")),
        "property"=>Some(("SELECT EXISTS(SELECT 1 FROM public.item_partial_property WHERE property_id=$1)","Свойство используется для частичного списания")),_=>None
    };
    if let Some((sql,msg))=guard{if c.query_one(sql,&[&id]).await.map_err(err)?.get::<_,bool>(0){return Err(bad(t,msg))}}
    if c.execute(&format!("UPDATE public.{t} SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL"),&[&id,&o]).await.map_err(err)?!=1{return Err(ApiError::Missing)}
    let after=if matches!(t,"property"|"store"){before}else{snapshot(c,t,o,id).await?};
    audit_as(c,t,actor,o,id,"deleted",json!({"snapshot":after}),agent).await
}

