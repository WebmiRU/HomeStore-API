use super::*;
#[test]
fn raster_cover_contain_and_no_upscale(){
    let im=image::DynamicImage::new_rgba8(100,50);
    let mut input=Cursor::new(Vec::new());im.write_to(&mut input,image::ImageFormat::Png).unwrap();
    let cover=render(input.get_ref(),22,22,true).unwrap();
    let im=image::load_from_memory(&cover).unwrap();assert_eq!((im.width(),im.height()),(22,22));
    let contain=render(input.get_ref(),38,38,false).unwrap();
    let im=image::load_from_memory(&contain).unwrap();assert_eq!((im.width(),im.height()),(38,19));
    assert!(render(input.get_ref(),120,120,true).is_err());
}

#[tokio::test]
async fn http_thumbnail_and_original_are_distinct(){
    use crate::{App,router};
    use tower::ServiceExt;
    use axum::{body::{Body,to_bytes},http::Request};
    use std::sync::Arc;
    use sha2::{Digest,Sha256};
    let c=crate::tests::fixture();
    let dir=std::env::temp_dir().join(format!("homestore-thumbs-{}",crate::item_write::fresh_code().unwrap()));
    fs::create_dir_all(dir.join("images/src")).unwrap();
    fs::write(dir.join("index.html"),"<html>HomeStore</html>").unwrap();
    let root=dir.canonicalize().unwrap();
    let mut png=Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(160,100).write_to(&mut png,image::ImageFormat::Png).unwrap();
    let png=png.into_inner();
    let hash=format!("{:x}",Sha256::digest(&png));
    let path=format!("images/src/{hash}.png");
    fs::write(root.join(&path),&png).unwrap();
    c.execute("INSERT INTO image(id,path,sha256,mime,width,height,size) VALUES(10,?1,?2,'image/png',160,100,?3)",rusqlite::params![path,hash,png.len() as i64]).unwrap();
    c.execute("INSERT INTO image_m2m_item(image_id,item_id,weight) VALUES(10,1,0)",[]).unwrap();
    let mut state=App{db:Arc::new(Mutex::new(c)),owner:1,port:8082,frontend:Some(root.clone()),image_root:Some(root.clone()),request_token:None,login_limit:Default::default()};
    let app=router(state.clone());
    async fn req(app:&axum::Router,path:&str)->axum::response::Response{
        app.clone().oneshot(Request::builder().uri(path).header("host","127.0.0.1:8082").header("sec-fetch-site","same-origin").body(Body::empty()).unwrap()).await.unwrap()
    }
    let r=req(&app,&format!("/files/{path}")).await;
    assert_eq!(r.status(),200);assert_eq!(r.headers()["content-type"],"image/png");
    assert_eq!(to_bytes(r.into_body(),1024*1024).await.unwrap().as_ref(),png.as_slice());
    let url=format!("/files/images/src/thumb/22x22_cover/{hash}");
    let r=req(&app,&url).await;
    assert_eq!(r.status(),200);assert_eq!(r.headers()["content-type"],"image/webp");
    let bytes=to_bytes(r.into_body(),1024*1024).await.unwrap();
    let thumb=image::load_from_memory(&bytes).unwrap();
    assert_eq!((thumb.width(),thumb.height()),(22,22));
    assert!(root.join(format!("images/rust-thumbnails/22x22_cover/{hash}.webp")).is_file());
    let r=req(&app,&format!("/image/22x22_cover/{hash}")).await;
    assert_eq!(r.status(),307);assert_eq!(r.headers()["location"].to_str().unwrap(),url);
    let r=req(&app,&url).await;
    assert_eq!(to_bytes(r.into_body(),1024*1024).await.unwrap(),bytes);
    let cache=root.join(format!("images/rust-thumbnails/22x22_cover/{hash}.webp"));
    fs::write(&cache,b"broken cache").unwrap();
    let r=req(&app,&url).await;
    assert_eq!(r.status(),200);
    assert_eq!(to_bytes(r.into_body(),1024*1024).await.unwrap(),bytes);
    assert_eq!(fs::read(&cache).unwrap().as_slice(),bytes.as_ref());
    let mut truncated=bytes.to_vec();truncated.pop();
    fs::write(&cache,truncated).unwrap();
    let r=req(&app,&url).await;
    assert_eq!(r.status(),200);
    assert_eq!(to_bytes(r.into_body(),1024*1024).await.unwrap(),bytes);
    assert_eq!(fs::read(root.join(&path)).unwrap(),png);
    state.owner=2;
    assert_eq!(req(&router(state),&url).await.status(),404);
    fs::remove_dir_all(dir).unwrap();
}
