//go:build !android

package main

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"testing"
	"time"
)

func TestPrivateOutput(t *testing.T) {
	if os.Getenv("MOKE_TEST_PRIVATE_OUTPUT") == "1" {
		saved := os.Stdout
		out, err := privateOutput()
		if err != nil {
			os.Exit(1)
		}
		fmt.Println("unrelated output")
		fmt.Fprintln(saved, "saved output")
		if _, err := fmt.Fprintln(out, "frame"); err != nil {
			os.Exit(1)
		}
		os.Exit(0)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, os.Args[0], "-test.run=^TestPrivateOutput$")
	cmd.Env = append(os.Environ(), "MOKE_TEST_PRIVATE_OUTPUT=1")
	output, err := cmd.Output()
	if err != nil || string(output) != "frame\n" {
		t.Fatalf("protocol output was not isolated (exit error %v)", err)
	}
}
