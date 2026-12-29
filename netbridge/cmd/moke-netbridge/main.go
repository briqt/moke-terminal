//go:build !android

// Command moke-netbridge serves a single private pair of control pipes.
package main

import (
	"context"
	"os"
	"os/signal"
	"runtime/debug"
	"syscall"

	"github.com/briqt/moke-terminal/netbridge"
)

// Keep the original stream for frames and divert incidental Go output.
func privateOutput() *os.File {
	out := os.Stdout
	os.Stdout = os.Stderr
	return out
}

func main() {
	out := privateOutput()
	debug.SetTraceback("none")
	// A broken output pipe must still run the working directory cleanup.
	signal.Ignore(syscall.SIGPIPE)
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	if !netbridge.RunDesktop(ctx, os.Stdin, out) {
		os.Exit(1)
	}
}
