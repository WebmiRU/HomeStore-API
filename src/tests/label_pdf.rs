use super::*;
#[test]
fn vector_pdf_grid_and_unicode(){
    let o=Options::read(&json!({"show_text":false})).unwrap();
    let ls=vec![Label{code:"0123456789012".into(),title:String::new()};25];
    let b=render(&ls,&o).unwrap();
    assert!(b.starts_with(b"%PDF-1.4"));
    assert!(String::from_utf8_lossy(&b).contains("/Count 2"));
    assert!(b.ends_with(b"%%EOF\n"));
    assert!(Options::read(&json!({"cell_width":2})).is_err());
    let o=Options::read(&json!({})).unwrap();
    let b=render(&[Label{code:"0123456789012".into(),title:"Болт М6".into()}],&o).unwrap();
    assert!(b.starts_with(b"%PDF-"));
}


#[test]
fn printed_vector_modules_decode_original_bytes_with_quiet_zone(){
    let o=Options::read(&json!({"page_width":16,"page_height":16,
        "page_margin_top":0,"page_margin_bottom":0,"page_margin_left":0,"page_margin_right":0,
        "cell_width":16,"cell_height":16,"cell_pad_top":3,"cell_pad_right":3,
        "cell_pad_bottom":3,"cell_pad_left":3,"barcode_size":10,"show_text":false})).unwrap();
    for code in ["0123456789012","000001","018f0000-0000-7000-8000-000000000001","ABC-42"]{
        let mut out=String::new();
        draw(&mut out,&o,&Label{code:code.into(),title:String::new()},0,None).unwrap();
        let mut rects=Vec::<[f64;4]>::new();
        for line in out.lines().filter(|l|l.ends_with(" re")){
            let p=line.split_whitespace().take(4).map(|s|s.parse::<f64>().unwrap()).collect::<Vec<_>>();
            rects.push([p[0],p[1],p[2],p[3]]);
        }
        let side=rects[0][2];
        let left=rects.iter().map(|r|r[0]).fold(f64::INFINITY,f64::min);
        let bottom=rects.iter().map(|r|r[1]).fold(f64::INFINITY,f64::min);
        let right=rects.iter().map(|r|r[0]+r[2]).fold(f64::NEG_INFINITY,f64::max);
        let top=rects.iter().map(|r|r[1]+r[3]).fold(f64::NEG_INFINITY,f64::max);
        assert!(left>=3.*MM+side-0.001&&bottom>=3.*MM+side-0.001);
        assert!(right<=13.*MM-side+0.001&&top<=13.*MM-side+0.001);
        let w=((right-left)/side).round() as usize;
        let h=((top-bottom)/side).round() as usize;
        let mut pixels=vec![false;w*h];
        for [x,y,dx,dy] in rects{
            assert!((dx-side).abs()<0.0001&&(dy-side).abs()<0.0001);
            let col=((x-left)/side).round() as usize;
            let row=h-1-((y-bottom)/side).round() as usize;
            pixels[row*w+col]=true;
        }
        assert_eq!(DataMatrix::decode(&pixels,w).unwrap(),code.as_bytes());
        let b=render(&[Label{code:code.into(),title:String::new()}],&o).unwrap();
        assert!(String::from_utf8_lossy(&b).contains("/MediaBox [0 0 45.3543 45.3543]"));
    }
}

#[test]
fn mini_capacity_and_invalid_layouts(){
    let mini=json!({"cell_width":16,"cell_height":16,"cell_pad_top":3,
        "cell_pad_right":3,"cell_pad_bottom":3,"cell_pad_left":3,
        "barcode_size":10,"show_text":false});
    let o=Options::read(&mini).unwrap();
    assert_eq!(checked_grid(&mini).unwrap(),(11,17));
    let ls=vec![Label{code:"00000001".into(),title:String::new()};188];
    let b=render(&ls,&o).unwrap();
    assert!(String::from_utf8_lossy(&b).contains("/Count 2"));
    for v in [json!({"show_text":"false"}),json!({"barcode_position":42}),
        json!({"page_width":10}),json!({"cell_pad_left":100}),
        json!({"barcode_position":"top","barcode_size":13,"show_text":true}),
        json!({"font_size_min":40,"font_size_max":20}),json!([])]{
        assert!(Options::read(&v).is_err(),"{v}");
    }
}


