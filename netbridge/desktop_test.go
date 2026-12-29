//go:build !android

package netbridge

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/briqt/moke-terminal/netbridge/internal/tailnet"
)

// Re-exec so the real entry point owns its globals, pipes and lifetime.
// Only the test binary can substitute the local HTTP control server.
func TestDesktopChild(t *testing.T) {
	url := os.Getenv("MOKE_TEST_DESKTOP_CONTROL")
	if url == "" {
		return
	}
	if url != "none" {
		real := defaultBridge.newNode
		defaultBridge.newNode = func(c tailnet.Config, s tailnet.Store) tailnetNode {
			c.ControlURL = url
			return real(c, s)
		}
	}
	if !RunDesktop(t.Context(), os.Stdin, os.Stdout) {
		os.Exit(1)
	}
	os.Exit(0)
}

type pipeHost struct {
	t      *testing.T
	input  io.WriteCloser
	output *bufio.Reader
	cmd    *exec.Cmd
}

func launchPipe(t *testing.T, control string) *pipeHost {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 45*time.Second)
	t.Cleanup(cancel)
	cmd := exec.CommandContext(ctx, os.Args[0], "-test.run=^TestDesktopChild$")
	cmd.Env = append(os.Environ(), "MOKE_TEST_DESKTOP_CONTROL="+control)
	in, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	out, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	h := &pipeHost{t, in, bufio.NewReader(out), cmd}
	t.Cleanup(func() {
		if cmd.ProcessState == nil {
			in.Close()
			if err := cmd.Wait(); err != nil {
				t.Errorf("helper exit: %v", err)
			}
		}
	})
	return h
}

func (h *pipeHost) send(frame any) {
	h.t.Helper()
	if err := json.NewEncoder(h.input).Encode(frame); err != nil {
		h.t.Fatal(err)
	}
}

func (h *pipeHost) read() fields {
	h.t.Helper()
	line, err := h.output.ReadBytes('\n')
	if err != nil {
		h.t.Fatal(err)
	}
	var frame fields
	if json.Unmarshal(line, &frame) != nil {
		h.t.Fatal("invalid output")
	}
	return frame
}

type peerList struct {
	Peers []tailnet.Peer `json:"peers"`
}

type dialTicket struct {
	Host     string `json:"host"`
	Port     uint16 `json:"port"`
	Username string `json:"username"`
	Password string `json:"password"`
}

// Dynamic values vary by node and listener. Round-trip their examples
// through the same payload types as the live calls.
func checkReplyShape(t *testing.T, in, out fields) {
	t.Helper()
	var id uint64
	var call string
	if !in.get("id", &id) || !in.get("call", &call) {
		t.Fatal("invalid sample call")
	}
	var reply string
	var payload any
	switch call {
	case "OpenDial":
		reply, payload = "Dial", new(dialTicket)
	case "OpenRelay":
		reply, payload = "Port", new(uint16)
	case "RefreshLocalRelay":
		reply, payload = "Backend", new(uint64)
	case "Status":
		reply, payload = "Json", new(statusJSON)
	case "Peers":
		reply, payload = "Json", new(peerList)
	default:
		t.Fatalf("unexpected dynamic sample %s", call)
	}
	if !out.get("value", payload) {
		t.Fatalf("invalid %s payload", call)
	}
	data, err := json.Marshal(desktopReply{ID: id, Reply: reply, Value: payload})
	var encoded fields
	if err != nil || json.Unmarshal(data, &encoded) != nil || !reflect.DeepEqual(out, encoded) {
		t.Fatalf("invalid %s example", call)
	}
}

