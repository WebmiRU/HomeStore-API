package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/consolelog"
	"golang.org/x/sys/windows/svc"
)

const serviceName = "HomeStore"

func runPlatform(config string, commandOnly bool, run serverRunner) error {
	if commandOnly {
		return runConsole(run)
	}
	isService, err := svc.IsWindowsService()
	if err != nil {
		return fmt.Errorf("detect Windows service: %w", err)
	}
	if !isService {
		return runConsole(run)
	}
	dir := filepath.Join(filepath.Dir(config), "data", "logs")
	if err = os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	logFile, err := os.OpenFile(filepath.Join(dir, "homestore-service.log"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	defer logFile.Close()
	consolelog.SetupWriter(logFile, false)
	err = svc.Run(serviceName, &windowsService{run: run})
	if err != nil {
		slog.Error("Windows SCM failed", "error", err.Error())
	}
	consolelog.Setup(false)
	return err
}

type windowsService struct {
	run serverRunner
}

func (s *windowsService) Execute(_ []string, requests <-chan svc.ChangeRequest, changes chan<- svc.Status) (bool, uint32) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	ready := make(chan struct{})
	done := make(chan error, 1)
	status := svc.Status{State: svc.StartPending, CheckPoint: 1, WaitHint: 10000}
	changes <- status
	go func() {
		done <- s.run(ctx, func() { close(ready) }, true)
	}()
	tick := time.NewTicker(2 * time.Second)
	defer tick.Stop()
	for {
		select {
		case <-ready:
			ready = nil
			if status.State == svc.StartPending {
				status = svc.Status{State: svc.Running, Accepts: svc.AcceptStop | svc.AcceptShutdown}
				changes <- status
			}
		case req, ok := <-requests:
			if !ok {
				requests = nil
				cancel()
				continue
			}
			switch req.Cmd {
			case svc.Interrogate:
				changes <- status
			case svc.Stop, svc.Shutdown:
				if status.State != svc.StopPending {
					status = svc.Status{State: svc.StopPending, CheckPoint: 1, WaitHint: 30000}
					changes <- status
					cancel()
				}
			}
		case <-tick.C:
			if status.State == svc.StartPending || status.State == svc.StopPending {
				status.CheckPoint++
				changes <- status
			}
		case err := <-done:
			if err != nil && !errors.Is(err, context.Canceled) {
				slog.Error("Windows service failed", "error", err.Error())
				return true, 1
			}
			return false, 0
		}
	}
}
