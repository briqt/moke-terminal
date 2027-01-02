// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later
#ifndef MOKE_H
#define MOKE_H

#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

#define MOKE_ABI 8u
#define MOKE_PREVIEW UINT64_C(0x7fffffffffffffff)
// Borrowed UTF-8 JSON for the lifetime of the library, or NULL on failure.
// pairs: [{name,dark,light}], more: [{name,id}].
const char *moke_schemes(void);
// NUL-terminated UTF-8 id and tone ("" for ink). Writes 0xRRGGBB values
// for ANSI 0..15, foreground and background. Returns MOKE_OK on success.
int32_t moke_palette(const char *id, const char *tone, uint32_t out[18]);

typedef struct Moke Moke;
enum MokeStatus {
    MOKE_OK = 0, MOKE_EMPTY = 1, MOKE_MORE = 2, MOKE_PASS = 3,
    MOKE_VERSION = -1, MOKE_INVALID = -2, MOKE_CLOSED = -3,
    MOKE_BUSY = -4, MOKE_PANIC = -5, MOKE_FAILED = -6
};

typedef struct {
    int32_t x, y;                 // origin in client pixels
    uint32_t width, height, dpi;
    uint32_t font;                // font in half points, 12..72, zero means 21
} MokeSize;
typedef struct {
    uint32_t message, vk, scan_flags, modifiers; // MSG, VK, low 32 bits of LPARAM, FVIRTKEY flags
} MokeKey;
enum MokeAction { MOKE_MOVE, MOKE_DOWN, MOKE_UP, MOKE_WHEEL, MOKE_LOST, MOKE_HOVER };
typedef struct {
    int32_t x, y, delta;          // panel pixels and signed wheel delta (120 per detent)
    uint32_t action, button, modifiers; // 0 none, 1 left, 2 middle, 3 right. Shift=4 Ctrl=8 Alt=16
    uint32_t clicks;              // left DOWN only, 0/1 single, 2 word, 3 line
} MokePointer;

// Process lifetime. Install once off the UI thread at startup. The failure
// callback can run on any thread, with at most 32 borrowed image offsets.
int32_t moke_diagnostics_start(uint32_t abi, uint64_t version, uint64_t os, uint32_t debug);
int32_t moke_managed_failure(uint32_t kind, uint32_t code, const uint32_t *frames, size_t count);

// Blocking clipboard write on a background thread, with borrowed UTF-8.
int32_t moke_copy_report(uintptr_t window, const uint8_t *bytes, size_t len);

// The shared text for an error code, on any thread and without a host. Returns
// its length in UTF-16 units and copies it when the buffer holds all of it.
// Zero means that the code has no text.
int32_t moke_message(const uint8_t *code, size_t len, int32_t chinese, uint16_t *out, size_t units);
// One SSH import list per panel, used on the UI thread. The UTF-8 JSON
// result is borrowed until the next edit or release. No private key data.
typedef struct MokeImportList MokeImportList;
MokeImportList *moke_import_list(void);
const char *moke_import_edit(MokeImportList *list, const uint8_t *json, size_t len);
void moke_import_release(MokeImportList *list);

// Returns owned UTF-8 JSON, or NULL for invalid input.
// Release each successful result with moke_host_edit_release.
char *moke_host_edit(const uint8_t *json, size_t len);
void moke_host_edit_release(char *result);

// Where a failure of an operation is shown, on any thread and without a host.
// 0 nowhere, 1 beside what it is about, 2 over the page.
int32_t moke_notice(const uint8_t *place, size_t place_len, const uint8_t *code, size_t code_len, int32_t attached);

