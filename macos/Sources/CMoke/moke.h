// Copyright (C) 2026 briqt
// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <stdint.h>
#include <stddef.h>

#define MOKE_ABI 3u
enum { MOKE_OK = 0, MOKE_EMPTY = 1, MOKE_MORE = 2 };

// Borrowed UTF-8 JSON for the lifetime of the library, or NULL on failure.
// pairs: [{name,dark,light}], more: [{name,id}].
const char *moke_schemes(void);
// NUL-terminated UTF-8 id and tone ("" for ink). Writes 0xRRGGBB values
// for ANSI 0..15, foreground and background. Returns MOKE_OK on success.
int32_t moke_palette(const char *id, const char *tone, uint32_t out[18]);
// Setting 0 follows the system, 1 is standard, 2 is high. Returns 0 or 1.
uint32_t moke_resolve_contrast(uint32_t setting, uint32_t system_high);

typedef struct Moke Moke;
typedef struct MokeImage MokeImage;
typedef struct { uint16_t cols, rows, width, height; } MokeSize;
typedef struct { uint64_t view, binding, attempt, question; } MokeFocus;
typedef struct {
    uint32_t offset, length, foreground, background;
    uint16_t flags;
    uint8_t columns, reserved;
} MokeCell;
typedef struct {
    uint64_t view, binding, attempt, serial;
    uint32_t background;
    uint16_t cols, rows, x, y;
    uint8_t visible, shape;
    const MokeCell *cells;
    const uint8_t *text;
    size_t bytes;
} MokeFrame;

// Single UI owner. Wake may only signal the event source, on any thread.
// Keep context alive through stopped and destroy. All input buffers are borrowed.
Moke *moke_create(uint32_t abi, void (*wake)(uintptr_t), uintptr_t context, const char *locale, const char *isolated_home);
int32_t moke_command(Moke *, uint64_t id, const uint8_t *, size_t);
int32_t moke_cancel(Moke *, uint64_t id);
int32_t moke_poll(Moke *, uint8_t *, size_t capacity, size_t *bytes);
int32_t moke_surface(Moke *, MokeFocus, MokeSize);
int32_t moke_text(Moke *, MokeFocus, const uint8_t *, size_t, uint8_t paste);
int32_t moke_key(Moke *, MokeFocus, uint16_t code, uint32_t scalar, uint8_t modifiers);
// One retained image until release. Confirm only after drawing this binding.
MokeImage *moke_frame(Moke *, MokeFrame *out);
void moke_presented(Moke *, uint64_t binding, uint64_t serial);
void moke_release(MokeImage *);
void moke_shutdown(Moke *);
int32_t moke_destroy(Moke *);
// Last resort for a disconnected consumer. Transfer sole ownership to a
// background queue, never call the handle again, keep context until return.
int32_t moke_abandon(Moke *);

// Physical pixel coordinates for cell-local paths and rectangles.
typedef struct { uint32_t kind; float x, y, a, b, c, d; } MokePath;
size_t moke_geometry(uint32_t scalar, uint16_t width, uint16_t height, MokePath *, size_t capacity);
