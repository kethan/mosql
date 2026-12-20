// File-backed collection store (spec §1): six formats behind vfs —
//
//   .ndjson  one JSON doc per line; inserts append, mutations rewrite
//   .json    the whole file is one JSON array; mutations rewrite
//   .db      binary log: "TMY1" header + (u32 kind, u32 len, payload)
//            records; kind 1 = put (upsert by _id), kind 2 = del
//   .csv     header row + one record per row; cells type-inferred
//            ("30" -> int, "true" -> bool) so numeric selectors work;
//            quoted fields per RFC 4180; empty cell = field absent;
//            "null" cell = null. Nested values are JSON in the cell.
//   .tsv     same, tab-delimited
//   .txt     one record per line: _id = line number (1-based),
//            text = the line; only `text` survives a rewrite
//
// Load replays the file into an arena-backed doc list; every mutation
// persists immediately (append for ndjson/db inserts, full rewrite for
// everything else). Single-threaded v1: no locks, no crash-safe
// journaling (compact rewrites the live set explicitly).
//
// Nostd: no std — paths are suffix-matched by hand, integers are
// little-endian by hand; the only OS touch is through vfs.
const json = @import("json.zig");
const Arena = @import("arena.zig").Arena;
const query = @import("query.zig");
const update = @import("update.zig");
const vfs = @import("vfs.zig");
const Value = json.Value;
const Member = json.Member;

pub const Format = enum { ndjson, json, db, csv, tsv, txt };

pub const Error = error{ OutOfMemory, InvalidFormat, BadJson, Io, NotSupported };

pub const UpdateResult = struct {
    matched: usize,
    modified: usize,
};