func TestDesktopExamples(t *testing.T) {
	data, err := os.ReadFile("testdata/pipe.json")
	if err != nil {
		t.Fatal(err)
	}
	var pairs []struct {
		In, Out fields
		Shape   bool
	}
	if err := json.Unmarshal(data, &pairs); err != nil {
		t.Fatal(err)
	}
	host := launchPipe(t, "none")
	peer, child := net.Pipe()
	defer peer.Close()
	defer child.Close()
	peer.SetDeadline(time.Now().Add(5 * time.Second))
	p := &desktopPipe{out: child, done: make(chan struct{}), pending: make(map[uint64]stateWaiter)}
	defer p.close()
	callbacks := pipeHost{t, peer, bufio.NewReader(peer), nil}
	var calls, states, shapes int
	for i, pair := range pairs {
		if pair.Shape {
			checkReplyShape(t, pair.In, pair.Out)
			shapes++
			continue
		}
		if pair.In["id"] != nil {
			host.send(pair.In)
			if !reflect.DeepEqual(host.read(), pair.Out) {
				t.Fatalf("call pair %d", i)
			}
			calls++
			continue
		}
		states++
		var op, network, key string
		var value []byte
		pair.Out.get("call", &op)
		pair.Out.get("network", &network)
		pair.Out.get("key", &key)
		pair.Out.get("value", &value)
		result := make(chan stateResult, 1)
		go func() {
			if op == "Read" {
				b, err := p.Read(network, key)
				result <- stateResult{b, err}
			} else {
				result <- stateResult{err: p.Write(network, key, value)}
			}
		}()
		if !reflect.DeepEqual(callbacks.read(), pair.Out) || !p.deliver(pair.In) {
			t.Fatalf("callback pair %d", i)
		}
		var ok bool
		var expected []byte
		pair.In.get("ok", &ok)
		pair.In.get("value", &expected)
		select {
		case got := <-result:
			if (got.err == nil) != ok || !reflect.DeepEqual(got.value, expected) {
				t.Fatalf("state result %d", i)
			}
		case <-time.After(time.Second):
			t.Fatal("state reply not delivered")
		}
	}
	if calls == 0 || states == 0 || shapes == 0 {
		t.Fatal("missing pipe examples")
	}
}

func TestDesktopFraming(t *testing.T) {
	const line = `{"id":1,"call":"Unknown","args":{}}`
	for _, bad := range []string{
		line, line + "\n" + line + "\n", strings.Repeat(" ", maxFrame-len(line)) + line + "\n",
		`{"state_id":1,"ok":true}` + "\n", `{"id":1,"id":2,"call":"Stop","args":{}}` + "\n",
	} {
		p := &desktopPipe{out: io.Discard, done: make(chan struct{})}
		if p.read(strings.NewReader(bad), "") {
			t.Fatal("accepted invalid input")
		}
	}
}

func TestDesktopStateOrderAndEOF(t *testing.T) {
	p := &desktopPipe{out: io.Discard, done: make(chan struct{}), pending: make(map[uint64]stateWaiter)}
	defer p.close()
	// Allow both replies to reach the same channel so a routing bug fails here instead of blocking.
	one, two := make(chan stateResult, 2), make(chan stateResult, 2)
	p.pending[1] = stateWaiter{true, one}
	p.pending[2] = stateWaiter{true, two}
	if !p.read(strings.NewReader(`{"state_id":2,"ok":false}
{"state_id":1,"ok":true,"value":"AQI="}
`), "") || len(one) != 1 || len(two) != 1 || (<-two).err == nil || !bytes.Equal((<-one).value, []byte{1, 2}) {
		t.Fatal("state replies did not follow IDs")
	}
	h := launchPipe(t, "none")
	h.send(nodeStart)
	if h.read()["state_id"] == nil {
		t.Fatal("expected state callback")
	}
	// A pending read cannot hold up an unrelated operation or EOF.
	h.send(json.RawMessage(`{"id":2,"call":"SweepTickets","args":{}}`))
	if got := h.read(); string(got["id"]) != "2" || string(got["reply"]) != `"Done"` {
		t.Fatal("blocked by callback")
	}
	h.input.Close()
	if err := h.cmd.Wait(); err != nil {
		t.Fatal(err)
	}
}

