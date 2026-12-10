use super::{ApiError, parse_json};
use rusqlite::{params,Connection};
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
fn typed(kind:&str,raw:&str)->Option<String>{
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
        let Some(norm)=raw.as_deref().and_then(numeric).filter(|v|*v>0.0)else{continue};
        let remaining=rem.unwrap_or(norm);
        let total=if quantity<=0{0.0}else{norm*(quantity-1) as f64+remaining.max(0.0)};
        if !total.is_finite()||!remaining.is_finite(){return Err(ApiError::Internal)}
        // Display only; stock mutation and exact decimal parity are separate work.
        out.push(json!({"property_id":pid,"step":step,"is_full_reason":full,"sort":sort,"property_title":title,
            "unit_short":short,"unit_full":long,"norm":norm,"remaining":remaining,"total":total,"available":total}));
    }
    Ok(out)
}
