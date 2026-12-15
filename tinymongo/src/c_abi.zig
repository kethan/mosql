// C ABI exports (spec §4) — the stable surface for Zig/C/Rust/Node/Python
// FFI. Handles are small integers into a fixed table (single-threaded
// v1: no locks). The caller supplies the arena at open; the Store and
// every doc live inside it, and tm_close only closes the file.
//
// Error codes (all negative): -1 open/io failed, -2 arena too small,
// -3 JSON/parse error, -4 bad handle or table full, -5 output buffer
// too small.
const store = @import("store.zig");
const json = @import("json.zig");

const MAX_HANDLES = 8;
var g_handles: [MAX_HANDLES]?*store.Store = @splat(null);

fn take(handle: i32) ?*store.Store {
    if (handle < 0 or handle >= MAX_HANDLES) return null;
    return g_handles[@intCast(handle)];
}

fn code(e: anyerror) i32 {
    return switch (e) {
        error.OutOfMemory => -2,
        error.BadJson, error.InvalidFormat => -3,
        else => -1,
    };
}

fn findSlot() ?usize {
    for (0..MAX_HANDLES) |i| {
        if (g_handles[i] == null) return i;
    }
    return null;
}

/// Open `path` with the caller-supplied arena; returns a handle >= 0 or a
/// negative error (-1 open failed, -2 arena too small, ...).
pub export fn tm_open(
    path_ptr: [*]const u8,
    path_len: usize,
    arena_ptr: [*]u8,
    arena_len: usize,
) i32 {
    const slot = findSlot() orelse return -4;
    const st = store.Store.open(path_ptr[0..path_len], arena_ptr[0..arena_len]) catch |e| return code(e);
    g_handles[slot] = st;
    return @intCast(slot);
}

/// Insert one JSON document; auto-generates hex `_id` when missing.
pub export fn tm_insert(handle: i32, json_ptr: [*]const u8, json_len: usize) i32 {
    const st = take(handle) orelse return -4;
    st.insert(json_ptr[0..json_len]) catch |e| return code(e);
    return 0;
}

/// Run a find spec ({selector, fields, sort, skip, limit}); writes a
/// JSON array into out_ptr, returns bytes written or a negative error.
pub export fn tm_find(
    handle: i32,
    query_ptr: [*]const u8,
    query_len: usize,
    out_ptr: [*]u8,
    out_cap: usize,
) isize {
    const st = take(handle) orelse return -4;
    const result = st.find(query_ptr[0..query_len]) catch |e| return code(e);
    const out = out_ptr[0..out_cap];
    const value: json.Value = switch (result) {
        .docs => |d| .{ .arr = d },
        .values => |v| .{ .arr = v },
        .count => |c| blk: {
            // ABI output is always a document array; count surfaces as
            // a single {count:n} row (harness shape).
            const m = st.arena.allocSlice(json.Member, 1) catch return code(error.OutOfMemory);
            m[0] = .{ .key = "count", .value = .{ .int = @intCast(c) } };
            const one = st.arena.allocSlice(json.Value, 1) catch return code(error.OutOfMemory);
            one[0] = .{ .obj = m };
            break :blk .{ .arr = one };
        },
    };
    const s = json.formatJson(&value, out) catch return -5;
    return @intCast(s.len);
}

/// Apply update operators ($set/$unset/$inc...) matching `filter`;
/// returns matched count or a negative error.
pub export fn tm_update(
    handle: i32,
    filter_ptr: [*]const u8,
    filter_len: usize,
    update_ptr: [*]const u8,
    update_len: usize,
) i32 {
    const st = take(handle) orelse return -4;
    const r = st.updateMany(filter_ptr[0..filter_len], update_ptr[0..update_len], false) catch |e| return code(e);
    return @intCast(r.matched);
}

/// Delete documents matching `filter`; returns count or negative error.
pub export fn tm_delete(handle: i32, filter_ptr: [*]const u8, filter_len: usize) i32 {
    const st = take(handle) orelse return -4;
    const n = st.deleteMany(filter_ptr[0..filter_len]) catch |e| return code(e);
    return @intCast(n);
}

/// Rewrite live records (drop tombstones), atomically.
pub export fn tm_compact(handle: i32) i32 {
    const st = take(handle) orelse return -4;
    st.compact() catch |e| return code(e);
    return 0;
}

/// Close the handle and free its arena slice.
pub export fn tm_close(handle: i32) void {
    const st = take(handle) orelse return;
    st.close();
    g_handles[@intCast(handle)] = null;
}
