//go:build !android

package netbridge

import (
	"bytes"
	"fmt"
	"io"
	"net"
	"strings"
	"testing"
	"time"
)

// The host sees the first reply before Write returns to the worker.
type heldReplyWriter struct {
	ready  chan struct{}
	resume chan struct{}
}

func (w heldReplyWriter) Write(b []byte) (int, error) {
	select {
	case w.ready <- struct{}{}:
		<-w.resume
	case <-w.resume:
	}
	return len(b), nil
}

func TestDesktopFullWindow(t *testing.T) {
	var calls bytes.Buffer
	for id := 1; id <= 128; id++ {
		fmt.Fprintf(&calls, "{\"id\":%d,\"call\":\"SweepTickets\",\"args\":{}}\n", id)
	}
	out := heldReplyWriter{make(chan struct{}), make(chan struct{})}
	defer close(out.resume)
	in, host := net.Pipe()
	host.SetWriteDeadline(time.Now().Add(5 * time.Second))
	defer host.Close()
	p := &desktopPipe{out: out, done: make(chan struct{})}
	result := make(chan bool, 1)
	go func() {
		defer in.Close()
		result <- p.read(io.MultiReader(&calls, in), "")
	}()
	select {
	case <-out.ready:
		// Refill the window immediately. Keep Write blocked until the
		// reader has either accepted the replacement and seen EOF or failed.
		if _, err := io.WriteString(host, "{\"id\":129,\"call\":\"SweepTickets\",\"args\":{}}\n"); err != nil {
			t.Fatal(err)
		}
		host.Close()
	case <-time.After(5 * time.Second):
		t.Fatal("no reply")
	}
	select {
	case ok := <-result:
		if !ok {
			t.Fatal("bridge stopped on replacement 129")
		}
	case <-time.After(5 * time.Second):
		t.Fatal("reader stalled")
	}
}

func TestDesktopOversizeReply(t *testing.T) {
	var out bytes.Buffer
	p := &desktopPipe{out: &out, done: make(chan struct{})}
	active := make(chan struct{}, 1)
	active <- struct{}{}
	p.send(desktopReply{ID: 7, Reply: "Text", Value: strings.Repeat("x", maxFrame)}, active)
	if len(active) != 0 {
		t.Fatal("failed reply held its slot")
	}
	active <- struct{}{}
	p.send(desktopReply{ID: 8, Reply: "Done"}, active)
	select {
	case <-p.done:
		t.Fatal("oversized reply ended the session")
	default:
	}
	const want = `{"id":7,"reply":"Error","value":{"code":"INTERNAL","detail":""}}
{"id":8,"reply":"Done"}
`
	if out.String() != want {
		t.Fatal("missing or invalid replacement reply")
	}
}
