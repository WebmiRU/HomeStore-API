use super::{ApiError, parse_json};
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};

pub(crate) fn label(kind:&str)->&str{
    match kind {"string"=>"Текст","int"=>"Целое число","float"=>"Дробное число","bool"=>"Да/Нет","dictionary"=>"Из справочника",_=>kind}
}
fn normalized(raw:&str)->String{raw.replace([' ','\u{a0}'],"").replace(',',".")}
fn numeric(raw:&str)->Option<f64>{
    let s=normalized(raw);
    let digits=s.strip_prefix(['+','-']).unwrap_or(&s);
    let mut parts=digits.split('.');
    let a=parts.next()?;
    if a.is_empty()||!a.bytes().all(|b|b.is_ascii_digit()){return None}
    if let Some(b)=parts.next(){if b.is_empty()||!b.bytes().all(|b|b.is_ascii_digit()){return None}}
    if parts.next().is_some(){return None}
    s.parse::<f64>().ok().filter(|v|v.is_finite())
}
pub(crate) fn typed(kind:&str,raw:&str)->Option<String>{
    match kind{
        "string"=>{let v=raw.replace('\u{a0}'," ");let t=v.trim_matches(' ');if t.is_empty(){None}else{Some(t.into())}},
        "int"=>{let s=normalized(raw);let digits=s.strip_prefix(['+','-']).unwrap_or(&s);if digits.is_empty()||digits.len()>18||!digits.bytes().all(|b|b.is_ascii_digit()){return None}s.parse::<i64>().ok().map(|n|n.to_string())},
        "float"=>numeric(raw).map(|n|format!("{n:.10}").trim_end_matches('0').trim_end_matches('.').to_string()),
        "bool"=>match raw.replace('\u{a0}'," ").trim_matches(' ').to_lowercase().as_str(){"да"|"yes"|"true"|"1"|"on"=>Some("да".into()),"нет"|"no"|"false"|"0"|"off"=>Some("нет".into()),_=>None},
        _=>None,
    }
}
pub(crate) fn item_properties(c:&Connection,owner:i64,id:i64)->Result<Vec<Value>,ApiError>{
    let mut s=c.prepare(r#"SELECT json_object('id',ip.id,'item_id',ip.item_id,'property_id',ip.property_id,'value',ip.value,'dictionary_value_id',ip.dictionary_value_id,'sort',ip.sort,
    'property',CASE WHEN p.id IS NOT NULL THEN json_object('id',p.id,'title',p.title,'type',p.type,'unit',CASE WHEN u.id IS NOT NULL THEN json_object('id',u.id,'title_short',u.title_short,'title_full',u.title_full) END) END,
    'dictionary_value',CASE WHEN v.id IS NOT NULL THEN json_object('id',v.id,'title',v.title) END)
    FROM item_property ip JOIN item i ON i.id=ip.item_id AND i.user_id=?1 AND i.deleted_at IS NULL
    LEFT JOIN property p ON p.id=ip.property_id AND p.user_id=?1 AND p.deleted_at IS NULL
    LEFT JOIN unit u ON u.id=p.unit_id AND u.user_id=p.user_id AND u.deleted_at IS NULL
    LEFT JOIN dictionary_value v ON v.id=ip.dictionary_value_id AND v.dictionary_id=p.dictionary_id AND v.deleted_at IS NULL
    WHERE ip.item_id=?2 ORDER BY ip.property_id,ip.sort,ip.id"#)?;
    let rows=s.query_map(params![owner,id],|r|r.get::<_,String>(0))?;
    let mut out=Vec::new();
    for row in rows{
        let mut v=parse_json(row?)?;
        let kind=v["property"]["type"].as_str().unwrap_or("").to_owned();
        v["value"]=json!(v["value"].as_str().and_then(|raw|typed(&kind,raw)));
        if v["property"].is_object(){v["property"]["type_label"]=json!(label(&kind));}
        out.push(v);
    }
    Ok(out)
}
pub(crate) fn partial(c:&Connection,owner:i64,id:i64,quantity:i64)->Result<Vec<Value>,ApiError>{
    let mut s=c.prepare(r#"SELECT sp.property_id,sp.step,sp.is_full_reason,sp.sort,p.title,u.title_short,u.title_full,
    (SELECT ip.value FROM item_property ip WHERE ip.item_id=sp.item_id AND ip.property_id=sp.property_id ORDER BY ip.sort,ip.id LIMIT 1),r.remaining
    FROM item_partial_property sp JOIN item i ON i.id=sp.item_id AND i.user_id=?1 AND i.deleted_at IS NULL
    LEFT JOIN property p ON p.id=sp.property_id AND p.user_id=?1 AND p.deleted_at IS NULL
    LEFT JOIN unit u ON u.id=p.unit_id AND u.user_id=p.user_id AND u.deleted_at IS NULL
    LEFT JOIN item_partial_remaining r ON r.item_id=sp.item_id AND r.property_id=sp.property_id
    WHERE sp.item_id=?2 ORDER BY sp.sort,sp.property_id"#)?;
    let rows=s.query_map(params![owner,id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,f64>(1)?,r.get::<_,bool>(2)?,r.get::<_,i64>(3)?,r.get::<_,Option<String>>(4)?,r.get::<_,Option<String>>(5)?,r.get::<_,Option<String>>(6)?,r.get::<_,Option<String>>(7)?,r.get::<_,Option<f64>>(8)?)))?;
    let mut out=Vec::new();
    for row in rows{
        let (pid,step,full,sort,title,short,long,raw,rem)=row?;
        if let Some(v)=partial_resource(quantity,pid,step,full,sort,title,short,long,raw,rem)?{out.push(v);}
    }
    Ok(out)
}