#[test]
fn print_job_selects_primary_all_and_blank_codes_without_foreign_items(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO label_list(id,user_id,title,label_preset_id,print_all_codes) VALUES(10,1,'Print',1,0);
        INSERT INTO label_list_m2m_item(label_list_id,item_id) VALUES(10,1),(10,3),(10,4);
        INSERT INTO label_list_m2m_store(label_list_id,store_id) VALUES(10,1);
        UPDATE item SET title_print='Print bolt' WHERE id=1;
        UPDATE store SET title_print='Print shelf' WHERE id=1;
        UPDATE code SET sort=10 WHERE item_id=1;
        UPDATE code SET sort=0 WHERE id=3;
        UPDATE code SET label_list_id=10 WHERE id IN (5,9);").unwrap();
    // Collisions are informational: the user may intentionally print
    // a barcode shared by several items, including items outside this set.
    assert!(crate::codes::label_conflicts(&c,1,10).unwrap());
    let job=set_job(&c,1,10).unwrap();
    assert_eq!(job["labels"],json!([
        {"code":"duplicate","title":"Print bolt"},
        {"code":"store000","title":"Print shelf"},
        {"code":"blank000","title":""}
    ]));
    c.execute("UPDATE label_list SET print_all_codes=1 WHERE id=10",[]).unwrap();
    let job=set_job(&c,1,10).unwrap();
    let rows=job["labels"].as_array().unwrap();
    assert_eq!(rows.len(),6);
    assert_eq!(rows[0]["code"],"duplicate");
    assert_eq!(rows[1]["code"],"0123456789012");
    assert_eq!(rows[2]["code"],"0123456789012");
    assert_eq!(rows[3]["code"],"abcdef12-3456-7890-abcd-ef1234567890");
    assert_eq!(rows[4]["code"],"store000");
    assert_eq!(rows[5]["code"],"blank000");
    assert!(set_job(&c,2,10).is_err());
    c.execute("UPDATE code SET code='unique-nut' WHERE id=4",[]).unwrap();
    assert!(!crate::codes::label_conflicts(&c,1,10).unwrap());
    assert_eq!(set_job(&c,1,10).unwrap()["labels"],job["labels"]);
}

#[test]
fn shared_sets_require_print_access_to_every_link_and_exclude_blank_codes(){
    let c=crate::tests::fixture();
    c.execute_batch("INSERT INTO warehouse(id,user_id,title) VALUES(10,1,'Shared'); UPDATE store SET warehouse_id=10,warehouse_root_id=10 WHERE id=1; INSERT INTO access_grant(owner_id,user_id,entity_type,entity_id,rights) VALUES(1,2,'warehouse',10,'[\"view\"]'); INSERT INTO label_list(id,user_id,title,label_preset_id) VALUES(10,1,'Shared set',1); INSERT INTO label_list_m2m_item(label_list_id,item_id) VALUES(10,1);").unwrap();
    assert!(labels::shared_set_owner(&c,2,10).is_err());
    c.execute("UPDATE access_grant SET rights='[\"view\",\"labels\"]'",[]).unwrap();
    assert_eq!(labels::shared_set_owner(&c,2,10).unwrap(),1);
    assert!(!set_job(&c,1,10).unwrap()["labels"].as_array().unwrap().is_empty());
    c.execute("INSERT INTO label_list_m2m_item(label_list_id,item_id) VALUES(10,3)",[]).unwrap();
    assert!(labels::shared_set_owner(&c,2,10).is_err());
    c.execute("DELETE FROM label_list_m2m_item WHERE label_list_id=10 AND item_id=3",[]).unwrap();
    c.execute("INSERT INTO code(code,user_id,label_list_id) VALUES('private-blank',1,10)",[]).unwrap();
    assert!(labels::shared_set_owner(&c,2,10).is_err());
    c.execute("DELETE FROM code WHERE label_list_id=10",[]).unwrap();
    assert!(labels::shared_set_owner(&c,2,10).is_ok());
    c.execute("DELETE FROM access_grant",[]).unwrap();
    assert!(labels::shared_set_owner(&c,2,10).is_err());
}

