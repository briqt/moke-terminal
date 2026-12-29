//go:build !android

package netbridge

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json/jsontext"
	"encoding/json/v2"
	"errors"
	"io"
	"os"
	"sync"

	"github.com/briqt/moke-terminal/netbridge/internal/codes"
)

const maxFrame = 4 << 20 // Including LF.

var errPipe = errors.New("network bridge pipe closed")

// RunDesktop owns one process. The caller must exit on return, including on
// EOF while a network operation, a state callback or stdout is blocked.
func RunDesktop(ctx context.Context, in io.Reader, out io.Writer) bool {
	dir, err := os.MkdirTemp("", "moke-netbridge-")
	if err != nil {
		return false
	}
	defer os.RemoveAll(dir)
	p := &desktopPipe{out: out, done: make(chan struct{}), pending: make(map[uint64]stateWaiter)}
	defer p.close()

	// Install the logging policy once, keeping native interface discovery.
	// No node may start before the state callback is installed.
	defaultBridge.setup(nil)
	SetStateStore(p)
	if SetLogsDir(dir) != nil || Initialize(`{"interfaces":[]}`) != nil {
		return false
	}
	defer defaultBridge.ln.Close()
	result := make(chan bool, 1)
	go func() { result <- p.read(in, dir) }()
	select {
	case ok := <-result:
		return ok
	case <-ctx.Done():
		return true
	case <-p.done:
		return false
	}
}

type desktopPipe struct {
	out    io.Writer
	output sync.Mutex
	done   chan struct{}
	once   sync.Once

	state   sync.Mutex
	next    uint64
	pending map[uint64]stateWaiter
}

func (p *desktopPipe) close() { p.once.Do(func() { close(p.done) }) }

// Never take the output lock in the reader. A full output pipe must not
// prevent us from seeing EOF or delivering a state reply.
func (p *desktopPipe) send(frame any, active <-chan struct{}) {
	data, err := json.Marshal(frame)
	if reply, ok := frame.(desktopReply); ok && (err != nil || len(data) >= maxFrame) {
		// A large result (for example a peer list) only fails its own call.
		small := failure(codes.Internal)
		small.ID = reply.ID
		data, err = json.Marshal(small)
	}
	p.output.Lock()
	defer p.output.Unlock()
	if active != nil {
		// Only the current writer can release its slot. The host may
		// replenish the window as soon as it sees the bytes, before Write returns.
		<-active
	}
	if err != nil || len(data) >= maxFrame {
		p.close()
		return
	}
	if n, err := p.out.Write(append(data, '\n')); err != nil || n != len(data)+1 {
		p.close()
	}
}

func splitFrame(data []byte, eof bool) (int, []byte, error) {
	if i := bytes.IndexByte(data, '\n'); i >= 0 {
		return i + 1, data[:i], nil
	}
	if eof && len(data) > 0 {
		return 0, nil, io.ErrUnexpectedEOF
	}
	return 0, nil, nil
}

type fields map[string]jsontext.Value

// Require every field, even when the empty string or false is valid.
// JSON v2 also rejects repeated names and malformed Unicode.
func (f fields) get(name string, dest any) bool {
	raw := f[name]
	return len(raw) > 0 && raw.Kind() != 'n' && json.Unmarshal(raw, dest) == nil
}

func (p *desktopPipe) read(in io.Reader, dir string) bool {
	scanner := bufio.NewScanner(in)
	scanner.Buffer(nil, maxFrame)
	scanner.Split(splitFrame)
	// Leave room for all kernel lanes, including releases and relay refreshes.
	active := make(chan struct{}, 128)
	var last uint64
	for scanner.Scan() {
		var frame fields
		if json.Unmarshal(scanner.Bytes(), &frame) != nil {
			return false
		}
		if _, ok := frame["state_id"]; ok {
			if !p.deliver(frame) {
				return false
			}
			continue
		}
		var id uint64
		var call string
		var args fields
		if len(frame) != 3 || !frame.get("id", &id) || id <= last ||
			!frame.get("call", &call) || !frame.get("args", &args) {
			return false
		}
		last = id
		select {
		case active <- struct{}{}:
		default:
			return false
		}
		go func() {
			reply := executeDesktop(dir, call, args)
			reply.ID = id
			p.send(reply, active)
		}()
	}
	return scanner.Err() == nil
}

type stateResult struct {
	value []byte
	err   error
}

type stateWaiter struct {
	read   bool
	result chan stateResult
}

func (p *desktopPipe) Read(network, key string) ([]byte, error) {
	return p.exchange(network, key, true, nil)
}

func (p *desktopPipe) Write(network, key string, value []byte) error {
	_, err := p.exchange(network, key, false, value)
	return err
}

func (p *desktopPipe) exchange(network, key string, read bool, value []byte) ([]byte, error) {
	wait := stateWaiter{read: read, result: make(chan stateResult, 1)}
	p.state.Lock()
	p.next++
	id := p.next
	p.pending[id] = wait
	p.state.Unlock()
	request := map[string]any{"state_id": id, "call": "Read", "network": network, "key": key}
	if !read {
		request["call"] = "Write"
		request["value"] = nil
		if value != nil {
			request["value"] = value
		}
	}
	p.send(request, nil)
	select {
	case result := <-wait.result:
		return result.value, result.err
	case <-p.done:
		return nil, errPipe
	}
}

func (p *desktopPipe) deliver(frame fields) bool {
	var id uint64
	var ok bool
	if !frame.get("state_id", &id) || !frame.get("ok", &ok) {
		return false
	}
	p.state.Lock()
	wait, found := p.pending[id]
	delete(p.pending, id)
	p.state.Unlock()
	if !found {
		return false
	}
	var result stateResult
	if ok && wait.read {
		if len(frame) != 3 || frame["value"] == nil {
			return false
		}
		if frame["value"].Kind() != 'n' && (!frame.get("value", &result.value) || len(result.value) == 0) {
			return false
		}
	} else if len(frame) != 2 {
		return false
	}
	if !ok {
		result.err = errors.New("node state operation failed")
	}
	wait.result <- result
	return true
}
