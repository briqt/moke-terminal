//go:build !android

// Command moke-netbridge serves a single private pair of control pipes.
package main

import (
	"os"
	"os/signal"
	"runtime/debug"
	"syscall"

	"github.com/briqt/moke-terminal/netbridge"
)

func main() {
	debug.SetTraceback("none")
	// A broken output pipe must still run the working directory cleanup.
	signal.Ignore(syscall.SIGPIPE)
	if !netbridge.RunDesktop(os.Stdin, os.Stdout) {
		os.Exit(1)
	}
}