#[test]
fn direct_print_uses_vector_html_and_can_exclude_partial_sheet(){
    let o=Options::read(&json!({"show_text":false})).unwrap();
    let cap=o.cols*o.rows;
    let labels=vec![Label{code:"ABC-42".into(),title:String::new()};cap*2+2];
    let all=String::from_utf8(render_html(&labels,&o,false).unwrap()).unwrap();
    let full=String::from_utf8(render_html(&labels,&o,true).unwrap()).unwrap();
    assert!(all.starts_with("<!doctype html>"));
    assert!(all.contains("@page{size:210mm 297mm;margin:0}"));
    assert_eq!(all.matches("<svg ").count(),3);
    assert_eq!(full.matches("<svg ").count(),2);
    assert_eq!(full.matches("<rect ").count(),cap*2);
    assert!(!full.contains("%PDF"));
    assert!(render_html(&labels[..cap-1],&o,true).is_err());
    let o=Options::read(&json!({})).unwrap();
    let labels=[Label{code:"ABC-42".into(),title:"Болт М6".into()}];
    let html=String::from_utf8(render_html(&labels,&o,false).unwrap()).unwrap();
    assert!(html.matches("<path ").count()>1);
    assert!(!html.contains("Болт М6"));
}

#[test]
fn label_text_preserves_measurements_and_balances_by_glyph_width(){
    assert_eq!(text_tokens("Зуммер активный HCM1203X, 3 В"),vec!["Зуммер","активный","HCM1203X,","3 В"]);
    assert_eq!(text_tokens("Резистор 4,7 кОм, 0.25 W"),vec!["Резистор","4,7 кОм,","0.25 W"]);
    assert_eq!(text_tokens("Размер 42.4 мм (5 V)"),vec!["Размер","42.4 мм","(5 V)"]);
    let raw=load_font("robotocondensedb").unwrap();
    let face=Face::parse(&raw,0).unwrap();
    let scale=18./f64::from(face.units_per_em());
    let tokens=text_tokens("AAAA AAAA AAAA AAAA AAAA");
    let cap=width(&face,"AAAA AAAA AAAA AAAA",scale).unwrap();
    let lines=wrap(&face,&tokens,scale,cap).unwrap().unwrap();
    assert_eq!(lines.len(),2);
    // Greedy wrapping would use four words plus one instead of two plus three.
    assert_eq!(lines.iter().map(|l|l.split_whitespace().count()).collect::<Vec<_>>(),vec![2,3]);
    let units=text_tokens("3 В");
    let narrow=width(&face,"3",scale).unwrap();
    assert!(wrap(&face,&units,scale,narrow).unwrap().is_none());
}

