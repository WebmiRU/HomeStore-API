package main

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"syscall"
	"unsafe"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/consolelog"
	"golang.org/x/sys/windows"
)

var (
	user32           = windows.NewLazySystemDLL("user32.dll")
	shell32          = windows.NewLazySystemDLL("shell32.dll")
	gdi32            = windows.NewLazySystemDLL("gdi32.dll")
	procDefWindow    = user32.NewProc("DefWindowProcW")
	procShowWindow   = user32.NewProc("ShowWindow")
	procSendMessage  = user32.NewProc("SendMessageW")
	procPostMessage  = user32.NewProc("PostMessageW")
	procCreateWindow = user32.NewProc("CreateWindowExW")
	procNotify       = shell32.NewProc("Shell_NotifyIconW")
)

const (
	wmSize            = 0x0005
	wmClose           = 0x0010
	wmDestroy         = 0x0002
	wmTimer           = 0x0113
	wmQueryEndSession = 0x0011
	wmEndSession      = 0x0016
	wmTray            = 0x8001
	wmLeftDoubleClick = 0x0203
	wmRightUp         = 0x0205
	swHide            = 0
	swRestore         = 9
)

type windowClass struct {
	Size, Style                        uint32
	Proc                               uintptr
	ClassExtra, WindowExtra            int32
	Instance, Icon, Cursor, Background uintptr
	Menu, Name                         *uint16
	SmallIcon                          uintptr
}

type point struct{ X, Y int32 }
type rectangle struct{ Left, Top, Right, Bottom int32 }
type message struct {
	Window         uintptr
	Message        uint32
	WParam, LParam uintptr
	Time           uint32
	Point          point
	Private        uint32
}

type notifyIcon struct {
	Size                uint32
	Window              uintptr
	ID, Flags, Callback uint32
	Icon                uintptr
	Tip                 [128]uint16
	State, StateMask    uint32
	Info                [256]uint16
	Version             uint32
	Title               [64]uint16
	InfoFlags           uint32
	GUID                [16]byte
	BalloonIcon         uintptr
}

func wide(s string) *uint16 {
	p, err := windows.UTF16PtrFromString(strings.ReplaceAll(s, "\x00", ""))
	if err != nil {
		panic(err)
	}
	return p
}

func shellOpen(target string) error {
	if target == "" {
		return errors.New("HTTP server is not ready")
	}
	verb, path := wide("open"), wide(target)
	r, _, _ := shell32.NewProc("ShellExecuteW").Call(0, uintptr(unsafe.Pointer(verb)), uintptr(unsafe.Pointer(path)), 0, 0, 1)
	runtime.KeepAlive(verb)
	runtime.KeepAlive(path)
	if r <= 32 {
		return fmt.Errorf("ShellExecute failed (%d)", r)
	}
	return nil
}

func showError(err error) {
	title, body := wide("HomeStore"), wide(err.Error())
	user32.NewProc("MessageBoxW").Call(0, uintptr(unsafe.Pointer(body)), uintptr(unsafe.Pointer(title)), 0x10)
	runtime.KeepAlive(title)
	runtime.KeepAlive(body)
}

// Keep the log viewer bounded; no unbounded accumulation in a long-lived tray.
type logBuffer struct {
	mu       sync.Mutex
	data     []byte
	revision uint64
}

func (b *logBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.data = append(b.data, p...)
	const max = 128 << 10
	if len(b.data) > max {
		tail := b.data[len(b.data)-max:]
		if i := bytes.IndexByte(tail, '\n'); i >= 0 {
			tail = tail[i+1:]
		}
		b.data = append([]byte(nil), tail...)
	}
	b.revision++
	return len(p), nil
}

func (b *logBuffer) snapshot(previous uint64) (string, uint64, bool) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if previous == b.revision {
		return "", previous, false
	}
	return strings.ReplaceAll(strings.ToValidUTF8(string(b.data), "\uFFFD"), "\n", "\r\n"), b.revision, true
}

type desktopWindow struct {
	hwnd, edit                      uintptr
	large, small                    uintptr
	taskbarCreated                  uint32
	notification                    notifyIcon
	cancel                          context.CancelFunc
	ready                           <-chan string
	done                            <-chan error
	instance                        *instance
	log                             *logBuffer
	revision                        uint64
	address, directory              string
	openWhenReady                   bool
	result                          error
	finished, added, fallbackWindow bool
}

