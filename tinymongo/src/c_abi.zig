// C ABI exports (spec §4) — the stable surface for Zig/C/Rust/Node/Python
// FFI. v1 skeleton: signatures locked, bodies return -1 (no storage yet);
// the conformance-driven engine is exercised through `zig build test`.

/// Open `path` with the caller-supplied arena; returns a handle >= 0 or a
/// negative error (-1 open failed, -2 arena too small, ...).
pub export fn tm_open(
    path_ptr: [*]const u8,
    path_len: usize,
    arena_ptr: [*]u8,
    arena_len: usize,
) i32 {
    _ = path_ptr;
    _ = path_len;
    _ = arena_ptr;
    _ = arena_len;
    return -1; // storage backend lands with vfs native bindings
}

/// Insert one JSON document; auto-generates hex `_id` when missing.
pub export fn tm_insert(handle: i32, json_ptr: [*]const u8, json_len: usize) i32 {
    _ = handle;
    _ = json_ptr;
    _ = json_len;
    return -1;
}

/// Run a Mango `find`; writes NDJSON/JSON into out_buf, returns bytes
/// written or a negative error.
pub export fn tm_find(
    handle: i32,
    query_ptr: [*]const u8,
    query_len: usize,
    out_ptr: [*]u8,
    out_cap: usize,
) isize {
    _ = handle;
    _ = query_ptr;
    _ = query_len;
    _ = out_ptr;
    _ = out_cap;
    return -1;
}

/// Apply update operators ($set/$unset/$inc...) matching `filter`.
pub export fn tm_update(
    handle: i32,
    filter_ptr: [*]const u8,
    filter_len: usize,
    update_ptr: [*]const u8,
    update_len: usize,
) i32 {
    _ = handle;
    _ = filter_ptr;
    _ = filter_len;
    _ = update_ptr;
    _ = update_len;
    return -1;
}

/// Delete documents matching `filter`; returns count or negative error.
pub export fn tm_delete(handle: i32, filter_ptr: [*]const u8, filter_len: usize) i32 {
    _ = handle;
    _ = filter_ptr;
    _ = filter_len;
    return -1;
}

/// Rewrite live records (drop tombstones), atomically.
pub export fn tm_compact(handle: i32) i32 {
    _ = handle;
    return -1;
}

/// Close the handle and free its arena slice.
pub export fn tm_close(handle: i32) void {
    _ = handle;
}
