# Desktop network bridge

Build with `bash scripts/build-netbridge-host.sh <os> <arch>` (`darwin`, `linux` or
`windows`, `amd64` or `arm64`). Launch one helper per network root on demand, with
private stdin and stdout pipes. Only the parent holds the input writer. Pass no
arguments or credentials in the environment. Never log frames, including errors.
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
oversized line, or pipe failure ends the session. EOF between frames exits normally
and abandons pending work, even if output is blocked. Wait for all required replies
before closing. On lost replies treat execution as unknown. Discard all tickets and
relays with the process. Never fall back to a direct connection.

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
| OpenDial | instance, file_root (null or a nonempty opaque root token) | Dial (host, port, username, password) |
| FileDialsDrained | file_root (same token) | Exists (boolean) |
| CancelDial | username | Done |
| OpenRelay | relay, instance, target | Port (u16) |
| StartLocalRelay | relay, port (u16), auth (32 bytes in standard padded base64) | Done |
| RefreshLocalRelay | relay, backend and request (positive i64), needed (boolean) | Backend (nonnegative integer) |
| CloseRelay | relay | Done |

Use Dial once for loopback SOCKS5. Send relay data to the loopback port using
the existing authenticated datagram format. Neither data stream uses these pipes.

## State callbacks

Service these independently of pending calls. Match the separate `state_id`
space, also positive u64. Encrypt values in the parent before storage. The pipe
carries opaque bytes in standard padded base64. A null value means missing on
read or delete on write. Acknowledge writes only after committing. Return
`{"state_id":1,"ok":false}` on failure, never a successful missing read.
See the [paired frames](testdata/pipe.json) for both directions.
