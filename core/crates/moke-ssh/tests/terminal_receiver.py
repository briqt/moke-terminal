# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
"""Run the generated request with the system shell on a real terminal."""
import errno
import os
import pty
import select
import subprocess
import sys
import time

request, ready, status = sys.argv[1:]
payload = sys.stdin.buffer.read()
master, slave = pty.openpty()
os.set_blocking(master, False)
child = subprocess.Popen(
    ["/bin/sh", "-c", request], stdin=slave, stdout=slave, stderr=slave,
    env=dict(os.environ, PATH="/bin:/usr/bin"),
)
os.close(slave)
try:
    deadline = time.monotonic() + 12
    output = bytearray()
    pending = memoryview(b"")
    while True:
        left = deadline - time.monotonic()
        assert left > 0, "receiver timed out"
        r, w, _ = select.select([master], [master] if pending else [], [], left)
        if r:
            try:
                chunk = os.read(master, 8192)
            except OSError as e:
                if e.errno != errno.EIO:
                    raise
                break
            if not chunk:
                break
            output.extend(chunk)
            if output == ready.encode() and payload:
                pending, payload = memoryview(payload), None
        if w:
            pending = pending[os.write(master, pending):]
    assert child.wait(timeout=2) == int(status), output[:160]
    assert not pending and payload is None
    assert output.startswith(ready.encode())
    sys.stdout.buffer.write(output[len(ready):].replace(b"\r\n", b"\n"))
finally:
    os.close(master)
    if child.poll() is None:
        child.kill()
        child.wait(timeout=2)
