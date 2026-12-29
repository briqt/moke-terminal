//go:build unix && !android

package main

import (
	"os"

	"golang.org/x/sys/unix"
)

// Reserve the original pipe for frames. Redirect descriptor 1 itself so
// writes through previously saved copies of os.Stdout are harmless too.
func privateOutput() (*os.File, error) {
	null, err := os.OpenFile(os.DevNull, os.O_WRONLY, 0)
	if err != nil {
		return nil, err
	}
	defer null.Close()
	fd, err := unix.FcntlInt(os.Stdout.Fd(), unix.F_DUPFD_CLOEXEC, 3)
	if err != nil {
		return nil, err
	}
	if err := unix.Dup2(int(null.Fd()), unix.Stdout); err != nil {
		unix.Close(fd)
		return nil, err
	}
	return os.NewFile(uintptr(fd), "frames"), nil
}
