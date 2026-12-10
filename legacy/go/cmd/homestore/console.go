package main

import (
	"context"
	"os"
	"os/signal"
	"syscall"
)

type serverRunner func(context.Context, func(string), bool) error

func runConsole(run serverRunner) error {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	return run(ctx, func(string) {}, false)
}
