fn main(){
    println!("cargo:rerun-if-changed=legacy/go/installer/windows/HomeStore-small.png");
    println!("cargo:rerun-if-changed=legacy/go/installer/windows/HomeStore-large.png");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref()==Ok("windows") {
        windows_icon();
    }
}
#[cfg(windows)]
fn windows_icon(){
    use std::{env,fs,io::Cursor,path::PathBuf};
    use image::{ImageFormat,imageops::FilterType};
    let small=image::load_from_memory(include_bytes!("legacy/go/installer/windows/HomeStore-small.png")).expect("Go tray artwork");
    let large=image::load_from_memory(include_bytes!("legacy/go/installer/windows/HomeStore-large.png")).expect("Go application artwork");
    // Match the final Go icon's frame sizes and source image selection.
    let sizes=[16u32,20,24,32,40,48,64,96,128,256];
    let mut frames=Vec::new();
    let mut dib_frames=Vec::new();
    for size in sizes{
        let src=if size<=48{&small}else{&large};
        let rgba=image::DynamicImage::ImageRgba8(src.resize_exact(size,size,FilterType::Lanczos3).to_rgba8());
        let mut dib=Vec::new();
        let stride=((size+31)/32*4) as usize;
        let mut mask=vec![0u8;stride*size as usize];
        dib.extend(40u32.to_le_bytes());dib.extend(size.to_le_bytes());dib.extend((size*2).to_le_bytes());
        dib.extend(1u16.to_le_bytes());dib.extend(32u16.to_le_bytes());
        dib.extend(0u32.to_le_bytes());dib.extend((size*size*4).to_le_bytes());dib.extend([0u8;16]);
        let pixels=rgba.to_rgba8();
        for y in (0..size).rev(){
            for x in 0..size{
                let [r,g,b,a]=pixels.get_pixel(x,y).0;
                dib.extend([b,g,r,a]);
                if a==0{mask[(size-1-y) as usize*stride+x as usize/8]|=1<<(7-x%8);}
            }
        }
        dib.extend(mask);dib_frames.push((size,dib));
        let mut bytes=Cursor::new(Vec::new());
        rgba.write_to(&mut bytes,ImageFormat::Png).expect("encode icon frame");
        frames.push((size,bytes.into_inner()));
    }
    let icon=|frames:Vec<(u32,Vec<u8>)>|{
    let mut ico=vec![0,0,1,0];ico.extend((frames.len() as u16).to_le_bytes());
    let mut offset=6+16*frames.len();
    for (size,png) in &frames{
        ico.extend([*size as u8,*size as u8,0,0]);ico.extend(1u16.to_le_bytes());ico.extend(32u16.to_le_bytes());
        ico.extend((png.len() as u32).to_le_bytes());ico.extend((offset as u32).to_le_bytes());offset+=png.len();
    }
    for (_,png) in frames{ico.extend(png)}
    ico};
    let out=PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let path=out.join("HomeStore.ico");
    fs::write(out.join("HomeStore-installer.ico"),icon(dib_frames)).expect("write NSIS icon");
    fs::write(&path,icon(frames)).expect("write HomeStore icon");
    winresource::WindowsResource::new().set_icon(path.to_str().expect("Unicode icon path"))
        .set("ProductName","HomeStore").set("FileDescription","HomeStore").set("OriginalFilename","HomeStore.exe")
        .compile().expect("compile HomeStore Windows resources");
}