pub(crate) fn replace(c:&Connection,o:i64,id:i64,input:&Value)->Result<(),ApiError>{
    write_values(c,o,id,input,true)
}
pub(crate) fn append_missing(c:&Connection,o:i64,id:i64,input:&Value)->Result<(),ApiError>{
    write_values(c,o,id,input,false)
}
fn write_values(c:&Connection,o:i64,id:i64,input:&Value,replace:bool)->Result<(),ApiError>{
    let bad=|s:&str|ApiError::Validation("properties".into(),s.into());
    let rows=input.as_array().ok_or_else(||bad("Invalid properties array"))?;
    if rows.len()>1000{return Err(bad("Too many properties"))}
    let mut values=Vec::new();
    let mut seen=std::collections::HashSet::new();
    let mut order=std::collections::HashMap::<i64,i64>::new();
    for row in rows{
        let pid=row["property_id"].as_i64().filter(|n|*n>0).ok_or_else(||bad("Invalid property id"))?;
        let (kind,dict):(String,Option<i64>)=c.query_row("SELECT type,dictionary_id FROM property WHERE id=?1 AND user_id=?2 AND deleted_at IS NULL",params![pid,o],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or_else(||bad("Property not found"))?;
        let vals=row["values"].as_array().ok_or_else(||bad("Invalid property values"))?;
        if vals.len()>1000{return Err(bad("Too many values"))}
        for v in vals{
            if v.is_null(){continue}
            let (raw,did,key)=if kind=="dictionary"{
                if v["dictionary_value_id"].is_null(){continue}
                let did=v["dictionary_value_id"].as_i64().ok_or_else(||bad("Invalid dictionary value"))?;
                let valid:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM dictionary_value v JOIN dictionary d ON d.id=v.dictionary_id WHERE v.id=?1 AND d.id=?2 AND d.user_id=?3 AND d.deleted_at IS NULL AND v.deleted_at IS NULL)",params![did,dict,o],|r|r.get(0))?;
                if !valid{return Err(bad("Dictionary value belongs to another dictionary"))}
                (None,Some(did),format!("d{did}"))
            }else{
                if v["value"].is_null(){continue}
                let raw=v["value"].as_str().ok_or_else(||bad("Invalid property value"))?;
                if raw.trim().is_empty(){continue}
                if raw.chars().count()>1000{return Err(bad("Value too long"))}
                let key=typed(&kind,raw).ok_or_else(||bad("Invalid typed value"))?;
                (Some(raw.to_owned()),None,format!("v{key}"))
            };
            if !seen.insert((pid,key)){continue}
            let n=order.entry(pid).or_default();
            values.push((pid,raw,did,*n));*n+=1;
        }
    }
    if replace{c.execute("DELETE FROM item_property WHERE item_id=?1",[id])?;}
    for (pid,raw,did,sort) in values{
        c.execute("INSERT INTO item_property(item_id,property_id,value,dictionary_value_id,sort,created_at,updated_at) VALUES(?1,?2,?3,?4,?5,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)",params![id,pid,raw,did,sort])?;
    }
    Ok(())
}

