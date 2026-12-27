# Terminal host ABI 2

Use the C calling convention and natural alignment from [moke.h](include/moke.h).
Create one host per process. All windows share one UI thread. Pass the ABI constant
and an auto-reset event owned by the caller. A version mismatch leaves the
output null and starts nothing. Keep the event alive through destroy. No
function retains a caller buffer. A host pointer is valid only until successful
destroy. Do not call the host recursively.

Workers signal the event when results are ready. They never call managed code.
Dispatch to the UI thread and poll until EMPTY. Poll also applies pending surface
bindings on that thread. MORE reports the required byte count and keeps the
message for retry. OK returns one UTF-8 JSON object without a terminator.
Use a periodic fallback drain in case UI dispatch was lost. The session worker
owns terminal state. A separate render thread presents visible changes.

## Views and input

The current implementation accepts one view per process. A view identifies a terminal, with or without a surface. Its nonzero ID
is never reused in the process. Bind a top-level HWND and a panel IUnknown.
Keep the HWND valid through detach. The host owns a panel reference until
replacement or detach (both null). An unbound terminal keeps running without
GPU resources. Rebinding in another window does not reopen the session.
Closing a window detaches or closes its views. Only process exit calls shutdown. Resize in physical pixels relative to the client
area. Call moke_measure with the target DPI, columns and rows for the required
panel size including padding. Repeat moke_resize on window moves even if the
client rectangle is unchanged, so TSF can update its screen coordinates.
Light values 0, 1 and 2 select dark, light and system contrast colors.
A zero extent suspends drawing without resizing the shell to zero.
Focus receives the actual keyboard HWND, or null on blur. End composition
before changing focus. Forward key messages before XAML translation. Only
PASS leaves them to the system. Use text for UTF-16 character input, never
for keys already handled. Pointer coordinates are relative to the panel. PASS on right click opens the host menu unless the
program requested mouse input and Shift is up.

## Commands and events

IDs are strictly increasing nonzero uint64 values scoped to a host. Submit
one UTF-8 object per command. OK means accepted, with one final result in
the event stream. All other return values mean no acceptance and no result.
Examples below use view 1. A view identifies the target even if focus changes.

| Request | Effect |
| --- | --- |
| `{"op":"info"}` | Read host information without a view. The success result includes `"data":{"abi":2}`. |
| `{"op":"open","view":1}` | Start the default local shell at the supplied dimensions. |
| `{"op":"close","view":1}` | Stop the session and release its resources. |
| `{"op":"copy","view":1}` | Copy the selected text. |
| `{"op":"paste","view":1}` | Read and paste clipboard text. |

A result is `{"id":1,"status":"ok"}` or `{"id":1,"status":"error","code":"start"}`.
Cancellation and shutdown use status `cancelled` and `closed`. Cancellation
returns OK to acknowledge the request, even during execution. A cancelled
command finishes as cancelled or with its actual result if already effective.
Unknown and completed IDs return INVALID. Results already queued survive shutdown. Notifications
have no id: `{"event":"exit","view":1,"code":0}` (code may be null),
`{"event":"error","view":1,"code":"render"}`, or `{"event":"stopped"}`.
After a render error, a successful rebuild emits an event named recovered
with value render. A clipboard operation can fail with busy, no_text,
clipboard or too_large. Ctrl+C interrupts a pending paste.
State notifications such as `{"event":"title","view":1,"value":"Shell"}`,
`{"event":"directory","view":1,"value":"…"}` and `{"event":"selection","view":1,"value":true}` replace any unread state
of the same kind and view. Never merge or reorder results or exit notices.
Call shutdown once, reject new work, drain through stopped, then destroy.
Destroy returns BUSY until drained. Handle command and worker panics as
errors. Never retry an accepted command with the same ID.

Status codes are OK (0), EMPTY (1), MORE (2), PASS (3), VERSION (-1),
INVALID argument (-2), CLOSED (-3), BUSY (-4), caught PANIC (-5) and
platform failure FAILED (-6). Non-null pointers must be valid and aligned.

## Prompts (format only)

A prompt is `{"event":"ask","ask":7,"view":1,"kind":"password"}`.
The UI responds with a numbered command such as
`{"op":"answer","ask":7,"value":"…"}`. Closing the view invalidates
outstanding questions. Use this exchange for credentials and host trust.
Never log secrets. Erase native secret buffers immediately after use.