pub const Store = struct {
    arena: Arena,
    /// Capacity slice; live docs are docs[0..n].
    docs: []Value,
    n: usize,
    path: []u8,
    format: Format,
    file: vfs.File,
    scratch: []u8,

    pub fn live(self: *Store) []Value {
        return self.docs[0..self.n];
    }

    /// Arena-owned pointer to a copy of `v` (escaping locals safely).
    fn valSlot(self: *Store, v: Value) Error!*const Value {
        const p = self.arena.allocSlice(Value, 1) catch return error.OutOfMemory;
        p[0] = v;
        return &p[0];
    }

    /// Carve a Store out of `mem` (struct first, arena over the rest),
    /// open/create the file, and load it. The Store lives in `mem`; the
    /// caller keeps ownership and frees it after `close`.
    pub fn open(path: []const u8, mem: []u8) Error!*Store {
        const format = detectFormat(path) orelse return error.InvalidFormat;
        const mask: usize = @alignOf(Store) - 1;
        const base = (@intFromPtr(mem.ptr) + mask) & ~mask;
        const end = @intFromPtr(mem.ptr) + mem.len;
        if (base + @sizeOf(Store) > end) return error.OutOfMemory;
        const st: *Store = @ptrFromInt(base);
        const arena_off = base + @sizeOf(Store) - @intFromPtr(mem.ptr);
        st.arena = Arena.init(mem[arena_off..]);
        st.format = format;
        st.n = 0;
        st.docs = st.arena.allocSlice(Value, 0) catch return error.OutOfMemory;
        st.path = st.arena.dupe(path) catch return error.OutOfMemory;
        st.scratch = st.arena.allocSlice(u8, 64 * 1024) catch return error.OutOfMemory;
        st.file = vfs.native(path, true) catch |e| switch (e) {
            error.NotSupported => return error.NotSupported,
            error.Io, error.FileNotFound => return error.Io,
        };
        st.load() catch |e| {
            vfs.close(st.file);
            return e;
        };
        return st;
    }

    pub fn close(self: *Store) void {
        vfs.close(self.file);
    }

    // ----- loading ---------------------------------------------------------

    fn load(self: *Store) Error!void {
        const size = vfs.size(self.file) catch return error.Io;
        if (size == 0) {
            // Fresh .db gets its header now so appends stay well-formed.
            if (self.format == .db) {
                var hdr: [8]u8 = undefined;
                @memcpy(hdr[0..4], "TMY1");
                writeU32Le(hdr[4..8], 1);
                vfs.writeAllAt(self.file, 0, &hdr) catch return error.Io;
                vfs.sync(self.file) catch return error.Io;
            }
            return;
        }
        const buf = self.arena.allocSlice(u8, @intCast(size)) catch return error.OutOfMemory;
        vfs.readAllAt(self.file, 0, buf) catch return error.Io;
        switch (self.format) {
            .ndjson => try self.loadLines(buf),
            .json => try self.loadArray(buf),
            .db => try self.loadDb(buf),
            .csv => try self.loadDelimited(buf, ','),
            .tsv => try self.loadDelimited(buf, '\t'),
            .txt => try self.loadTxt(buf),
        }
    }

    fn loadLines(self: *Store, buf: []const u8) Error!void {
        var start: usize = 0;
        var i: usize = 0;
        while (i < buf.len) : (i += 1) {
            if (buf[i] == '\n') {
                if (i > start) try self.pushParsed(buf[start..i]);
                start = i + 1;
            }
        }
        if (start < buf.len) try self.pushParsed(buf[start..]);
    }

    fn loadArray(self: *Store, buf: []const u8) Error!void {
        const v = json.parse(buf, &self.arena) catch return error.BadJson;
        const items = switch (v) {
            .arr => |a| a,
            else => return error.InvalidFormat,
        };
        for (items) |*it| {
            if (it.* != .obj) return error.BadJson;
            try self.pushPut(it.*);
        }
    }

    fn loadDb(self: *Store, buf: []const u8) Error!void {
        if (buf.len < 8) return error.InvalidFormat;
        if (!query.eqlBytes(buf[0..4], "TMY1")) return error.InvalidFormat;
        if (readU32Le(buf[4..8]) != 1) return error.InvalidFormat;
        var pos: usize = 8;
        while (pos < buf.len) {
            if (pos + 8 > buf.len) return error.InvalidFormat;
            const kind = readU32Le(buf[pos .. pos + 4]);
            const len = readU32Le(buf[pos + 4 .. pos + 8]);
            pos += 8;
            if (pos + len > buf.len) return error.InvalidFormat;
            const payload = buf[pos .. pos + len];
            pos += len;
            switch (kind) {
                1 => try self.pushParsedPut(payload),
                2 => {
                    // Del record: payload is the _id value as JSON.
                    const id = json.parse(payload, &self.arena) catch return error.BadJson;
                    self.removeById(&id);
                },
                else => return error.InvalidFormat,
            }
        }
    }

    fn pushParsed(self: *Store, bytes: []const u8) Error!void {
        const v = json.parse(bytes, &self.arena) catch return error.BadJson;
        if (v != .obj) return error.BadJson;
        try self.pushPut(v);
    }

    fn pushParsedPut(self: *Store, bytes: []const u8) Error!void {
        try self.pushParsed(bytes);
    }

    /// .txt: one record per line; `_id` = line number, `text` = line.
    fn loadTxt(self: *Store, buf: []const u8) Error!void {
        var start: usize = 0;
        var line_no: i64 = 0;
        var i: usize = 0;
        while (i < buf.len) : (i += 1) {
            if (buf[i] != '\n') continue;
            var end = i;
            if (end > start and buf[end - 1] == '\r') end -= 1;
            line_no += 1;
            try self.pushTxtLine(buf[start..end], line_no);
            start = i + 1;
        }
        if (start < buf.len) {
            var end = buf.len;
            if (end > start and buf[end - 1] == '\r') end -= 1;
            line_no += 1;
            try self.pushTxtLine(buf[start..end], line_no);
        }
    }

    fn pushTxtLine(self: *Store, text: []const u8, line_no: i64) Error!void {
        const ms = self.arena.allocSlice(Member, 2) catch return error.OutOfMemory;
        ms[0] = .{ .key = "_id", .value = .{ .int = line_no } };
        ms[1] = .{ .key = "text", .value = .{ .str = text } };
        try self.push(.{ .obj = ms });
    }

    /// .csv/.tsv: first record is the header; each later record becomes
    /// a doc keyed by it.
    fn loadDelimited(self: *Store, buf: []const u8, delim: u8) Error!void {
        var pos: usize = 0;
        var header = try self.nextRecord(buf, &pos, delim);
        while (pos < buf.len and header.len == 1 and header[0].len == 0)
            header = try self.nextRecord(buf, &pos, delim); // skip blank lines
        if (header.len == 1 and header[0].len == 0) return;
        for (header) |k| if (k.len == 0) return error.InvalidFormat;
        while (pos < buf.len) {
            const row = try self.nextRecord(buf, &pos, delim);
            if (row.len == 1 and row[0].len == 0) continue; // blank line
            const ms = self.arena.allocSlice(Member, header.len) catch return error.OutOfMemory;
            var n: usize = 0;
            for (header, 0..) |key, ci| {
                if (ci >= row.len or row[ci].len == 0) continue; // absent
                ms[n] = .{ .key = key, .value = try self.inferCell(row[ci]) };
                n += 1;
            }
            try self.push(.{ .obj = ms[0..n] });
        }
    }

    /// Parse one CSV/TSV record at pos (fields point into buf or arena).
    fn nextRecord(self: *Store, buf: []const u8, pos: *usize, delim: u8) Error![]const []const u8 {
        if (pos.* >= buf.len) return self.arena.allocSlice([]const u8, 0);
        var list = self.arena.allocSlice([]const u8, 8) catch return error.OutOfMemory;
        var n: usize = 0;
        var done = false;
        while (!done) {
            var field: []const u8 = "";
            if (pos.* < buf.len and buf[pos.*] == '"') {
                var o: usize = 0;
                var j: usize = pos.* + 1;
                var closed = false;
                while (j < buf.len) {
                    if (buf[j] == '"') {
                        if (j + 1 < buf.len and buf[j + 1] == '"') {
                            if (o >= self.scratch.len) return error.InvalidFormat;
                            self.scratch[o] = '"';
                            o += 1;
                            j += 2;
                            continue;
                        }
                        j += 1;
                        closed = true;
                        break;
                    }
                    if (o >= self.scratch.len) return error.InvalidFormat;
                    self.scratch[o] = buf[j];
                    o += 1;
                    j += 1;
                }
                if (!closed) return error.InvalidFormat;
                field = self.arena.dupe(self.scratch[0..o]) catch return error.OutOfMemory;
                pos.* = j;
                if (pos.* < buf.len and buf[pos.*] != delim and buf[pos.*] != '\n' and buf[pos.*] != '\r')
                    return error.InvalidFormat; // junk after closing quote
            } else {
                var j = pos.*;
                while (j < buf.len and buf[j] != delim and buf[j] != '\n' and buf[j] != '\r') j += 1;
                var lo = pos.*;
                while (lo < j and buf[lo] == ' ') lo += 1;
                var hi = j;
                while (hi > lo and buf[hi - 1] == ' ') hi -= 1;
                field = buf[lo..hi];
                pos.* = j;
            }
            if (n == list.len) {
                const grown = self.arena.allocSlice([]const u8, list.len * 2) catch return error.OutOfMemory;
                @memcpy(grown[0..n], list[0..n]);
                list = grown;
            }
            list[n] = field;
            n += 1;
            if (pos.* < buf.len and buf[pos.*] == delim) {
                pos.* += 1;
            } else {
                done = true;
            }
            if (pos.* < buf.len and buf[pos.*] == '\r') pos.* += 1;
            if (pos.* < buf.len and buf[pos.*] == '\n') pos.* += 1;
        }
        return list[0..n];
    }

    /// Cell -> Value: try JSON (numbers/bools/null), else keep string.
    /// Leading-zero ids ("007") stay strings.
    fn inferCell(self: *Store, s: []const u8) Error!Value {
        if (s.len > 1 and s[0] == '0' and s[1] >= '0' and s[1] <= '9') return .{ .str = s };
        return json.parse(s, &self.arena) catch |e| switch (e) {
            error.OutOfMemory => return error.OutOfMemory,
            else => .{ .str = s },
        };
    }

    // ----- doc list --------------------------------------------------------

    fn push(self: *Store, v: Value) Error!void {
        if (self.n == self.docs.len) {
            const cap = if (self.docs.len == 0) 8 else self.docs.len * 2;
            const grown = self.arena.allocSlice(Value, cap) catch return error.OutOfMemory;
            @memcpy(grown[0..self.n], self.docs[0..self.n]);
            self.docs = grown;
        }
        self.docs[self.n] = v;
        self.n += 1;
    }

    /// Append, or replace in place when the _id already exists (db log
    /// replay semantics; also harmless for the line/array formats).
    fn pushPut(self: *Store, v: Value) Error!void {
        const id = query.getPath(&v, "_id");
        if (id) |the_id| {
            for (self.docs[0..self.n]) |*slot| {
                if (query.getPath(slot, "_id")) |existing| {
                    if (query.deepEquals(existing, the_id)) {
                        slot.* = v;
                        return;
                    }
                }
            }
        }
        try self.push(v);
    }

    fn removeById(self: *Store, id: *const Value) void {
        for (self.docs[0..self.n], 0..) |*slot, i| {
            if (query.getPath(slot, "_id")) |existing| {
                if (query.deepEquals(existing, id)) {
                    for (i + 1..self.n) |j| self.docs[j - 1] = self.docs[j];
                    self.n -= 1;
                    return;
                }
            }
        }
    }

    // ----- serialization ---------------------------------------------------

    /// formatJson with a grow-on-demand buffer (scratch first, then
    /// arena chunks — rare paths leak into the arena by design).
    fn formatDoc(self: *Store, doc: *const Value) Error![]const u8 {
        var cap: usize = self.scratch.len;
        while (true) {
            const buf: []u8 = if (cap <= self.scratch.len)
                self.scratch
            else
                self.arena.allocSlice(u8, cap) catch return error.OutOfMemory;
            if (json.formatJson(doc, buf)) |s| return s else |e| switch (e) {
                error.BufferTooSmall => {
                    if (cap > 64 * 1024 * 1024) return error.OutOfMemory;
                    cap *= 4;
                },
            }
        }
    }

    fn emit(self: *Store, off: *u64, bytes: []const u8) Error!void {
        vfs.writeAllAt(self.file, off.*, bytes) catch return error.Io;
        off.* += bytes.len;
    }

    /// Rewrite the file from the live doc set (all formats).
    fn rewriteAll(self: *Store) Error!void {
        vfs.truncate(self.file, 0) catch return error.Io;
        var off: u64 = 0;
        switch (self.format) {
            .ndjson => {
                for (self.live()) |*doc| {
                    const ser = try self.formatDoc(doc);
                    try self.emit(&off, ser);
                    try self.emit(&off, "\n");
                }
            },
            .json => {
                try self.emit(&off, "[");
                for (self.live(), 0..) |*doc, i| {
                    if (i > 0) try self.emit(&off, ",");
                    const ser = try self.formatDoc(doc);
                    try self.emit(&off, ser);
                }
                try self.emit(&off, "]\n");
            },
            .db => {
                var hdr: [8]u8 = undefined;
                @memcpy(hdr[0..4], "TMY1");
                writeU32Le(hdr[4..8], 1);
                try self.emit(&off, &hdr);
                for (self.live()) |*doc| {
                    const ser = try self.formatDoc(doc);
                    var rec: [8]u8 = undefined;
                    writeU32Le(rec[0..4], 1); // kind = put
                    writeU32Le(rec[4..8], @intCast(ser.len));
                    try self.emit(&off, &rec);
                    try self.emit(&off, ser);
                }
            },
            .csv => try self.emitDelimited(&off, ','),
            .tsv => try self.emitDelimited(&off, '\t'),
            .txt => try self.emitTxt(&off),
        }
        vfs.sync(self.file) catch return error.Io;
    }

    /// Header = first-seen top-level keys across live docs; missing
    /// cells are written empty (empty reloads as absent — CSV cannot
    /// distinguish "" from missing; `null` round-trips as `null`).
    fn emitDelimited(self: *Store, off: *u64, delim: u8) Error!void {
        if (self.n == 0) return;
        var keys = self.arena.allocSlice([]const u8, 16) catch return error.OutOfMemory;
        var kn: usize = 0;
        for (self.live()) |doc| {
            const ms = switch (doc) { .obj => |m| m, else => continue };
            for (ms) |m| {
                var seen = false;
                for (keys[0..kn]) |k| {
                    if (query.eqlBytes(k, m.key)) {
                        seen = true;
                        break;
                    }
                }
                if (seen) continue;
                if (kn == keys.len) {
                    const grown = self.arena.allocSlice([]const u8, keys.len * 2) catch return error.OutOfMemory;
                    @memcpy(grown[0..kn], keys[0..kn]);
                    keys = grown;
                }
                keys[kn] = m.key;
                kn += 1;
            }
        }
        for (keys[0..kn], 0..) |k, i| {
            if (i > 0) try self.emit(off, &[_]u8{delim});
            try self.emitField(off, k, delim);
        }
        try self.emit(off, "\n");
        for (self.live()) |*doc| {
            for (keys[0..kn], 0..) |k, i| {
                if (i > 0) try self.emit(off, &[_]u8{delim});
                if (query.getPath(doc, k)) |v| try self.emitCell(off, v, delim);
            }
            try self.emit(off, "\n");
        }
    }

    fn emitCell(self: *Store, off: *u64, v: *const Value, delim: u8) Error!void {
        if (v.* == .str) return self.emitField(off, v.str, delim);
        const ser = try self.formatDoc(v); // int/float/bool/null/obj/arr as JSON
        return self.emitField(off, ser, delim);
    }

    /// RFC 4180: wrap in quotes when the value contains the delimiter,
    /// a quote, or a newline; double inner quotes.
    fn emitField(self: *Store, off: *u64, raw: []const u8, delim: u8) Error!void {
        var need = false;
        for (raw) |c| {
            if (c == delim or c == '"' or c == '\n' or c == '\r') {
                need = true;
                break;
            }
        }
        if (!need) return self.emit(off, raw);
        try self.emit(off, "\"");
        var start: usize = 0;
        for (raw, 0..) |c, i| {
            if (c != '"') continue;
            try self.emit(off, raw[start..i]);
            try self.emit(off, "\"\"");
            start = i + 1;
        }
        try self.emit(off, raw[start..]);
            try self.emit(off, "\"");
    }

    fn emitTxt(self: *Store, off: *u64) Error!void {
        for (self.live()) |*doc| {
            if (query.getPath(doc, "text")) |v| {
                switch (v.*) {
                    .str => |t| try self.emit(off, t),
                    else => {
                        const ser = try self.formatDoc(v);
                        try self.emit(off, ser);
                    },
                }
            }
            try self.emit(off, "\n");
        }
    }

    // ----- operations ------------------------------------------------------

    /// Insert one JSON document (auto hex _id when missing) and append
    /// it to the file.
    pub fn insert(self: *Store, doc_json: []const u8) Error!void {
        const v = json.parse(doc_json, &self.arena) catch return error.BadJson;
        if (v != .obj) return error.BadJson;
        var doc = v;
        if (query.getPath(&doc, "_id") == null) {
            const id = update.genId(self.live(), &self.arena) catch return error.OutOfMemory;
            try query.setPath(&doc, "_id", id, &self.arena);
        }
        try self.push(doc);

        const last = &self.docs[self.n - 1];
        switch (self.format) {
            .ndjson => {
                const ser = try self.formatDoc(last);
                const line = self.arena.allocSlice(u8, ser.len + 1) catch return error.OutOfMemory;
                @memcpy(line[0..ser.len], ser);
                line[ser.len] = '\n';
                const size = vfs.size(self.file) catch return error.Io;
                vfs.writeAllAt(self.file, size, line) catch return error.Io;
                vfs.sync(self.file) catch return error.Io;
            },
            .db => {
                const ser = try self.formatDoc(last);
                const rec = self.arena.allocSlice(u8, 8 + ser.len) catch return error.OutOfMemory;
                writeU32Le(rec[0..4], 1);
                writeU32Le(rec[4..8], @intCast(ser.len));
                @memcpy(rec[8..], ser);
                const size = vfs.size(self.file) catch return error.Io;
                vfs.writeAllAt(self.file, size, rec) catch return error.Io;
                vfs.sync(self.file) catch return error.Io;
            },
            .json, .csv, .tsv, .txt => try self.rewriteAll(),
        }
    }

    fn buildArgs(self: *Store, sel: *const Value, upd: *const Value, upsert: bool) Error!*const Value {
        const cap: usize = if (upsert) 3 else 2;
        const ms = self.arena.allocSlice(Member, cap) catch return error.OutOfMemory;
        ms[0] = .{ .key = "query", .value = sel.* };
        ms[1] = .{ .key = "update", .value = upd.* };
        if (upsert) {
            const om = self.arena.allocSlice(Member, 1) catch return error.OutOfMemory;
            om[0] = .{ .key = "upsert", .value = .{ .boolean = true } };
            ms[2] = .{ .key = "options", .value = .{ .obj = om } };
        }
        return self.valSlot(.{ .obj = ms });
    }

    /// updateMany semantics: apply operators to every match, persist,
    /// return matched/modified counts.
    pub fn updateMany(self: *Store, sel_json: []const u8, upd_json: []const u8, upsert: bool) Error!UpdateResult {
        const sel = try self.parseObj(sel_json);
        const upd = try self.parseObj(upd_json);
        const args = try self.buildArgs(&sel, &upd, upsert);
        const outcome = update.run(self.live(), "updateMany", args, &self.arena) catch |e| switch (e) {
            error.OutOfMemory => return error.OutOfMemory,
            else => return error.BadJson,
        };
        self.docs = outcome.docs;
        self.n = outcome.docs.len;
        try self.rewriteAll();
        return .{
            .matched = intMember(&outcome.result, "matchedCount"),
            .modified = intMember(&outcome.result, "modifiedCount"),
        };
    }

    /// deleteMany semantics: remove every match, persist, return count.
    pub fn deleteMany(self: *Store, sel_json: []const u8) Error!usize {
        const sel = try self.parseObj(sel_json);
        const args = try self.valSlot(.{ .obj = blk: {
            const m = self.arena.allocSlice(Member, 1) catch return error.OutOfMemory;
            m[0] = .{ .key = "query", .value = sel };
            break :blk m;
        } });
        const outcome = update.run(self.live(), "deleteMany", args, &self.arena) catch |e| switch (e) {
            error.OutOfMemory => return error.OutOfMemory,
            else => return error.BadJson,
        };
        self.docs = outcome.docs;
        self.n = outcome.docs.len;
        try self.rewriteAll();
        return intMember(&outcome.result, "deletedCount");
    }

    /// Run a find spec: {selector?, fields?, sort?, skip?, limit?}.
    pub fn find(self: *Store, spec_json: []const u8) Error!query.FindResult {
        const spec: Value = if (spec_json.len == 0)
            .{ .obj = self.arena.allocSlice(Member, 0) catch return error.OutOfMemory }
        else
            try self.parseObj(spec_json);

        var fargs = query.FindArgs{
            .query = query.getPath(&spec, "selector") orelse try self.valSlot(.{
                .obj = self.arena.allocSlice(Member, 0) catch return error.OutOfMemory,
            }),
        };
        if (query.getPath(&spec, "fields")) |fields| {
            const items = switch (fields.*) { .arr => |a| a, else => return error.BadJson };
            const pm = self.arena.allocSlice(Member, items.len) catch return error.OutOfMemory;
            for (items, 0..) |*it, i| {
                const key = switch (it.*) { .str => |s| s, else => return error.BadJson };
                pm[i] = .{ .key = key, .value = .{ .int = 1 } };
            }
            fargs.projection = try self.valSlot(.{ .obj = pm });
        }
        if (query.getPath(&spec, "sort")) |srt| fargs.sort = srt;
        if (query.getPath(&spec, "skip")) |sk| switch (sk.*) {
            .int => |i| fargs.skip = @intCast(@max(i, 0)),
            else => return error.BadJson,
        };
        if (query.getPath(&spec, "limit")) |l| switch (l.*) {
            .int => |i| fargs.limit = @intCast(@max(i, 0)),
            else => return error.BadJson,
        };
        return query.find(self.live(), fargs, &self.arena) catch return error.OutOfMemory;
    }

    /// Rewrite the live set (defragment; for .db this is where stale
    /// records would be dropped — v1 never writes dead records, so the
    /// result is an equivalent, canonical file).
    pub fn compact(self: *Store) Error!void {
        try self.rewriteAll();
    }

    fn parseObj(self: *Store, bytes: []const u8) Error!Value {
        const v = json.parse(bytes, &self.arena) catch return error.BadJson;
        if (v != .obj) return error.BadJson;
        return v;
    }
};

