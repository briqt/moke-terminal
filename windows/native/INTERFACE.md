# Terminal host ABI 8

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

Assign a fresh increasing view ID in 1..2^63-2 for each new session.
Each visible view has its own panel. Attach it with
`moke_surface(host, view, hwnd, panel)`, report its size with `moke_resize`,
then use `moke_focus(host, view, input)` to select the current view. Pass a
null input window when another control has the keyboard. Submit open only
for a new session, after its first size. To reuse a panel call
`moke_surface` with the new view and the same panel directly. This retires
the old binding and keeps the display resources. The next view needs its
own size and focus reports. Remove a panel with
`moke_surface(host, view, NULL, NULL)`. Other panels are unaffected.
Keep the HWND alive while the host retains its panel IUnknown.
Detached shells keep running without rendering. Only process exit calls shutdown.

The reserved view MOKE_PREVIEW shows sample content through the same renderer.
Bind and resize it like a terminal without open, focus or input. Detach when done.
Pass physical client coordinates to resize, also on moves and after system
setting changes, which can alter the smoothing of text. Use the same
font in moke_measure(dpi, cols, rows, font, out) and resize, including after
settings changes. A zero extent suspends drawing. Focus takes the actual input
HWND or null. Report window activation separately with `moke_window_active`
(1 active, 0 inactive) even while a menu or sidebar holds keyboard focus.
Report each visible panel independently. A view is visible while attached
with a nonzero extent, outside close and retirement. A visible view may be
current even while another control has keyboard focus.

| Owner | Operations |
| --- | --- |
| Window | Activation, appearance, application shortcuts, close confirmation, shutdown and clipboard revocation |
| Panel | Swap chain, rendering target and optional drawing surface |
| Visible view | Grid size, frame delivery and acknowledgement, pointer input, links, selection, copy, find, notice placement and upload actions |
| Current view | Keyboard and text input, composition, paste and file drop, program clipboard writes, remembered selection in the window record |

Every visible session in the foreground window counts as seen and receives
the window's focus state. Input requires the current binding and keyboard
focus. Losing keyboard focus alone need not end a paste. Changing the
current view ends composition and cancels pending paste. Deactivation
immediately revokes program clipboard writes. An upload may be dismissed
after its view disappears.

Route application shortcuts on the UI thread.
Before consuming a shortcut call moke_shortcut(host, key). OK permits the
application action. PASS leaves it to system text services. It does not post
a key. Send ordinary terminal keys only through moke_key. Forward terminal
keys before XAML translation, then UTF-16 text only for unclaimed characters.
Only PASS leaves a key to the system. Pointer coordinates are in panel pixels.
Append uint32 clicks to MokePointer. Supply system click count on left DOWN.
The native layer handles Shift extension, copy-on-select and direct right clicks.
PASS on right DOWN opens the menu. Shift+right always opens it locally.
Capture a press only on OK. Before a picture is available, including a
failed start and a panel handoff, local right clicks, middle clicks and
ordinary movement return PASS. A left or direct-paste press returns EMPTY
without starting a drag, copying or pasting. Other grid-dependent events
are consumed without using the previous grid. Hover and Ctrl+click on a
visible picture do not require keyboard focus.

For the keyboard menu, call `moke_menu_point(host, view, &x, &y)`. On OK,
the bottom left of the displayed cursor cell is in physical pixels relative
to the panel. Convert to logical units before opening the menu. EMPTY means
the panel has no current picture with a visible cursor. Use the panel center.

A program that asked for the mouse gets the left button, drags and the
wheel. With Shift they stay in the terminal. In a remote session opened here,
drags, double and triple clicks also select in the terminal while the single
pane of its window runs a program that did not ask for the mouse. A click
that selected nothing goes to the session when the button is released. Without
a current report on the pane, the mode of the terminal alone decides. The
`tmuxScroll` setting (default true) turns on the mouse of remote sessions
opened from then on, so the wheel reaches their history. Turning it off leaves
the sessions already changed as they are.

Pointer action 5 is a hover update only. Supply the panel position on Ctrl
press or movement, and clear Ctrl on release or exit. Ordinary motion remains
separate for mouse tracking. Ctrl+left on a verified direct link consumes
the click and emits a single `openLink` event with the full URL as its string
value. Hand that value to the system URI launcher in the originating view.
Never interpret it as a command. Double-click uses the kernel word gesture,
which selects a complete recognized link or path before falling back to a word.

## Colors

Report how the window looks with `moke_appearance` once its theme applies, then
whenever that or a color of the system changes, whether a terminal is bound or
not. It takes 0 for dark, 1 for light and 2 for a contrast theme of the system.
Sessions wait for the first report, as their programs can ask for the colors at
once.
Together with the settings `schemeDark`, `schemeLight` and `highContrast` this
decides the colors of every session, shown or not, and of the preview.

Programs that ask for the colors with OSC 4, 10, 11 or 12, or for the dark or
light scheme with `CSI ? 996 n`, get the ones on the screen. Those that set
mode 2031 are told of every change. What a program changed for itself stays.
`highContrast` adjusts text while it is drawn and changes no answer. In a contrast
theme the terminals use the colors of the system alone, and answer with them.
A transparent background is answered as its color without the transparency.

`moke_schemes` returns what there is to choose from as JSON: `pairs` with
`name`, `dark` and `light`, and `more` with `name` and `id`, which only have a
dark side. The text belongs to the library and stays valid. It is null after a
failure. `moke_palette` takes one of these identifiers and an empty tone, and
writes 18 values of 0xRRGGBB: the 16 colors, the text and the background. An
unknown identifier gives the default scheme, a null pointer INVALID. Neither
call needs a host.

## Updates

The window makes the requests of an update check, while the library decides what
to ask and what the answers mean. Pass `moke_update` one question at a time:

- `{"ask":"repository"}` returns the project home page as `{"url":...}` without a network request.
- `{"ask":"check","current":"1.2.0","previews":null,"replies":[]}` looks for a
  newer release. `previews` is whether to include them, or null if nobody chose:
  then they count for whoever runs one. The outcome is `{"state":"current"}`, `{"state":"newer","tag",
  "page"}` or `{"state":"failed","reason"}`. The sentence for a reason is the
  message `update.<reason>`.
- `{"ask":"details","tag":"v1.3.0","language":"zh","replies":[]}` reads what there
  is to say about a release: whether it has a `package` for this computer, its
  size in `bytes`, and its `notes` with `summary` and `changes`. Whatever could
  not be read is left out.
- `{"ask":"remembered","current","previews","tag","at","now"}` tells whether the
  release that an earlier run found is still one to offer, whether `previews`
  count, and whether another automatic check is `due`. Times are in seconds since
  1970.
- `{"ask":"package","tag":"v1.3.0","current":"1.2.0","replies":[]}` requests
  the manifest and its detached signature. Only a signed, newer release matching
  the tag and architecture returns a `file` and a `transfer` request.
- `{"ask":"install","language","state","allowed","automatic","manual","metered"}`
  returns the download decision, button label and availability, inline failure
  message and notification state.

For a transfer pass the final package question, including the original replies,
to `moke_download_begin`. The caller owns the returned verifier exclusively.
Pass each block to `moke_download_chunk` before writing it and stop on any error.
Call `moke_download_end` exactly once, including after cancellation. Only a successful
end verifies the length and digest. Repeat the verification on the open file before
launching setup and deny other writers through launch.

An answer with a `request` is not the last one. Make that GET request with its
`userAgent` and `accept`, append `{"status","text"}` to `replies` and ask again.
Read no more than `limit` bytes. A longer body, or one that is not UTF-8, counts
as an empty text. With `follow` false the text is the full address a redirect
leads to. Without any answer append `{"missing"}` with `timeout`, `certificate`,
`network` or another word. Send no cookies and nothing else about the user.

The settings `checkUpdates` (true) and `previewUpdates` (null until it is chosen)
belong to the window, as does `updateCheck` with the last outcome.

## Optional drawing surface

When settings reports `drawingSurface: true`, a UI thread may call
`moke_material_device` for one owned ID2D1Device reference. Release it after
creating the composition graphics device on the UI thread. For an attached
view, `moke_material_resize` takes the same physical size as `moke_resize`,
a borrowed agile composition drawing surface, a background opacity in
percent (10–100) and a nonzero token. The surface must be at least as large as
the view. Do not resize, draw to or close a submitted surface while the native
host holds it. The native host controls the lease for each physical panel.

| Step | Lifetime of a drawing surface token |
| --- | --- |
| Allocate | The UI proposes a fresh token for a new surface. First submissions must increase across all panels of the host. Never reuse a surface with another token. |
| Admit | On successful validation the host records the token and retains the surface. A rejected first submission owns no lease. BUSY allows retry. A token already admitted on another panel or retired cannot be admitted again. |
| Draw | The screen thread holds a reference through EndDraw. The UI may attach the visual on a matching `surfaceReady`. Repeated size and opacity reports use the same surface and token. |
| Reassign | Retirement, cancellation, close and undo of a view invalidate its grid. The lease stays with the panel. Replacing its view transfers the same lease to the new binding before dropping the previous reference. |
| Replace or remove | A different surface, an opaque resize or explicit panel removal ends the panel's use of the old lease. Detach its visual and keep its surface until release. On a matching `surfaceFallback` submit a replacement or switch to `moke_resize`. |
| Release | The last native reference emits one `surfaceReleased`. Dispose only that retired surface. Ignore obsolete ready and fallback notifications. Each event carries the token as its value. |
| Shut down | Keep submitted surfaces through final delivery. Successful host destruction joins the screen thread and permits disposal even if the last release event could not be delivered. |

