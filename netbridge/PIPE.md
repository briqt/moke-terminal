# Desktop network bridge

Build with `bash scripts/build-netbridge-host.sh <os> <arch>` (`darwin`, `linux` or
`windows`, `amd64` or `arm64`). Launch one helper per network root on demand, with
private stdin and stdout pipes. Only the parent holds the input writer. Redirect
stderr to the null device. Pass no arguments or credentials in the environment,
and remove inherited `TS_*` variables before launch. Never log frames or stderr.
Set `TMPDIR`, `TEMP` and `TMP` to an application-owned temporary directory.
On startup remove only stale helper directories left by previous processes.
The helper uses system interfaces and trust roots. It changes no system routes.

## Framing

Each frame is one UTF-8 JSON object terminated by LF, at most 4 MiB including LF.
Assign strictly increasing positive u64 `id` values in **write order**, independent
of kernel IDs. Keep at most 128 calls in flight. Send dependent calls after their
prerequisites reply. Read continuously, including during shutdown and state I/O.
Each call gets one reply with its ID, possibly out of order. Unknown calls and
invalid arguments return `INVALID_ARGUMENT` without execution.

    {"id":1,"call":"Leases","args":{"instance":"sample"}}
    {"id":1,"reply":"Count","value":0}

A bad envelope, repeated ID or JSON member, unmatched state reply, truncated or
oversized input line, or pipe failure ends the session. An oversized call result
returns `INTERNAL` for that ID only. EOF between frames and handled termination
signals abandon pending work, clean up and exit even if output is blocked.
Wait for required replies before closing. Use `NotExecuted` only for calls known
to be unsent. A missing reply after submission means execution is unknown.
Do not replay it. Discard all tickets and relays with the process. Never fall
back to a direct connection.

## Calls

`args` is an object with exactly the fields below. Fields are strings unless
marked otherwise. Success carries `value` except for Done. Error carries
`{"code":"NOT_STARTED","detail":""}` or another bridge code. Pass that object
to the kernel as raw JSON. Keep marker, identity, retirement and eviction
operations in the parent.

| Call | Arguments | Reply |
| --- | --- | --- |
| StartNode | instance, network (same node ID), control, hostname, auth_key | Done |
| StartProxy | instance, kind, host, port (u16), username, password, ca | Done |
| Stop, Logout | instance | Done |
| LoginUrl | instance | Text (string) |
| Status, Peers | instance | Json (object, serialize for the kernel) |
| Resolve | instance, target | Text |
| Leases | instance | Count (u32) |
| SweepTickets | empty object | Done |
| DialError | username | Text (empty or a serialized error) |
| OpenDial | instance, file_root (null or a nonempty opaque root token) | Dial (host, port as a u16 integer, username, password) |
| FileDialsDrained | file_root (same token) | Exists (boolean) |
| CancelDial | username | Done |
| OpenRelay | relay, instance, target | Port (u16) |
| StartLocalRelay | relay, port (u16), auth (32 bytes in standard padded base64) | Done |
| RefreshLocalRelay | relay, backend and request (positive i64), needed (boolean) | Backend (0 while pending, otherwise the active backend number) |
| CloseRelay | relay | Done |

Immediately before writing `StartLocalRelay` or `RefreshLocalRelay`, the parent
must check the kernel deadline including suspend time. At or past the deadline,
return `NotExecuted` to the kernel without writing the call. A pending refresh
keeps its original request number and backend.

Use Dial once for loopback SOCKS5. Send relay data to the loopback port using
the existing authenticated datagram format. Neither data stream uses these pipes.

## State callbacks

Service these independently of pending calls. Match the separate `state_id`
space, also positive u64. Encrypt values in the parent before storage. The pipe
carries nonempty opaque bytes in standard padded base64. A null value means
missing on read or delete on write. Acknowledge writes only after committing.
Return `{"state_id":1,"ok":false}` for failures, including a corrupt or zero-byte
file. Only a confirmed missing key warrants a successful null read. An empty
string on a successful read is a protocol violation and ends the session.

The [paired frames](testdata/pipe.json) use `in` for stdin and `out` for stdout.
Pairs marked `shape` illustrate dynamic results with synthetic values and are
independent of the replay sequence.
