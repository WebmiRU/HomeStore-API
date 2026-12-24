fn git(args: &[&str]) -> Option<String> {
    let output=std::process::Command::new("git").args(args).output().ok()?;
    if !output.status.success(){return None}
    String::from_utf8(output.stdout).ok().map(|s|s.trim().to_owned())
}
fn stable_tag(tag:&str)->bool{
    let Some(version)=tag.strip_prefix('v') else{return false};
    let parts:Vec<_>=version.split('.').collect();
    parts.len()==3 && parts.iter().all(|p|!p.is_empty() && p.bytes().all(|c|c.is_ascii_digit()) && (*p=="0" || !p.starts_with('0')) && p.parse::<u32>().is_ok())
}
fn version()->String{
    for name in ["HEAD","refs/heads","refs/tags","packed-refs"]{
        if let Some(path)=git(&["rev-parse","--git-path",name]){
            println!("cargo:rerun-if-changed={path}");
        }
    }
    // A normal commit updates the branch ref, not the contents of HEAD.
    if let Some(reference)=git(&["symbolic-ref","-q","HEAD"]){
        if let Some(path)=git(&["rev-parse","--git-path",&reference]){
            println!("cargo:rerun-if-changed={path}");
        }
    }
    // The packaging scripts supply the exact identity as an additional Cargo
    // fingerprint, independent of filesystem timestamps and packed refs.
    println!("cargo:rerun-if-env-changed=HOMESTORE_BUILD_IDENTITY");
    let commit=git(&["rev-parse","HEAD"]).unwrap_or_else(||"unknown".into());
    let tags=git(&["tag","--points-at","HEAD"]).unwrap_or_default();
    let tags:Vec<_>=tags.lines().filter(|t|stable_tag(t)).collect();
    assert!(tags.len()<=1,"Multiple release tags on HEAD");
    let version=tags.first().map(|t|t[1..].to_owned()).unwrap_or_else(||format!("0.0.0-dev+{}", &commit[..commit.len().min(12)]));
    if let Ok(expected)=std::env::var("HOMESTORE_BUILD_IDENTITY"){
        assert_eq!(expected,format!("{version}/{commit}"),"Git identity changed during the build; retry with a stable checkout");
    }
    println!("cargo:rustc-env=HOMESTORE_VERSION={version}");
    println!("cargo:rustc-env=HOMESTORE_COMMIT={commit}");
    version
}
fn main(){
    let _version=version();
    println!("cargo:rerun-if-env-changed=HOMESTORE_DISTRIBUTION");
    let os=std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let distribution=std::env::var("HOMESTORE_DISTRIBUTION").unwrap_or_else(|_|if os=="windows"{"windows".into()}else{"unmanaged".into()});
    assert!(matches!((os.as_str(),distribution.as_str()),("windows","windows")|("linux","portable"|"deb"|"rpm"|"flatpak"|"docker"|"unmanaged"))||distribution=="unmanaged","Invalid HomeStore distribution for target OS");
    println!("cargo:rustc-env=HOMESTORE_DISTRIBUTION={distribution}");
    println!("cargo:rerun-if-changed=legacy/go/installer/windows/HomeStore-small.png");
    println!("cargo:rerun-if-changed=legacy/go/installer/windows/HomeStore-large.png");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref()==Ok("windows") {
        windows_icon(&_version);
    }
}
#[cfg(windows)]
fn windows_icon(version:&str){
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
    // Windows stores a four-part numeric version alongside the full text.
    // The full version retains the development commit suffix.
    let numeric=version.split('-').next().unwrap();
    let parts:Vec<u16>=numeric.split('.').map(|s|s.parse::<u16>().expect("Windows version components must be in 0..=65535")).collect();
    assert_eq!(parts.len(),3,"Expected a three-part HomeStore version");
    let fixed=(u64::from(parts[0])<<48)|(u64::from(parts[1])<<32)|(u64::from(parts[2])<<16);
    winresource::WindowsResource::new()
        .set("FileVersion",version).set("ProductVersion",version)
        .set_version_info(winresource::VersionInfo::FILEVERSION,fixed)
        .set_version_info(winresource::VersionInfo::PRODUCTVERSION,fixed)
        .set_icon(path.to_str().expect("Unicode icon path"))
        .set("ProductName","HomeStore").set("FileDescription","HomeStore").set("OriginalFilename","HomeStore.exe")
        .compile().expect("compile HomeStore Windows resources");
}
