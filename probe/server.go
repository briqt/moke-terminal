// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later
package main

import (
	"bytes"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/pem"
	"errors"
	"fmt"
	"golang.org/x/crypto/ssh"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"time"
)

type paced struct{ w io.Writer }

func (d paced) Write(data []byte) (int, error) {
	if len(data) > 4096 {
		time.Sleep(8 * time.Millisecond)
	}
	return d.w.Write(data)
}
func serve(c net.Conn, cfg *ssh.ServerConfig) {
	defer c.Close()
	c.SetDeadline(time.Now().Add(4 * time.Minute))
	if _, err := os.Stat(filepath.Join(os.Getenv("RUNNER_TEMP"), "delay-connect")); err == nil {
		time.Sleep(5 * time.Second)
	}
	session, channels, requests, err := ssh.NewServerConn(c, cfg)
	if err != nil {
		fmt.Println(err)
		return
	}
	defer session.Close()
	go ssh.DiscardRequests(requests)
	for newCh := range channels {
		go func() {
			ch, calls, err := newCh.Accept()
			if err != nil {
				return
			}
			defer ch.Close()
			for req := range calls {
				switch req.Type {
				case "shell", "pty-req", "env", "window-change":
					req.Reply(true, nil)
					if req.Type == "shell" {
						ch.Write([]byte("ready\r\n$ "))
						data := make([]byte, 256)
						for {
							n, err := ch.Read(data)
							if err != nil {
								return
							}
							if string(data[:n]) == "close" {
								session.Close()
								return
							}
						}
						return
					}
				case "exec":
					req.Reply(true, nil)
					ch.Stderr().Write([]byte("tmux: command not found\n"))
					ch.SendRequest("exit-status", false, ssh.Marshal(struct{ Status uint32 }{127}))
					return
				case "subsystem":
					var sub struct{ Name string }
					if ssh.Unmarshal(req.Payload, &sub) != nil || sub.Name != "sftp" {
						req.Reply(false, nil)
						return
					}
					req.Reply(true, nil)
					cmd := exec.Command(os.Args[1], "-d", ".")
					cmd.Dir = os.Args[2]
					cmd.Stdout = paced{ch}
					cmd.Stderr = os.Stderr
					stdin, err := cmd.StdinPipe()
					if err != nil {
						panic(err)
					}
					if err := cmd.Start(); err != nil {
						panic(err)
					}
					go func() { io.Copy(stdin, ch); stdin.Close() }()
					cmd.Wait()
					return
				default:
					req.Reply(false, nil)
				}
			}
		}()
	}
}
func main() {
	if filepath.Base(os.Args[0]) == "ssh.exe" {
		if len(os.Args) != 3 || os.Args[1] != "--" || os.Args[2] != "Office" {
			os.Exit(42)
		}
		fmt.Println("Local ssh client example: -- Office")
		var line string
		fmt.Scanln(&line)
		return
	}
	if len(os.Args) == 4 && os.Args[1] == "fixture-key" {
		_, key, e := ed25519.GenerateKey(rand.Reader)
		if e != nil {
			panic(e)
		}
		var block *pem.Block
		if os.Args[3] == "encrypted" {
			block, e = ssh.MarshalPrivateKeyWithPassphrase(key, "test", []byte(os.Getenv("KEY_PASS")))
		} else {
			block, e = ssh.MarshalPrivateKey(key, "test")
		}
		if e != nil {
			panic(e)
		}
		pub, err := ssh.NewPublicKey(key.Public())
		if err != nil {
			panic(err)
		}
		if err = os.WriteFile(filepath.Join(os.Getenv("RUNNER_TEMP"), "fixture-authorized"), pub.Marshal(), 0600); err != nil {
			panic(err)
		}
		if err := os.WriteFile(os.Args[2], pem.EncodeToMemory(block), 0600); err != nil {
			panic(err)
		}
		return
	}
	_, key, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		panic(err)
	}
	signer, err := ssh.NewSignerFromKey(key)
	if err != nil {
		panic(err)
	}
	cfg := &ssh.ServerConfig{PasswordCallback: func(session ssh.ConnMetadata, p []byte) (*ssh.Permissions, error) {
		valid := len(p) > 0 && string(p) == os.Getenv("PROBE_PASSWORD")
		fmt.Println("password event, loopback client", session.RemoteAddr(), "accepted", valid)
		if valid {
			return nil, nil
		}
		return nil, errors.New("invalid")
	}}
	cfg.PublicKeyCallback = func(_ ssh.ConnMetadata, p ssh.PublicKey) (*ssh.Permissions, error) {
		pub, err := os.ReadFile(filepath.Join(os.Getenv("RUNNER_TEMP"), "fixture-authorized"))
		if err == nil && bytes.Equal(pub, p.Marshal()) {
			return nil, nil
		}
		return nil, errors.New("unexpected test key")
	}
	var changed ssh.ServerConfig
	changed.PasswordCallback = cfg.PasswordCallback
	_, other, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		panic(err)
	}
	second, err := ssh.NewSignerFromKey(other)
	if err != nil {
		panic(err)
	}
	changed.AddHostKey(second)
	cfg.AddHostKey(signer)
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		panic(err)
	}
	fmt.Println(l.Addr().(*net.TCPAddr).Port)
	for {
		conn, err := l.Accept()
		if err != nil {
			panic(err)
		}
		fmt.Println("accepted loopback transport")
		if _, err := os.Stat(filepath.Join(os.Getenv("RUNNER_TEMP"), "rotate-key")); err == nil {
			go serve(conn, &changed)
		} else {
			go serve(conn, cfg)
		}
	}
}
