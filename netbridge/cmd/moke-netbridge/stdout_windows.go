package main

import (
	"os"
	"syscall"

	"golang.org/x/sys/windows"
)

// Give only the protocol writer a live handle to the pipe. Redirect both
// the process standard handle and the copies cached by the Go packages.
func privateOutput() (*os.File, error) {
	null, err := os.OpenFile(os.DevNull, os.O_WRONLY, 0)
	if err != nil {
		return nil, err
	}
	process := windows.CurrentProcess()
	var pipe windows.Handle
	if err := windows.DuplicateHandle(process, windows.Handle(os.Stdout.Fd()), process, &pipe, 0, false, windows.DUPLICATE_SAME_ACCESS); err != nil {
		null.Close()
		return nil, err
	}
	if err := windows.SetStdHandle(windows.STD_OUTPUT_HANDLE, windows.Handle(null.Fd())); err != nil {
		windows.CloseHandle(pipe)
		null.Close()
		return nil, err
	}
	os.Stdout.Close()
	os.Stdout = null
	syscall.Stdout = syscall.Handle(null.Fd())
	windows.Stdout = windows.Handle(null.Fd())
	return os.NewFile(uintptr(pipe), "frames"), nil
}
