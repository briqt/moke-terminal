// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <stdint.h>
#include <stddef.h>

#define MOKE_ABI 15u
enum { MOKE_OK = 0, MOKE_EMPTY = 1, MOKE_MORE = 2, MOKE_FILE_EVENT = 3, MOKE_BUSY = -4 };

// Borrowed UTF-8 JSON for the lifetime of the library, or NULL on failure.
// pairs: [{name,dark,light}], more: [{name,id}].
const char *moke_schemes(void);
// Returns the length in UTF-16 units. Zero means no message for that code.
size_t moke_detail(const uint8_t *row, size_t len, uint64_t elapsed, int32_t chinese, uint16_t *out, size_t units);
// UTF-8 JSON {hosts:[{name,stage,destination,moshWait}], local, check}, see session/closing.rs.
// The same length and copy rule. Zero if nothing is lost.
size_t moke_close_note(const uint8_t *question, size_t len, int32_t chinese, uint16_t *out, size_t units);
// The session to show when one goes, or zero if it is the only one. UTF-8 JSON
// [{view,host,folded}] in the order of the list, with the one that goes.
uint64_t moke_neighbor(const uint8_t *list, size_t len, uint64_t gone);
// Shader cursor: 0 hidden, 1 bar, 2 block, 3 underline, 4 outline.
uint8_t moke_cursor_shape(uint8_t visible, uint8_t shape, uint8_t keyboard_focus);
// Whether a notice belongs at the bottom of its pane. was is less than zero while none is shown.
uint8_t moke_below(int32_t cursor, int32_t last, int32_t height, int32_t top, int32_t cell, int32_t reach, int32_t was, uint8_t prefer_bottom);
// Whether a failure is worth telling: 0 nowhere, 1 in place, 2 over the page.
uint8_t moke_notice(const char *place, const char *code, uint8_t attached);
int32_t moke_message(const uint8_t *code, size_t len, int32_t chinese, uint16_t *out, size_t units);
int32_t moke_route_below(double available, double address, double route, double gap);
// Returns the replacement port when toggling Telnet, or zero to keep the input.
int32_t moke_switched_port(const uint8_t *port, size_t len, int32_t was_telnet, int32_t telnet);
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
// NUL-terminated UTF-8 id and tone ("" for ink). Writes 0xRRGGBB values
// for ANSI 0..15, foreground and background. Returns MOKE_OK on success.
int32_t moke_palette(const char *id, const char *tone, uint32_t out[18]);

// Stateless UTF-8 JSON. MOKE_MORE reports the size needed for the answer.
int32_t moke_update(const uint8_t *question, size_t length, uint8_t *out, size_t capacity, size_t *size);
// Stateless layout query with the same buffer and thread contract.
int32_t moke_layout(const uint8_t *question, size_t length, uint8_t *out, size_t capacity, size_t *size);
typedef struct Moke Moke;
typedef struct { uint64_t code; uint16_t version[4], os[3]; } MokeBuild;
typedef struct MokeImage MokeImage;
typedef struct { uint16_t cols, rows, width, height; } MokeSize;
typedef struct { uint64_t view, binding, attempt, question; } MokeFocus;
typedef struct {
    uint32_t offset, length, foreground, background;
    uint16_t flags;
    uint8_t columns, highlight;
} MokeCell;
typedef struct {
    uint64_t view, binding, attempt, serial;
    // 0xAARRGGBB. The cursor gives way to black or white on a cell as dark or bright as itself.
    uint32_t background, cursor;
    uint16_t cols, rows, x, y;
    uint8_t visible, shape;
    const MokeCell *cells;
    const uint8_t *text;
    size_t bytes;
    uint16_t crop, terminal_rows;
    uint64_t selection, revision, find_query;
    uint8_t high_contrast, alternate;
    // The rows that somebody follows, less than zero without one.
    int32_t cursor_row, last_row;
} MokeFrame;

typedef struct {
    int32_t col, row, lines;
    uint8_t action, button, clicks, modifiers;
} MokePointer;

// Single UI owner. Wake may only signal the event source, on any thread.
// Keep context alive through stopped and destroy. All input buffers are borrowed.
Moke *moke_create(uint32_t abi, void (*wake)(uintptr_t), uintptr_t context, const char *locale, const char *isolated_home,
                  const char *directory, int32_t (*unlock)(uint8_t create, uint8_t *key32), const uint8_t *test_key32,
                  MokeBuild build);
int32_t moke_command(Moke *, uint64_t id, const uint8_t *, size_t);
int32_t moke_backup_bytes(Moke *, uint64_t request, uint32_t part, uint8_t *out, size_t capacity, size_t *size);
int32_t moke_backup_reply(Moke *, uint64_t request, const uint8_t *json, size_t len, const uint8_t *body, size_t bytes);
int32_t moke_cancel(Moke *, uint64_t id);
// MOKE_FILE_EVENT returns a complete file event for serial background decoding.
int32_t moke_poll(Moke *, uint8_t *, size_t capacity, size_t *bytes);
// Copy a preview by its content ID, or a read-only path by its launch token.
// With copy=0, text and small images return data. Stored images return paths.
// With copy=1, fetch the path for a launch token. MORE returns the size.
// On MORE or OK, is_path=1 indicates raw path bytes without a trailing NUL.
int32_t moke_file_bytes(Moke *, uint64_t view, uint64_t id, uint8_t copy, uint8_t *, size_t capacity, size_t *bytes, uint8_t *is_path);
int32_t moke_composing(Moke *, MokeFocus, uint8_t active);
size_t moke_image_pixels(void);
int32_t moke_begin_read(Moke *, MokeFocus, uint64_t id);
int32_t moke_finish_read(Moke *, uint64_t id, uint8_t kind, const uint8_t *, size_t);
int32_t moke_activity(Moke *, uint64_t window, uint64_t sequence, uint8_t covered, uint64_t (*version)(void));
int32_t moke_appearance(Moke *, uint8_t dark, uint8_t system_high);
// A fresh binding shows one view. Resize with the same binding. Only
// withdraw removes it. The current view owns the keyboard.
int32_t moke_surface(Moke *, MokeFocus, MokeSize);
int32_t moke_withdraw(Moke *, MokeFocus);
int32_t moke_current(Moke *, MokeFocus);
int32_t moke_text(Moke *, MokeFocus, const uint8_t *, size_t, uint8_t paste);
// Takes ownership even on failure. Encode is called at most once on a worker.
int32_t moke_picture(Moke *, MokeFocus, uint64_t read, uintptr_t, intptr_t (*encode)(uintptr_t, const uint8_t **), void (*release)(uintptr_t));
int32_t moke_pointer(Moke *, MokeFocus, uint64_t serial, MokePointer);
int32_t moke_key(Moke *, MokeFocus, uint16_t code, uint32_t scalar, uint8_t modifiers);
// Drain until empty. Release every image. Confirm only the binding drawn.
MokeImage *moke_frame(Moke *, MokeFrame *out);
void moke_presented(Moke *, uint64_t binding, uint64_t serial);
void moke_release(MokeImage *);
void moke_session_ending(Moke *, uint8_t);
void moke_shutdown(Moke *);
int32_t moke_destroy(Moke *);
// Last resort for a disconnected consumer. Transfer sole ownership to a
// background queue, never call the handle again, keep context until return.
int32_t moke_abandon(Moke *);

// Physical pixel coordinates for cell-local paths and rectangles.
typedef struct { uint32_t kind; float x, y, a, b, c, d; } MokePath;
size_t moke_geometry(uint32_t scalar, uint16_t width, uint16_t height, MokePath *, size_t capacity);
