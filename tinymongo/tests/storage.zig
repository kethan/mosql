// Storage roundtrip tests: create/insert/reopen/update/delete/compact
// across the three formats, plus a C ABI smoke test. Tests may use std;
// only the core is nostd. Temp files live under .zig-cache/tmp.
const std = @import("std");
const tm = @import("tinymongo");

const Store = tm.store.Store;

fn tmpFilePath(buf: []u8, tmp: *std.testing.TmpDir, name: []const u8) ![]const u8 {
    // TmpDir exposes its cwd-relative sub_path; the store opens paths
    // through the process cwd, so no realpath is needed.
    return std.fmt.bufPrint(buf, ".zig-cache/tmp/{s}/{s}", .{ tmp.sub_path, name });
}

fn expectDocs(st: *Store, want: usize) !void {
    try std.testing.expectEqual(want, st.n);
}

// Full lifecycle on one format: create, insert, reopen, find, update,
// reopen, delete, reopen, compact, reopen.
fn roundtrip(ext: []const u8) !void {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();

    var name_buf: [64]u8 = undefined;
    var path_buf: [512]u8 = undefined;
    const name = try std.fmt.bufPrint(&name_buf, "rt{s}", .{ext});
    const path = try tmpFilePath(&path_buf, &tmp, name);

    const mem_a = try alloc.alloc(u8, 8 * 1024 * 1024);
    defer alloc.free(mem_a);
    const mem_b = try alloc.alloc(u8, 8 * 1024 * 1024);
    defer alloc.free(mem_b);
    const mem_c = try alloc.alloc(u8, 8 * 1024 * 1024);
    defer alloc.free(mem_c);
    const mem_d = try alloc.alloc(u8, 8 * 1024 * 1024);
    defer alloc.free(mem_d);
    const mem_e = try alloc.alloc(u8, 8 * 1024 * 1024);
    defer alloc.free(mem_e);

    // create + insert three docs
    {
        const st = try Store.open(path, mem_a);
        defer st.close();
        try st.insert("{\"_id\":1,\"name\":\"Alice\",\"age\":30}");
        try st.insert("{\"_id\":2,\"name\":\"Bob\",\"age\":22}");
        try st.insert("{\"_id\":3,\"name\":\"Carol\",\"age\":35}");
        try expectDocs(st, 3);
    }
    // reopen: all three persisted, find works
    {
        const st = try Store.open(path, mem_b);
        defer st.close();
        try expectDocs(st, 3);
        const r = try st.find("{\"selector\":{\"age\":{\"$gte\":25}}}");
        switch (r) {
            .docs => |d| try std.testing.expectEqual(@as(usize, 2), d.len),
            else => return error.UnexpectedResult,
        }
        const r2 = try st.find("{\"selector\":{},\"fields\":[\"name\"],\"limit\":2,\"sort\":{\"age\":1}}");
        switch (r2) {
            .docs => |d| {
                try std.testing.expectEqual(@as(usize, 2), d.len);
                // Bob(22), Alice(30) — fields projection drops age
                const n0 = tm.query.getPath(&d[0], "name").?;
                try std.testing.expect(tm.query.eqlBytes(n0.str, "Bob"));
                const has_age = tm.query.getPath(&d[0], "age");
                try std.testing.expect(has_age == null);
            },
            else => return error.UnexpectedResult,
        }
    }
    // update one, reopen and verify
    {
        const st = try Store.open(path, mem_c);
        defer st.close();
        const r = try st.updateMany("{\"_id\":2}", "{\"$set\":{\"age\":99}}", false);
        try std.testing.expectEqual(@as(usize, 1), r.matched);
        try std.testing.expectEqual(@as(usize, 1), r.modified);
    }
    {
        const st = try Store.open(path, mem_d);
        defer st.close();
        try expectDocs(st, 3);
        const r = try st.find("{\"selector\":{\"age\":99}}");
        switch (r) {
            .docs => |d| try std.testing.expectEqual(@as(usize, 1), d.len),
            else => return error.UnexpectedResult,
        }
        // delete Bob, verify count via delete of a missing key (0) — real delete below
        const gone = try st.deleteMany("{\"_id\":2}");
        try std.testing.expectEqual(@as(usize, 1), gone);
        try expectDocs(st, 2);
    }
    // reopen after delete, then compact and reopen once more
    {
        const st = try Store.open(path, mem_e);
        defer st.close();
        try expectDocs(st, 2);
        try st.compact();
        try expectDocs(st, 2);
    }
    {
        const mem_f = try alloc.alloc(u8, 8 * 1024 * 1024);
        defer alloc.free(mem_f);
        const st = try Store.open(path, mem_f);
        defer st.close();
        try expectDocs(st, 2);
        const r = try st.find("{\"selector\":{}}");
        switch (r) {
            .docs => |d| try std.testing.expectEqual(@as(usize, 2), d.len),
            else => return error.UnexpectedResult,
        }
    }
}

