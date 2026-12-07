// The obvious Zig: read the whole file, split lines, std.json parse each,
// compare .city. Written for Zig 0.14.x (the last release before std.Io);
// 0.15 renamed reader APIs, 0.17 moved the filesystem behind std.Io.
//
// Allocator note: this uses an arena. With std.heap.GeneralPurposeAllocator
// the same program takes 6.6 s instead of 0.1 s, because GPA is a
// leak-checking debug allocator and this loop allocates per line. That is an
// allocator choice, not a Zig result -- measured both ways, reported once.
const std = @import("std");

pub fn main() !void {
    var arena = std.heap.ArenaAllocator.init(std.heap.page_allocator);
    defer arena.deinit();
    const a = arena.allocator();

    const args = try std.process.argsAlloc(a);
    if (args.len < 3) {
        std.debug.print("usage: count <file> <city>\n", .{});
        std.process.exit(2);
    }
    const want = args[2];

    const file = try std.fs.cwd().openFile(args[1], .{});
    defer file.close();
    const text = try file.readToEndAlloc(a, 1 << 31);

    var n: usize = 0;
    var it = std.mem.splitScalar(u8, text, '\n');
    while (it.next()) |line| {
        if (line.len == 0) continue;
        const v = std.json.parseFromSlice(std.json.Value, a, line, .{}) catch continue;
        if (v.value.object.get("city")) |c| {
            if (std.mem.eql(u8, c.string, want)) n += 1;
        }
    }
    var buf: [32]u8 = undefined;
    const out = try std.fmt.bufPrint(&buf, "{d}\n", .{n});
    try std.io.getStdOut().writeAll(out);
}
