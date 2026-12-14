//! Native Windows notification area, using the original Go artwork from the EXE.
use sha2::{Digest,Sha256};
use std::{cell::{Cell,RefCell},io,path::Path,ptr::{null,null_mut},thread,time::Duration};
use tokio::sync::oneshot;
use windows_sys::Win32::{
    Foundation::{CloseHandle,GetLastError,ERROR_ALREADY_EXISTS,HANDLE,HWND,LPARAM,LRESULT,WPARAM,POINT,RECT,WAIT_OBJECT_0},
    Graphics::Gdi::{GetStockObject,DEFAULT_GUI_FONT,InvalidateRect},
    System::{Console::{AttachConsole,ATTACH_PARENT_PROCESS,GetStdHandle,GetConsoleMode,SetConsoleMode,STD_OUTPUT_HANDLE,STD_ERROR_HANDLE,ENABLE_VIRTUAL_TERMINAL_PROCESSING},LibraryLoader::{GetModuleHandleW,LoadLibraryExW,LOAD_LIBRARY_SEARCH_SYSTEM32},
        Threading::{CreateMutexW,OpenProcess,WaitForSingleObject}},
    UI::{Shell::{Shell_NotifyIconW,ShellExecuteW,NOTIFYICONDATAW,NIF_MESSAGE,NIF_ICON,NIF_TIP,NIM_ADD,NIM_DELETE},
        WindowsAndMessaging::*},
};
const CLASS:&str="HomeStoreRustTray";
const TRAY:u32=WM_APP+1;
const OPEN:u32=WM_APP+2;
const SET_PORT:u32=WM_APP+3;
const LOG_CLASS:&str="HomeStoreRustConsole";
thread_local!{
    static PORT:Cell<u16>=const{Cell::new(0)};
    static HAS_TRAY:Cell<bool>=const{Cell::new(false)};
    static TASKBAR:Cell<u32>=const{Cell::new(0)};
    static DIRECTORY:RefCell<String>=const{RefCell::new(String::new())};
    static ICON:Cell<HICON>=const{Cell::new(null_mut())};
    static LOG_WINDOW:Cell<HWND>=const{Cell::new(null_mut())};
    static LOG_EDIT:Cell<HWND>=const{Cell::new(null_mut())};
    static LOG_REVISION:Cell<u64>=const{Cell::new(u64::MAX)};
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
    for _ in 0..50{
        let w=unsafe{window(&k)};
        if !w.is_null(){
            if !background&&unsafe{PostMessageW(w,OPEN,0,0)}==0{return Err(io::Error::last_os_error())}
            return Ok(None)
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(error("HomeStore is already running or starting; retry shortly"))
}
pub(crate) fn quit(path:&Path)->io::Result<()>{
    let k=key(path);let(_h,exists)=mutex(&k)?;
    if !exists{return Ok(())}
    unsafe{
        let mut w=window(&k);
        for _ in 0..50{
            if !w.is_null(){break}
            thread::sleep(Duration::from_millis(100));w=window(&k);
        }
        if w.is_null(){return Err(error("HomeStore control window is not available; close it manually"))}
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
pub(crate) fn attach_console(){unsafe{
    AttachConsole(ATTACH_PARENT_PROCESS);
    for stream in [STD_OUTPUT_HANDLE,STD_ERROR_HANDLE]{
        let h=GetStdHandle(stream);let mut mode=0;
        if GetConsoleMode(h,&mut mode)!=0{SetConsoleMode(h,mode|ENABLE_VIRTUAL_TERMINAL_PROCESSING);}
    }
}}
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
        let tip=wide(concat!("HomeStore v",env!("HOMESTORE_VERSION")));let len=tip.len().min(d.szTip.len()-1);d.szTip[..len].copy_from_slice(&tip[..len]);
    }
    Shell_NotifyIconW(if add{NIM_ADD}else{NIM_DELETE},&d)!=0
}
// RichEdit's CHARFORMATW ABI. Only foreground color is modified.
#[repr(C)]
struct CharFormat {
    size:u32, mask:u32, effects:u32, height:i32, offset:i32, color:u32,
    charset:u8, pitch:u8, face:[u16;32],
}
const SET_CHAR_FORMAT:u32=WM_USER+68;
const SET_BACKGROUND:u32=WM_USER+67;
const SET_SEL:u32=0x00b1;
const REPLACE_SEL:u32=0x00c2;
const SET_READ_ONLY:u32=0x00cf;
const SCROLL_CARET:u32=0x00b7;
fn rgb(r:u8,g:u8,b:u8)->u32{r as u32|((g as u32)<<8)|((b as u32)<<16)}
unsafe fn resize_log(w:HWND){
    let edit=LOG_EDIT.with(Cell::get);
    if edit.is_null(){return}
    let mut rect:RECT=std::mem::zeroed();
    if GetClientRect(w,&mut rect)!=0{MoveWindow(edit,0,0,rect.right-rect.left,rect.bottom-rect.top,1);}
}
unsafe fn refresh_log(){
    let w=LOG_WINDOW.with(Cell::get);let edit=LOG_EDIT.with(Cell::get);
    if w.is_null()||edit.is_null()||IsWindowVisible(w)==0{return}
    let Some((revision,lines))=crate::consolelog::snapshot(LOG_REVISION.with(Cell::get)) else{return};
    SendMessageW(edit,WM_SETREDRAW,0,0);
    SendMessageW(edit,SET_READ_ONLY,0,0);
    SetWindowTextW(edit,wide("").as_ptr());
    for (level,line) in lines{
        use crate::consolelog::Level;
        let color=if crate::consolelog::colors(){match level{Level::Info=>rgb(23,91,155),Level::Warn=>rgb(153,89,0),Level::Error=>rgb(179,27,42)}}else{rgb(0,0,0)};
        let mut fmt:CharFormat=std::mem::zeroed();
        fmt.size=std::mem::size_of::<CharFormat>() as u32;fmt.mask=0x40000000;fmt.color=color;
        SendMessageW(edit,SET_SEL,0x7fffffff,0x7fffffff);
        SendMessageW(edit,SET_CHAR_FORMAT,1,&fmt as *const CharFormat as LPARAM);
        let text=wide(&(line+"\r\n"));
        SendMessageW(edit,REPLACE_SEL,0,text.as_ptr() as LPARAM);
    }
    SendMessageW(edit,SET_READ_ONLY,1,0);
    SendMessageW(edit,SET_SEL,0x7fffffff,0x7fffffff);
    SendMessageW(edit,SCROLL_CARET,0,0);
    SendMessageW(edit,WM_SETREDRAW,1,0);
    InvalidateRect(edit,null(),1);
    LOG_REVISION.with(|r|r.set(revision));
}
unsafe extern "system" fn log_proc(w:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
    match msg{
        WM_SIZE=>{if wp==SIZE_MINIMIZED as usize{ShowWindow(w,SW_HIDE);}else{resize_log(w);}0},
        WM_CLOSE=>{ShowWindow(w,SW_HIDE);0},
        WM_DESTROY=>{LOG_WINDOW.with(|v|v.set(null_mut()));LOG_EDIT.with(|v|v.set(null_mut()));0},
        _=>DefWindowProcW(w,msg,wp,lp)
    }
}
unsafe fn create_log()->io::Result<HWND>{
    // RichEdit ships with Windows; do not load a DLL from the working directory.
    if LoadLibraryExW(wide("msftedit.dll").as_ptr(),null_mut(),LOAD_LIBRARY_SEARCH_SYSTEM32).is_null(){return Err(io::Error::last_os_error())}
    let instance=GetModuleHandleW(null());
    let class=wide(LOG_CLASS);
    let mut wc:WNDCLASSW=std::mem::zeroed();wc.hInstance=instance;wc.lpfnWndProc=Some(log_proc);
    wc.lpszClassName=class.as_ptr();wc.hIcon=ICON.with(Cell::get);wc.hCursor=LoadCursorW(null_mut(),IDC_ARROW);
    if RegisterClassW(&wc)==0&&GetLastError()!=1410{return Err(io::Error::last_os_error())}
    let w=CreateWindowExW(0,class.as_ptr(),wide("HomeStore — консоль").as_ptr(),WS_OVERLAPPEDWINDOW,
        CW_USEDEFAULT,CW_USEDEFAULT,900,600,null_mut(),null_mut(),instance,null());
    if w.is_null(){return Err(io::Error::last_os_error())}
    let edit=CreateWindowExW(WS_EX_CLIENTEDGE,wide("RICHEDIT50W").as_ptr(),wide("").as_ptr(),
        WS_CHILD|WS_VISIBLE|WS_VSCROLL|WS_TABSTOP|0x0004|0x0040|0x0800,
        0,0,1,1,w,null_mut(),instance,null());
    if edit.is_null(){let e=io::Error::last_os_error();DestroyWindow(w);return Err(e)}
    SendMessageW(edit,WM_SETFONT,GetStockObject(DEFAULT_GUI_FONT) as WPARAM,1);
    SendMessageW(edit,SET_BACKGROUND,0,rgb(255,255,255) as LPARAM);
    SendMessageW(edit,WM_USER+53,0,1024*1024);
    LOG_WINDOW.with(|v|v.set(w));LOG_EDIT.with(|v|v.set(edit));LOG_REVISION.with(|v|v.set(u64::MAX));
    resize_log(w);
    Ok(w)
}
unsafe fn toggle_log(){
    let mut w=LOG_WINDOW.with(Cell::get);
    if w.is_null(){match create_log(){Ok(hwnd)=>w=hwnd,Err(e)=>{show_error(&format!("Не удалось открыть консоль: {e}"));return}}}
    if IsWindowVisible(w)!=0{ShowWindow(w,SW_HIDE);}
    else{ShowWindow(w,SW_RESTORE);SetForegroundWindow(w);refresh_log();}
}

unsafe fn menu(w:HWND){
    let h=CreatePopupMenu();if h.is_null(){return}
    AppendMenuW(h,MF_STRING,1,wide("Открыть HomeStore").as_ptr());
    let log=LOG_WINDOW.with(Cell::get);
    let title=if !log.is_null()&&IsWindowVisible(log)!=0{"Скрыть консоль"}else{"Показать консоль"};
    AppendMenuW(h,MF_STRING,4,wide(title).as_ptr());
    AppendMenuW(h,MF_STRING,2,wide("Открыть папку программы").as_ptr());
    AppendMenuW(h,MF_SEPARATOR,0,null());
    AppendMenuW(h,MF_STRING,3,wide("Завершить работу").as_ptr());
    let mut pt=POINT{x:0,y:0};GetCursorPos(&mut pt);SetForegroundWindow(w);
    let id=TrackPopupMenu(h,TPM_RETURNCMD|TPM_RIGHTBUTTON,pt.x,pt.y,0,w,null());
    DestroyMenu(h);PostMessageW(w,WM_NULL,0,0);
    match id{1=>open_browser(),2=>DIRECTORY.with(|p|shell_open(&p.borrow())),3=>{PostMessageW(w,WM_CLOSE,0,0);},4=>toggle_log(),_=>{}}
}
unsafe extern "system" fn wndproc(w:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
    if msg!=0&&HAS_TRAY.with(Cell::get)&&TASKBAR.with(Cell::get)==msg{notification(w,true);return 0}
    match msg{
        TRAY=>{if HAS_TRAY.with(Cell::get){match lp as u32{WM_LBUTTONDBLCLK=>open_browser(),WM_RBUTTONUP=>menu(w),_=>{}}}0},
        OPEN=>{open_browser();0},
        SET_PORT=>{PORT.with(|p|p.set(wp as u16));0},
        WM_TIMER=>{refresh_log();0},
        WM_QUERYENDSESSION=>1,
        WM_ENDSESSION=>{if wp!=0{DestroyWindow(w);}0},
        WM_CLOSE=>{DestroyWindow(w);0},
        WM_DESTROY=>{if HAS_TRAY.with(Cell::get){KillTimer(w,1);let log=LOG_WINDOW.with(Cell::get);if !log.is_null(){DestroyWindow(log);}notification(w,false);}PostQuitMessage(0);0},
        _=>DefWindowProcW(w,msg,wp,lp)
    }
}
pub(crate) struct Tray{hwnd:usize,thread:Option<thread::JoinHandle<()>>}
impl Tray{
    pub(crate) fn set_port(&self,port:u16){unsafe{PostMessageW(self.hwnd as HWND,SET_PORT,port as WPARAM,0);}}
}
impl Drop for Tray{
    fn drop(&mut self){
        if let Some(t)=self.thread.take(){
            if !t.is_finished(){unsafe{PostMessageW(self.hwnd as HWND,WM_CLOSE,0,0);}}
            let _=t.join();
        }
    }
}
pub(crate) fn start(path:&Path,port:u16,background:bool,console:bool)->io::Result<(Tray,oneshot::Receiver<()>)>{
    let k=key(path);let directory=path.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new(".")).canonicalize()?.to_string_lossy().into_owned();
    let (ready,wait)=std::sync::mpsc::sync_channel::<io::Result<usize>>(1);
    let (stopped,stop)=oneshot::channel();
    let t=thread::Builder::new().name("homestore-control".into()).spawn(move||unsafe{
        PORT.with(|p|p.set(port));DIRECTORY.with(|p|*p.borrow_mut()=directory);
        HAS_TRAY.with(|v|v.set(!console));
        if !console{TASKBAR.with(|m|m.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr())));}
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
        if !console{
            if !notification(w,true){warnln!("HomeStore tray icon not available yet");}
            if SetTimer(w,1,500,None)==0{let e=io::Error::last_os_error();DestroyWindow(w);let _=ready.send(Err(e));return}
        }
        if ready.send(Ok(w as usize)).is_err(){DestroyWindow(w);return}
        if !background&&!console{open_browser();}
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