User preferences `terminalTransparent` (false) and `terminalOpacity` (30)
are independent of current availability.

## Tab layout

The window owns one workspace. A `tabs` event replaces the entire previous
snapshot. Its value contains `revision`, `tabs` and optional undo information.
A tab has a root pane or a split with weighted parts, and an optional zoomed
view. Revision zero is valid after restoration. Ignore revisions no newer
than the last one received. Removing a keyboard binding for settings does
not clear the selected pane.

Use `moke_layout` on any thread without a host, with the same buffer rules
as `moke_update`. Pass `{"ask":"members","tabs":[{"root":{"pane":2}}]}` to
obtain a list of tabs with ordered `views` and `zoom`. For geometry, divider,
neighbor, hit, placement and resize queries supply a single tree and its
physical bounds, scale, cell and chrome sizes.

Send `{"op":"layout","kind":"zoom","view":2,"enabled":true,"revision":4}`
to edit the current workspace. Other kinds are move, merge, swap, detach,
adjust, resize, equalize, equalizePair and undo. An open command can carry
a `split` object with revision, target, side and measurements. A stale
request returns the actual revision without replaying the command.

### Dragging between panes and tabs

Keep the original selection and revision until release. Supply client pixels
(left, top, right, bottom) and the display scale. Use the same origin for
the pointer and all geometry in a query. Use `moke_layout` locally.

| ask | Inputs | Output |
| --- | --- | --- |
| dragStart | source tree, view, folded, start and point (coordinate pairs), scale | started after more than five logical pixels, drag (pane or tab). A folded row represents the entire tab. |
| hit | tree, bounds, cell, chrome, scale, strip as for geometry, revision, view, drag, point, zh, titles keyed by decimal view ID, source tree for a different tab only, optional previous | action (target and zone) for the next previous, highlight, hint, command and done. A noSpace reply has a hint but no command or highlight. |
| dragSidebar | tabs, revision, view, drag, point, scale, zh, bounds of the scroll viewport, rows, groups | line, hint, command and done for an insertion between blocks. |

Pass every row as `{view,host,name,span}` using its real host ID and host
name. Supply span as [top,bottom] or omit for folded-away rows. Groups in
display order have host, name, header [top,bottom] and folded. Recompute
after scrolling. The whole list is a target, including the centers of rows
and empty space below them. Snap to the nearest allowed block boundary.
Keep keyboard input live until the drag threshold is crossed. During the
drag consume keys, with Escape cancelling. A line may
therefore be away from the pointer. The returned at is a workspace index.

Dim the source row and visible panes while dragging. Extend a highlight
sharing the system toolbar to the very top of the window. Never start from
terminal text, controls or empty title bar space. Recheck on release. Send
only the unchanged command for a visible highlight or line. Escape, capture
loss, a new revision or a drop outside the window cancels the gesture.
On success follow current and offer done with Undo for five seconds,
bound to the result revision. Layout undo remains separate from close undo.

### Closing panes

Supply `folded` on close as an array of folded host IDs. Close replies
and exits from the workspace include `tabClosed`, `current` and
`recipients`. A surviving sibling receives focus before any other tab.
Only an empty tab needs a neighbor, chosen from one first pane per tab,
with a zoomed pane taking precedence at the destination.

## Commands

Command IDs are independent increasing positive uint64 values. OK accepts one
UTF-8 JSON object for exactly one result. Other return codes reject it without
a result. All operation names and field names are case-sensitive. Missing
optional fields use the defaults below. Global commands omit view.

| Request | Result data and effect |
| --- | --- |
| `{"op":"info","tmuxClose":1}` | `{"abi":8,"remote":1,"config":1,"tmux":1,"tmuxCreate":1,"tmuxManage":1,"tmuxClose":1,"find":1,"savedLogin":1,"transports":1,"files":false}` |
| `{"op":"settings","language":"zh"}` | Read preferences. Optional language zh or en sets built-in shell names in this process. Send first on startup. |
| `{"op":"set","patch":{"font":16}}` | Merge changed fields only, persist, return full preferences. |
| `{"op":"restoreWindow"}` | Load the complete session list once after settings, before opening any view. |
| `{"op":"shells","refresh":true}` | Discover and merge shells, return menu. False or omitted reads cache, scanning if empty. Keep the last menu visible while refreshing. |
| `{"op":"open","view":2,"after":1,"shell":"cmd","directory":"D:/","clean":false}` | Omit shell for default, after for first window, directory to inherit from after according to settings. Insert after that view. Completion means ready. |
| `{"op":"open","view":3,"directory":"D:/src"}` | Open one local tab in the requested directory. A remote default selects the automatic local shell. Hand off the path once, without executing it as a command. |
| `{"op":"open","view":3,"after":2,"duplicate":1}` | Same shell and current directory as view 1. |
| `{"op":"restart","view":2,"clean":true}` | Retry a failed or ended session in place. Default clean false. |
| `{"op":"rename","view":2,"title":"api"}` | Empty resets the title. |
| `{"op":"foreground","view":2}` | `{"state":"running","program":"vim"}`, state idle/running/unknown. |
| `{"op":"foreground"}` | Window summary `{"running":2,"unknown":0}` counting live local sessions including pending closes. Connections are left out: nothing can tell what runs on a server. |
| `{"op":"close","view":2}` | UI confirms first. Hide the pane after approval and return its undo eligibility. The last visible session closes without undo and returns false. |
| `{"op":"undo","view":2}` | Within 5000 ms restore in place. Rebind and focus on success. Error expired otherwise. |
| `{"op":"copy","view":2}`, `paste`, `selectAll` | Clipboard or selection operation on this view. |
| `{"op":"link","view":2,"x":120,"y":64}` | Look up the link at a panel position, in the picture shown when the command is sent. Data is `{"link":null}` or `{"link":{"url":"https://…","opens":true}}`. Without `opens`, offer only to copy it. |
| `{"op":"copyLink","view":2,"url":"https://…"}` | Copy a link from that reply. The selection stays. |
| `{"op":"dropFiles","view":2,"paths":["C:\\one.txt"]}` | Insert a nonempty list of absolute paths into the focused local shell, or offer to upload the files of a remote one. A remote view adds the input target of `paste`. |
| `{"op":"pasteDecision","view":2,"token":7,"accept":true}` | Answer the current paste prompt once. False cancels. Token 0 with false refuses a paste that has not asked yet as well. |
| `{"op":"upload","view":2,"token":3,"action":"confirm"}` | `confirm` sends the shown or failed files, `insert` inserts their paths, `close` stops or forgets the batch. |

Pass optional `"requireUndo":true` on close when relying on the undo period.
If this would now close the last session, the command returns status error
and code last without changing any state. Repeat the last-session check.

UI asks foreground before closing a running or unknown session when confirmClose
is on, and always checks the last session. On window close query the global
summary once, then call shutdown after confirmation. A close result with
undo false on the last view or the last exit closes the window unless the
hosts page or settings are open. The UI owns active view choice and the undo
strip. Expire the strip on its timer, but retain the hidden row until the
worker sends exit or reopened. Both undo and selecting a still-live hidden
tmux session send reopened before the command reply. Restore that row in
place without starting another connection.

## Window restoration

The `restoreWindow` command reserves increasing view IDs and returns
`{"active":0,"tabs":[{"view":1,"shell":"cmd","title":"Build","start":true}]}`.
The active index is zero-based. A remote entry has a `host` card in place of
`shell`. An unavailable card can contain only `source` and `id`.
Install all rows in order before showing the window. With no entries or
on read failure, open the default shell. Allocate new views after the last
reserved ID.

Use `restart` on each row with `start:true`, including all visible remote
panes in the selected tab. A row marked `manual:true` requires explicit
action. Bind the active view. Start other SSH rows on first selection. Before
login its session snapshot has `restored:true` and no attempt. After lookup
it carries the resolved `card`. The host checks the original route, runs
normal authentication, skips startup commands on this view and its retries,
and verifies any saved tmux object before attaching. A replacement with
the same name requires a new choice.

The `restoreWindow` setting defaults to true. False clears the session list
and keeps window bounds. The local file is `.moke/window.json` or, for an
elevated process, `.moke/window.admin.json`. Each v1 row contains one
`root.pane` with a destination, custom title and local directory. Optional
top-level `splits` groups these rows by index and stores weights and zoom.
A window with single-pane tabs omits this field. Keep
credentials, command lines and terminal contents out of this file.
The writer replaces complete records. Corrupt data is moved aside. An
unsupported or unreadable record disables writes for this launch.

Call `moke_session_ending(1)` on WM_QUERYENDSESSION and return TRUE at once.
This process-wide function takes no host pointer and can run from a nested
window procedure. It freezes layout writes without waiting for disk.
On WM_ENDSESSION pass 0 to resume on cancellation or 1 to stay frozen.
On a normal window close use shutdown directly, without closing each view.

## Data and events

