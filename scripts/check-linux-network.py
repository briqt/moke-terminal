# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later

"""Run a GTK test through a SOCKS5 endpoint serving only its disposable SSH server."""

import asyncio
import os
import sys

TARGET = "only-proxy.invalid"


async def copy(reader, writer):
    while data := await reader.read(65536):
        writer.write(data)
        await writer.drain()


async def main():
    connected = False

    async def relay(reader, writer):
        nonlocal connected
        peer = None
        tasks = []
        try:
            version, count = await reader.readexactly(2)
            if version != 5 or 0 not in await reader.readexactly(count):
                return
            writer.write(bytes([5, 0]))
            await writer.drain()
            request = bytes([5, 1, 0, 3, len(TARGET)]) + TARGET.encode() + bytes([0, 22])
            if await reader.readexactly(len(request)) != request:
                return
            source, peer = await asyncio.open_connection("127.0.0.1", int(os.environ["MOKE_TEST_PORT"]))
            connected = True
            writer.write(bytes([5, 0, 0, 1, 127, 0, 0, 1, 0, 0]))
            await writer.drain()
            tasks = [asyncio.create_task(copy(reader, peer)), asyncio.create_task(copy(source, writer))]
            await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
        finally:
            for task in tasks:
                task.cancel()
            await asyncio.gather(*tasks, return_exceptions=True)
            if peer:
                peer.close()
            writer.close()

    async with await asyncio.start_server(relay, "127.0.0.1", 0) as server:
        port = server.sockets[0].getsockname()[1]
        env = dict(os.environ, MOKE_TEST_TARGET=TARGET, MOKE_TEST_PROXY_PORT=str(port))
        child = await asyncio.create_subprocess_exec(*sys.argv[1:], env=env)
        status = await child.wait()
        if status:
            sys.exit(status)
        if not connected:
            sys.exit("The window test did not connect through the proxy")


if __name__ == "__main__":
    asyncio.run(main())
