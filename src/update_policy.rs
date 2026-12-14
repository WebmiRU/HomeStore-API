//! Linux self-update is opt-in at build time, never inferred from config.json.
//! A system package, supervisor, privileged process or sandbox always wins.
use super::{Result,invalid};
use std::path::Path;
pub(super) fn distribution()->&'static str{env!("HOMESTORE_DISTRIBUTION")}
pub(super) fn installation_kind()->&'static str{
    #[cfg(target_os="linux")]
    {
        if container_kind()==Some("flatpak"){return "flatpak"}
        if container_kind()==Some("docker"){return "docker"}
        if distribution()=="portable"{
            if let Ok(exe)=std::env::current_exe().and_then(|p|p.canonicalize()){
                if let Some(kind)=package_owner(&exe){return kind}
            }
        }
    }
    distribution()
}
#[cfg(target_os="linux")]
fn container_kind()->Option<&'static str>{
    use std::{fs,env};
    if Path::new("/.flatpak-info").exists()||env::var_os("FLATPAK_ID").is_some(){return Some("flatpak")}
    if Path::new("/.dockerenv").exists()||Path::new("/run/.containerenv").exists()||
        env::var_os("container").is_some()||env::var_os("KUBERNETES_SERVICE_HOST").is_some()||
        Path::new("/run/systemd/container").exists(){return Some("docker")}
    if ["/proc/1/cgroup","/proc/self/cgroup"].iter().any(|p|fs::read_to_string(p).ok().is_some_and(|s|["docker","kubepods","libpod","lxc"].iter().any(|k|s.contains(k)))){return Some("docker")}
    None
}
#[cfg(target_os="linux")]
fn supervised()->bool{
    if ["INVOCATION_ID","NOTIFY_SOCKET","JOURNAL_STREAM","SYSTEMD_EXEC_PID","LISTEN_FDS"].iter().any(|k|std::env::var_os(k).is_some()){return true}
    let Ok(cgroup)=std::fs::read_to_string("/proc/self/cgroup")else{return true};
    cgroup.lines().any(|l|l.rsplit(':').next().is_some_and(|p|p.split('/').any(|part|part.ends_with(".service")&&!part.starts_with("user@"))))
}
#[cfg(target_os="linux")]
fn uid()->Option<u32>{
    let s=std::fs::read_to_string("/proc/self/status").ok()?;
    let ids=s.lines().find_map(|l|l.strip_prefix("Uid:"))?.split_whitespace().map(str::parse::<u32>).collect::<std::result::Result<Vec<_>,_>>().ok()?;
    if ids.len()!=4||ids.iter().any(|v|*v==0||*v!=ids[0]){return None}
    Some(ids[0])
}
#[cfg(target_os="linux")]
fn system_path(path:&Path)->bool{
    ["/usr","/bin","/sbin","/lib","/lib64","/etc","/var","/run","/proc","/sys","/dev","/nix","/snap","/app","/boot"].iter().any(|p|path.starts_with(p))
}
#[cfg(target_os="linux")]
fn package_owner(exe:&Path)->Option<&'static str>{
    // Query only trusted, absolute package-manager executables; no shell,
    // privilege escalation, package installation or database mutation.
    for (program,args,kind,db) in [
        ("/usr/bin/dpkg-query",&["-S","--"][..],"deb","/var/lib/dpkg/status"),
        ("/usr/bin/rpm",&["-qf","--"][..],"rpm","/var/lib/rpm"),
        ("/usr/bin/pacman",&["-Qo","--"][..],"package","/var/lib/pacman/local"),
    ]{
        let present=Path::new(program).is_file();
        let db_exists=Path::new(db).exists()||(kind=="rpm"&&Path::new("/usr/lib/sysimage/rpm").exists());
        if !present{if db_exists{return Some("package")}continue}
        match std::process::Command::new(program).args(args).arg(exe).env("LC_ALL","C").output(){
            Ok(o) if o.status.success()=>return Some(kind),
            Ok(o) if o.status.code()==Some(1)=>{
                let err=String::from_utf8_lossy(&o.stderr);let out=String::from_utf8_lossy(&o.stdout);
                let unowned=match kind{"deb"=>err.contains("no path found matching pattern"),"rpm"=>out.contains("is not owned by any package")||err.contains("is not owned by any package"),_=>err.contains("No package owns")};
                if !unowned{return Some("package")}
            }
            _=>return Some("package"),
        }
    }
    None
}
#[cfg(target_os="linux")]
fn writable_owned(path:&Path,uid:u32,dir:bool)->bool{
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path).ok().is_some_and(|m|!m.file_type().is_symlink()&&
        if dir{m.is_dir()&&m.uid()==uid&&m.mode()&0o300==0o300}else{m.is_file()&&m.uid()==uid&&m.mode()&0o200!=0&&m.nlink()==1})
}
// The root here is the TARGET installation, not the temporary controller.
fn check(root:&Path,restarting:bool,recovering:bool)->Option<&'static str>{
    #[cfg(target_os="linux")]
    {
        if let Some(kind)=container_kind(){return Some(kind)}
        if distribution()!="portable"{return Some(distribution())}
        if restarting&&supervised(){return Some("service")}
        let Some(uid)=uid()else{return Some("privileged")};
        let Ok(root)=root.canonicalize()else{return Some("permissions")};
        let exe=root.join("homestore");
        if system_path(&root){return Some("system_path")}
        if !writable_owned(&root,uid,true)||!writable_owned(&root.join("data"),uid,true){return Some("permissions")}
        if recovering{
            // A crash between renames may leave the executable in old/.
            // Recovery still requires an owned portable installation and
            // the existing transaction journal; recover_pending validates it.
            let old=root.join(".homestore-update-pending/old/homestore");
            if !writable_owned(&exe,uid,false)&&!writable_owned(&old,uid,false){return Some("permissions")}
        }else if !writable_owned(&exe,uid,false){return Some("permissions")}
        if let Some(kind)=package_owner(&exe){return Some(kind)}
    }
    #[cfg(not(target_os="linux"))]
    {let _=(root,restarting,recovering);}
    None
}
pub(super) fn block_reason(root:&Path,restarting:bool)->Option<&'static str>{check(root,restarting,false)}
pub(super) fn require_recovery(root:&Path)->Result<()>{
    if let Some(reason)=check(root,false,true){return Err(invalid("update",&format!("Восстановление Portable запрещено ({reason})")))}
    Ok(())
}
pub(super) fn require(root:&Path,restarting:bool)->Result<()>{
    if let Some(reason)=block_reason(root,restarting){
        return Err(invalid("update",&format!("Самостоятельное обновление запрещено для этой установки ({reason})")))
    }
    Ok(())
}
#[cfg(all(test,target_os="linux"))]
mod tests{
    use super::*;
    #[test]fn system_paths_are_never_portable(){
        for p in ["/usr/bin","/usr/local/bin","/etc/homestore","/var/lib/homestore","/nix/store/foo","/app/bin"]{assert!(system_path(Path::new(p)))}
        assert!(!system_path(Path::new("/home/user/homestore")));
        assert!(!system_path(Path::new("/opt/homestore")));
        assert!(!system_path(Path::new("/usr-home/homestore")));
    }
    #[test]fn unmanaged_build_cannot_replace_files(){
        if distribution()!="portable"{assert!(require(Path::new("/tmp"),false).is_err());}
        assert!(require(Path::new("/usr"),false).is_err());
    }
}
