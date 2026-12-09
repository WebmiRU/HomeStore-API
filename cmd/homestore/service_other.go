//go:build !windows

package main

func registerPlatformFlags() {}

func runPlatform(_ string, _ bool, run serverRunner) error {
	return runConsole(run)
}
