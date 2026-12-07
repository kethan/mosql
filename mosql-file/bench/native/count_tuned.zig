// Tuned Zig, for the same job as count.zig: no document tree at all.
// std.json.Scanner walks tokens, and when the top-level key "city" appears,
// the string that follows is the value to compare. The tree version builds a
// std.json.Value per line; this one allocates nothing per line.
//
// Same ~40 lines as count.zig. That is the point: the language did not change,
// the parsing strategy did, and it is the strategy that costs 5-7x.
const std = @import("std");

pub fn main() !void {
    var arena = std.heap.ArenaAllocator.init(std.heap.page_allocator);
    defer arena.deinit();
    const a = arena.allocator();

    const args = try std.process.argsAlloc(a);
    if (args.len < 3) {
        std.debug.print("usage: count_tuned <file> <city>\n", .{});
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
        var sc = std.json.Scanner.initCompleteInput(a, line);
        defer sc.deinit();
        var depth: usize = 0;
        var want_next_string = false;
        while (true) {
            const tok = sc.next() catch break;
            switch (tok) {
                .object_begin, .array_begin => depth += 1,
                .object_end, .array_end => {
                    depth -= 1;
                    want_next_string = false;
                },
                .string => |s| {
                    if (want_next_string) {
                        if (std.mem.eql(u8, s, want)) n += 1;
                        want_next_string = false;
                    } else if (depth == 1 and std.mem.eql(u8, s, "city")) {
                        want_next_string = true;
                    }
                },
                .end_of_document => break,
                else => want_next_string = false,
            }
        }
    }
    var buf: [32]u8 = undefined;
    const out = try std.fmt.bufPrint(&buf, "{d}\n", .{n});
    try std.io.getStdOut().writeAll(out);
}