func runDesktop(config string, i *instance, run serverRunner, openBrowser bool) (err error) {
	// All HWND operations and window callbacks run on a single OS thread.
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	defer func() {
		if err != nil {
			showError(err)
		}
	}()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	log := &logBuffer{}
	consolelog.SetupWriter(log, false)
	defer consolelog.Setup(false)
	ready := make(chan string, 1)
	done := make(chan error, 1)
	absolute, err := filepath.Abs(config)
	if err != nil {
		return err
	}
	d := &desktopWindow{
		cancel: cancel, ready: ready, done: done, instance: i,
		log: log, directory: filepath.Dir(absolute), openWhenReady: openBrowser,
	}
	if err = d.create(); err != nil {
		return err
	}
	defer d.cleanup()
	go func() { done <- run(ctx, func(url string) { ready <- url }, true) }()
	defer func() {
		cancel()
		if !d.finished {
			runErr := <-done
			if err == nil {
				err = runErr
			}
		}
	}()
	for {
		var m message
		r, _, e := user32.NewProc("GetMessageW").Call(uintptr(unsafe.Pointer(&m)), 0, 0, 0)
		if int32(r) == -1 {
			return fmt.Errorf("GetMessageW: %w", e)
		}
		if r == 0 {
			return d.result
		}
		user32.NewProc("TranslateMessage").Call(uintptr(unsafe.Pointer(&m)))
		user32.NewProc("DispatchMessageW").Call(uintptr(unsafe.Pointer(&m)))
	}
}

func (d *desktopWindow) create() error {
	module, _, e := kernel.NewProc("GetModuleHandleW").Call(0)
	if module == 0 {
		return e
	}
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	p := wide(exe)
	shell32.NewProc("ExtractIconExW").Call(uintptr(unsafe.Pointer(p)), 0, uintptr(unsafe.Pointer(&d.large)), uintptr(unsafe.Pointer(&d.small)), 1)
	runtime.KeepAlive(p)
	if d.large == 0 {
		d.large, _, _ = user32.NewProc("LoadIconW").Call(0, 32512)
	}
	if d.small == 0 {
		d.small = d.large
	}
	name := wide("HomeStoreLogWindow")
	cursor, _, _ := user32.NewProc("LoadCursorW").Call(0, 32512)
	class := windowClass{
		Proc: syscall.NewCallback(d.windowProc), Instance: module, Icon: d.large,
		SmallIcon: d.small, Cursor: cursor, Background: 6, Name: name,
	}
	class.Size = uint32(unsafe.Sizeof(class))
	atom, _, e := user32.NewProc("RegisterClassExW").Call(uintptr(unsafe.Pointer(&class)))
	if atom == 0 {
		return fmt.Errorf("register log window: %w", e)
	}
	title := wide("HomeStore — консоль")
	d.hwnd, _, e = procCreateWindow.Call(0, uintptr(unsafe.Pointer(name)), uintptr(unsafe.Pointer(title)), 0x00cf0000, 0x80000000, 0x80000000, 900, 600, 0, 0, module, 0)
	runtime.KeepAlive(name)
	runtime.KeepAlive(title)
	if d.hwnd == 0 {
		return fmt.Errorf("create log window: %w", e)
	}
	editClass, empty := wide("EDIT"), wide("")
	d.edit, _, e = procCreateWindow.Call(0x200, uintptr(unsafe.Pointer(editClass)), uintptr(unsafe.Pointer(empty)), 0x50200844, 0, 0, 1, 1, d.hwnd, 0, module, 0)
	runtime.KeepAlive(editClass)
	runtime.KeepAlive(empty)
	if d.edit == 0 {
		d.cleanup()
		return fmt.Errorf("create log control: %w", e)
	}
	font, _, _ := gdi32.NewProc("GetStockObject").Call(17)
	procSendMessage.Call(d.edit, 0x0030, font, 1)
	procSendMessage.Call(d.edit, 0x00c5, 0x7ffffffe, 0)
	d.resize()
	taskbar := wide("TaskbarCreated")
	m, _, _ := user32.NewProc("RegisterWindowMessageW").Call(uintptr(unsafe.Pointer(taskbar)))
	runtime.KeepAlive(taskbar)
	d.taskbarCreated = uint32(m)
	d.notification = notifyIcon{Window: d.hwnd, ID: 1, Flags: 7, Callback: wmTray, Icon: d.small}
	d.notification.Size = uint32(unsafe.Sizeof(d.notification))
	copy(d.notification.Tip[:], windows.StringToUTF16("HomeStore"))
	if !d.addIcon() {
		// Explorer may not have created its notification area during logon.
		// Keep an accessible log window until the icon can be registered.
		d.fallbackWindow = true
		procShowWindow.Call(d.hwnd, swRestore)
	}
	timer, _, e := user32.NewProc("SetTimer").Call(d.hwnd, 1, 250, 0)
	if timer == 0 {
		d.cleanup()
		return fmt.Errorf("create tray timer: %w", e)
	}
	return nil
}

func (d *desktopWindow) addIcon() bool {
	r, _, _ := procNotify.Call(0, uintptr(unsafe.Pointer(&d.notification)))
	d.added = r != 0
	return d.added
}

func (d *desktopWindow) cleanup() {
	if d.hwnd != 0 {
		user32.NewProc("KillTimer").Call(d.hwnd, 1)
		if d.added {
			procNotify.Call(2, uintptr(unsafe.Pointer(&d.notification)))
			d.added = false
		}
		user32.NewProc("DestroyWindow").Call(d.hwnd)
		d.hwnd = 0
	}
}

