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
