// Minimal CLI wrapper (spec §5) — usage surface now, file commands as
// the storage backend lands. Not part of the nostd core: the CLI may
// use std. v1 prints usage (stderr) unconditionally; argument handling
// arrives with the file commands.
const std = @import("std");

const usage =
    "tinymongo — embedded document database (skeleton)\n" ++
    "\n" ++
    "usage:\n" ++
    "  tinymongo <file.db|file.ndjson> insert '{\"_id\":\"1\",\"age\":30}'\n" ++
    "  tinymongo <file.db|file.ndjson> find    '{\"selector\":{\"age\":{\"$gte\":25}},\"fields\":[\"_id\",\"age\"],\"limit\":10}'\n" ++
    "  tinymongo <file.db|file.ndjson> update  '{\"_id\":\"1\"}' '{\"$set\":{\"age\":31}}'\n" ++
    "  tinymongo <file.db|file.ndjson> delete  '{\"_id\":\"1\"}'\n" ++
    "  tinymongo <file.db|file.ndjson> compact\n" ++
    "\n" ++
    "status: query engine ready (conformance-tested); file storage,\n" ++
    ".db/.ndjson/.json formats and the commands above land next.\n";

pub fn main() void {
    std.debug.print("{s}", .{usage});
}
