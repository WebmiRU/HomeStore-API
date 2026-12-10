package main

import (
	"context"
	"crypto/sha256"
	"errors"
	"flag"
	"fmt"
	"log/slog"
	"os"
	"os/signal"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"
	"time"
	"unsafe"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/consolelog"
	"golang.org/x/sys/windows"
)

var (
	desktopDefault bool
	consoleMode    bool
	backgroundMode bool
	quitMode       bool
)

func registerPlatformFlags() {
	flag.BoolVar(&consoleMode, "console", false, "run without tray or automatic browser")
	flag.BoolVar(&backgroundMode, "background", false, "start in tray without opening browser")
	flag.BoolVar(&quitMode, "quit", false, "stop the running HomeStore instance")
}

type instance struct {
	mutex, activate, quit, finished windows.Handle
}

var kernel = windows.NewLazySystemDLL("kernel32.dll")
var createMutex = kernel.NewProc("CreateMutexW")

func objectName(config string) (string, error) {
	absolute, err := filepath.Abs(config)
	if err != nil {
		return "", err
	}
	dir := filepath.Dir(absolute)
	if resolved, err := filepath.EvalSymlinks(dir); err == nil {
		dir = resolved
	}
	hash := sha256.Sum256([]byte(strings.ToLower(dir)))
	return fmt.Sprintf("Local\\HomeStore-%x", hash[:16]), nil
}

// Kernel mutex and events are automatically released when the process exits.
// Object names are per installation and per interactive Windows session.
func acquireInstance(config string) (*instance, bool, error) {
	name, err := objectName(config)
	if err != nil {
		return nil, false, err
	}
	n, _ := windows.UTF16PtrFromString(name + "-mutex")
	h, _, e := createMutex.Call(0, 0, uintptr(unsafe.Pointer(n)))
	runtime.KeepAlive(n)
	if h == 0 {
		return nil, false, e
	}
	i := &instance{mutex: windows.Handle(h)}
	already := errors.Is(e, windows.ERROR_ALREADY_EXISTS)
	if already {
		return i, true, nil
	}
	if quitMode {
		return i, false, nil
	}
	for _, item := range []struct {
		suffix string
		handle *windows.Handle
		manual uint32
	}{
		{"-activate", &i.activate, 0},
		{"-quit", &i.quit, 1},
		{"-finished", &i.finished, 1},
	} {
		n, _ := windows.UTF16PtrFromString(name + item.suffix)
		*item.handle, err = windows.CreateEvent(nil, item.manual, 0, n)
		if err != nil {
			i.close()
			return nil, false, err
		}
	}
	return i, false, nil
}

func (i *instance) close() {
	for _, h := range []windows.Handle{i.activate, i.quit, i.finished, i.mutex} {
		if h != 0 {
			_ = windows.CloseHandle(h)
		}
	}
}

func signalExisting(config, suffix string, wait bool) error {
	name, err := objectName(config)
	if err != nil {
		return err
	}
	open := func(suffix string, access uint32) (windows.Handle, error) {
		n, _ := windows.UTF16PtrFromString(name + suffix)
		deadline := time.Now().Add(5 * time.Second)
		for {
			h, err := windows.OpenEvent(access, false, n)
			if err == nil || time.Now().After(deadline) {
				return h, err
			}
			time.Sleep(50 * time.Millisecond)
		}
	}
	var finished windows.Handle
	if wait {
		finished, err = open("-finished", 0x00100000) // SYNCHRONIZE
		if err != nil {
			return err
		}
		defer windows.CloseHandle(finished)
	}
	h, err := open(suffix, 0x0002) // EVENT_MODIFY_STATE
	if err != nil {
		return err
	}
	defer windows.CloseHandle(h)
	if err := windows.SetEvent(h); err != nil {
		return err
	}
	if wait {
		result, err := windows.WaitForSingleObject(finished, 45000)
		if err != nil {
			return err
		}
		if result != windows.WAIT_OBJECT_0 {
			return errors.New("HomeStore did not finish shutting down")
		}
	}
	return nil
}

func eventSet(h windows.Handle) bool {
	state, err := windows.WaitForSingleObject(h, 0)
	return err == nil && state == windows.WAIT_OBJECT_0
}

func runPlatform(config string, commandOnly bool, run serverRunner) error {
	if commandOnly {
		attachDiagnosticConsole()
		return runConsole(run)
	}
	i, already, err := acquireInstance(config)
	if err != nil {
		return err
	}
	defer i.close()
	if already {
		if quitMode {
			return signalExisting(config, "-quit", true)
		}
		if backgroundMode {
			return nil
		}
		return signalExisting(config, "-activate", false)
	}
	if quitMode {
		return nil
	}
	defer windows.SetEvent(i.finished)
	if consoleMode || (!desktopDefault && !backgroundMode) {
		attachDiagnosticConsole()
		return runWindowsConsole(i, run)
	}
	return runDesktop(config, i, run, !backgroundMode)
}

func runWindowsConsole(i *instance, run serverRunner) error {
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	ready := make(chan string, 1)
	stopped := make(chan struct{})
	workerDone := make(chan struct{})
	defer func() { close(stopped); <-workerDone }()
	go func() {
		defer close(workerDone)
		tick := time.NewTicker(250 * time.Millisecond)
		defer tick.Stop()
		var address string
		pending := false
		for {
			select {
			case <-stopped:
				return
			case url := <-ready:
				address = url
			case <-tick.C:
				if eventSet(i.quit) {
					cancel()
					return
				}
				if eventSet(i.activate) {
					pending = true
				}
				if pending && address != "" {
					if err := shellOpen(address); err != nil {
						slog.Warn("Cannot open browser", "error", err.Error())
					}
					pending = false
				}
			}
		}
	}()
	return run(ctx, func(url string) { ready <- url }, false)
}

func attachDiagnosticConsole() {
	// GUI-subsystem releases do not create an extra terminal. Attach only
	// when stdout is absent; redirected handles used by CI stay untouched.
	if os.Stdout != nil {
		if _, err := os.Stdout.Stat(); err == nil {
			return
		}
	}
	r, _, _ := kernel.NewProc("AttachConsole").Call(uintptr(uint32(0xffffffff)))
	if r == 0 {
		return
	}
	for _, item := range []struct {
		id     uint32
		target **os.File
	}{
		{windows.STD_OUTPUT_HANDLE, &os.Stdout},
		{windows.STD_ERROR_HANDLE, &os.Stderr},
		{windows.STD_INPUT_HANDLE, &os.Stdin},
	} {
		h, err := windows.GetStdHandle(item.id)
		if err == nil && h != 0 && h != windows.InvalidHandle {
			*item.target = os.NewFile(uintptr(h), "console")
		}
	}
	consolelog.Setup(true)
}
