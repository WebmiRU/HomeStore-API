//! Native item CRUD, using shared type validation and norm transition planner.
use super::{Result,catalog_pg,native,write_pg};
use crate::{ApiError,item_write::{number,text,fresh_code},operations::{Setting,decimal,real,total,sub},properties,norms,writes};
use rust_decimal::Decimal;
use serde_json::{json,Value};
use std::collections::{BTreeMap,HashMap,HashSet};
use tokio_postgres::Transaction;
fn err(e:tokio_postgres::Error)->ApiError{
    eprintln!("PostgreSQL item SQLSTATE {}",e.code().map(|c|c.code()).unwrap_or("unknown"));ApiError::Internal
}
fn bad(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
pub(super) async fn codes(c:&Transaction<'_>,o:i64,id:i64,input:&Value,release:bool)->Result<()>{
    let list=if input.is_null(){Vec::new()}else{input.as_array().cloned().ok_or_else(||bad("codes","Expected an array"))?};
    if list.len()>100{return Err(bad("codes","Maximum 100 codes"))}
    let mut wanted=Vec::new();let mut seen=HashSet::new();
    for x in list{
        if x.is_null(){continue}
        let s=x.as_str().ok_or_else(||bad("codes","Expected a string"))?.trim();
        if s.is_empty(){continue}
        if !(8..=256).contains(&s.len()){return Err(bad("codes","Invalid code length"))}
        // UUID spellings refer to the same physical label. Preserve the
        // original spelling of an existing row, but do not count aliases twice.
        let key=crate::candidates(s).2;
        if seen.insert(key){wanted.push(s.to_owned())}
    }
    if wanted.is_empty()&&!release{wanted.push(fresh_code()?)}
    let old=c.query("SELECT id,code FROM public.code WHERE item_id=$1 ORDER BY sort,id FOR UPDATE",&[&id]).await.map_err(err)?.into_iter().map(|r|(r.get::<_,i64>(0),r.get::<_,String>(1))).collect::<Vec<_>>();
    let mut used=HashSet::new();
    for (sort,code) in wanted.iter().enumerate(){
        let sort=sort as i64;let(a,b,d)=crate::candidates(code);
        if c.query_one("SELECT EXISTS(SELECT 1 FROM public.code c JOIN public.store s ON s.id=c.store_id WHERE s.user_id=$1 AND s.deleted_at IS NULL AND c.code IN($2,$3,$4))",&[&o,&a,&b,&d]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("codes","Код уже привязан к хранилищу"))}
        if let Some((n,_))=old.iter().find(|(n,s)|crate::candidates(s).2==d&&!used.contains(n)){
            used.insert(*n);c.execute("UPDATE public.code SET sort=$1,updated_at=CURRENT_TIMESTAMP WHERE id=$2 AND item_id=$3",&[&sort,&n,&id]).await.map_err(err)?;
        }else if let Some(row)=c.query_opt("SELECT id FROM public.code WHERE user_id=$1 AND code IN($2,$3,$4) AND item_id IS NULL AND store_id IS NULL ORDER BY CASE WHEN code=$2 THEN 0 ELSE 1 END,id DESC LIMIT 1 FOR UPDATE",&[&o,&a,&b,&d]).await.map_err(err)?{
            let n:i64=row.get(0);c.execute("UPDATE public.code SET item_id=$1,sort=$2,updated_at=CURRENT_TIMESTAMP WHERE id=$3",&[&id,&sort,&n]).await.map_err(err)?;
        }else{
            c.execute("INSERT INTO public.code(code,item_id,user_id,sort,created_at,updated_at) VALUES($1,$2,$3,$4,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",&[&d,&id,&o,&sort]).await.map_err(err)?;
        }
    }
    for(n,_)in old{if !used.contains(&n){
        c.execute("UPDATE public.code SET item_id=NULL,sort=0,updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND item_id=$2 AND label_list_id IS NOT NULL",&[&n,&id]).await.map_err(err)?;
        c.execute("DELETE FROM public.code WHERE id=$1 AND item_id=$2",&[&n,&id]).await.map_err(err)?;
    }}
    Ok(())
}
async fn replace_properties(c:&Transaction<'_>,o:i64,id:i64,input:&Value)->Result<()>{
    write_properties(c,o,id,input,true).await
}
pub(super) async fn append_missing_properties(c:&Transaction<'_>,o:i64,id:i64,input:&Value)->Result<()>{
    write_properties(c,o,id,input,false).await
}
async fn write_properties(c:&Transaction<'_>,o:i64,id:i64,input:&Value,replace:bool)->Result<()>{
    let rows=input.as_array().filter(|r|r.len()<=1000).ok_or_else(||bad("properties","Invalid properties array"))?;
    let mut values=Vec::new();let mut seen=HashSet::new();let mut order=HashMap::<i64,i64>::new();
    for row in rows{
        let pid=row["property_id"].as_i64().filter(|n|*n>0).ok_or_else(||bad("properties","Invalid property id"))?;
        let p=c.query_opt("SELECT type,dictionary_id FROM public.property WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL",&[&pid,&o]).await.map_err(err)?.ok_or_else(||bad("properties","Property not found"))?;
        let kind:String=p.get(0);let dict:Option<i64>=p.get(1);
        let vals=row["values"].as_array().filter(|v|v.len()<=1000).ok_or_else(||bad("properties","Invalid property values"))?;
        for v in vals{
            if v.is_null(){continue}
            let(raw,did,key)=if kind=="dictionary"{
                if v["dictionary_value_id"].is_null(){continue}
                let did=v["dictionary_value_id"].as_i64().ok_or_else(||bad("properties","Invalid dictionary value"))?;
                if !c.query_one("SELECT EXISTS(SELECT 1 FROM public.dictionary_value v JOIN public.dictionary d ON d.id=v.dictionary_id WHERE v.id=$1 AND d.id=$2 AND d.user_id=$3 AND d.deleted_at IS NULL AND v.deleted_at IS NULL)",&[&did,&dict,&o]).await.map_err(err)?.get::<_,bool>(0){return Err(bad("properties","Dictionary value belongs to another dictionary"))}
                (None,Some(did),format!("d{did}"))
            }else{
                if v["value"].is_null(){continue}
                let raw=v["value"].as_str().ok_or_else(||bad("properties","Invalid property value"))?;
                if raw.trim().is_empty(){continue}
                if raw.chars().count()>1000{return Err(bad("properties","Value too long"))}
                let key=properties::typed(&kind,raw).ok_or_else(||bad("properties","Invalid typed value"))?;
                (Some(raw.to_owned()),None,format!("v{key}"))
            };
            if !seen.insert((pid,key)){continue}
            let sort=order.entry(pid).or_default();values.push((pid,raw,did,*sort));*sort+=1;
        }
    }
    if replace{c.execute("DELETE FROM public.item_property WHERE item_id=$1",&[&id]).await.map_err(err)?;}
    for(pid,raw,did,sort)in values{
        c.execute("INSERT INTO public.item_property(item_id,property_id,value,dictionary_value_id,sort,created_at,updated_at) VALUES($1,$2,$3,$4,$5,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",&[&id,&pid,&raw,&did,&sort]).await.map_err(err)?;
    }Ok(())
}
async fn replace_partial(c:&Transaction<'_>,id:i64,input:&Value)->Result<()>{
    let rows=input.as_array().filter(|r|r.len()<=100).ok_or_else(||bad("partial_properties","Некорректные настройки списания"))?;
    let mut seen=HashSet::new();
    c.execute("DELETE FROM public.item_partial_property WHERE item_id=$1",&[&id]).await.map_err(err)?;
    for(i,p)in rows.iter().enumerate(){
        let pid=p["property_id"].as_i64().filter(|v|*v>0).ok_or_else(||bad("partial_properties","Некорректное свойство"))?;
        if !seen.insert(pid){return Err(bad("partial_properties","Свойство указано дважды"))}
        let step=if p["step"].is_null(){Decimal::ONE}else{decimal(&p["step"])?};
        if step<=Decimal::ZERO{return Err(bad("partial_properties","Шаг должен быть положительным"))}
        let full=if p["is_full_reason"].is_null(){true}else{p["is_full_reason"].as_bool().ok_or_else(||bad("partial_properties","Некорректный признак опустошения"))?};
        let sort=if p["sort"].is_null(){i as i64}else{p["sort"].as_i64().ok_or_else(||bad("partial_properties","Некорректный порядок"))?};
        c.execute("INSERT INTO public.item_partial_property(item_id,property_id,step,is_full_reason,sort,created_at,updated_at) VALUES($1,$2,$3,$4,$5,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",&[&id,&pid,&real(step)?,&full,&sort]).await.map_err(err)?;
    }
    c.execute("DELETE FROM public.item_partial_remaining r WHERE item_id=$1 AND NOT EXISTS(SELECT 1 FROM public.item_partial_property s WHERE s.item_id=$1 AND s.property_id=r.property_id)",&[&id]).await.map_err(err)?;Ok(())
}
async fn apply_norms(c:&Transaction<'_>,o:i64,id:i64,q:i64,old:&[Setting],body:&Value)->Result<(i64,Vec<Setting>)>{
    if let Some(v)=body.get("partial_properties"){if !v.is_null(){replace_partial(c,id,v).await?;}}
    let mut next=native::load_settings(c,o,id,false).await?;
    if next.is_empty(){
        if body.get("partial_norms").is_some()||body.get("partial_actual").is_some(){return Err(bad("partial_properties","Расход частями не настроен"))}
        return Ok((q,next))
    }
    let(n,r)=norms::transition(q,old,&next,body)?;
    for s in &mut next{s.remaining=r[&s.pid];}
    native::persist_parts(c,o,id,n,r).await?;Ok((n,next))
}
pub(super) async fn movement(c:&Transaction<'_>,actor:i64,o:i64,id:i64,title:&str,before:i64,after:i64,comment:&str)->Result<()>{
    if before==after{return Ok(())}
    let(dir,delta)=if after>before{("replenish",after-before)}else{("writeoff",before-after)};
    let op:i64=c.query_one("INSERT INTO public.stock_operation(user_id,direction,comment,created_at,updated_at) VALUES($1,$2,$3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&actor,&dir,&comment]).await.map_err(err)?.get(0);
    c.execute("INSERT INTO public.stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",&[&op,&id,&o,&title,&delta,&before,&after]).await.map_err(err)?;
    Ok(())
}
async fn norm_journal(c:&Transaction<'_>,actor:i64,o:i64,id:i64,title:&str,old_q:i64,new_q:i64,old:&[Setting],next:&[Setting],initial:bool,agent:&str)->Result<()>{
    let mut replenish=Vec::new();let mut writeoff=Vec::new();
    for x in next{
        let b=if initial{Decimal::ZERO}else if let Some(p)=old.iter().find(|p|p.pid==x.pid){total(old_q,p)?}else{continue};
        let a=total(new_q,x)?;if a==b{continue}
        let row=native::Entry{id,title:title.into(),code:String::new(),before:old_q,after:new_q,quantity:0,released:None,part:Some((x.pid,x.title.clone(),real(sub(a,b)?.abs())?,real(b)?,real(a)?)),source:None};
        if a>b{replenish.push(row)}else{writeoff.push(row)}
    }
    let comment=if initial{"Заведение карточки"}else{"Изменение нормы"};
    for(dir,rows)in [("replenish",replenish),("writeoff",writeoff)]{
        if !rows.is_empty(){native::record_as(c,actor,o,dir,Some(comment),None,rows,agent).await?;}
    }Ok(())
}
async fn conflicts(c:&Transaction<'_>,o:i64,id:i64)->Result<Value>{
    let rows=c.query("SELECT DISTINCT c.code,i.id,i.title FROM public.code c JOIN public.item i ON i.id=c.item_id WHERE i.user_id=$1 AND i.deleted_at IS NULL AND i.id<>$2 AND c.code IN(SELECT code FROM public.code WHERE item_id=$2) ORDER BY c.code,i.id",&[&o,&id]).await.map_err(err)?;
    let mut result=BTreeMap::<String,Vec<Value>>::new();
    for r in rows{result.entry(r.get(0)).or_default().push(json!({"id":r.get::<_,i64>(1),"title":r.get::<_,String>(2)}));}
    Ok(if result.is_empty(){json!([])}else{json!(result)})
}
pub(super) async fn save(c:&Transaction<'_>,actor:i64,id:Option<i64>,body:Value,agent:&str)->Result<Value>{
    let o=if let Some(id)=id{
        if super::access_pg::owner(c,actor,"item",id).await?!=actor{
            if !crate::access::catalog_update(&body){return super::access_pg::rename(c,actor,"item",id,&body,agent).await}
            super::access_pg::catalog_update_owner(c,actor,id,&body).await?
        }else{write_pg::catalog_lock(c,actor,true).await?;actor}
    }else{
        let o=super::access_pg::new_item_owner(c,actor,&body).await?;
        if actor!=o{
            let store=number(&body["store_id"],"store_id",1)?.ok_or(ApiError::Forbidden)?;
            match super::access_pg::authorize(c,actor,"store",store,"catalog").await{Ok(_)=>{},Err(ApiError::Forbidden)=>crate::access::shared_item_fields(&body)?,Err(e)=>return Err(e)}
        }
        o
    };
    let map=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    let before=if let Some(id)=id{catalog_pg::payload(c,o,"item",id).await?}else{Value::Null};
    if let Some(expected)=map.get("expected_stock"){
        if actor!=o{return Err(ApiError::Forbidden)}
        let id=id.ok_or(ApiError::Bad("Stock expectation requires an existing item"))?;
        let codes=c.query("SELECT code FROM public.code WHERE item_id=$1 ORDER BY sort,id",&[&id]).await.map_err(err)?.into_iter().map(|r|r.get::<_,String>(0)).collect::<Vec<_>>();
        crate::item_write::check_expected_stock(expected,&before,&codes)?;
    }
    let old=if let Some(id)=id{native::settings(c,o,id).await?}else{Vec::new()};
    if before["partial_writeoff"]==true&&old.is_empty(){return Err(bad("partial_properties","Некорректные старые настройки"))}
    let old_coded=before["release_code_on_writeoff"]==true;
    let release=if let Some(v)=map.get("release_code_on_writeoff"){
        match v{Value::Bool(b)=>*b,_ if v==&json!(0)||v==&json!("0")=>false,_ if v==&json!(1)||v==&json!("1")=>true,_=>return Err(bad("release_code_on_writeoff","Invalid boolean"))}
    }else{old_coded};
    let field=|k:&str|map.get(k).or_else(||before.get(k)).unwrap_or(&Value::Null);
    let title=text(field("title"),"title",true)?.ok_or(ApiError::Internal)?;
    let print=text(field("title_print"),"title_print",false)?;
    let store=number(field("store_id"),"store_id",1)?;let category=number(field("category_id"),"category_id",1)?;let vendor=number(field("vendor_id"),"vendor_id",1)?;
    let mut quantity=number(field("quantity"),"quantity",0)?;let old_qty=before["quantity"].as_i64().unwrap_or(1);
    if !old.is_empty()&&quantity.unwrap_or(1)!=old_qty{return Err(bad("quantity","Изменяйте частичный остаток складской операцией"))}
    if old_coded||release{quantity=before["quantity"].as_i64();}
    for(t,k,v)in [("store","store_id",store),("category","category_id",category),("vendor","vendor_id",vendor)]{
        if id.is_none()||before[k].as_i64()!=v{write_pg::reference(c,o,t,v).await?;}
    }
    let item_id=if let Some(id)=id{
        if c.execute("UPDATE public.item SET title=$1,title_print=$2,store_id=$3,category_id=$4,vendor_id=$5,quantity=$6,updated_at=CURRENT_TIMESTAMP WHERE id=$7 AND user_id=$8 AND deleted_at IS NULL",&[&title,&print,&store,&category,&vendor,&quantity,&id,&o]).await.map_err(err)?!=1{return Err(ApiError::Missing)}id
    }else{
        c.query_one("INSERT INTO public.item(user_id,title,title_print,store_id,category_id,vendor_id,quantity,release_code_on_writeoff,partial_writeoff,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,false,false,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id",&[&o,&title,&print,&store,&category,&vendor,&quantity]).await.map_err(err)?.get(0)
    };
    if let Some(v)=map.get("codes"){codes(c,o,item_id,v,release).await?}
    else if let Some(v)=map.get("code"){codes(c,o,item_id,&json!([v]),release).await?}
    else if id.is_none(){codes(c,o,item_id,&Value::Null,release).await?}
    if let Some(v)=map.get("properties"){if !v.is_null(){replace_properties(c,o,item_id,v).await?;}}
    let base=if old.is_empty(){quantity.unwrap_or(1)}else{old_qty};
    let(next_q,next)=apply_norms(c,o,item_id,base,&old,&body).await?;
    if release&&!next.is_empty(){return Err(bad("partial_properties","Индивидуальные коды несовместимы с частичным списанием"))}
    if release{quantity=Some(c.query_one("SELECT count(*) FROM public.code WHERE item_id=$1",&[&item_id]).await.map_err(err)?.get(0));}
    else if !next.is_empty(){quantity=Some(next_q);}
    c.execute("UPDATE public.item SET quantity=$1,release_code_on_writeoff=$2,partial_writeoff=$3 WHERE id=$4 AND user_id=$5",&[&quantity,&release,&!next.is_empty(),&item_id,&o]).await.map_err(err)?;
    if let Some(v)=map.get("images"){write_pg::attach_input_as(c,actor,o,"item",item_id,v,agent).await?;}
    if let Some(v)=map.get("copy_files_from"){
        if id.is_some(){return Err(ApiError::Bad("File copy requires item creation"))}
        let source=v.as_i64().filter(|n|*n>0).ok_or(ApiError::Bad("Invalid source item"))?;
        super::access_pg::authorize(c,actor,"item",source,"view").await?;
        c.execute("INSERT INTO public.item_file(item_id,path,sha256,mime,original_name,size,description) SELECT $1,path,sha256,mime,original_name,size,description FROM public.item_file WHERE item_id=$2",&[&item_id,&source]).await.map_err(err)?;
    }
    if let Some(v)=map.get("label_list_ids"){if id.is_some(){return Err(ApiError::Bad("Label list IDs require item creation"))}super::labels_pg::attach_created(c,actor,o,"item",item_id,v).await?;}
    let after=catalog_pg::payload(c,o,"item",item_id).await?;
    let data=if id.is_some(){
        let mut changes=writes::changes(&before,&after);
        if map.contains_key("properties"){changes["properties_changed"]=json!(true)}
        if map.contains_key("partial_properties"){changes["partial_settings_changed"]=json!(true)}
        if map.contains_key("partial_norms"){changes["partial_norms"]=body["partial_norms"].clone()}
        if map.contains_key("codes")||map.contains_key("code"){changes["codes_changed"]=json!(true)}
        json!({"changes":changes})
    }else{json!({"snapshot":after})};
    write_pg::audit_as(c,"item",actor,o,item_id,if id.is_some(){"updated"}else{"created"},data,agent).await?;
    if old.is_empty()&&next.is_empty(){
        if id.is_some(){movement(c,actor,o,item_id,&title,old_qty,quantity.unwrap_or(1),"Изменение количества").await?}
        else if let Some(n)=quantity{movement(c,actor,o,item_id,&title,0,n,"Заведение карточки").await?}
    }else if id.is_none()&&!next.is_empty(){
        norm_journal(c,actor,o,item_id,&title,0,quantity.unwrap_or(1),&old,&next,true,agent).await?;
    }else if !old.is_empty()&&!next.is_empty()&&map.contains_key("partial_norms"){
        norm_journal(c,actor,o,item_id,&title,old_qty,quantity.unwrap_or(1),&old,&next,false,agent).await?;
    }
    let mut result=catalog_pg::item_detail(c,actor,item_id).await?;
    if actor==o{result["data"]["conflicts"]=conflicts(c,o,item_id).await?;}
    Ok(result)
}
pub(super) async fn delete(c:&Transaction<'_>,actor:i64,id:i64,agent:&str)->Result<()>{
    let o=super::access_pg::delete_owner(c,actor,"item",id).await?;
    let before=catalog_pg::payload(c,o,"item",id).await?;
    if c.execute("UPDATE public.item SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL",&[&id,&o]).await.map_err(err)?!=1{return Err(ApiError::Missing)}
    write_pg::audit_as(c,"item",actor,o,id,"deleted",json!({"snapshot":before}),agent).await
}

pub(super) async fn place(c:&Transaction<'_>,actor:i64,body:Value,agent:&str)->Result<Value>{
    let (dest,rows)=crate::item_write::placement_input(&body)?;
    let owner=super::access_pg::owner(c,actor,"store",dest).await?;
    write_pg::catalog_lock(c,owner,true).await?;
    if super::access_pg::authorize(c,actor,"store",dest,"move").await?!=owner{return Err(ApiError::Forbidden)}
    let mut planned=Vec::new();
    for row in rows{
        if super::access_pg::authorize(c,actor,"item",row.id,"move").await?!=owner{return Err(ApiError::Forbidden)}
        c.query_opt("SELECT id FROM public.item WHERE id=$1 AND user_id=$2 AND deleted_at IS NULL FOR UPDATE",&[&row.id,&owner]).await.map_err(err)?.ok_or(ApiError::Missing)?;
        let before=catalog_pg::payload(c,owner,"item",row.id).await?;
        if row.quantity.is_some() && c.query_one("SELECT EXISTS(SELECT 1 FROM public.item_partial_property WHERE item_id=$1)",&[&row.id]).await.map_err(err)?.get::<_,bool>(0){
            return Err(bad("quantity","Количество расходуемого предмета нельзя изменить размещением"));
        }
        let quantity=crate::item_write::placement_quantity(&row,&before)?;
        if row.quantity.is_some(){
            super::access_pg::authorize(c,actor,"item",row.id,"correct").await?;
            super::access_pg::authorize(c,actor,"store",dest,"correct").await?;
        }
        planned.push((row.id,before,quantity));
    }
    let mut result=Vec::new();
    for (id,before,quantity) in planned{
        if before["store_id"].as_i64()!=Some(dest)||before["quantity"].as_i64()!=quantity{
            if c.execute("UPDATE public.item SET store_id=$1,quantity=$2,updated_at=CURRENT_TIMESTAMP WHERE id=$3 AND user_id=$4 AND deleted_at IS NULL",&[&dest,&quantity,&id,&owner]).await.map_err(err)?!=1{return Err(ApiError::Missing)}
            let after=catalog_pg::payload(c,owner,"item",id).await?;
            write_pg::audit_as(c,"item",actor,owner,id,"updated",json!({"changes":writes::changes(&before,&after),"placement":true}),agent).await?;
            if let (Some(b),Some(a))=(before["quantity"].as_i64(),quantity){
                movement(c,actor,owner,id,before["title"].as_str().ok_or(ApiError::Internal)?,b,a,"Размещение в хранилище: установка количества").await?;
            }
        }
        result.push(json!({"item_id":id,"store_id":dest,"quantity":quantity}));
    }
    Ok(json!({"data":result}))
}
