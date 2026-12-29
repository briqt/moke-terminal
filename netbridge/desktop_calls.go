//go:build !android

package netbridge

import (
	"encoding/hex"
	"encoding/json/jsontext"
	"encoding/json/v2"
	"net"
	"path/filepath"
	"strconv"

	"github.com/briqt/moke-terminal/netbridge/internal/codes"
	"github.com/briqt/moke-terminal/netbridge/internal/proxynet"
	"github.com/briqt/moke-terminal/netbridge/internal/relay"
)

type desktopReply struct {
	ID    uint64 `json:"id"`
	Reply string `json:"reply"`
	Value any    `json:"value,omitzero"`
}

func failure(code codes.Code) desktopReply {
	// Never forward system errors or strings derived from configuration.
	return desktopReply{Reply: "Error", Value: codes.New(code, "")}
}

func answer(kind string, value any, err error) desktopReply {
	if err != nil {
		return failure(codes.Of(err, codes.Internal).Code)
	}
	return desktopReply{Reply: kind, Value: value}
}

func done(err error) desktopReply                 { return answer("Done", nil, err) }
func textResult(s string, err error) desktopReply { return answer("Text", s, err) }
func jsonResult(s string, err error) desktopReply { return answer("Json", jsontext.Value(s), err) }

// executeDesktop only adapts one call. All admission, retry and lifetime
// decisions remain with the kernel and the shared bridge.
func executeDesktop(dir, call string, a fields) desktopReply {
	invalid := failure(codes.InvalidArgument)
	var instance, target, username, relayID, root string
	switch call {
	case "StartNode":
		var c nodeConfig
		var network string
		if len(a) != 5 || !a.get("instance", &c.ID) || !a.get("network", &network) ||
			network != c.ID || !validID(c.ID) || !a.get("control", &c.ControlURL) ||
			!a.get("hostname", &c.Hostname) || !a.get("auth_key", &c.AuthKey) {
			return invalid
		}
		// IDs may contain dots or differ only in case. Never interpret one as a path.
		c.Dir = filepath.Join(dir, hex.EncodeToString([]byte(c.ID)))
		data, err := json.Marshal(c)
		if err != nil {
			return invalid
		}
		return done(StartNode(string(data)))
	case "StartProxy":
		var c proxynet.Config
		if len(a) != 7 || !a.get("instance", &c.ID) || !a.get("kind", &c.Type) ||
			!a.get("host", &c.Host) || !a.get("port", &c.Port) || !a.get("username", &c.Username) ||
			!a.get("password", &c.Password) || !a.get("ca", &c.TLSRootsPEM) {
			return invalid
		}
		data, err := json.Marshal(c)
		if err != nil {
			return invalid
		}
		return done(StartProxy(string(data)))
	case "Stop", "Logout", "LoginUrl", "Status", "Peers", "Leases":
		if len(a) != 1 || !a.get("instance", &instance) {
			return invalid
		}
		switch call {
		case "Stop":
			return done(Stop(instance))
		case "Logout":
			return done(Logout(instance))
		case "LoginUrl":
			return textResult(LoginURL(instance))
		case "Status":
			return jsonResult(NodeStatus(instance))
		case "Peers":
			return jsonResult(NodePeers(instance))
		case "Leases":
			return answer("Count", Leases(instance), nil)
		}
	case "Resolve":
		if len(a) != 2 || !a.get("instance", &instance) || !a.get("target", &target) {
			return invalid
		}
		return textResult(ResolveTarget(instance, target))
	case "SweepTickets":
		if len(a) != 0 {
			return invalid
		}
		SweepTickets()
		return done(nil)
	case "DialError", "CancelDial":
		if len(a) != 1 || !a.get("username", &username) {
			return invalid
		}
		if call == "CancelDial" {
			CancelDial(username)
			return done(nil)
		}
		raw := ""
		if err := defaultBridge.dialErrorOf(username); err != nil {
			raw = codes.New(err.Code, "").Error()
		}
		return textResult(raw, nil)
	case "OpenDial":
		if len(a) != 2 || !a.get("instance", &instance) || a["file_root"] == nil {
			return invalid
		}
		if a["file_root"].Kind() != 'n' && (!a.get("file_root", &root) || root == "") {
			return invalid
		}
		info, err := defaultBridge.issueDial(instance, root)
		if err != nil {
			return done(err)
		}
		host, number, err := net.SplitHostPort(info.Addr)
		port, parseErr := strconv.ParseUint(number, 10, 16)
		if err != nil || parseErr != nil || port == 0 {
			CancelDial(info.Username)
			return failure(codes.Internal)
		}
		return answer("Dial", map[string]any{"host": host, "port": port, "username": info.Username, "password": info.Password}, nil)
	case "FileDialsDrained":
		if len(a) != 1 || !a.get("file_root", &root) || root == "" {
			return invalid
		}
		return answer("Exists", FileDialsDrained(root), nil)
	case "OpenRelay":
		var c relay.Config
		if len(a) != 3 || !a.get("relay", &c.ID) || !a.get("instance", &c.NetworkID) ||
			!a.get("target", &c.TargetHost) {
			return invalid
		}
		data, err := json.Marshal(c)
		if err != nil {
			return invalid
		}
		info, err := defaultBridge.openUDPRelay(string(data))
		return answer("Port", info.LocalPort, err)
	case "StartLocalRelay":
		var auth [32]byte
		var port uint16
		if len(a) != 3 || !a.get("relay", &relayID) || !a.get("port", &port) ||
			!a.get("auth", &auth) {
			return invalid
		}
		return done(StartLocalRelay(relayID, int(port), auth[:]))
	case "RefreshLocalRelay":
		var backend, request int64
		var needed bool
		if len(a) != 4 || !a.get("relay", &relayID) || !a.get("backend", &backend) ||
			!a.get("request", &request) || !a.get("needed", &needed) {
			return invalid
		}
		current, err := RefreshLocalRelay(relayID, backend, request, needed)
		return answer("Backend", current, err)
	case "CloseRelay":
		if len(a) != 1 || !a.get("relay", &relayID) {
			return invalid
		}
		return done(CloseUDPRelay(relayID))
	}
	return invalid
}