test "ndjson roundtrip" {
    try roundtrip(".ndjson");
}

test "db roundtrip" {
    try roundtrip(".db");
}

test "json roundtrip" {
    try roundtrip(".json");
}

test "csv roundtrip" { try roundtrip(".csv"); }
test "tsv roundtrip" { try roundtrip(".tsv"); }

// .csv extras: cell type inference (int/bool), leading-zero ids stay
// strings, and quoted fields containing the delimiter survive.
test "csv types and quoting" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var path_buf: [512]u8 = undefined;
    const path = try tmpFilePath(&path_buf, &tmp, "types.csv");

    const mem_a = try alloc.alloc(u8, 8 * 1024 * 1024);
    defer alloc.free(mem_a);
    {
        const st = try Store.open(path, mem_a);
        defer st.close();
        try st.insert("{\"_id\":1,\"zip\":\"007\",\"note\":\"a,b \\\"c\\\"\",\"age\":30,\"ok\":true}");
        try expectDocs(st, 1);
    }
    const mem_b = try alloc.alloc(u8, 8 * 1024 * 1024);
    defer alloc.free(mem_b);
    {
        const st = try Store.open(path, mem_b);
        defer st.close();
        try expectDocs(st, 1);
        // "007" must not become 7
        {
            const r = try st.find("{\"selector\":{\"zip\":\"007\"}}");
            switch (r) {
                .docs => |d| try std.testing.expectEqual(@as(usize, 1), d.len),
                else => return error.UnexpectedResult,
            }
        }
        // numeric selector: age reloaded as int
        {
            const r = try st.find("{\"selector\":{\"age\":{\"$gte\":25}}}");
            switch (r) {
                .docs => |d| try std.testing.expectEqual(@as(usize, 1), d.len),
                else => return error.UnexpectedResult,
            }
        }
        // bool inference
        {
            const r = try st.find("{\"selector\":{\"ok\":true}}");
            switch (r) {
                .docs => |d| try std.testing.expectEqual(@as(usize, 1), d.len),
                else => return error.UnexpectedResult,
            }
        }
        // quoted field with comma + escaped quotes survived the file
        {
            const r = try st.find("{\"selector\":{\"note\":\"a,b \\\"c\\\"\"}}");
            switch (r) {
                .docs => |d| try std.testing.expectEqual(@as(usize, 1), d.len),
                else => return error.UnexpectedResult,
            }
        }
    }
}

// .txt: ids are line numbers; only `text` is persisted.
test "txt roundtrip" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var path_buf: [512]u8 = undefined;
    const path = try tmpFilePath(&path_buf, &tmp, "lines.txt");

    const mem_a = try alloc.alloc(u8, 8 * 1024 * 1024);
    defer alloc.free(mem_a);
    {
        const st = try Store.open(path, mem_a);
        defer st.close();
        try st.insert("{\"text\":\"first line\"}");
        try st.insert("{\"text\":\"second line\"}");
        try expectDocs(st, 2);
    }
    const mem_b = try alloc.alloc(u8, 8 * 1024 * 1024);
    defer alloc.free(mem_b);
    {
        const st = try Store.open(path, mem_b);
        defer st.close();
        try expectDocs(st, 2);
        {
            const r = try st.find("{\"selector\":{\"_id\":2}}");
            switch (r) {
                .docs => |d| try std.testing.expectEqual(@as(usize, 1), d.len),
                else => return error.UnexpectedResult,
            }
        }
        {
            const r = try st.find("{\"selector\":{\"text\":\"second line\"}}");
            switch (r) {
                .docs => |d| try std.testing.expectEqual(@as(usize, 1), d.len),
                else => return error.UnexpectedResult,
            }
        }
        const u = try st.updateMany("{\"_id\":1}", "{\"$set\":{\"text\":\"changed\"}}", false);
        try std.testing.expectEqual(@as(usize, 1), u.matched);
        const gone = try st.deleteMany("{\"_id\":2}");
        try std.testing.expectEqual(@as(usize, 1), gone);
        try expectDocs(st, 1);
    }
    const mem_c = try alloc.alloc(u8, 8 * 1024 * 1024);
    defer alloc.free(mem_c);
    {
        const st = try Store.open(path, mem_c);
        defer st.close();
        try expectDocs(st, 1);
        const r = try st.find("{\"selector\":{\"text\":\"changed\"}}");
        switch (r) {
            .docs => |d| try std.testing.expectEqual(@as(usize, 1), d.len),
            else => return error.UnexpectedResult,
        }
        try st.compact();
        try expectDocs(st, 1);
    }
}