func (d *desktopWindow) resize() {
	if d.edit == 0 {
		return
	}
	var r rectangle
	user32.NewProc("GetClientRect").Call(d.hwnd, uintptr(unsafe.Pointer(&r)))
	user32.NewProc("MoveWindow").Call(d.edit, 0, 0, uintptr(r.Right-r.Left), uintptr(r.Bottom-r.Top), 1)
}

func (d *desktopWindow) visible() bool {
	r, _, _ := user32.NewProc("IsWindowVisible").Call(d.hwnd)
	return r != 0
}

func (d *desktopWindow) refreshLog() {
	if !d.visible() {
		return
	}
	s, revision, changed := d.log.snapshot(d.revision)
	if !changed {
		return
	}
	value := wide(s)
	user32.NewProc("SetWindowTextW").Call(d.edit, uintptr(unsafe.Pointer(value)))
	runtime.KeepAlive(value)
	procSendMessage.Call(d.edit, 0x00b1, ^uintptr(0), ^uintptr(0))
	procSendMessage.Call(d.edit, 0x00b7, 0, 0)
	d.revision = revision
}

func (d *desktopWindow) open() {
	if d.address == "" {
		d.openWhenReady = true
		return
	}
	if err := shellOpen(d.address); err != nil {
		slog.Warn("Cannot open browser", "error", err.Error())
	}
}

func (d *desktopWindow) recoverIcon() {
	if !d.added && d.addIcon() && d.fallbackWindow {
		d.fallbackWindow = false
		procShowWindow.Call(d.hwnd, swHide)
	}
}

func (d *desktopWindow) update() {
	d.recoverIcon()
	select {
	case url := <-d.ready:
		d.address = url
	default:
	}
	select {
	case err := <-d.done:
		d.result, d.finished = err, true
		d.cleanup()
		return
	default:
	}
	if eventSet(d.instance.quit) {
		d.cancel()
	}
	if eventSet(d.instance.activate) {
		d.openWhenReady = true
	}
	if d.address != "" && d.openWhenReady {
		d.openWhenReady = false
		d.open()
	}
	d.refreshLog()
}

func (d *desktopWindow) menu() {
	menu, _, _ := user32.NewProc("CreatePopupMenu").Call()
	if menu == 0 {
		return
	}
	defer user32.NewProc("DestroyMenu").Call(menu)
	add := func(id uintptr, text string) {
		s := wide(text)
		user32.NewProc("AppendMenuW").Call(menu, 0, id, uintptr(unsafe.Pointer(s)))
		runtime.KeepAlive(s)
	}
	add(1, "Открыть HomeStore")
	if d.visible() {
		add(2, "Скрыть консоль")
	} else {
		add(2, "Показать консоль")
	}
	add(3, "Открыть папку программы")
	user32.NewProc("AppendMenuW").Call(menu, 0x800, 0, 0)
	add(4, "Завершить работу")
	var p point
	user32.NewProc("GetCursorPos").Call(uintptr(unsafe.Pointer(&p)))
	user32.NewProc("SetForegroundWindow").Call(d.hwnd)
	cmd, _, _ := user32.NewProc("TrackPopupMenu").Call(menu, 0x102, uintptr(p.X), uintptr(p.Y), 0, d.hwnd, 0)
	procPostMessage.Call(d.hwnd, 0, 0, 0)
	switch cmd {
	case 1:
		d.open()
	case 2:
		if d.visible() {
			procShowWindow.Call(d.hwnd, swHide)
		} else {
			procShowWindow.Call(d.hwnd, swRestore)
			user32.NewProc("SetForegroundWindow").Call(d.hwnd)
			d.refreshLog()
		}
	case 3:
		if err := shellOpen(d.directory); err != nil {
			slog.Warn("Cannot open installation folder", "error", err.Error())
		}
	case 4:
		d.cancel()
	}
}

func (d *desktopWindow) windowProc(hwnd, msg, wparam, lparam uintptr) uintptr {
	if d.taskbarCreated != 0 && uint32(msg) == d.taskbarCreated {
		d.added = false
		d.recoverIcon()
		return 0
	}
	switch msg {
	case wmSize:
		if wparam == 1 && d.added {
			procShowWindow.Call(hwnd, swHide)
		} else {
			d.resize()
		}
		return 0
	case wmClose:
		if d.added {
			procShowWindow.Call(hwnd, swHide)
		} else {
			d.cancel()
		}
		return 0
	case wmTimer:
		d.update()
		return 0
	case wmTray:
		switch lparam {
		case wmLeftDoubleClick:
			d.open()
		case wmRightUp:
			d.menu()
		}
		return 0
	case wmQueryEndSession:
		return 1
	case wmEndSession:
		if wparam != 0 {
			d.cancel()
		}
		return 0
	case wmDestroy:
		user32.NewProc("PostQuitMessage").Call(0)
		return 0
	}
	r, _, _ := procDefWindow.Call(hwnd, msg, wparam, lparam)
	return r
}
