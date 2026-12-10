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