test "auto hex id on insert" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var path_buf: [512]u8 = undefined;
    const path = try tmpFilePath(&path_buf, &tmp, "ids.ndjson");

    const mem = try alloc.alloc(u8, 4 * 1024 * 1024);
    defer alloc.free(mem);
    const st = try Store.open(path, mem);
    defer st.close();
    try st.insert("{\"name\":\"no id here\"}");
    try st.insert("{\"name\":\"nor here\"}");
    try expectDocs(st, 2);
    const id0 = tm.query.getPath(&st.docs[0], "_id").?;
    try std.testing.expect(id0.* == .str);
    try std.testing.expectEqual(@as(usize, 16), id0.str.len);
    const id1 = tm.query.getPath(&st.docs[1], "_id").?;
    try std.testing.expect(!tm.query.eqlBytes(id0.str, id1.str));
}

test "c abi smoke" {
    const alloc = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var path_buf: [512]u8 = undefined;
    const path = try tmpFilePath(&path_buf, &tmp, "abi.ndjson");

    const mem = try alloc.alloc(u8, 8 * 1024 * 1024);
    defer alloc.free(mem);

    const h = tm.c_abi.tm_open(path.ptr, path.len, mem.ptr, mem.len);
    try std.testing.expect(h >= 0);

    const d1 = "{\"_id\":1,\"a\":1}";
    const d2 = "{\"_id\":2,\"a\":2}";
    try std.testing.expectEqual(@as(i32, 0), tm.c_abi.tm_insert(h, d1.ptr, d1.len));
    try std.testing.expectEqual(@as(i32, 0), tm.c_abi.tm_insert(h, d2.ptr, d2.len));

    const spec = "{\"selector\":{\"a\":{\"$gte\":2}}}";
    var out: [4096]u8 = undefined;
    const n = tm.c_abi.tm_find(h, spec.ptr, spec.len, &out, out.len);
    try std.testing.expect(n > 0);
    // parse the output back: must be a1-element array
    var arena_buf: [256 * 1024]u8 align(16) = undefined;
    var arena = tm.Arena.init(&arena_buf);
    const parsed = try tm.json.parse(out[0..@intCast(n)], &arena);
    switch (parsed) {
        .arr => |items| try std.testing.expectEqual(@as(usize, 1), items.len),
        else => return error.UnexpectedResult,
    }

    const sel1 = "{\"_id\":1}";
    const upd1 = "{\"$set\":{\"a\":10}}";
    const sel2 = "{\"_id\":2}";
    try std.testing.expectEqual(@as(i32, 1), tm.c_abi.tm_update(h, sel1.ptr, sel1.len, upd1.ptr, upd1.len));
    try std.testing.expectEqual(@as(i32, 1), tm.c_abi.tm_delete(h, sel2.ptr, sel2.len));
    try std.testing.expectEqual(@as(i32, 0), tm.c_abi.tm_compact(h));
    tm.c_abi.tm_close(h);

    // Reopen through the plain store: one doc, a=10.
    const mem2 = try alloc.alloc(u8, 4 * 1024 * 1024);
    defer alloc.free(mem2);
    const st = try Store.open(path, mem2);
    defer st.close();
    try expectDocs(st, 1);
    const r = try st.find("{\"selector\":{\"a\":10}}");
    switch (r) {
        .docs => |d| try std.testing.expectEqual(@as(usize, 1), d.len),
        else => return error.UnexpectedResult,
    }
}
