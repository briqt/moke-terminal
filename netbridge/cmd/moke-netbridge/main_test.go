//go:build !android

package main

import (
	"os"
	"testing"
)

func TestPrivateOutput(t *testing.T) {
	original := os.Stdout
	defer func() { os.Stdout = original }()
	if out := privateOutput(); out != original || os.Stdout != os.Stderr {
		t.Fatal("only protocol frames may use the original output")
	}
}
