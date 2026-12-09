//go:build !windows

package main

func runPlatform(_ string, _ bool, run serverRunner) error {
	return runConsole(run)
}