// Shared display calculation for both database drivers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn partial_resource(quantity:i64,pid:i64,step:f64,full:bool,sort:i64,title:Option<String>,short:Option<String>,long:Option<String>,raw:Option<String>,rem:Option<f64>)->Result<Option<Value>,ApiError>{
        let Some(norm)=raw.as_deref().and_then(numeric).filter(|v|*v>0.0)else{return Ok(None)};
        let remaining=rem.unwrap_or(norm);
        let approximate=if quantity<=0{0.0}else{norm*(quantity-1) as f64+remaining.max(0.0)};
        if !approximate.is_finite()||!remaining.is_finite(){return Err(ApiError::Internal)}
        // Display the same decimal total as stock mutations, rather than a
        // floating point artifact the user cannot submit back as an amount.
        // Fall back for legacy imported values outside the supported precision.
        let total=if quantity<=0{0.0}else{
            use crate::operations::{dec,mul,add,real};
            let exact=raw.as_deref().and_then(|s|dec(s).ok()).and_then(|n|mul(n,quantity-1).ok())
                .and_then(|n|dec(&remaining.max(0.0).to_string()).ok().and_then(|r|add(n,r).ok()))
                .and_then(|n|real(n).ok());
            exact.unwrap_or(approximate)
        };
        Ok(Some(json!({"property_id":pid,"step":step,"is_full_reason":full,"sort":sort,"property_title":title,
            "unit_short":short,"unit_full":long,"norm":norm,"remaining":remaining,"total":total,"available":total})))
}


