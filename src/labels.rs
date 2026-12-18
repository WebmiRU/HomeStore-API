//! Label preset and set CRUD; system presets are immutable.
use super::{App,ApiError,ApiResult,auth::{self,Scoped},catalog,item_detail,item_write,parse_json,writes};
use axum::{extract::{Path,Query},http::{HeaderMap,StatusCode},routing::{get,post},Json,Router};
use rusqlite::{params,Connection,OptionalExtension,types::Value as Sql};
use serde::Deserialize;
use serde_json::{json,Value};
pub(crate) const NUM:&[(&str,f64)]=&[("page_width",1.0),("page_height",1.0),("page_margin_top",0.0),("page_margin_right",0.0),("page_margin_bottom",0.0),("page_margin_left",0.0),("cell_width",1.0),("cell_height",1.0),("cell_pad_top",0.0),("cell_pad_right",0.0),("cell_pad_bottom",0.0),("cell_pad_left",0.0),("barcode_text_gap",0.0),("barcode_size",1.0),("font_size_min",1.0),("font_size_max",1.0),("font_size_step",0.1),("line_height_factor",0.5)];
fn invalid(k:&str,s:&str)->ApiError{ApiError::Validation(k.into(),s.into())}
pub(crate) fn boolean(v:&Value,k:&str)->Result<bool,ApiError>{
    match v{Value::Bool(b)=>Ok(*b),_ if v==&json!(0)||v==&json!("0")=>Ok(false),_ if v==&json!(1)||v==&json!("1")=>Ok(true),_=>Err(invalid(k,"Ожидается логическое значение"))}
}
pub(crate) fn num(v:&Value,k:&str,min:f64)->Result<f64,ApiError>{
    v.as_f64().or_else(||v.as_str()?.parse().ok()).filter(|n|n.is_finite()&&*n>=min&&*n<=100000.0).ok_or_else(||invalid(k,"Некорректное число"))
}
fn preset_query()->String{
    let extra=NUM.iter().map(|(n,_)|format!(",'{n}',p.{n}")).collect::<String>();
    format!("SELECT json_object('id',p.id,'title',p.title,'user_id',p.user_id,'is_system',json(CASE WHEN p.is_system THEN 'true' ELSE 'false' END),'show_text',json(CASE WHEN p.show_text THEN 'true' ELSE 'false' END),'show_borders',json(CASE WHEN p.show_borders THEN 'true' ELSE 'false' END),'barcode_position',p.barcode_position,'font_id',p.font_id,'font',CASE WHEN f.id IS NOT NULL THEN json_object('id',f.id,'name',f.name,'key',f.key) END,'user',CASE WHEN u.id IS NOT NULL THEN json_object('id',u.id,'name',u.name,'email',u.email) END,'created_at',CAST(p.created_at AS TEXT),'updated_at',CAST(p.updated_at AS TEXT),'deleted',json(CASE WHEN p.deleted_at IS NULL THEN 'false' ELSE 'true' END){extra}) FROM label_preset p LEFT JOIN font f ON f.id=p.font_id LEFT JOIN \"user\" u ON u.id=p.user_id AND u.deleted_at IS NULL WHERE (p.user_id=?1 OR p.is_system=1)")
}
pub(crate) fn layout(mut v:Value)->Value{
    // Invalid imported presets remain visible and editable but cannot be used
    // to generate blank labels until corrected.
    let(cols,rows)=crate::label_pdf::checked_grid(&v).unwrap_or((0,0));
    v["columns"]=json!(cols);v["rows"]=json!(rows);v["labels_per_sheet"]=json!(cols*rows);v
}
pub(crate) fn preset(c:&Connection,o:i64,id:i64,deleted:bool)->ApiResult{
    let q=format!("{} AND p.id=?2{}",preset_query(),if deleted{""}else{" AND p.deleted_at IS NULL"});
    c.query_row(&q,params![o,id],|r|r.get::<_,String>(0)).optional()?.map(parse_json).transpose()?.map(layout).ok_or(ApiError::Missing)
}
fn save_preset(c:&Connection,o:i64,id:Option<i64>,body:Value,agent:&str)->ApiResult{
    let m=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    let before=if let Some(id)=id{let x=preset(c,o,id,false)?;if x["is_system"]==true{return Err(ApiError::Forbidden)}x}else{Value::Null};
    let get=|k:&str|m.get(k).or_else(||before.get(k)).unwrap_or(&Value::Null);
    let title=item_write::text(get("title"),"title",true)?.ok_or(ApiError::Internal)?;
    if c.query_row("SELECT EXISTS(SELECT 1 FROM label_preset WHERE title=?1 AND id<>?2 AND deleted_at IS NULL AND (user_id=?3 OR is_system=1))",params![title,id.unwrap_or(0),o],|r|r.get::<_,bool>(0))?{return Err(invalid("title","Название уже используется"))}
    let position=get("barcode_position").as_str().filter(|s|matches!(*s,"left"|"right"|"top"|"bottom")).ok_or_else(||invalid("barcode_position","Некорректное положение кода"))?;
    let show=if get("show_text").is_null(){true}else{boolean(get("show_text"),"show_text")?};
    let borders=if get("show_borders").is_null(){true}else{boolean(get("show_borders"),"show_borders")?};
    let font=item_write::number(get("font_id"),"font_id",1)?;
    if let Some(fid)=font{if !c.query_row("SELECT EXISTS(SELECT 1 FROM font WHERE id=?1)",[fid],|r|r.get::<_,bool>(0))?{return Err(invalid("font_id","Шрифт не найден"))}}
    let mut keys=vec!["title","barcode_position","show_text","show_borders","font_id"];
    let mut args=vec![Sql::Text(title),Sql::Text(position.into()),Sql::Integer(i64::from(show)),Sql::Integer(i64::from(borders)),font.map(Sql::Integer).unwrap_or(Sql::Null)];
    for &(k,min)in NUM{keys.push(k);args.push(Sql::Real(num(get(k),k,min)?));}
    let mut candidate=json!({"barcode_position":position,"show_text":show,"show_borders":borders});
    for &(k,min)in NUM{candidate[k]=json!(num(get(k),k,min)?);}
    crate::label_pdf::checked_grid(&candidate)?;
    let n=args.len();
    let next=if let Some(id)=id{
        let assigns=keys.iter().enumerate().map(|(i,k)|format!("{k}=?{}",i+1)).collect::<Vec<_>>().join(",");
        args.push(Sql::Integer(id));args.push(Sql::Integer(o));
        if c.execute(&format!("UPDATE label_preset SET {assigns},updated_at=CURRENT_TIMESTAMP WHERE id=?{} AND user_id=?{} AND is_system=0 AND deleted_at IS NULL",n+1,n+2),rusqlite::params_from_iter(args))?!=1{return Err(ApiError::Missing)}id
    }else{
        let placeholders=(1..=n+1).map(|i|format!("?{i}")).collect::<Vec<_>>().join(",");
        args.push(Sql::Integer(o));c.execute(&format!("INSERT INTO label_preset({},user_id,is_system,created_at,updated_at) VALUES({placeholders},0,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",keys.join(",")),rusqlite::params_from_iter(args))?;c.last_insert_rowid()
    };
    let after=preset(c,o,next,false)?;
    writes::audit(c,"label_preset",o,next,if id.is_some(){"updated"}else{"created"},if id.is_some(){json!({"changes":writes::changes(&before,&after)})}else{json!({"snapshot":after})},agent)?;
    Ok(json!({"data":after}))
}
fn remove_preset(c:&Connection,o:i64,id:i64,agent:&str)->ApiResult{
    let p=preset(c,o,id,false)?;if p["is_system"]==true{return Err(ApiError::Forbidden)}
    c.execute("UPDATE label_preset SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND user_id=?2",params![id,o])?;
    writes::audit(c,"label_preset",o,id,"deleted",json!({"snapshot":p}),agent)?;Ok(Value::Null)
}
const SET:&str=r#"SELECT json_object('id',l.id,'title',l.title,'user_id',l.user_id,'user',json_object('id',u.id,'name',u.name,'email',u.email),'label_preset_id',l.label_preset_id,'print_all_codes',json(CASE WHEN l.print_all_codes THEN 'true' ELSE 'false' END),'created_at',CAST(l.created_at AS TEXT),'updated_at',CAST(l.updated_at AS TEXT),'codes_count',(SELECT count(*) FROM code c WHERE c.user_id=?1 AND c.label_list_id=l.id)) FROM label_list l JOIN "user" u ON u.id=l.user_id WHERE l.user_id=?1 AND l.deleted_at IS NULL"#;
pub(crate) fn set_base(c:&Connection,o:i64,id:i64)->ApiResult{
    c.query_row(&format!("{SET} AND l.id=?2"),params![o,id],|r|r.get::<_,String>(0)).optional()?.map(parse_json).transpose()?.ok_or(ApiError::Missing)
}
fn linked(c:&Connection,o:i64,id:i64,k:&str)->Result<Vec<i64>,ApiError>{
    if !matches!(k,"item"|"store"){return Err(ApiError::Bad("Invalid label entity"))}
    let mut stmt=c.prepare(&format!("SELECT DISTINCT e.id FROM label_list_m2m_{k} p JOIN {k} e ON e.id=p.{k}_id WHERE p.label_list_id=?1 AND e.user_id=?2 AND e.deleted_at IS NULL ORDER BY e.id"))?;
    let rows=stmt.query_map(params![id,o],|r|r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

 // Keep the printable rows and the list summary on exactly the same selection.
 // Only the two supported SQL dialects are interpolated here.
pub(crate) fn print_queries(pg:bool,all:bool)->[String;3]{
    let(ns,o,id)=if pg{("public.","$1","$2")}else{("","?1","?2")};
    let mut items=format!("SELECT c.code,COALESCE(NULLIF(i.title_print,''),i.title) FROM {ns}item i JOIN {ns}label_list_m2m_item t ON t.item_id=i.id JOIN {ns}code c ON c.item_id=i.id WHERE t.label_list_id={id} AND i.user_id={o} AND i.deleted_at IS NULL");
    if !all{items.push_str(&format!(" AND c.id=(SELECT id FROM {ns}code WHERE item_id=i.id ORDER BY sort,id LIMIT 1)"));}
    items.push_str(" ORDER BY i.id,c.sort,c.id");
    [items,format!("SELECT c.code,COALESCE(NULLIF(s.title_print,''),s.title) FROM {ns}store s JOIN {ns}label_list_m2m_store t ON t.store_id=s.id JOIN {ns}code c ON c.id=(SELECT id FROM {ns}code WHERE store_id=s.id ORDER BY sort,id LIMIT 1) WHERE t.label_list_id={id} AND s.user_id={o} AND s.deleted_at IS NULL ORDER BY s.id"),
        format!("SELECT code,'' FROM {ns}code WHERE user_id={o} AND label_list_id={id} ORDER BY id")]
}
pub(crate) fn sheet_stats(count:i64,capacity:Option<i64>)->Value{
    let Some(cap)=capacity.filter(|n|*n>0)else{return Value::Null};
    let full=count/cap;
    let rest=count%cap;
    let sheets=full+i64::from(rest!=0);
    let last=if count>0&&rest==0{cap}else{rest};
    json!({"labels_count":count,"labels_per_sheet":cap,"full_sheets":full,"total_sheets":sheets,
        "last_sheet_labels":last,"free_slots":cap-last})
}
fn set_sheet_stats(c:&Connection,o:i64,id:i64,v:&Value)->ApiResult{
    let capacity=v["label_preset"]["labels_per_sheet"].as_i64().filter(|n|*n>0);
    if capacity.is_none(){return Ok(Value::Null)}
    let mut count=0i64;
    for q in print_queries(false,v["print_all_codes"]==true){
        count+=c.query_row(&format!("SELECT count(*) FROM ({q}) AS printable"),params![o,id],|r|r.get::<_,i64>(0))?;
    }
    Ok(sheet_stats(count,capacity))
}
#[cfg(test)]
mod sheet_stats_tests{
    use super::*;
    #[test]fn sheet_fill_counts_the_same_printable_rows_as_pdf(){
        let c=crate::tests::fixture();
        c.execute_batch(r#"
            INSERT INTO item(id,user_id,title) VALUES(901,1,'Example'),(902,1,'Deleted');
            UPDATE item SET deleted_at=CURRENT_TIMESTAMP WHERE id=902;
            INSERT INTO store(id,user_id,title) VALUES(901,1,'Example store');
            INSERT INTO label_list(id,user_id,title,print_all_codes) VALUES(901,1,'Example list',0);
            INSERT INTO label_list_m2m_item(label_list_id,item_id) VALUES(901,901),(901,902);
            INSERT INTO label_list_m2m_store(label_list_id,store_id) VALUES(901,901);
            INSERT INTO code(id,code,user_id,item_id,store_id,label_list_id,sort) VALUES
                (901,'sheet-item-1',1,901,NULL,NULL,0),
                (902,'sheet-item-2',1,901,NULL,NULL,1),
                (903,'sheet-store-1',1,NULL,901,NULL,0),
                (904,'sheet-store-2',1,NULL,901,NULL,1),
                (905,'sheet-blank',1,NULL,NULL,901,0),
                (906,'sheet-deleted',1,902,NULL,NULL,0);
        "#).unwrap();
        let mut v=json!({"label_preset":{"labels_per_sheet":3},"print_all_codes":false});
        assert_eq!(set_sheet_stats(&c,1,901,&v).unwrap(),sheet_stats(3,Some(3)));
        v["print_all_codes"]=json!(true);
        assert_eq!(set_sheet_stats(&c,1,901,&v).unwrap(),sheet_stats(4,Some(3)));
    }
    #[test]fn sheet_fill_edges(){
        for (n,full,total,last,free) in [(0,0,0,0,24),(10,0,1,10,14),(24,1,1,24,0),(34,1,2,10,14),(48,2,2,24,0)]{
            assert_eq!(sheet_stats(n,Some(24)),json!({"labels_count":n,"labels_per_sheet":24,"full_sheets":full,"total_sheets":total,"last_sheet_labels":last,"free_slots":free}));
        }
        assert!(sheet_stats(10,None).is_null());
        assert!(sheet_stats(10,Some(0)).is_null());
    }
}

fn hydrate(c:&Connection,o:i64,mut v:Value)->ApiResult{
    let id=v["id"].as_i64().ok_or(ApiError::Internal)?;
    v["label_preset"]=if let Some(p)=v["label_preset_id"].as_i64(){match preset(c,o,p,true){Ok(x)=>x,Err(ApiError::Missing)=>Value::Null,Err(e)=>return Err(e)}}else{Value::Null};
    v["sheet_stats"]=set_sheet_stats(c,o,id,&v)?;
    let mut items=Vec::new();
    for n in linked(c,o,id,"item")?{let mut x=item_detail(c,o,n)?["data"].clone();item_write::capability(c,o,&mut x)?;items.push(x)}
    let wanted=linked(c,o,id,"store")?;
    let stores=if wanted.is_empty(){Vec::new()}else{catalog::records(c,o,"store")?.into_iter().filter(|v|v["id"].as_i64().is_some_and(|id|wanted.contains(&id))).collect()};
    v["items"]=json!(items);v["stores"]=json!(stores);v["has_collisions"]=json!(crate::codes::label_conflicts(c,o,id)?);Ok(v)
}
pub(crate) fn set(c:&Connection,o:i64,id:i64)->ApiResult{hydrate(c,o,set_base(c,o,id)?)}
pub(crate) fn save_set(c:&Connection,o:i64,id:Option<i64>,body:Value,agent:&str)->ApiResult{
    let m=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    let before=if let Some(id)=id{set_base(c,o,id)?}else{Value::Null};
    let get=|k:&str|m.get(k).or_else(||before.get(k)).unwrap_or(&Value::Null);
    let title=item_write::text(get("title"),"title",true)?.ok_or(ApiError::Internal)?;
    let p=item_write::number(get("label_preset_id"),"label_preset_id",1)?.ok_or_else(||invalid("label_preset_id","Выберите шаблон"))?;
    if id.is_none()||m.contains_key("label_preset_id"){preset(c,o,p,false)?;}
    let all=if get("print_all_codes").is_null(){false}else{boolean(get("print_all_codes"),"print_all_codes")?};
    if c.query_row("SELECT EXISTS(SELECT 1 FROM label_list WHERE user_id=?1 AND title=?2 AND id<>?3 AND deleted_at IS NULL)",params![o,title,id.unwrap_or(0)],|r|r.get::<_,bool>(0))?{return Err(invalid("title","Название уже используется"))}
    let next=if let Some(id)=id{c.execute("UPDATE label_list SET title=?1,label_preset_id=?2,print_all_codes=?3,updated_at=CURRENT_TIMESTAMP WHERE id=?4 AND user_id=?5",params![title,p,all,id,o])?;id}else{
        c.execute("INSERT INTO label_list(user_id,title,label_preset_id,print_all_codes,created_at,updated_at) VALUES(?1,?2,?3,?4,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,title,p,all])?;c.last_insert_rowid()
    };
    let after=set_base(c,o,next)?;
    writes::audit(c,"label_list",o,next,if id.is_some(){"updated"}else{"created"},if id.is_some(){json!({"changes":writes::changes(&before,&after)})}else{json!({"snapshot":after})},agent)?;
    Ok(json!({"data":hydrate(c,o,after)?}))
}
fn blank(c:&Connection,o:i64,body:Value,agent:&str)->ApiResult{
    let p=item_write::number(&body["label_preset_id"],"label_preset_id",1)?.ok_or_else(||invalid("label_preset_id","Выберите шаблон"))?;
    let count=preset(c,o,p,false)?["labels_per_sheet"].as_i64().filter(|n|(1..=10000).contains(n)).ok_or_else(||invalid("label_preset_id","Слишком много этикеток на листе"))?;
    c.execute("INSERT INTO label_list(user_id,title,label_preset_id,print_all_codes,created_at,updated_at) VALUES(?1,?2,?3,0,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![o,item_write::fresh_code()?,p])?;
    let id=c.last_insert_rowid();
    c.execute("UPDATE label_list SET title=?1 WHERE id=?2",params![format!("Безымянные этикетки {id}"),id])?;
    let mut stmt=c.prepare("INSERT INTO code(code,user_id,label_list_id,created_at,updated_at) VALUES(?1,?2,?3,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)")?;
    for _ in 0..count{stmt.execute(params![item_write::fresh_code()?.replace('-',"") ,o,id])?;}
    let v=set_base(c,o,id)?;writes::audit(c,"label_list",o,id,"created",json!({"snapshot":v}),agent)?;
    Ok(json!({"data":hydrate(c,o,v)?}))
}
fn remove_set(c:&Connection,o:i64,id:i64,agent:&str)->ApiResult{
    let v=set_base(c,o,id)?;
    c.execute("UPDATE label_list SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id=?1 AND user_id=?2",params![id,o])?;
    writes::audit(c,"label_list",o,id,"deleted",json!({"snapshot":v}),agent)?;Ok(Value::Null)
}
pub(crate) fn link(c:&Connection,o:i64,id:i64,k:&str,target:i64,attach:bool)->ApiResult{
    set_base(c,o,id)?;
    if !matches!(k,"item"|"store"){return Err(ApiError::Missing)}
    if !c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {k} WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL)"),params![target,o],|r|r.get::<_,bool>(0))?{return Err(ApiError::Missing)}
    if attach{c.execute(&format!("INSERT INTO label_list_m2m_{k}(label_list_id,{k}_id,created_at,updated_at) VALUES(?1,?2,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) ON CONFLICT(label_list_id,{k}_id) DO NOTHING"),params![id,target])?;}
    else{c.execute(&format!("DELETE FROM label_list_m2m_{k} WHERE label_list_id=?1 AND {k}_id=?2"),params![id,target])?;}
    Ok(if attach{json!({"attached":true})}else{json!({"detached":true})})
}
// A shared print set is atomic: all linked objects must be active and
// accessible with labels permission. Blank/generated codes and mixed scopes
// are deliberately excluded; no foreign titles, codes or presets are exposed.
pub(crate) fn shared_scope(pg:bool)->(String,String){
    let (tree,bind,ns)=if pg{
        ("","$1","public.")
    }else{
        (crate::access::TREE,"?1","")
    };
    let tree=tree.replace("AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='view')","AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='view') AND EXISTS(SELECT 1 FROM json_each(g.rights) WHERE value='labels')");
    let from=format!(r#"FROM {ns}label_list l JOIN {ns}"user" u ON u.id=l.user_id AND u.deleted_at IS NULL
        JOIN {ns}label_preset p ON p.id=l.label_preset_id AND p.deleted_at IS NULL AND (p.user_id=l.user_id OR p.is_system)
        WHERE l.user_id<>{bind} AND l.deleted_at IS NULL
        AND (EXISTS(SELECT 1 FROM {ns}label_list_m2m_item m WHERE m.label_list_id=l.id) OR EXISTS(SELECT 1 FROM {ns}label_list_m2m_store m WHERE m.label_list_id=l.id))
        AND NOT EXISTS(SELECT 1 FROM {ns}code c WHERE c.label_list_id=l.id)
        AND NOT EXISTS(SELECT 1 FROM {ns}label_list_m2m_item m LEFT JOIN {ns}item i ON i.id=m.item_id WHERE m.label_list_id=l.id AND NOT EXISTS(SELECT 1 FROM shared_store s WHERE s.id=i.store_id AND s.owner_id=i.user_id AND i.user_id=l.user_id AND i.deleted_at IS NULL))
        AND NOT EXISTS(SELECT 1 FROM {ns}label_list_m2m_store m LEFT JOIN {ns}store x ON x.id=m.store_id WHERE m.label_list_id=l.id AND NOT EXISTS(SELECT 1 FROM shared_store s WHERE s.id=x.id AND s.owner_id=x.user_id AND x.user_id=l.user_id AND x.deleted_at IS NULL))
        AND NOT EXISTS(SELECT 1 FROM {ns}code c WHERE (c.item_id IN(SELECT item_id FROM {ns}label_list_m2m_item WHERE label_list_id=l.id) OR c.store_id IN(SELECT store_id FROM {ns}label_list_m2m_store WHERE label_list_id=l.id)) AND (c.user_id IS NULL OR c.user_id<>l.user_id))"#);
    (tree,from)
}
pub(crate) fn shared_set_owner(c:&Connection,actor:i64,id:i64)->Result<i64,ApiError>{
    let(tree,from)=shared_scope(false);
    c.query_row(&format!("{tree} SELECT l.user_id {from} AND l.id=?2"),params![actor,id],|r|r.get(0)).optional()?.ok_or(ApiError::Forbidden)
}
fn shared_sets(c:&Connection,actor:i64,page:u32,limit:u32)->ApiResult{
    let page=page.max(1);let limit=limit.clamp(1,100);
    let(tree,from)=shared_scope(false);
    let total=c.query_row(&format!("{tree} SELECT count(*) {from}"),[actor],|r|r.get::<_,i64>(0))?;
    let mut stmt=c.prepare(&format!("{tree} SELECT l.id,l.title,u.name,p.title {from} ORDER BY l.id DESC LIMIT {limit} OFFSET ?2"))?;
    let data=stmt.query_map(params![actor,i64::from(page-1)*i64::from(limit)],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,"owner_name":r.get::<_,String>(2)?,"preset_title":r.get::<_,String>(3)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(catalog::pagination(data,page,limit,total))
}
async fn shared_collisions(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{
    a.read(move|c,actor|{let owner=shared_set_owner(c,actor,id)?;Ok(json!({"has_collisions":crate::codes::label_conflicts(c,owner,id)?}))}).await
}
async fn shared_list(Scoped(a):Scoped,Query(p):Query<Page>)->Result<Json<Value>,ApiError>{a.read(move|c,o|shared_sets(c,o,p.page.unwrap_or(1),p.per_page.unwrap_or(10))).await}
#[derive(Deserialize)]struct Page{page:Option<u32>,per_page:Option<u32>}
fn listing(c:&Connection,o:i64,presets:bool,page:Option<u32>,limit:u32)->ApiResult{
    let limit=limit.clamp(1,100);
    let (query,count)=if presets{(format!("{} AND p.deleted_at IS NULL ORDER BY p.id DESC",preset_query()),"SELECT count(*) FROM label_preset WHERE deleted_at IS NULL AND (user_id=?1 OR is_system=1)")}else{(format!("{SET} ORDER BY l.id DESC"),"SELECT count(*) FROM label_list WHERE user_id=?1 AND deleted_at IS NULL")};
    let total:i64=c.query_row(count,[o],|r|r.get(0))?;
    let query=if page.is_some(){format!("{query} LIMIT {limit} OFFSET ?2")}else{query};
    let mut s=c.prepare(&query)?;
    let args=if let Some(p)=page{vec![o,i64::from(p.max(1)-1)*i64::from(limit)]}else{vec![o]};
    let rows=s.query_map(rusqlite::params_from_iter(args),|r|r.get::<_,String>(0))?;
    let mut out=Vec::new();for row in rows{let v=parse_json(row?)?;out.push(if presets{layout(v)}else{hydrate(c,o,v)?});}
    Ok(if let Some(p)=page{catalog::pagination(out,p.max(1),limit,total)}else{json!({"data":out})})
}
async fn presets(Scoped(a):Scoped,Query(p):Query<Page>)->Result<Json<Value>,ApiError>{a.read(move|c,o|listing(c,o,true,Some(p.page.unwrap_or(1)),p.per_page.unwrap_or(10))).await}
async fn sets(Scoped(a):Scoped,Query(p):Query<Page>)->Result<Json<Value>,ApiError>{a.read(move|c,o|listing(c,o,false,Some(p.page.unwrap_or(1)),p.per_page.unwrap_or(10))).await}
async fn all(Scoped(a):Scoped)->Result<Json<Value>,ApiError>{a.read(move|c,o|listing(c,o,false,None,10)).await}
async fn get_preset(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,o|Ok(json!({"data":preset(c,o,id,false)?}))).await}
async fn get_set(Scoped(a):Scoped,Path(id):Path<i64>)->Result<Json<Value>,ApiError>{a.read(move|c,o|Ok(json!({"data":set(c,o,id)?}))).await}
async fn create_preset(Scoped(a):Scoped,h:HeaderMap,Json(v):Json<Value>)->Result<(StatusCode,Json<Value>),ApiError>{let agent=auth::agent(&h);Ok((StatusCode::CREATED,Json(writes::run(a,move|c,o|save_preset(c,o,None,v,&agent)).await?)))}
async fn update_preset(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>,ApiError>{let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|save_preset(c,o,Some(id),v,&agent)).await?))}
async fn delete_preset(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap)->Result<StatusCode,ApiError>{let agent=auth::agent(&h);writes::run(a,move|c,o|remove_preset(c,o,id,&agent)).await?;Ok(StatusCode::NO_CONTENT)}
async fn create_set(Scoped(a):Scoped,h:HeaderMap,Json(v):Json<Value>)->Result<(StatusCode,Json<Value>),ApiError>{let agent=auth::agent(&h);Ok((StatusCode::CREATED,Json(writes::run(a,move|c,o|save_set(c,o,None,v,&agent)).await?)))}
async fn update_set(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap,Json(v):Json<Value>)->Result<Json<Value>,ApiError>{let agent=auth::agent(&h);Ok(Json(writes::run(a,move|c,o|save_set(c,o,Some(id),v,&agent)).await?))}
async fn delete_set(Scoped(a):Scoped,Path(id):Path<i64>,h:HeaderMap)->Result<StatusCode,ApiError>{let agent=auth::agent(&h);writes::run(a,move|c,o|remove_set(c,o,id,&agent)).await?;Ok(StatusCode::NO_CONTENT)}
async fn create_blank(Scoped(a):Scoped,h:HeaderMap,Json(v):Json<Value>)->Result<(StatusCode,Json<Value>),ApiError>{let agent=auth::agent(&h);Ok((StatusCode::CREATED,Json(writes::run(a,move|c,o|blank(c,o,v,&agent)).await?)))}
pub(crate) fn batch_targets(body:&Value)->Result<Vec<(&'static str,i64)>,ApiError>{
    let obj=body.as_object().ok_or(ApiError::Bad("Expected JSON object"))?;
    if obj.keys().any(|k|!matches!(k.as_str(),"item_ids"|"store_ids")){return Err(ApiError::Bad("Invalid batch fields"))}
    let mut targets=std::collections::BTreeSet::new();
    let mut count=0usize;
    for (field,kind) in [("item_ids","item"),("store_ids","store")]{
        if let Some(value)=obj.get(field){
            let rows=value.as_array().ok_or(ApiError::Bad("Expected ID array"))?;
            count+=rows.len();
            if count>1000{return Err(ApiError::Bad("Batch exceeds 1000 entries"))}
            for row in rows{targets.insert((kind,row.as_i64().filter(|n|*n>0).ok_or(ApiError::Bad("Invalid ID"))?));}
        }
    }
    if targets.is_empty(){return Err(ApiError::Bad("Empty batch"))}
    Ok(targets.into_iter().collect())
}
async fn attach_batch(Scoped(a):Scoped,Path(id):Path<i64>,Json(v):Json<Value>)->Result<Json<Value>,ApiError>{
    let targets=batch_targets(&v)?;
    Ok(Json(writes::run(a,move|c,o|{
        for (k,target) in &targets{link(c,o,id,k,*target,true)?;}
        Ok(json!({"attached":targets.len()}))
    }).await?))
}
async fn attach(Scoped(a):Scoped,Path((id,k,target)):Path<(i64,String,i64)>)->Result<Json<Value>,ApiError>{Ok(Json(writes::run(a,move|c,o|link(c,o,id,&k,target,true)).await?))}
async fn detach(Scoped(a):Scoped,Path((id,k,target)):Path<(i64,String,i64)>)->Result<Json<Value>,ApiError>{Ok(Json(writes::run(a,move|c,o|link(c,o,id,&k,target,false)).await?))}

#[derive(Deserialize)]
pub(crate) struct ChoicesQuery{pub kind:String,pub target:Option<i64>}

pub(crate) fn creation_ids(v:&Value)->Result<Vec<i64>,ApiError>{
    let rows=v.as_array().filter(|a|a.len()<=1000).ok_or_else(||invalid("label_list_ids","Некорректный список наборов этикеток"))?;
    rows.iter().map(|x|x.as_i64().filter(|n|*n>0).ok_or_else(||invalid("label_list_ids","Некорректный ID набора"))).collect::<Result<std::collections::BTreeSet<_>,_>>().map(|s|s.into_iter().collect())
}
pub(crate) fn attach_created(c:&Connection,actor:i64,o:i64,k:&str,id:i64,v:&Value)->Result<(),ApiError>{
    let ids=creation_ids(v)?;
    if !ids.is_empty()&&actor!=o{return Err(ApiError::Forbidden)}
    for list in ids{link(c,o,list,k,id,true)?;}
    Ok(())
}
fn choices(c:&Connection,o:i64,q:ChoicesQuery)->ApiResult{
    let k=q.kind.as_str();
    if !matches!(k,"item"|"store"){return Err(ApiError::Missing)}
    if let Some(id)=q.target{
        if !c.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {k} WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL)"),params![id,o],|r|r.get::<_,bool>(0))?{return Err(ApiError::Missing)}
    }
    let sql=format!("SELECT l.id,l.title,EXISTS(SELECT 1 FROM label_list_m2m_{k} m WHERE m.label_list_id=l.id AND m.{k}_id=?2) FROM label_list l WHERE l.user_id=?1 AND l.deleted_at IS NULL ORDER BY l.title,l.id");
    let mut stmt=c.prepare(&sql)?;
    let rows=stmt.query_map(params![o,q.target],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,"selected":r.get::<_,bool>(2)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"data":rows}))
}
async fn label_choices(Scoped(a):Scoped,Query(q):Query<ChoicesQuery>)->Result<Json<Value>,ApiError>{a.read(move|c,o|choices(c,o,q)).await}
pub(crate) fn routes()->Router<App>{
    Router::new().route("/label-preset",get(presets).post(create_preset)).route("/label-preset/{id}",get(get_preset).put(update_preset).delete(delete_preset))
        .route("/label-list",get(sets).post(create_set)).route("/label-list/all",get(all)).route("/label-list/choices",get(label_choices)).route("/label-list/shared",get(shared_list)).route("/label-list/shared/{id}/collisions",get(shared_collisions)).route("/label-list/blank",post(create_blank))
        .route("/label-list/{id}",get(get_set).put(update_set).delete(delete_set)).route("/label-list/{id}/attach-batch",post(attach_batch)).route("/label-list/{id}/{kind}/{target}",post(attach).delete(detach))
}
#[cfg(test)]
#[path="tests/labels.rs"]
mod tests;