#[test]
fn a4_trial_labels_keep_models_and_units_intact(){
    let o=Options::read(&json!({
        "page_width":210,"page_height":297,"page_margin_left":0,"page_margin_right":0,
        "page_margin_top":0.1,"page_margin_bottom":0.1,"cell_width":70,"cell_height":42.4,
        "cell_pad_top":6,"cell_pad_right":6,"cell_pad_bottom":6,"cell_pad_left":6,
        "barcode_size":18,"barcode_text_gap":3,"font_size_min":7,"font_size_max":18,
        "font_size_step":0.5,"line_height_factor":1.2,"barcode_position":"left"
    })).unwrap();
    let raw=load_font(&o.font).unwrap();
    let face=Face::parse(&raw,0).unwrap();
    let w=o.cw-o.pl-o.pr-o.size-o.gap;let h=o.ch-o.pt-o.pb;
    let cases=[
        ("Транзистор IRF520N","IRF520N"),
        ("Транзистор 2SC9018-H","2SC9018-H"),
        ("Кнопка AL6-M (белый)","AL6-M"),
        ("Зуммер активный HCM1203X, 3 В","3 В"),
        ("Зуммер активный HCM1205X, 5 В","5 В"),
        ("Зуммер пассивный электромагнитный, 40 Ом","40 Ом"),
        ("Реле SRD-03VDC-SL-C","SRD-03VDC-SL-C"),
        ("Реле SRD-05VDC-SL-C","SRD-05VDC-SL-C"),
        ("Реле SRA-05VDC-CL","SRA-05VDC-CL"),
        ("Реле SRA-12VDC-CL","SRA-12VDC-CL"),
        ("Реле T73-24VDC (833H)","T73-24VDC"),
        ("Драйвер шагового двигателя A4988","A4988"),
        ("Драйвер шагового двигателя DRV8825 (готовый модуль)","DRV8825"),
    ];
    let mut labels=Vec::new();
    for (title,protected) in cases{
        let (size,lines)=fit_text(&face,&o,title,w,h).unwrap();
        assert_eq!(lines.join(" "),title);
        assert!(lines.iter().any(|l|l.contains(protected)),"{title}: {lines:?}");
        assert!(lines.iter().all(|l|width(&face,l,size/f64::from(face.units_per_em())).unwrap()<=w*MM));
        assert!(lines.len() as f64*size*o.line<=h*MM+1e-8);
        if title.starts_with("Реле SRD"){assert!(size<o.max);}
        if title.contains("электромагнитный"){assert!(lines.iter().any(|l|l.contains("электромагнитный")));}
        labels.push(Label{title:title.into(),code:format!("trial-{}",labels.len())});
    }
    assert!(render(&labels,&o).unwrap().starts_with(b"%PDF"));
    assert!(String::from_utf8(render_html(&labels,&o,false).unwrap()).unwrap().contains("<svg"));
    assert!(fit_text(&face,&o,"SRD-03VDC-SL-C",1.,h).is_err());
}

#[test]
fn balance_multiline_text_across_font_sizes_and_line_counts(){
    let o=Options::read(&json!({
        "page_width":210,"page_height":297,"page_margin_left":0,"page_margin_right":0,
        "page_margin_top":0.1,"page_margin_bottom":0.1,"cell_width":70,"cell_height":42.4,
        "cell_pad_top":6,"cell_pad_right":6,"cell_pad_bottom":6,"cell_pad_left":6,
        "barcode_size":18,"barcode_text_gap":3,"font_size_min":7,"font_size_max":18,
        "font_size_step":0.5,"line_height_factor":1.2,"barcode_position":"left"
    })).unwrap();
    let raw=load_font(&o.font).unwrap();
    let face=Face::parse(&raw,0).unwrap();
    let units=f64::from(face.units_per_em());
    let w=o.cw-o.pl-o.pr-o.size-o.gap;let h=o.ch-o.pt-o.pb;
    let title="Зуммер активный HCM1203X, 3 В";
    let initial=wrap(&face,&text_tokens(title),17.5/units,w*MM*0.98).unwrap().unwrap();
    assert_eq!(initial.len(),4);
    let (size,lines)=fit_text(&face,&o,title,w,h).unwrap();
    assert_eq!(lines,vec!["Зуммер активный","HCM1203X, 3 В"]);
    assert_eq!(size,13.);
    assert!(line_spread(&face,&lines,size/units).unwrap()<0.11);
    assert!(line_spread(&face,&initial,17.5/units).unwrap()>0.35);
    let (size,lines)=fit_text(&face,&o,"Драйвер шагового двигателя DRV8825 (готовый модуль)",w,h).unwrap();
    assert_eq!(lines,vec!["Драйвер шагового","двигателя DRV8825","(готовый модуль)"]);
    assert!(line_spread(&face,&lines,size/units).unwrap()<0.06);
    // Don't shrink ordinary readable two-line labels into a tiny single line.
    let (size,lines)=fit_text(&face,&o,"Транзистор IRF520N",w,h).unwrap();
    assert_eq!(size,18.);
    assert_eq!(lines,vec!["Транзистор","IRF520N"]);
    let (size,lines)=fit_text(&face,&o,"IRF520N",w,h).unwrap();
    assert_eq!(size,18.);
    assert_eq!(lines,vec!["IRF520N"]);
}