// Keep raw stored values visible, even when a previous type change made them invalid.
// Include trashed items: restoring them must not restore incompatible data.
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct PropertyUsage {
    pub id: i64,
    pub item_id: i64,
    pub title: String,
    pub deleted: bool,
    pub raw: Option<String>,
    pub dictionary_value_id: Option<i64>,
    pub dictionary_title: Option<String>,
}
pub(crate) fn usage(c: &Connection, owner: i64, property: i64) -> Result<Vec<PropertyUsage>, ApiError> {
    let mut stmt = c.prepare("SELECT ip.id,i.id,i.title,i.deleted_at IS NOT NULL,ip.value,ip.dictionary_value_id,v.title FROM item_property ip JOIN item i ON i.id=ip.item_id LEFT JOIN dictionary_value v ON v.id=ip.dictionary_value_id WHERE ip.property_id=?1 AND i.user_id=?2 ORDER BY i.title,i.id,ip.sort,ip.id")?;
    let rows = stmt.query_map(params![property,owner], |r| Ok(PropertyUsage {
        id:r.get(0)?, item_id:r.get(1)?, title:r.get(2)?, deleted:r.get(3)?,
        raw:r.get(4)?, dictionary_value_id:r.get(5)?, dictionary_title:r.get(6)?,
    }))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
pub(crate) fn conversion_error() -> ApiError {
    ApiError::Validation("type".into(), "Не удалось преобразовать все значения свойства".into())
}
type Converted = (i64, Option<String>, Option<i64>);
fn convert_text(kind: &str, raw: &str) -> Option<String> {
    if kind == "int" {
        if let Some(v) = typed(kind, raw) { return Some(v); }
        let s = normalized(raw);
        let (whole, fraction) = s.split_once('.')?;
        if fraction.is_empty() || !fraction.bytes().all(|b| b == b'0') { return None; }
        return typed(kind, whole);
    }
    if kind == "float" {
        // The existing float formatter rounds to 10 decimals. Never silently round
        // a value during a schema conversion; ask the user instead.
        let s = normalized(raw);
        let value = typed(kind, raw)?;
        let canonical = |s: &str| {
            let negative = s.starts_with('-');
            let s = s.trim_start_matches(['+', '-']);
            let (whole, fraction) = s.split_once('.').unwrap_or((s, ""));
            let whole = whole.trim_start_matches('0');
            let fraction = fraction.trim_end_matches('0');
            (negative && (!whole.is_empty() || !fraction.is_empty()), whole.to_owned(), fraction.to_owned())
        };
        if canonical(&s) != canonical(&value) { return None; }
        return Some(value);
    }
    typed(kind, raw)
}
// Manual corrections are bound to the exact original row shown to the user.
// No row may be removed, coerced to NULL, or silently overwritten on stale input.
pub(crate) fn plan_conversion(rows: &[PropertyUsage], kind: &str, dict: &[(i64,String)], corrections: Option<&Value>) -> Result<Vec<Converted>, ApiError> {
    let mut manual = std::collections::BTreeMap::new();
    if let Some(v) = corrections {
        for entry in v.as_array().ok_or_else(conversion_error)? {
            let id = entry["id"].as_i64().ok_or_else(conversion_error)?;
            if manual.insert(id,entry).is_some() { return Err(conversion_error()); }
        }
    }
    let mut plan = Vec::new();
    let mut errors = Vec::new();
    for row in rows {
        let old = row.raw.as_deref().or(row.dictionary_title.as_deref());
        let manual_row = manual.remove(&row.id);
        let mut stale = false;
        let input = match manual_row {
            Some(m) => {
                if m.get("old_raw") != Some(&json!(row.raw)) || m.get("old_dictionary_value_id") != Some(&json!(row.dictionary_value_id)) || m.get("old_dictionary_title") != Some(&json!(row.dictionary_title)) {
                    stale = true;
                    None
                } else { m["value"].as_str() }
            },
            None => old,
        };
        let converted = input.filter(|v| !v.trim().is_empty() && v.chars().count()<=1000 && !v.contains('\0')).and_then(|v| {
            if kind == "dictionary" {
                let mut matches = dict.iter().filter(|(_,name)| name == v.trim());
                let (id,_) = matches.next()?;
                if matches.next().is_some() { return None; }
                Some((row.id,None,Some(*id)))
            } else {
                convert_text(kind,v).map(|v|(row.id,Some(v),None))
            }
        });
        if let Some(value) = converted { plan.push(value); } else {
            let mut v = json!(row);
            v["reason"] = json!(if stale {"Значение изменилось после проверки"} else {"Несовместимое или пустое значение"});
            errors.push(v);
        }
    }
    if !manual.is_empty() { return Err(conversion_error()); }
    if !errors.is_empty() { return Err(ApiError::PropertyConversion(json!(errors))); }
    Ok(plan)
}
pub(crate) fn convert_usage(c: &Connection, owner: i64, property: i64, kind: &str, dictionary: Option<i64>, corrections: Option<&Value>) -> Result<Value, ApiError> {
    // Refuse to alter another owner's data even if legacy references are broken.
    let foreign: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM item_property ip JOIN item i ON i.id=ip.item_id WHERE ip.property_id=?1 AND i.user_id IS NOT ?2)",params![property,owner],|r|r.get(0))?;
    if foreign { return Err(ApiError::Forbidden); }
    let rows = usage(c,owner,property)?;
    let dict = if let Some(id) = dictionary {
        let mut s = c.prepare("SELECT id,title FROM dictionary_value WHERE dictionary_id=?1 AND deleted_at IS NULL")?;
        let rows = s.query_map([id],|r|Ok((r.get(0)?,r.get(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<(i64,String)>>>()?
    } else { Vec::new() };
    let plan = plan_conversion(&rows,kind,&dict,corrections)?;
    let mut changes=Vec::new();
    for (id,value,did) in plan {
        let old=rows.iter().find(|r|r.id==id).ok_or(ApiError::Internal)?;
        if old.raw==value && old.dictionary_value_id==did { continue; }
        changes.push(json!({"old":old,"new_value":value,"new_dictionary_value_id":did}));
        c.execute("UPDATE item_property SET value=?1,dictionary_value_id=?2,updated_at=CURRENT_TIMESTAMP WHERE id=?3 AND property_id=?4",params![value,did,id,property])?;
    }
    Ok(json!(changes))
}

#[cfg(test)]
mod conversion_tests {
    use super::*;
    fn row(id:i64, raw:&str)->PropertyUsage {
        PropertyUsage{id,item_id:id,title:format!("Item {id}"),deleted:false,raw:Some(raw.into()),dictionary_value_id:None,dictionary_title:None}
    }
    #[test]
    fn converts_whole_numbers_and_requires_manual_repair() {
        let rows = [row(1,"10"),row(2,"20 шт."),row(3,"005"),row(4,"7,0")];
        assert!(matches!(plan_conversion(&rows,"int",&[],None),Err(ApiError::PropertyConversion(_))));
        let corrections=json!([{"id":2,"old_raw":"20 шт.","old_dictionary_value_id":null,"old_dictionary_title":null,"value":"20"}]);
        let result=plan_conversion(&rows,"int",&[],Some(&corrections)).unwrap();
        assert_eq!(result.iter().map(|r|r.1.as_deref()).collect::<Vec<_>>(),vec![Some("10"),Some("20"),Some("5"),Some("7")]);
        assert!(plan_conversion(&[row(2,"21 шт.")],"int",&[],Some(&corrections)).is_err());
    }
    #[test]
    fn sqlite_conversion_does_not_change_any_row_on_failure() {
        let c=Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE item(id INTEGER PRIMARY KEY,user_id INTEGER,title TEXT,deleted_at TEXT); CREATE TABLE item_property(id INTEGER PRIMARY KEY,item_id INTEGER,property_id INTEGER,value TEXT,dictionary_value_id INTEGER,sort INTEGER,updated_at TEXT); CREATE TABLE dictionary_value(id INTEGER PRIMARY KEY,dictionary_id INTEGER,title TEXT,deleted_at TEXT); INSERT INTO item VALUES(1,1,'one',NULL),(2,1,'two','deleted'); INSERT INTO item_property VALUES(1,1,7,'005',NULL,0,NULL),(2,2,7,'10 шт.',NULL,0,NULL);").unwrap();
        assert!(convert_usage(&c,1,7,"int",None,None).is_err());
        assert_eq!(usage(&c,1,7).unwrap()[0].raw.as_deref(),Some("005"));
        let corrections=json!([{"id":2,"old_raw":"10 шт.","old_dictionary_value_id":null,"old_dictionary_title":null,"value":"10"}]);
        convert_usage(&c,1,7,"int",None,Some(&corrections)).unwrap();
        let rows=usage(&c,1,7).unwrap();
        assert_eq!(rows[0].raw.as_deref(),Some("5"));
        assert_eq!(rows[1].raw.as_deref(),Some("10"));
        assert!(rows[1].deleted);
    }
    #[test]
    fn no_rounding_or_guessing_dictionary() {
        assert!(convert_text("int","2.5").is_none());
        assert!(convert_text("float","0.123456789012").is_none());
        let rows=[row(1,"Красный")];
        assert_eq!(plan_conversion(&rows,"dictionary",&[(3,"Красный".into())],None).unwrap()[0].2,Some(3));
        assert!(plan_conversion(&rows,"dictionary",&[],None).is_err());
    }
}