Settings data, also the allowed patch fields (window is a complete object in
physical pixels for the restored bounds, or null). Theme is system/light/dark,
font in half points (12..72, 0 selects 21), sidebarWidth an integer 200..360, defaultShell null for
automatic, a local menu ID, `{"host":"saved ID"}` or `{"sshConfig":"alias"}`.
For a remote default use `open` with `host.default` set to that object,
and source, id and name as provisional labels. The worker resolves a fresh
card and includes it in the session event before questions. On a lookup
failure retain the pane and retry with `restart`. When the default host was
deleted or its alias is no longer in the SSH configuration, use `open` with
`defaultGone:true` and no `host` instead. It opens the automatic shell and
reports `host` in the fallback event. `defaultHostName` keeps the name of a
saved default host for that text. Once connected the normal
route checks apply. UI applies transparency, theme, window and
sidebar settings. Report the resolved theme with `moke_appearance` and resize
the visible surface with the font. `schemeDark` and `schemeLight` take the
identifiers from `moke_schemes`: set both for a pair, and only the dark one for
an entry of `more`.

```json
{"theme":"system","schemeDark":"default","schemeLight":"default_light","highContrast":false,"transparent":true,"font":21,"rightClickPaste":false,"copyOnSelect":false,"tmuxScroll":true,"restoreWindow":true,"defaultShell":null,"newTabAtHome":false,"confirmClose":true,"sidebarWidth":248,"collapsed":false,"window":null}
{"window":{"x":80,"y":80,"width":1237,"height":610,"maximized":false}}
```

Shell menu data in shortcut order. Use name as supplied. automatic and default
are the currently resolved IDs or null. kind is powerShell, windowsPowerShell,
preview, cmd, gitBash, wsl, nu, msys2, cygwin or manual. After changing the
default request shells again. Show command, the program that the entry runs, as
its second line. No executable paths or arguments come from UI.

```json
{"automatic":"powerShell","default":"powerShell","items":[{"id":"powerShell","kind":"powerShell","name":"PowerShell","icon":"window_console_20_regular","clean":true,"command":"pwsh.exe"}]}
```

The session event replaces title and directory events. One full value per
changed view. Keep an ordered UI list using after and the original undo slot.
Title is complete: the remote session, if any, then userTitle or else
automaticTitle, then the duplicate suffix. An editor starts from userTitle or
automaticTitle and never from title, or the remote session is repeated. Send
an empty rename to return to automaticTitle, which is empty when a remote
session has no title of its own.
Render detail from its localization key and fields. program and message
are plain text. Seconds is elapsed at delivery, increment locally while visible.
Use mark and bold verbatim. The collapsed indicator counts attention marks.
Phase starting/ready/ended/failed. On ended or failed retain the row and
screen, offer restart and clean if supported. reason is empty or missing,
denied, blocked, start, crash. detailCode is the optional system error number.
An explicit close never sends exit. A natural exit after input sends exit
instead of leaving the session visible. Discard late events for removed views.

```json
{"event":"session","view":2,"value":{"shell":"cmd","name":"Command Prompt","icon":"window_console_20_regular","clean":false,"title":"api (2)","userTitle":"","automaticTitle":"api","directory":"D:/api","phase":"ready","reason":"","detailCode":null,"mark":"none","bold":false,"detail":"directory","program":"","message":"","percent":null,"seconds":0}}
{"event":"fallback","view":2,"value":{"missing":"PowerShell","opened":"Windows PowerShell"}}
{"event":"fallback","view":3,"value":{"host":true,"opened":"PowerShell"}}
{"event":"storage","view":0,"value":"tooBroad"}
```

mark is none, progress, attention, unread, failed, disconnected or ended.
detail is directory, running, fullScreen, working, blocked, permission, answer,
login, bell, notification, done, finished, failed, output, disconnected or ended.
`moke_detail` words the second line from the whole value and the seconds since
its event. Wrap that with `detailBefore` and `detailAfter`. Never use a title or
idle text to launch a shell, navigate, or transfer a file.
When `detailPath` is true, shorten the second line at its start. When
`endpoint` is present, prefix the displayed title with this original
destination. Neither field is a connection reference or a title edit.
`moke_close_note` words the question before sessions close, by what ends with them.
`moke_neighbor` names the session to show when one goes, from `[{view,host,folded}]`
in the order of the list and with the one that goes. Zero means that it is the only one.
Storage warnings are tooBroad, unverified, recovered, read, write or
layoutWrite. Failed writes also return status error with code write.

A result is `{"id":1,"status":"ok"}` or `{"id":1,"status":"error","code":"start"}`.
Cancellation and shutdown use status `cancelled` and `closed`. Cancellation
returns OK to acknowledge the request, even during execution. A cancelled
command finishes as cancelled or with its actual result if already effective.
Cancelling an unfinished open retires the new view and emits exit, with
the workspace change in `value` or a null `code`, before its cancelled result. Cancelling a restart keeps the
previous view and last frame. Foreground checks use a shared 300 ms
deadline. Inconclusive observations return unknown.
Unknown and completed IDs return INVALID. Results already queued survive shutdown. Notifications
have no id. Exit may carry an object in `value` or a numeric or null `code`.
Other examples include
`{"event":"error","view":1,"code":"render"}`, or `{"event":"stopped"}`.
After a render error, a successful rebuild emits an event named recovered
with value render. A clipboard operation can fail with busy, no_text,
clipboard or too_large. Ctrl+C interrupts a pending paste.
Session state and `{"event":"selection","view":1,"value":true}` replace any unread state
of the same kind and view. Never merge or reorder results or exit notices.
Call shutdown once, reject new work, drain through stopped, then destroy.
Call `moke_shutdown_budget_ms()` for the total shutdown allowance. Include
time spent flushing and detaching when passing the remaining milliseconds to
`moke_shutdown_for`. The original `moke_shutdown` uses the full allowance.
The worker reserves time for final event delivery. At the deadline it forces
the network helper to exit. An unacknowledged change may be lost.

Destroy returns BUSY until drained. Handle command and worker panics as
errors. Never retry an accepted command with the same ID.

Status codes are OK (0), EMPTY (1), MORE (2), PASS (3), VERSION (-1),
INVALID argument (-2), CLOSED (-3), BUSY (-4), caught PANIC (-5) and
platform failure FAILED (-6). Non-null pointers must be valid and aligned.

## Error texts

`moke_message(code, len, chinese, out, units)` returns the shared text for an
error code, in Chinese for a nonzero flag and in English otherwise. The code
is UTF-8 and the text UTF-16 without a terminator. The result is the length of
the text. It is copied when `units` is large enough, and zero means the code has
no text. The call needs no host and may run on any thread. Do not word these
codes in the app.

Some codes mean something else in one place. Prefix them with `config.` for
`configError` and `manage.` for creating, renaming or closing a remote
session. Without a text of its own the prefixed code gets the common one. An
empty code is a plain disconnect.

## Notices

`moke_notice(place, len, code, len, attached)` decides whether a failure is
shown and where: 0 nowhere, 1 beside the session, form or list it is about,
2 over the page. Pass the operation as `place`, its original error code, and
whether what it belongs to is still there. An empty code means that the
request was not accepted. The text is `moke_message` of `place.code`. The
places are `window`, `start`, `settings`, `storage`, `layout`, `paste`, `drop`,
`copy`, `terminal`, `launch`, `duplicate`, `close`, `disconnect`, `undo`,
`login`, `answer`, `control`, `manage`, `hosts`, `shells`, `report` and
`upload`.
An `error` event without a place in its code belongs to `terminal`. A failed
copy or paste without a command arrives as `copy.` or `paste.` and the code.

No notice changes the size of the panel. Ask
`moke_strip(host, view, reach, was, prefer_bottom)` for the position, with
the physical pixels the strip reaches into the panel, margin included.
A result of 1 means bottom and 0 means top. Pass 1 for `prefer_bottom`
only for the persistent notice of an ended or disconnected session. It
goes below the visible output if it fits without hiding the cursor or the
last nonempty row, otherwise above. Other notices prefer the top.
Use -1 for `was` on a new notice, view or page and the current side on
subsequent wakes. The result is BUSY until a picture has been presented,
except that an end notice can use the empty panel once its view
confirms it has no picture. A saved picture still awaiting presentation
does not count as an empty panel.

## File panel

When `info.files` is true, use `{"op":"files","view":2,"action":"visible","visible":true}`
for the current pane. Hide the panel when covered. The host follows the current
surface and the session that owns it. Each command completes on admission.
Results arrive as `{"event":"files","view":2,"value":{"kind":"…"}}`.

Apply `location`, `reset`, `rows` and `end` in order for the current revision.
Pass that revision with commands on the list. Use the original `key` for
`enter`, `rename`, `preview` or `open` and `keys` for selection or deletion.
Names and local paths are JSON strings or arrays of unsigned UTF-16 units
for unpaired surrogates. Preserve drive and share roots. Never use a display
label as the key. Convert the UTF-8 byte offset in `edit.field.selectionEnd`
with `Native.FileSelectionEnd` before selecting UTF-16 text. A null field ends editing.

The `location` event carries `segments` with a `title` and the original absolute
`path` for each segment. Use `short` for the folded path, `parent` for the parent
row and `showFollow` for the return button. A new home or input target can
update the header without replacing the list. Use `insertable` from both the
header and each selected row. The host rechecks the input target on delivery.
Use `buttons` on a question for each `choice`, `label`, `default` and `destructive`
flag. The same applies to a preview confirmation.

Use `moke_layout` with `ask` set to `files` and `zh` set to the current language
choice. These queries have no file system access and do not authorize actions.

