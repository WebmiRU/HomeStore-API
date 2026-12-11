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