var nodeStart = json.RawMessage(`{"id":1,"call":"StartNode","args":{"instance":"sample","network":"sample","control":"https://control.invalid","hostname":"client","auth_key":"test-only"}}`)

// Keep servicing state I/O during the SOCKS handshake and data transfer.
// The node can request state even when no control call is outstanding.
func (h *pipeHost) serveState(store *memStore) <-chan fields {
	replies := make(chan fields)
	go func() {
		defer close(replies)
		scanner := bufio.NewScanner(h.output)
		scanner.Buffer(nil, maxFrame)
		for scanner.Scan() {
			var frame fields
			if json.Unmarshal(scanner.Bytes(), &frame) != nil {
				return
			}
			if frame["state_id"] == nil {
				select {
				case replies <- frame:
				case <-h.t.Context().Done():
					return
				}
				continue
			}
			var op, network, key string
			if !frame.get("call", &op) || !frame.get("network", &network) || network != "sample" || !frame.get("key", &key) {
				return
			}
			result := map[string]any{"state_id": frame["state_id"], "ok": true}
			switch op {
			case "Read":
				result["value"], _ = store.Read(network, key)
			case "Write":
				var value []byte
				if json.Unmarshal(frame["value"], &value) != nil {
					return
				}
				store.Write(network, key, value)
			default:
				return
			}
			if json.NewEncoder(h.input).Encode(result) != nil {
				return
			}
		}
	}()
	return replies
}

func TestDesktopTailnet(t *testing.T) {
	control, _ := startInProcessTailnetLab(t, 0, false)
	peer, _, _ := startPeerServer(t, control, "peer")
	h := launchPipe(t, control)
	store := &memStore{}
	replies := h.serveState(store)
	id := 0
	next := func(reply string) fields {
		t.Helper()
		id++
		frame := <-replies
		if string(frame["id"]) != fmt.Sprint(id) || string(frame["reply"]) != fmt.Sprintf("%q", reply) {
			t.Fatalf("unexpected reply for call %d", id)
		}
		return frame
	}
	call := func(name, args, reply string) fields {
		t.Helper()
		h.send(json.RawMessage(fmt.Sprintf(`{"id":%d,"call":%q,"args":{"instance":"sample"%s}}`, id+1, name, args)))
		return next(reply)
	}
	h.send(nodeStart)
	next("Done")
	if string(call("LoginUrl", "", "Text")["value"]) != `""` {
		t.Fatal("unexpected login page")
	}
	tick := time.NewTicker(50 * time.Millisecond)
	defer tick.Stop()
	for {
		var status statusJSON
		if !call("Status", "", "Json").get("value", &status) {
			t.Fatal("bad status")
		}
		if status.State == "Running" {
			break
		}
		<-tick.C
	}
	var visible peerList
	if !call("Peers", "", "Json").get("value", &visible) || len(visible.Peers) != 1 ||
		len(visible.Peers[0].IPs) == 0 || visible.Peers[0].IPs[0] != peer {
		t.Fatal("missing peer")
	}
	var ticket dialTicket
	if !call("OpenDial", `,"file_root":"1:7"`, "Dial").get("value", &ticket) {
		t.Fatal("missing dial")
	}
	conn, err := dialVia(t, dialInfo{net.JoinHostPort(ticket.Host, fmt.Sprint(ticket.Port)), ticket.Username, ticket.Password}, "peer:22")
	if err != nil {
		t.Fatal("SOCKS dial failed")
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(5 * time.Second))
	banner, err := bufio.NewReader(conn).ReadString('\n')
	if err != nil || !strings.HasPrefix(banner, "SSH-2.0-") {
		t.Fatal("missing banner")
	}
	conn.Close()
	for string(call("Leases", "", "Count")["value"]) != "0" {
		<-tick.C
	}
	call("Stop", "", "Done")
	store.mu.Lock()
	defer store.mu.Unlock()
	if len(store.m) == 0 {
		t.Fatal("no node state")
	}
}