| `kind` | Inputs and result |
| --- | --- |
| `places` | Pass the current drives or volumes as `volumes`, each with `path` and an optional `title`. Use `items` in order. The home item has an `action` instead of a path. |
| `menu` | Pass `menu` (`rows`, `more`, `preview` or `transfers`), `source`, `writable`, `disconnected`, `editing`, `hasPath`, `sort`, `reverse`, `hidden`, `retryStorage` and the current selection (`count`, `folders`, `insertable`). For a preview include `text`, `wrapped` and `changed`. Render `items` by `id` and `title`, using `enabled`, optional `checked`, `direction` and nested `items`. |
| `drop` | Pass `remote`, `host`, `short` and an optional hovered `folder` label. Show the returned `title`. Keep the original drop key separately. |
| `fixture` | Debug builds return a listing event sequence and its expected final rows, selection and anchor. |

A `preview` event includes `line.parts` in display order. Format `date` (Unix
seconds) locally and join it with `text` fields using `line.separator`.
A `preview` without a new content number preserves the current image or text
until closed. Call `moke_file_bytes` with the view, latest content number and
launch 0, or with the launch token and launch 1. EMPTY means expired or missing.
MORE gives the byte count without copying. On OK a nonzero path flag denotes
a UTF-16LE path with no terminator. Use `Native.FilePath` for the path and the
preview type and encoding for other content. Recheck the result on retry.
The copy is read-only and lives until the viewer or originating session releases it.
Use `moke_image_pixels()` for the decoded pixel limit before loading a preview.
External viewer copies carry an Internet zone marker. A normal download does
not add that marker. Always present the system application chooser to open a file.

Send the revision of the rows that received the gesture. A refresh keeps
that revision until the replacement rows arrive. After navigation wait for
the destination location and the matching end event on that pane.
End an interaction with
`active:false` on its original pane, even after a folder change. A stale
directory or changed entry fails with `files.stale` or `files.itemChanged`.

For `kind:native`, reply once on the original view with `action:nativeReply`,
`request` and `result`. Cancellation uses `status:cancelled`. A refusal uses
`status:refused` and a file error code. Success depends on the operation.

| Operation | Result |
| --- | --- |
| `trash` | Report `moved` after a move. Use `unavailable` only when recycling is impossible and nothing moved. The host verifies the outcome. |
| `chooseSources` | `sources` with absolute `paths` |
| `saveAs` | `destination` with the selected absolute `path` |
| `open`, `reveal`, `launch`, `copy`, `insert` | `ok`. Resolve launch tokens with `moke_file_bytes`. Before sending `insert`, return keyboard focus to the terminal. Insert into the original input target without a return. |

Honor `cancelNative` where possible. Report a completed move even after
cancellation. For a drop, start a drag interaction before sending `drop`
with the original revision, paths and optional `into` directory key.
Use `path` on a finished download to reveal it. Use `retryStorage` and
`clearRecords` for the transfer history.

Each `transfer` carries `name`, `detail` and `buttons` with `action`, `title` and
`enabled`. Use `transfers.foldable` and `transfers.showSidebar` with the native
expanded and visible states. Preserve button identity on progress updates.
Oversize commands receive `commandTooLarge` on the original request ID.

For close decisions use the same query with `kind` set to `close`. Start with
`event` set to `start`, a monotonic millisecond `now` and `state` containing
`views`, `tab` (closing a single tab), `exit` (ending the app), `guarded`
(require undo), the ordinary `note` and `button`, and `zh`. Pass the returned
`state` unchanged on the next call for that decision. Check the original
tab and attempt before acting. Ignore late replies to expired requests.

| `effect` | Native action |
| --- | --- |
| `send` | After `afterMs` send `command` with the original view and `op` set to `files`. Report `event` set to `reply` with the complete `reply`, or `timeout` after `timeoutMs`. |
| `ask` | Show `detail` and `button`. Report `accept` or `reject`. |
| `cancel` | Send `reopen` if a `request` is present. Resume the original window and show a nonempty `code`. |
| `close` | Use the normal close path with the returned `guarded` value. Reopen the request if closing fails. |

## Files for a remote terminal

Pasting or dropping files onto an SSH or mosh terminal offers to upload them.
A picture on the clipboard is uploaded at once. Both use the connection of
the session, without another login. The files get private access rights in
`/tmp/moke-terminal-<user>`, and their paths are inserted with a space after
each and without a return.

The `upload` event is the whole state of the one batch a view can have. A
newer token replaces an older one. The preview in `files` contains up to five
items. Both `count` and `total` cover the entire batch.

```json
{"event":"upload","view":2,"value":{"token":3,"state":"sending","code":"","count":1,"files":[{"name":"a.png","size":52431}],"sent":32768,"total":52431}}
```

- `reading`: the files are looked up or the picture is converted, and that
  takes longer than 400 ms. Offer `close`.
- `asking`: show the files, their sizes, the remaining count and the target
  in `destination`. Answer with `confirm` or `close`.
- `sending`: show the progress with a way to `close`. A batch of less than
  400 ms sends no progress.
- `sent`: the files arrived, but the window was not in front by then, or
  something was typed or composed, a full screen program started or ended,
  another pane was entered or another view or none was bound meanwhile. Offer
  `insert`.
- `failed`: `code` names the reason, worded as `upload.code`. Offer `close`
  while disconnected and also `confirm` once the session is ready again.
  A reconnect never resends a batch by itself.
- `closed`: remove whatever is shown.

Confirm or insert only in the visible view owning the batch. The close
action also works while that view is hidden.

A stopped or failed batch removes the files it wrote. Those a lost connection
left behind are removed before the next upload of the view. Files that could
not be read, a folder among them or an unreadable picture arrive as an `error` event
with `upload.` and the code. A paste during another upload fails with
`uploading`, one of files into a Telnet session with `telnet`, and one into a
session on a Windows server with `windowsServer`.

## Program clipboard writes

The kernel accepts only complete OSC 52 writes within its 1 MiB limit.
Only the visible current view may offer a write. The host rechecks the
originating session and visibility epoch, then writes on a separate
best-effort thread while the window is still in front.
While a write is in progress, only the latest program request waits.
User operations take priority and discard any waiting program request.
Only a confirmed write by the same owner can advance the expected clipboard
sequence. Other changes invalidate the request, as do loss of visibility
and session or window closure. Clipboard queries receive no reply.

## Files and images