// ----- helpers -------------------------------------------------------------

fn detectFormat(path: []const u8) ?Format {
    if (endsWith(path, ".ndjson")) return .ndjson;
    if (endsWith(path, ".json")) return .json;
    if (endsWith(path, ".db")) return .db;
    if (endsWith(path, ".csv")) return .csv;
    if (endsWith(path, ".tsv")) return .tsv;
    if (endsWith(path, ".txt")) return .txt;
    return null;
}

fn endsWith(s: []const u8, suffix: []const u8) bool {
    if (s.len < suffix.len) return false;
    return query.eqlBytes(s[s.len - suffix.len ..], suffix);
}

fn readU32Le(b: []const u8) u32 {
    return @as(u32, b[0]) | (@as(u32, b[1]) << 8) | (@as(u32, b[2]) << 16) | (@as(u32, b[3]) << 24);
}

fn writeU32Le(b: []u8, v: u32) void {
    b[0] = @truncate(v);
    b[1] = @truncate(v >> 8);
    b[2] = @truncate(v >> 16);
    b[3] = @truncate(v >> 24);
}

fn intMember(v: *const Value, key: []const u8) usize {
    if (query.getPath(v, key)) |m| {
        if (m.* == .int) return @intCast(@max(m.int, 0));
    }
    return 0;
}