// Exclusive verifier. End once on every path. Only a successful end authenticates the file.
typedef struct MokeDownload MokeDownload;
MokeDownload *moke_download_begin(const uint8_t *question, size_t len);
int32_t moke_download_chunk(MokeDownload *state, const uint8_t *data, size_t len);
int32_t moke_download_end(MokeDownload *state);
// One question about updates and its answer, both UTF-8 JSON, on any thread and
// without a host. MOKE_MORE reports the size of a longer answer.
int32_t moke_update(const uint8_t *question, size_t len, uint8_t *out, size_t capacity, size_t *size);
int32_t moke_layout(const uint8_t *question, size_t len, uint8_t *out, size_t capacity, size_t *size);

// All calls on the creating UI thread. See INTERFACE.md for the lifetime protocol.
int32_t moke_create(uint32_t abi, void *wake_event, Moke **out);
// Reuse a panel by passing it with the new view. Two nulls remove the panel.
int32_t moke_surface(Moke *, uint64_t view, void *window, void *panel);
int32_t moke_switched_port(const uint16_t *port, size_t units, int32_t was_telnet, int32_t telnet);
int32_t moke_measure(uint32_t dpi, uint32_t cols, uint32_t rows, uint32_t font, MokeSize *out);
int32_t moke_resize(Moke *, uint64_t view, const MokeSize *);
// Optional composition path. The caller owns the returned ID2D1Device reference.
int32_t moke_material_device(void **out);
// Issue increasing tokens. Reuse a token only for its live panel and surface.
int32_t moke_material_resize(Moke *, uint64_t view, const MokeSize *, void *surface, uint32_t opacity, uint64_t token);
// Keyboard menu anchor in panel pixels, or EMPTY without a visible cursor.
int32_t moke_menu_point(Moke *, uint64_t view, int32_t *x, int32_t *y);
// Whether a notice reaching that many pixels into the panel goes to its bottom,
// 1, or its top, 0. Pass its place so far as was, or -1 for a new one.
// Only the persistent session end notice requests prefer_bottom = 1.
int32_t moke_strip(Moke *, uint64_t view, uint32_t reach, int32_t was, int32_t prefer_bottom);
int32_t moke_window_active(Moke *, uint32_t active);
// 0 dark, 1 light, 2 a contrast theme of the system. Report it whenever it or
// the colors of that theme change. Sessions wait for the first report.
int32_t moke_appearance(Moke *, uint32_t look);
// Select this view. A null input window leaves keyboard input disabled.
int32_t moke_focus(Moke *, uint64_t view, void *input_window);
// OK for an application shortcut, PASS for composition or AltGr. No key is sent.
int32_t moke_shortcut(Moke *, const MokeKey *);
int32_t moke_key(Moke *, uint64_t view, const MokeKey *);
int32_t moke_text(Moke *, uint64_t view, const uint16_t *text, size_t units);
// Capture DOWN only on OK. PASS delegates to the UI. EMPTY ignores the press.
int32_t moke_pointer(Moke *, uint64_t view, const MokePointer *);
int32_t moke_command(Moke *, uint64_t id, const uint8_t *json, size_t bytes);
int32_t moke_backup_bytes(Moke *, uint64_t request, uint32_t part, uint8_t *out, size_t capacity, size_t *size);
int32_t moke_backup_reply(Moke *, uint64_t request, const uint8_t *json, size_t len, const uint8_t *body, size_t bytes);
int32_t moke_cancel(Moke *, uint64_t id);
size_t moke_image_pixels(void);
// A nonzero path flag means the bytes are a UTF-16LE copy path.
int32_t moke_file_bytes(Moke *, uint64_t view, uint64_t id, uint32_t launch,
                       uint8_t *buffer, size_t capacity, size_t *bytes, uint32_t *path);
int32_t moke_poll(Moke *, uint8_t *buffer, size_t capacity, size_t *bytes);
void moke_session_ending(int32_t ending);
uint32_t moke_shutdown_budget_ms(void);
int32_t moke_shutdown_for(Moke *, uint32_t remaining_ms);
int32_t moke_shutdown(Moke *);
int32_t moke_destroy(Moke *);

#ifdef __cplusplus
}
#endif
#endif
