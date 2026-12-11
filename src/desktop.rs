//! Native Windows notification area, using the original Go artwork from the EXE.
use sha2::{Digest,Sha256};
use std::{cell::{Cell,RefCell},io,path::Path,ptr::{null,null_mut},thread,time::Duration};
use tokio::sync::oneshot;
use windows_sys::Win32::{
    Foundation::{CloseHandle,GetLastError,ERROR_ALREADY_EXISTS,HANDLE,HWND,LPARAM,LRESULT,WPARAM,POINT,WAIT_OBJECT_0},
    System::{Console::{AttachConsole,ATTACH_PARENT_PROCESS},LibraryLoader::GetModuleHandleW,
        Threading::{CreateMutexW,OpenProcess,WaitForSingleObject}},
    UI::{Shell::{Shell_NotifyIconW,ShellExecuteW,NOTIFYICONDATAW,NIF_MESSAGE,NIF_ICON,NIF_TIP,NIM_ADD,NIM_DELETE},
        WindowsAndMessaging::*},
};
const CLASS:&str="HomeStoreRustTray";
const TRAY:u32=WM_APP+1;
const OPEN:u32=WM_APP+2;
thread_local!{
    static PORT:Cell<u16>=const{Cell::new(0)};
    static TASKBAR:Cell<u32>=const{Cell::new(0)};
    static DIRECTORY:RefCell<String>=const{RefCell::new(String::new())};
    static ICON:Cell<HICON>=const{Cell::new(null_mut())};
}
fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
fn error(s:&str)->io::Error{io::Error::other(s)}
fn key(path:&Path)->String{
    let parent=path.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let dir=parent.canonicalize().unwrap_or_else(|_|std::env::current_dir().unwrap_or_default().join(parent));
    let name=path.file_name().unwrap_or_default();
    let identity=dir.join(name).to_string_lossy().to_lowercase();
    format!("HomeStoreRust-{:x}",Sha256::digest(identity.as_bytes()))
}
unsafe fn window(k:&str)->HWND{FindWindowW(wide(CLASS).as_ptr(),wide(k).as_ptr())}
struct Handle(HANDLE);
impl Drop for Handle{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
pub(crate) struct Instance{_handle:Handle}
fn mutex(k:&str)->io::Result<(Handle,bool)>{
    unsafe{
        let h=CreateMutexW(null(),0,wide(&format!("Local\\{k}")).as_ptr());
        let e=GetLastError();
        if h.is_null(){return Err(io::Error::from_raw_os_error(e as i32))}
        Ok((Handle(h),e==ERROR_ALREADY_EXISTS))
    }
}
pub(crate) fn acquire(path:&Path,background:bool)->io::Result<Option<Instance>>{
    let k=key(path);let(h,exists)=mutex(&k)?;
    if !exists{return Ok(Some(Instance{_handle:h}))}
    for _ in 0..20{
        let w=unsafe{window(&k)};
        if !w.is_null(){
            if !background&&unsafe{PostMessageW(w,OPEN,0,0)}==0{return Err(io::Error::last_os_error())}
            return Ok(None)
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(error("HomeStore already runs in console mode or is starting; close it first"))
}
pub(crate) fn quit(path:&Path)->io::Result<()>{
    let k=key(path);let(_h,exists)=mutex(&k)?;
    if !exists{return Ok(())}
    unsafe{
        let w=window(&k);
        if w.is_null(){return Err(error("HomeStore is running without a tray window; close it manually"))}
        let mut pid=0;GetWindowThreadProcessId(w,&mut pid);
        if pid==0{return Err(error("Cannot identify HomeStore process"))}
        // SYNCHRONIZE, only for waiting on this process, never termination.
        let h=OpenProcess(0x00100000,0,pid);
        if h.is_null(){return Err(io::Error::last_os_error())}
        let process=Handle(h);
        if PostMessageW(w,WM_CLOSE,0,0)==0{return Err(io::Error::last_os_error())}
        if WaitForSingleObject(process.0,30000)!=WAIT_OBJECT_0{return Err(error("HomeStore did not stop gracefully; close active requests and retry"))}
        Ok(())
    }
}
pub(crate) fn attach_console(){unsafe{AttachConsole(ATTACH_PARENT_PROCESS);}}
pub(crate) fn show_error(message:&str){unsafe{MessageBoxW(null_mut(),wide(message).as_ptr(),wide("HomeStore").as_ptr(),MB_OK|MB_ICONERROR);}}
fn shell_open(target:&str){
    unsafe{
        let result=ShellExecuteW(null_mut(),wide("open").as_ptr(),wide(target).as_ptr(),null(),null(),SW_SHOWNORMAL);
        if (result as isize)<=32{show_error("Не удалось открыть выбранный адрес.");}
    }
}
fn open_browser(){let port=PORT.with(Cell::get);if port>0{shell_open(&format!("http://127.0.0.1:{port}/"))}}
unsafe fn notification(w:HWND,add:bool)->bool{
    let mut d:NOTIFYICONDATAW=std::mem::zeroed();
    d.cbSize=std::mem::size_of::<NOTIFYICONDATAW>() as u32;d.hWnd=w;d.uID=1;
    if add{
        d.uFlags=NIF_MESSAGE|NIF_ICON|NIF_TIP;d.uCallbackMessage=TRAY;d.hIcon=ICON.with(Cell::get);
        let tip=wide("HomeStore");d.szTip[..tip.len()].copy_from_slice(&tip);
    }
    Shell_NotifyIconW(if add{NIM_ADD}else{NIM_DELETE},&d)!=0
}
unsafe fn menu(w:HWND){
    let h=CreatePopupMenu();if h.is_null(){return}
    AppendMenuW(h,MF_STRING,1,wide("Открыть HomeStore").as_ptr());
    AppendMenuW(h,MF_STRING,2,wide("Открыть папку программы").as_ptr());
    AppendMenuW(h,MF_SEPARATOR,0,null());
    AppendMenuW(h,MF_STRING,3,wide("Завершить работу").as_ptr());
    let mut pt=POINT{x:0,y:0};GetCursorPos(&mut pt);SetForegroundWindow(w);
    let id=TrackPopupMenu(h,TPM_RETURNCMD|TPM_RIGHTBUTTON,pt.x,pt.y,0,w,null());
    DestroyMenu(h);PostMessageW(w,WM_NULL,0,0);
    match id{1=>open_browser(),2=>DIRECTORY.with(|p|shell_open(&p.borrow())),3=>{PostMessageW(w,WM_CLOSE,0,0);},_=>{}}
}
unsafe extern "system" fn wndproc(w:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
    if msg!=0&&TASKBAR.with(Cell::get)==msg{notification(w,true);return 0}
    match msg{
        TRAY=>{match lp as u32{WM_LBUTTONDBLCLK=>open_browser(),WM_RBUTTONUP=>menu(w),_=>{}}0},
        OPEN=>{open_browser();0},
        WM_QUERYENDSESSION=>1,
        WM_ENDSESSION=>{if wp!=0{DestroyWindow(w);}0},
        WM_CLOSE=>{DestroyWindow(w);0},
        WM_DESTROY=>{notification(w,false);PostQuitMessage(0);0},
        _=>DefWindowProcW(w,msg,wp,lp)
    }
}
pub(crate) struct Tray{hwnd:usize,thread:Option<thread::JoinHandle<()>>}
impl Drop for Tray{
    fn drop(&mut self){
        if let Some(t)=self.thread.take(){
            if !t.is_finished(){unsafe{PostMessageW(self.hwnd as HWND,WM_CLOSE,0,0);}}
            let _=t.join();
        }
    }
}
pub(crate) fn start(path:&Path,port:u16,background:bool)->io::Result<(Tray,oneshot::Receiver<()>)>{
    let k=key(path);let directory=path.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new(".")).canonicalize()?.to_string_lossy().into_owned();
    let (ready,wait)=std::sync::mpsc::sync_channel::<io::Result<usize>>(1);
    let (stopped,stop)=oneshot::channel();
    let t=thread::Builder::new().name("homestore-tray".into()).spawn(move||unsafe{
        PORT.with(|p|p.set(port));DIRECTORY.with(|p|*p.borrow_mut()=directory);
        TASKBAR.with(|m|m.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr())));
        let class=wide(CLASS);let title=wide(&k);let instance=GetModuleHandleW(null());
        // Load the small frame, at the system tray size, rather than scaling
        // down the full warehouse illustration.
        let ico=LoadImageW(instance,1usize as *const u16,IMAGE_ICON,GetSystemMetrics(SM_CXSMICON),GetSystemMetrics(SM_CYSMICON),LR_SHARED) as HICON;
        let icon=if ico.is_null(){LoadIconW(null_mut(),IDI_APPLICATION)}else{ico};ICON.with(|i|i.set(icon));
        let mut wc:WNDCLASSW=std::mem::zeroed();wc.hInstance=instance;wc.lpfnWndProc=Some(wndproc);wc.lpszClassName=class.as_ptr();wc.hIcon=icon;
        if RegisterClassW(&wc)==0{let _=ready.send(Err(io::Error::last_os_error()));return}
        let w=CreateWindowExW(0,class.as_ptr(),title.as_ptr(),0,0,0,0,0,null_mut(),null_mut(),instance,null());
        if w.is_null(){let _=ready.send(Err(io::Error::last_os_error()));return}
        // Explorer can start after logon; TaskbarCreated re-adds the icon.
        if !notification(w,true){eprintln!("HomeStore tray icon not available yet");}
        if ready.send(Ok(w as usize)).is_err(){DestroyWindow(w);return}
        if !background{open_browser();}
        let mut msg:MSG=std::mem::zeroed();
        loop{let result=GetMessageW(&mut msg,null_mut(),0,0);if result<=0{break}TranslateMessage(&msg);DispatchMessageW(&msg);}
        if IsWindow(w)!=0{DestroyWindow(w);}
        let _=stopped.send(());
    })?;
    match wait.recv(){
        Ok(Ok(hwnd))=>Ok((Tray{hwnd,thread:Some(t)},stop)),
        Ok(Err(e))=>{let _=t.join();Err(e)},
        Err(_)=>{let _=t.join();Err(error("Tray startup failed"))}
    }
}