A clipboard read prefers Unicode text, then original file paths, then an
image. A local shell receives paths, a remote one
[uploads](#files-for-a-remote-terminal). The window passes dropped
paths in order after checking the original view and input binding. The
worker uses the shell identity selected at launch, quotes each argument,
and adds a separating space without sending Return. Image files live in
a private subdirectory of the system temporary directory for seven days
or until a later startup removes them. Only paths accepted by the paste
queue retain their image. A failed or cancelled transfer removes the staged
file. An unreadable PNG falls back to a bitmap, which is encoded as PNG. An image exceeding the
buffer budget or a failed allocation returns `too_large`.

For manual profiles the executable determines quoting. An unknown shell
accepts simple paths only. A batch requiring quotes fails with `path_quoting`.
In interactive cmd, quotes protect spaces and operators but do not suppress
`%NAME%` expansion or `!NAME!` with delayed expansion enabled. There is no
general literal spelling for both modes and all receiving programs. Insert
these paths quoted as supplied and leave execution to the user. Trailing
backslashes go after the closing quote.

## Text paste

Keyboard shortcuts, menu paste, direct right clicks and text commits containing
a line break use the same terminal paste path. Keep sending ordinary keys
through the key API. A server question accepts only its own answer, without
a preview. Require a focused, visible, ready terminal for all other pastes.

The host checks the clipboard sequence when opening the clipboard, reads it
once and prepares one batch. CRLF and LF become CR. Other control characters
except tab are removed. When the terminal requests bracketed paste the host
sends the batch directly with one pair of delimiters. Otherwise any CR,
including a single final return, needs an explicit decision. Which of the two
applies is settled as the batch is written, so the prompt can also appear
after a program has just turned bracketed paste off. An accepted batch is
sent either way. A long batch stops with `paste.interrupted` if the program
ends the bracketed paste in the middle of it. Other mode changes have no effect.
Show that notice as long as the session and its pane are there, even if the
window has lost the keyboard. Other paste failures need the keyboard.

~~~json
{"event":"pasteConfirm","view":2,"value":{"token":7,"attempt":0,"paneSample":0,"lines":4,"first":["one","","three"],"top":64}}
{"event":"pasteConfirm","view":2,"value":{"token":7,"closed":true}}
~~~

Show the first event only in the original view, attempt and pane sample
(both numbers are zero for a local session). Keep focus there. The top
offset in logical pixels suggests a position below the cursor. The preview
contains up to three plain text lines, each
limited to 160 scalars plus an ellipsis. Directional controls and Unicode
line separators appear as replacement characters. Empty lines count. A
trailing return terminates the last line without adding another. Never log,
store or send the preview back.

Send pasteDecision for the displayed token on Enter or Paste, with accept
false on Escape or Cancel. Unrelated, late and duplicate replies cannot
authorize a batch. A decision acknowledges only the answer. Input from before
the prompt follows an accepted batch in order and is dropped with a refused
one. A menu paste keeps its own command ID until completion, cancellation or
failure.
Send token 0 with accept false when a question of the window is about to
take the keyboard, before moke_focus. It withdraws the prompt, or keeps a
paste that is still being prepared from showing one. Input from before is
dropped with such a paste, and input from after the question is not.
The closed event retires the matching prompt and replaces any unread prompt
for this view. Keep a pending paste and its preview through window
deactivation and minimization. Only accept a decision in the foreground.

Changing the current view, detaching or rebinding its surface, changing connection, switching
the observed remote pane or closing the view invalidates pending input.
Ctrl+C interrupts a long paste. If the opener reached the
writer, the matching pane still receives one closing delimiter while the
same bracketed-paste request is active. Bytes already handed to the connection
cannot be recalled.

## Saved hosts

Check `info.data.remote == 1` and `savedLogin == 1` before showing SSH controls. Hosts are saved
separately from window preferences. The host list returns public fields only.
Each entry carries an opaque revision string. Preserve it when editing,
deleting or connecting, including the connection after a save. Refer to
hosts by source, id and revision, never by their display names.

| Request | Result data and effect |
| --- | --- |
| `{"op":"hosts"}` | `{"hosts":[{"source":"saved","id":"…","revision":"…","name":"…","group":"","user":"…","address":"…","port":22,"auth":"password","last":0}]}` |
| `{"op":"saveHost","name":"…","group":"","address":"…","port":22,"user":"…"}` | Create a saved SSH host. Returns the saved entry. For an edit include source, id and revision at the top level. |
| `{"op":"deleteHost","source":"saved","id":"…","revision":"…"}` | Delete after confirmation. Does not retarget any open sessions. |
| `{"op":"duplicateHost","source":"saved","id":"…","revision":"…"}` | Duplicate the saved entry and refresh the list on success. The public `connectCommand` field of a saved card contains only its connection command. |
| `{"op":"open","view":4,"after":2,"host":{"source":"saved","id":"…","revision":"…"}}` | Open a saved host. Do not include shell, directory, clean or duplicate. Completes when the session is ready. |
| `{"op":"restart","view":4}` | Reconnect in place using the original host reference. Keep the old screen on failure or cancellation. |
| `{"op":"restart","view":4,"attempt":7,"host":{"source":"saved","id":"…","revision":"…"}}` | Retry once with the newly saved reference from this disconnected view. Require the same saved host and the current attempt. Resolve the revision again and retain the previous attachment only if its route and launch settings still match. |
| `{"op":"answer","view":4,"attempt":5,"ask":8,"accept":true}` | Trust the displayed fingerprint. False rejects it. |
| `{"op":"answer","view":4,"attempt":5,"ask":9,"value":"…"}` | Supply a password or passphrase for this question only. Never store this command or log its contents. |

The hosts reply includes `menu`, an array of up to eight visible,
connectable remote targets in the same format as `defaultShell`. A visible
default host always comes first. The remaining entries are ordered by the
later of their last connection and import times, then by listing order.
Configuration timestamps are local to the app. Never write them to SSH files.

End the menu with an action to search all hosts. When `menuAdd` is true,
offer to add a host instead. For cards with `menuShowAddress: true`,
include the endpoint beside the name.

With `transports:1`, saved cards and `saveHost` carry `protocol` (`ssh`,
`mosh` or `telnet`), `loginCommand` and, for SSH and mosh, `forwardPorts`.
An omitted protocol keeps the previous choice or defaults to SSH for a new
host. Default ports are 22 for SSH and mosh and 23 for Telnet.
`moke_switched_port(text, units, wasTelnet, telnet)` takes a UTF-16 field
and two boolean flags. Replace the field only for a positive result.
Telnet uses `auth:"none"`, an empty user and no multiplexer. It may use
an SSH jump host. Only that hop can ask for credentials. SSH configuration
entries always use SSH.

| Request | Effect |
| --- | --- |
| `{"op":"telnetCoding","view":4,"attempt":5,"telnetCharset":"UTF_8","telnetBackspace":"DEL"}` | Change only this connection. Both values are required. Session events include the current pair. Reconnect restores the saved pair. |
| `{"op":"transportEvent","kind":"path"}` | Ask active mosh sessions to refresh their UDP path. Use `resume` after wake to check each route before resuming. |
| `{"op":"restart","view":4,"attempt":5,"useSsh":true}` | Retry this attempt over SSH once, only after `moshMissing` or `moshNoReply`. Leave the saved host unchanged. |
| `{"op":"restart","view":4,"attempt":5,"useShell":true}` | Request a plain shell for this retry, bound to the previously verified server keys. |

A disconnected session can offer an `alternative` of `ssh` or `shell`
alongside ordinary reconnect. Only send the corresponding flag for an
explicit choice on that attempt. An ordinary restart requests neither.

When an SSH control connection for a running mosh session needs input,
`controlRequired` names its view and attempt. Repeated reads and forwards
pause dialing. Keep the terminal open and offer **Log in**. Only on user
request send `{"op":"controlLogin","view":4,"attempt":5}`. A credential
`ask` for this operation also has `command`, the command ID. Match all three
identifiers before showing the question. Use the usual answer and cancel
paths. Cancellation or failure keeps the original terminal and the login
option. Success restores the control connection without restarting mosh.
A `challenge:true` notification means the server requires additional
verification. Offer guidance to reconnect instead of another control login.
A user-initiated credential prompt has the same 100-second deadline as initial
login. An idle control connection that required manual credentials stays open
until the session ends or the connection fails.

A server that refuses a password and still takes one is asked again on the
same connection. The next `ask` for that hop carries `"again":true`. Tell the
user that the password was refused and offer the same form. The saved password
is then not tried again by itself until it changes or the same password
succeeds.

Send `"save":true` with the `value` of a password answer to keep it with the
host. Offer this unchecked, for passwords only. Keep the choice for the next
`ask` only if that has `again` and the same attempt, `command` and `jump`.

The password goes into the encrypted host record once the server has accepted
this very password and the whole login has succeeded. It is dropped if the
login ends before the write is due, or if the saved password has been replaced
or cleared, or the host changed or deleted, since the login asked.
`passwordNotSaved` names the `attempt` and the `jump` of a password that was to
be saved and was not, although the login succeeded. That includes a server that
let the user in for another reason, such as a code in the same conversation.
From a remote command it carries `ownerAttempt`, and may follow its result.

A saved card has `passwordSaved:true` while the password fits its route: the
same address, port, user, jump host and network, and both of these unchanged as
well. On another route the login asks for a password. It also asks for one that
was saved without a note of its route, such as one that came with a backup.

`saveHost` takes an optional `password`. A value replaces the saved one, an
empty string clears it, and without the field it stays, unless the edit changes
the route. Write this command straight into a wiped buffer like an answer.

Telnet cards and edits use `telnetCharset` (`UTF_8` by default or `GB18030`)
and `telnetBackspace` (`DEL` by default or `CTRL_H`). A mismatched attempt
on a coding change or SSH retry returns `stale`. Session events identify
`mosh` or `telnet` in `protocol`, with SSH implied by its absence.
While mosh is waiting, `moshWait` is `first`, `server`, `ack`, `offline`
or `unreachable`. Show `moshSeconds` for `server` and `ack`. A missing
wait field clears the indicator. A ready UDP socket can still time out
waiting for the first screen and report `moshNoReply`.

For SSH and mosh, pass `auth` (password, key or agent), `keyId`, `startupCommand` and
`jumpHostId` in saveHost. An empty jump ID means direct. When choosing a
jump host, send its `jumpRevision` too. A saved card includes these fields
except jumpRevision. Its optional `jump` carries the frozen id, address,
port, user, auth and key reference. Check the opaque `route` as part of
endpoint identity when present. A missing jump never implies direct access.
The startup command is retained but inactive with tmux.

| Request | Result data and effect |
| --- | --- |
| `{"op":"keys"}` | A keys array of public summaries with id, name, algorithm, fingerprint and publicKey. |
| `{"op":"saveKey","name":"…","method":"ed25519","remember":false}` | Generate and save a key. Returns one public summary. Also accepts rsa4096, file with path, or import with pem. With `reuse:true` a key that is stored already, by any name, is returned instead of saving it again. |

| `{"op":"importPreview"}` | What importing the SSH configuration would mean for the saved hosts. Add `files` with 1 to 32 paths the user picked to read those instead. |
| `{"op":"import","revision":"…","choices":[{"row":1,"action":"add"}]}` | Carry out the choices in one write. Pass the same `files` as in the preview. Returns the counts `added` and `updated`, `keys`, and the optional `firstHost` ID to focus in the saved list. |
| `{"op":"useKey","hosts":["…"],"keyId":"…"}` | Log in to these saved hosts with a stored key from now on. |

The preview has `groups` of rows, each with a name or `system:true`. A row has an
id, the name, address, port, user and `via`, and a `status`: new, imported,
sameAsSaved, changed, changedBoth, sameName, needsUsername or unsupported. Only
offer what `actions` lists, `add` or `update`, the usual one first. `checked` is
the first choice. `digest` changes with anything the import would save for the
row or its jump host, also what the row does not show. `extras` holds the
`startupCommand` and `forwardPorts` that only a new host gets. Show them, those
with a `jump` for either action and the others for `add`. `brings` names the row of
a jump host that comes along, and `waitsFor` one the user has to choose first.
`changes` and `problem` explain the status. `codeHosts` are left out of the
groups but can be chosen by id. `keys` lists the private key files with the rows
that need them. A row that is saved as a new host instead can need another one.

Each import panel owns one `moke_import_list()` and releases it with
`moke_import_release`. Call `moke_import_edit` on the UI thread with a JSON
object containing `preview`, `chinese` and optionally `only` (a host name).
To change the selection pass `row` or `group` and `on`, `row` and `action`, or
`withKeys`. The borrowed result includes the display rows and groups, current
`choices`, eligible `keys` and explicitly agreed paths. Copy it before the next
call. A replacement preview retains choices only for unchanged entries.
Any change to the list of key paths clears consent.

The files are read again for the import. If the list would look different by
then, nothing is written and the result is `conflict`. Show a new preview.
These commands never write to the configuration. The private key files of the
imported hosts are not read either. Each entry of `keys` in the result names such
a file, the IDs and names of the hosts that need it, and its path on this computer
if known. Read a file automatically only if its path was explicitly approved in the preview.
Save the key with `saveKey`, or let the user select a stored one, and then send
`useKey`.

Pass the displayed id, name and fingerprint for key operations.
`copyPublicKey` also takes the owner HWND as a positive integer named
`window`. It copies only the public line through the native clipboard.
`deleteKey` returns `{"deleted":false,"users":[],"usersRevision":"…"}`
for a preview. Each affected host has name, user, address and port,
including indirect users via a jump host. Show the list and count before
deletion. On explicit confirmation send `confirm:true` and the exact
`usersRevision` from this preview, even for an empty list. A changed
reference returns a fresh preview that requires a new confirmation.
Only `deleted:true` means removal. Host records are retained. A changed
key returns `keyChanged`, a missing one returns `keyMissing`.

Key input is limited to 256 KiB. The optional passphrase unlocks an
import or protects a generated key. Save it only for remember true.
Never log saveKey, saveHost or answer. No saved secret is returned to the caller.
A key write is independent of editing the host. Reload keys after success.

A session and each question carry a boolean `jump`. True selects the
frozen jump endpoint for a failure or question. Match its address, user
and port with that hop. Answer `kind:"passphrase"` like a password.
Route errors include jumpMissing, jumpCycle, jumpChain, jumpUnsupported,
keyMissing and jumpKeyMissing. Distinguish keyRead from a missing key.
Key input errors include keyName, keyExists, keyFile, keySize, invalidKey,
generate, selectKey, passphraseRequired and wrongPassphrase. The server
can return keyRejected. Agent errors include agentLogin, agentUnavailable
and agentRefused. Failure after authentication can return opening.

The session snapshot alone describes a host key comparison. Both
`oldFingerprint` and `newFingerprint` must be present. A secondary
connection can encounter a changed key while the terminal stays ready.
Withdraw the offer and close its comparison form if the attempt, hop or
either fingerprint changes. A different tab may have cleared the pin.
Send `{"op":"clearFingerprint","view":4,"attempt":5,"jump":true,"saved":"…"}`
after confirmation. Its reply acknowledges the operation. Only a new
snapshot can withdraw the warning or report `clearedPin`.
The rejected handshake supplies the exact storage key. Only a matching
attempt, hop and saved fingerprint can clear it. A conflicting record is
left untouched. Clearing never opens a connection or trusts a new key.
On reconnect, retain the remote session destination only while both
hops still match the saved pins. Otherwise start a fresh login and ask
for the remote session again.
A system-only mismatch has no application pin to clear. Agent failures
also include agentEmpty for a successful lookup with no identities.

The last connection time (`last`) is in Unix milliseconds. Zero means
there is no recorded connection time. On failure before the first session
or ask event remove the provisional row and display the error. Once the
session exists keep its row on failure. Closing during startup cancels
login. A foreground query on a connecting view returns unknown.

An error code of `conflict` means the record changed. Keep the draft and
offer to refresh. `missing`, `unsupported` and `read` indicate a missing
host, unsupported settings or unavailable records. Never try a different
target. Invalid input returns `invalid`. A write failure returns `write`.
On successful save or deletion reload the host list. Passwords never go
in host entries.

The session event for a remote view also contains `source:"saved"`, `host`
(the host id), `attempt` (a new number for each connection), `address`,
`port`, `user`, `stage` and `question`. Stages are `connecting`, `trust`, `login`,
`asking`, `opening`, `ready` and `disconnected`. An ended or failed
connection keeps its view. Offer reconnect and close. Failures include
`changed` (different host key), `refused` (trust rejected), `auth`
(login failed), `write`, `read`, `conflict`, `missing`, `unsupported` and
`connect`. A connection that could not be made reports `unknownHost`,
`connectTimeout`, `hostRefused`, `hostUnreachable`, `networkUnreachable`,
`reset` or `protocol`, and for a jump host `jumpRefused`, `jumpUnreachable` or
`beyondJump` when it could not reach the destination. `connect` is left for a
cause that is not known, and `protocol` for a protocol error without a known
reason. `incompatible` means that both sides have no algorithm in common. Once
the host has shown its key, a silent server is a `timeout` of the login. An
optional `failureDetail` holds the original words of the system, the SSH
library or the server on a single line, for the hop that `jump` names. Nothing
that a server says is quoted once any server of the connection was sent a
password or another answer. Offer it under a details button and never in place
of the message. It is untrusted plain text. The code of a network has none.

A changed key stops login. Show `oldFingerprint` and `newFingerprint` when
present. Do not retry automatically. Local session
events are unchanged.

```json
{"event":"sections","view":0,"value":[{"host":"","name":"","views":[2]},{"host":"…","name":"…","views":[4]}]}
{"event":"ask","view":4,"value":{"attempt":5,"ask":8,"kind":"trust","address":"…","port":22,"user":"…","algorithm":"…","fingerprint":"…"}}
{"event":"dismiss","view":4,"value":{"attempt":5,"ask":8}}
{"event":"ask","view":4,"value":{"attempt":5,"ask":9,"kind":"password","address":"…","port":22,"user":"…"}}
```

A `trustNotSaved` event carries `attempt` and `jump`. Show a warning for
that host. Its fingerprint was trusted for this connection only. It needs
no answer. A management login also supplies `command` and `ownerAttempt`.

Sections replace the sidebar grouping and order. The empty host denotes
the local group. Each tab follows its first pane as one block. Keep groups
with a remote action and an explicitly empty views array. The source of
that action can belong to another block. Questions belong to a
single view, attempt and ask number. A session event for that attempt
precedes each initial ask. Show them in that pane only, even
when switching sessions. Clear a password field on submission or dismissal.
A late answer returns `stale`. Cancel the pending open or restart to abort
a login. Never forward pending keystrokes into a new connection. Before
ready the terminal accepts only the current server question in stage
`asking`. Those questions are answered directly in the terminal.
The `question` field identifies the current server question or is zero
when none is active. For a remote paste pass the attempt, question and
`paneSample` captured when invoking the menu, e.g.
`{"op":"paste","view":4,"attempt":5,"question":0,"paneSample":3}`.
An absent sample means zero. The native host checks these values against the
delivered session and the active input target. Only the current question may
accept an answer. Pasted answers use the first line only, ignore control
characters and submit on a line ending. Submission discards keys buffered
during the read. A pending picker cannot authorize input for a later shell
on the same connection.

### Host editor

`moke_host_edit` takes UTF-8 JSON on the UI thread. Supply the original
public fields in `base`, the current controls in `draft` and optionally a
freshly read card for the same ID in `latest`. The form sends only
`passwordEdited`, never a password. Set `cancel` for Cancel or Escape and
`chinese` for the Chinese summary. Release the returned UTF-8 JSON with
`moke_host_edit_release`.

Use `ask` before leaving the page. On conflict, show `summary` and, if the
user keeps their edits, refill the form from `merged`. Clear the password
input when `resetPassword` is true. Save with the latest reference. Offer a
new host without the old reference only after a successful list read confirms
the original ID is gone.

## Read-only SSH configuration

When `info.data.config == 1`, the existing `hosts` result also carries a
`config` array. A `configError` string reports `read`, `permission`,
`unsupported`, `too_large` or `busy` for this source only. Saved hosts
remain usable. Read the list again when entering the hosts page, returning
to the foreground or receiving `{"event":"configChanged","view":0,"value":1}`.
The value is a change number, never a snapshot or connection ticket.

A configuration entry is a read-only card. Its id identifies the source
and original case-sensitive name. Its revision also covers the selected
route, authentication and trust options. The route field is an opaque
identity for comparing a live session with the displayed destination.
Keep aliases searchable, respect the supplied file order and group names,
and keep hidden repository hosts out of the initial list. An empty group
names the main file. The optional system flag identifies system entries.
Saved cards may carry aliases from equivalent configuration entries.
An optional represented count gives the number of equivalent entries.
Their cards are in `representedEntries` for the tabs opened from one. Do
not list them.

```json
{"source":"config","id":"…","revision":"…","name":"…","group":"","address":"…","port":22,"user":"…","file":"…","line":3,"aliases":[],"mode":"native","reason":"","unused":[],"route":"…","system":false,"hidden":false}
```

When the system configuration cannot be read, user entries remain visible
with `mode:"local"`, `reason:"systemConfigUnreadable"` and `reasonFile`
naming the system file or include pattern that failed. Show that path
with the localized reason. The original `file` and `line` still describe
the user entry. These cards cannot authorize a connection. A missing user
configuration still allows system entries to be listed.

Only `native` cards can open a session here. `local` requires the local
client. `blocked` cannot be used. Show the reason without executing a
command or substituting a direct connection. Do not pass command text,
key material, credentials or configuration file contents to the UI.

An entry that goes over one jump host carries `jumpHostId` and `jump` like
a saved card, with the id, address, port and user. `jump.name` is how the
configuration writes it. Every hop has its own fingerprint, identities and
strictness, so questions and failures name theirs by the boolean `jump`.
With more jump hosts the card is `local` and its reason is `JumpChain`.
With names that lead back to each other it is `blocked` with `JumpLoop`.
`reasonJump` names the jump host if the reason is a setting of that one.

Open with the same numbered command and only the frozen reference:
`{"op":"open","view":4,"host":{"source":"config","id":"…","revision":"…"}}`.
A restart uses the original reference. Both re-read and check the source.
A mismatch returns `conflict`. Offer to refresh the list, never retry under
an updated identity. The session event carries `source:"config"` and
`route`. No edit, delete or last-connection write applies to these cards.
Terminal questions still belong to their original attempt and question.

## Remote sessions

When `info.data.tmux == 1`, saved SSH and mosh hosts support a boolean
`tmux` in their cards and in `saveHost`. New hosts default to false. Return
the setting on edit. Configuration sources remain read-only. An open
that finds a pending pane returns its existing `data.view`.

An enabled session adds `tmux:true`, `destination` (pending, shell or
remote), `remoteName`, `paneSample` and `remoteList`. The sample identifies
the observed pane binding within an attempt. It changes even on a switch
away and back. Use the list generation separately for list actions.
After login a pending pane reaches phase ready, stage selecting.
Keep its terminal input disabled until
stage ready. Server questions in stage asking retain their normal priority.
Escape in the picker closes only the local pane.

```json
{"state":"known","generation":7,"busy":false,"shell":true,"ended":false,"items":[{"token":"…","name":"build","doing":"","windows":1,"elsewhere":0,"ownClientsExcluded":false,"here":false,"front":false,"selected":false,"landing":4}]}
```

The list state is known, checking, connecting, offline, notInstalled,
unsupported, unreadable or idle. Only known has a count. An idle source is
ready for a refresh but has no list yet. Show its entry without a count or
progress indicator and refresh when the user opens it. A section's optional `remote` contains
the source view, attempt, generation, state and count. Use the matching
session list. A token tracks an object through a rename. Always submit it
together with the current source, attempt and generation. Generation can
be zero before a list arrives. Never infer identity from a row number or
name. Keep the selection on a refresh only if its token still exists.

Use the section name for the group heading and both remote session lists.
A name change affects display only. `elsewhere` counts remaining clients.
Show a positive count as other clients only when `ownClientsExcluded` is
true, meaning at least one live attachment of this app was subtracted.
If false or absent, show the count as connected clients. Omit zero and
unknown counts. `here` and `front` can include disconnected views.

```json
{"op":"remoteRefresh","view":4,"attempt":5}
{"op":"remoteShell","view":4,"attempt":5,"generation":7}
{"op":"remoteSelect","view":4,"sourceView":4,"attempt":5,"generation":7,"token":"…","targetAttempt":5,"reuseOnly":false}
```

Allow shell only when shell is true and busy is false. For selection, use
the suggested landing view or allocate a new increasing view if landing
is zero. The attempt and generation refer to sourceView. An open may
require a new login in the landing pane. Use the returned data.view to
locate the confirmed session. Pass targetAttempt for the landing pane (zero for a new one). When
reuseOnly is true a disconnect invalidates the choice and cannot start
a new login. A reused session keeps its existing login. A cancelled
replacement can restore its disconnected predecessor. Its session event
then names the cancelled attempt in rollbackFrom.
The result precedes exit of a redundant picker. Do not steal focus after
a switch. A stale selection requires another explicit choice. Restart
retains the original destination and never creates a replacement session.

### Remote session management

Send `tmuxClose:1` with the info request before exposing SSH connections.
A client without that handshake receives `remote:0`. Require both `remote`
and `tmuxClose` in the response. This only negotiates the interface.
Only saved SSH and mosh connections with multiplexing enabled are
eligible. Check `info.data.tmuxCreate`,
`info.data.tmuxManage` and `info.data.tmuxClose` independently. The choices
list supplies `canCreate`, `defaultName` and a suggested `landing`.
A manageable item has `canManage:true`. For the pane's rename shortcut,
match the list's nonempty `ownToken` to such an item. Only the current
verified attachment supplies this token. Do not use the landing pane or
the displayed name to infer a binding. For creation pass `targetAttempt`
for the suggested pending pane, or zero for a new pane. A verified empty
list can allow creation. Present the suggested name for explicit submission.
Creation and renaming require a
user action and a current generation. A confirmed creation supplies its
own object identity. No later step looks it up by name.

```json
{"op":"remoteCreate","view":4,"sourceView":4,"attempt":5,"generation":7,"targetAttempt":5,"name":"work"}
{"op":"remoteRename","view":4,"attempt":5,"generation":7,"token":"…","name":"work"}
{"op":"remoteCloseCheck","view":4,"attempt":5,"confirmClose":true}
{"op":"close","view":4,"attempt":5,"closeToken":"…"}
```

Management may ask for a password using an independent authentication
attempt. The `manageAsk` and `manageDismiss` events add `ownerAttempt` and
`command` to the regular question fields. Check both before showing the
question. Use its own attempt and ask number with `answer`. For a new
landing pane ownerAttempt is zero. A subsequent terminal login has a
separate attempt. Keep the source pane when opening a new one. Discard
a provisional pane if no terminal login was started. Never repeat a write
after an unknown outcome.

A new terminal attempt is delivered before its opening command completes,
even if login fails before a password prompt. After a confirmed creation,
cancelling the separate login retains the disconnected destination for
restart. If a write invalidates the source list, request a fresh read without
repeating the write. An error with `notApplied:true` indicates that the
management request was rejected before admission. Only restore the draft
after rechecking the same endpoint and object. Never submit it automatically.
An error code alone does not establish whether a write was applied.

A close check freezes the connection and any verified client. Pass the
current `confirmClose` preference for a plain shell (default true). Keep
it true on the last pane. A live attachment or uncertain destination
still requires confirmation. Send the close token and attempt when
closing any settled multiplexed pane. Unselected panes close directly.
The check returns
`closeToken`, `action` (ask or close), `name`, `otherClients`, `unknown`
and `canEnd:false`. Only disconnect locally. A stale token requires
another check.

## Terminal find

The extended info response includes `"find":1`. Enable find on a ready,
attached terminal. Opening the editor changes keyboard focus only. Keep
the same surface and grid. A find request has an ordinary positive command
ID below 2^63. Reuse that number as the query handle for navigation and
close. Send a fresh find request on every edit, including clearing the field.
Use zero for both connection fields on a local shell.

```json
{"op":"find","view":2,"attempt":0,"paneSample":0,"text":"build"}
{"op":"findStep","view":2,"query":42,"newer":false}
{"op":"findClose","view":2,"query":42}
```

The command result acknowledges the change. Stale targets return `stale`.
Find events replace unread find events for the view. Display only the
matching query in its visible view. Changing the current view leaves other
visible searches open. A suspended view may close an existing query. The first result selects the newest match. False moves toward
older matches, true toward newer ones, wrapping at each end. Steps received
while scanning apply on completion. Counts are one-based, with 0/0 for an
empty result. Keep the previous count during a refresh of the same query.
A pending or failed search has no new count. Errors are `limit` or `failed`.

```json
{"event":"find","view":2,"value":{"query":42,"screenOnly":false,"pending":true}}
{"event":"find","view":2,"value":{"query":42,"screenOnly":false,"current":4,"total":5}}
{"event":"find","view":2,"value":{"query":42,"screenOnly":true,"error":"limit"}}
{"event":"find","view":2,"value":{"query":42,"closed":true}}
```

Detach, disconnect and a different remote pane or connection retire the query.
A new grid or screen restarts it with the same text. Show the screen-only
label when reported, including for empty text. Query text remains in
memory. The renderer takes highlights from the confirmed frame.

## Local diagnostics

Start diagnostics once on a background thread during application startup.
The library must stay loaded until process exit. These exports do not borrow
a host. Wait for initialization before requesting the startup notice.

- `moke_diagnostics_start(abi, version, os, debug)` checks the ABI. Pack the four
  unsigned 16-bit assembly version components most significant first. Pack
  OS major, minor and build in the low three words. Set debug to 0 or 1.
  Initialization opens a private, exclusive emergency file for this process.
  A missing or failed installation must not prevent a normal launch.
- `moke_managed_failure(kind, code, frames, count)` accepts a 32-bit HRESULT
  and up to 32 relative instruction offsets in the app image. A null pointer
  is valid only with zero count. Kinds 0–6 mean other, out of memory,
  invalid operation, null reference, index out of range, argument and I/O.
  The callback can run on any thread and does not handle the exception.
- `moke_copy_report(window, bytes, len)` copies the displayed UTF-8 JSON to
  the clipboard on explicit request. Run on a background thread, with a
  valid owner HWND and at most 48 KiB. Check the returned status.

Rust panic handling still unwinds to the existing isolation boundary. The
last-chance exception filter preserves the previous filter. The writer runs
independently of the terminal and UI. Fault callbacks wait at most three
seconds for their own write. The worker releases waiters even on unwind.
Native faults and out-of-memory exceptions only write and flush a fixed
48-byte numeric record. A subsequent launch imports a complete record into
the journal under the same ID. Reporting is best effort, including during
initialization and process teardown.
No exception messages, paths, absolute addresses or terminal data are inputs.

All three JSON commands omit view and use the normal asynchronous result path.

| op | arguments | success data |
| --- | --- | --- |
| crashNotice | none, once on startup | reportId or null, claimed before display |
| crashes | none | reports, newest first, each with id and report |
| deleteCrash | reportId | empty object, missing if already gone |

Shutdown drains accepted deletions with settings writes under the same
deadline. A null report indicates an unreadable body. A list failure returns read,
never a successful empty list. Only display, copy or save the validated
report object. The private numeric capture fields stay on disk. Reports have the
common fields of every platform, with platform windows and no Android device fields.
Native failures use native_crash, Rust panics use uncaught, and managed
failures use uncaught or oom. Retain five reports. Suppress the startup
notice from the third consecutive failure with gaps of at most ten seconds.

## Network runtime

These numbered commands omit `view`. Wait for the preceding lifecycle result
before issuing a dependent command. The host supplies all paths. The network
helper must be installed next to the application as `moke-netbridge.exe`.

| Command | Result |
| --- | --- |
| `{"op":"networkOpen"}` | Bind the kernel network root and its encrypted identity store. Opening returns before the initial identity scan completes. The first bridge call starts the helper. A duplicate open returns `busy`. |
| `{"op":"networkClose"}` | Seal the root and drain its work. Success confirms process exit, completion of both pipe workers and release of the profile lock. Closing a closed root succeeds. `busy` leaves the root sealed while cleanup is incomplete. |
| `{"op":"networkStatus"}` | Read the current root and the kernel's network snapshot. This does not open a root. |

The `data` of a successful status result has a `state`. For `closed`, `closing`
or `failed`, discard previous entries. A failed helper cannot restart on the
same root. Discard its tickets and relays. A new connection, page watch,
device query or edit can bind a fresh root once the old process, state
callbacks and leases drain. The new root resumes durable retirement.
A lost result after dispatch has unknown effect. Never replay a call or
switch to a direct route.

`idle` means the root is open without a helper. `running` means the helper is
present. Both include a kernel snapshot version and a `networks` array.

```json
{"state":"idle","version":2,"networks":[{"id":"sample","running":false,"leases":0,"phase":"checking","loggedIn":null,"expired":false,"login":null}]}
```

Each entry uses the saved network ID. The entry's `running` and `leases`
describe the current identity or proxy revision. For a proxy, `phase` and
`loggedIn` are null. A null login marker for a node means unread. Node phases
are `checking`, `notLoggedIn`, `connecting`, `waitingBrowser`, `waitingApproval`,
`expired`, `loggedIn` and `active`. An optional `login` carries an attempt number
and a state of `busy`, `browser` or `failed`. A failed login has an `error` of
kind `inUse`, `network` (bridge code) or `store` (storage status code).
The optional `node` holds the current sample's `loginName`, `tailnet` and `ips`.
No credentials or authorization URLs appear in this snapshot. A `read` error
leaves the catalog unknown. Discard a `stale` result from a replaced root.

### Network editing and selection

All network commands are global. Read `networkList` for `items` and
`defaultControl`. Each row includes `id`, `stamp`, `revision`, `name`, `kind` and
the number of referring hosts (null when unavailable). Pass the ID and stamp
back for edits, logout and deletion. They protect the selected revision.
Passwords and registration keys are absent from the listing.

- `networkSave` creates a row when the ID is absent. For `PROXY`, supply
  `proxyType` (SOCKS5, SOCKS4, HTTP or HTTPS), `proxyHost`, `proxyPort`,
  `username` and `extraCaPem`. Set `keepPassword` to retain an existing
  credential only when the proxy type, host, port, username and trusted
  roots are unchanged. For `TAILSCALE`, supply `controlUrl`
  and `deviceName`. Set `login` to start login after saving and `useKey`
  to register with a key. Only the top-level `value` supplies a password
  or registration key. Return the saved ID. A save is not a login receipt.
- `networkWatch` takes a boolean `on` indicating page visibility.
  Wait for a successful watch before polling or opening the device picker.
  `networkStatus` reports the current attempt, including a presentation
  code on failure. Use that same code at connection time.
- `networkLoginUrl` takes `id`, `attempt` and `auto`. Consume the optional
  `url` only for that attempt and never log it. Automatic delivery is
  single-use. `networkCancel` takes the ID and attempt.
- `networkDevices` takes `id` and returns `items` with device ID, name,
  address, online flag and OS. Selecting a device only fills the host form.
- `networkLogout` retains the entry. `networkDelete` removes it after
  retirement. An `offline` result means local cleanup completed without
  confirmed server logout. On `unconfirmed`, reload the saved state.

Saved SSH, mosh and Telnet hosts and jump records carry `networkId`.
Open the network root before starting a routed connection, including a
restored tab when first selected. An empty ID selects a direct first hop. With a jump host its network determines the first hop. An invalid
or missing reference prevents the connection. A changed network revision
or identity invalidates the previous connection and remote-session references.

## Configuration backup

Use `{"op":"backup","action":"status","zh":false}` without a view. Supply
`zh` on every command. Submit one command at a time. On status ok, read
`data` below or `{error,message}` with a stable upper-case error code and
localized text. Use ordinary cancellation by command ID for reads, setup
and upload. Wait for the actual result before releasing an open backup.
Do not infer rollback on dismissal. Tokens and IDs are nonzero integers.

| action | Additional fields | Result |
| --- | --- | --- |
| status | | connected, unreadable, damaged, hasPassword, hasPassphrase (flags), url, username, directory, lastBackupMillis (0 if unknown), message (empty if none) |
| configure | url, username, directory, password (server), passphrase (backup, omit to reuse) | {} |
| clear | confirmed true after confirmation | {} |
| export | passphrase (omit to reuse) | token, name for the save dialog |
| save | token, absolute path, replace (true only after system overwrite confirmation) | {}, retry another path on failure |
| open | absolute path | Open result, trying the stored passphrase |
| unlock | token, passphrase for this file | Open result |
| preview | file, categories (array, initially hosts, keys, networks, fingerprints, settings), replace (initially false), auto (true only when selecting hosts) | preview, categories including automatic selections, lines (string array), canApply, dangerous, confirmTitle, confirmMessage |
| apply | preview, confirmed true | outcome (full, partial or failed), title, lines, needsLogin (network names), retry (allow a fresh preview) |
| close | token | {}, releases the export, opened file and preview for that token |
| list | | items, newest first. Each item has name, size, modifiedMillis (0 if unknown), etag (string or null), title, subtitle |
| upload | | name |
| download | item (whole row) | Open result |
| delete | latest item, confirmed true | {} or error. CHANGED may supply current (a replacement item). Require a new inspection and confirmation |

An open result includes token, file, title, subtitle and counts keyed by
category. On failure after reading, it has token, error and message instead.
Retry PASSWORD_REQUIRED or WRONG_PASSWORD with unlock. Remote details
also have item, deleteTitle and deleteMessage, even for a locked backup.
A failed download has only error and message. Keep the name including
any directory prefix intact. Never automatically retry a deletion.
Close the token on dismissal, including after a save or a cancelled dialog.
Invalidate an old preview on every selection or mode change. Confirm the
latest applicable preview using its strings and dangerous flag, defaulting
to cancel. Saving stages the file with normal folder permissions before renaming it in place.
On `{"event":"backupRefresh","view":0,"value":{"command":42,"phase":"before"}}`
reload hosts, preferences, networks and keys across windows. Repeat for
phase after, even on failure. Discard stale responses from the earlier phase.
Command is the original apply ID. No acknowledgement is needed.
Check status after configuration, removal or upload and refresh remote items.

Confirm new passphrases twice, with at least eight Unicode scalar values.
Keep secrets untrimmed in top-level password and passphrase fields only.
Clear secret buffers after use. Never log them or keep them in page state.

### One WebDAV exchange

On `{"event":"backupHttp","view":0,"value":{"request":7}}` use
`moke_backup_bytes` with this request ID and part 0 for UTF-8 JSON
`{method,url,headers,limit,follow}` (headers is a string map), part 1 for
raw body bytes. MORE gives the required size, OK the copied size, without
a terminator. A zero-length buffer may be null. The headers contain secrets.
Use HTTPS with the system proxy and certificate settings. Bypass in-app proxies and Tailscale. Disable system credentials, cookies, caches, automatic
retry or redirect. Return redirects to the host even when follow is true.
Cancel the transport on backupHttpCancel with the same request number.

Call `moke_backup_reply` once with UTF-8 JSON `{status,etag,location}`
(omit absent headers, preserve quotes) and the complete binary body for
GET 200 or PROPFIND 207 only. Enforce limit and 32 MiB on both declared
and received lengths. Send `{"error":"TooLarge"}` on excess, Certificate
for certificate failures or Network for other failures including stalls,
with no body. OK acknowledges delivery. INVALID includes expired requests.
Clear buffers after use. Never log credentials, headers or response bodies.

Status also returns lastBackup (local short date and time to minutes, empty
if unknown) and labels with username, confirmPassphrase, backups, login,
mergeHint and replaceHint. Use subtitle for the formatted time in each item
and open result. Preview includes modeHint for the current mode. Apply
includes loginTitle for the networks needing sign-in.
