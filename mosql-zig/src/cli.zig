// Command-line grammar and dispatch — mirrors mosql-file's cli.rs:
//
//   mosql-file <file | -> <command> [args...] [flags...]
//   mosql-zig --help | --version
//
// exit codes: 0 ok · 1 runtime (engine/IO) · 2 usage (flags, JSON parse)

const sys = @import("sys.zig");
const mem = @import("mem.zig");
const json = @import("json.zig");
const toon = @import("toon.zig");
const yamlop = @import("yaml.zig");
const query = @import("query.zig");
const exec = @import("exec.zig");
const codec = @import("codec.zig");
const store = @import("store.zig");
const remote = @import("remote.zig");
const stdio_mod = @import("stdio.zig");
const agg = @import("agg.zig");
const schema = @import("schema.zig");
const rest = @import("rest.zig");
const serve_mod = @import("serve.zig");
const Arena = mem.Arena;

const VERSION = "mosql-file 0.9.0";

pub const HELP =
    \\mosql-file — MongoDB-compatible queries over flat files
    \\
    \\USAGE
    \\  mosql-file <file | -> <command> [args...] [flags...]
    \\  mosql-file --db <dir> <collection> <command> [args...] [flags...]
    \\  mosql-file --db <dir> collections
    \\  mosql-file --db <dir> drop <collection>
    \\  mosql-file --stdio
    \\  mosql-file serve [--addr ip:port] [--static dir] [--paginate n]
    \\
    \\COMMANDS
    \\  find [query] [select]        find documents
    \\  find-one [query] [select]    first matching document (null when none)
    \\  count [query]                number of matching documents
    \\  distinct <field> [query]     distinct values of a field
    \\  insert <doc_or_array>        insert one or many documents
    \\  update <query> <update>      update matching documents
    \\  update-one <query> <update>  update the first match
    \\  delete <query>               delete matching documents
    \\  delete-one <query>           delete the first match
    \\  aggregate <pipeline>         run an aggregation pipeline
    \\  schema                       describe the file: fields, types, ranges, nulls
    \\                               (one streaming pass; --sample <n> sets its depth)
    \\  serve                        HTTP server in-process: POST /query (one JSON
    \\                               body -> engine), GET/HEAD static files from
    \\                               --static; loopback by default
    \\
    \\FLAGS
    \\  --db <dir>                database directory (collections are <name>.<ext>)
    \\  --select <json|a,b>       projection
    \\  --sort <json>             sort spec, e.g. {"age":-1}
    \\  --skip <n> --limit <n>    windowing
    \\  --distinct                dedupe results (find / count)
    \\  --upsert                  create the document when update matches nothing
    \\  --allow-delete-all        required to delete with an empty {} query
    \\  --returning [*|f1,f2]     return affected documents (bare = all fields)
    \\  --in <csv|tsv|txt|json|ndjson>   input format override
    \\  --out <json|ndjson|csv|tsv>      output format for results
    \\  --write <path>            write results to <path> (format from its extension)
    \\  -d <char>                 TXT split delimiter
    \\  --no-header               CSV/TSV rows have no header (fields $1,$2,…)
    \\                            TXT is always headerless: fields are $1,$2,…
    \\  --raw                     keep CSV/TSV/TXT cells as strings
    \\  --auto-id                 always inject a generated 24-hex _id
    \\  --no-id                   never inject an _id
    \\  --format <ext>            format for newly created collections
    \\  --dry-run                 compute the mutation without writing to disk
    \\  --sample <n>              rows schema reads before it stops (default 20000)
    \\  --pretty                  pretty-print JSON output
    \\  --stdio                   persistent newline-delimited JSON-RPC on stdin
    \\  --addr <ip:port>          serve listen address (default 127.0.0.1:8787)
    \\  --static <dir>            serve files from <dir> (GET / -> index.html)
    \\  --paginate <n>            REST find returns Feathers pages {total,limit,skip,data}
    \\                            of n rows (default page size = paginate.default)
    \\  --paginate-max <n>        cap the effective $limit (paginate.max; needs --paginate)
    \\
    \\JSON arguments accept relaxed syntax (unquoted keys, single quotes, trailing
    \\commas) and `@file.json` to read the payload from a file.
    \\
    ;

pub fn run(args: []const []const u8) u8 {
    var arena = Arena.init();
    var line_arena = Arena.init();

    // flags
    var select_flag: ?[]const u8 = null;
    var sort_flag: ?[]const u8 = null;
    var skip: i64 = 0;
    var limit: ?i64 = null;
    var dedupe = false;
    var target_name: ?[]const u8 = null;
    var out_fmt: ?codec.Format = null; // --out (null = json)
    var pretty = false;
    var raw = false;
    var no_header = false;
    var delimiter: ?u8 = null;
    var write_to: ?[]const u8 = null;
    var in_fmt: ?codec.Format = null; // --in
    var create_fmt: ?codec.Format = null; // --format
    var auto_id = false;
    var no_id = false;
    var dry_run = false;
    var allow_delete_all = false;
    var upsert = false;
    var returning = false;
    var returning_raw: []const u8 = "*";
    var db_dir: ?[]const u8 = null;
    var collection_flag: ?[]const u8 = null;
    var stdio = false;
    var sample_flag: ?i64 = null;
    var addr_flag: ?[]const u8 = null;
    var static_flag: ?[]const u8 = null;
    var paginate_flag: ?i64 = null;
    var paginate_max_flag: ?i64 = null;
    var target: ?store.Target = null;
    var command: ?[]const u8 = null;
    var pos = ArrayList{};

    var i: usize = 1; // skip argv[0]
    while (i < args.len) : (i += 1) {
        const a = args[i];
        if (eql(a, "--help") or eql(a, "-h")) {
            _ = sys.write(sys.STDOUT, HELP);
            return 0;
        } else if (eql(a, "--version")) {
            _ = sys.write(sys.STDOUT, VERSION ++ "\n");
            return 0;
        } else if (eql(a, "--distinct")) {
            dedupe = true;
        } else if (eql(a, "--pretty")) {
            pretty = true;
        } else if (eql(a, "--raw")) {
            raw = true;
        } else if (eql(a, "--no-header")) {
            no_header = true;
        } else if (eql(a, "--auto-id")) {
            auto_id = true;
        } else if (eql(a, "--no-id")) {
            no_id = true;
        } else if (eql(a, "--dry-run")) {
            dry_run = true;
        } else if (eql(a, "--allow-delete-all")) {
            allow_delete_all = true;
        } else if (eql(a, "--upsert")) {
            upsert = true;
        } else if (eql(a, "--stdio")) {
            stdio = true;
        } else if (eql(a, "--select") or eql(a, "--sort") or eql(a, "--skip") or eql(a, "--limit") or eql(a, "--out")) {
            i += 1;
            if (i >= args.len) return usage(a);
            const v = args[i];
            if (eql(a, "--select")) select_flag = v else if (eql(a, "--sort")) sort_flag = v else if (eql(a, "--skip")) {
                skip = parseI64(v) orelse return usage("--skip needs a number");
            } else if (eql(a, "--limit")) {
                limit = parseI64(v) orelse return usage("--limit needs a number");
            } else {
                out_fmt = parseFormat(v) orelse return fail("--out supports json|ndjson|csv|tsv|txt", 2);
            }
        } else if (eql(a, "-d") or eql(a, "--delim") or eql(a, "--delimiter")) {
            i += 1;
            if (i >= args.len) return usage(a);
            const v = args[i];
            if (v.len != 1) return fail("--delimiter needs a single character", 2);
            delimiter = v[0];
        } else if (eql(a, "--write")) {
            i += 1;
            if (i >= args.len) return usage(a);
            write_to = args[i];
        } else if (eql(a, "--in")) {
            i += 1;
            if (i >= args.len) return usage(a);
            in_fmt = parseFormat(args[i]) orelse return fail("--format supports ndjson|json|csv|tsv|txt", 2);
        } else if (eql(a, "--format")) {
            i += 1;
            if (i >= args.len) return usage(a);
            create_fmt = parseFormat(args[i]) orelse return fail("--format supports ndjson|json|csv|tsv|txt", 2);
        } else if (eql(a, "--db")) {
            i += 1;
            if (i >= args.len) return usage(a);
            db_dir = args[i];
        } else if (eql(a, "--collection") or eql(a, "-c")) {
            i += 1;
            if (i >= args.len) return usage(a);
            if (db_dir == null) return fail("--collection requires --db <dir> before it", 2);
            collection_flag = args[i];
        } else if (eql(a, "--returning")) {
            returning = true;
            if (i + 1 < args.len and args[i + 1].len > 0 and args[i + 1][0] != '-') {
                i += 1;
                returning_raw = args[i];
            } else {
                returning_raw = "*";
            }
        } else if (eql(a, "--sample")) {
            i += 1;
            if (i >= args.len) return usage(a);
            sample_flag = parseI64(args[i]) orelse return usage("--sample needs a number");
        } else if (eql(a, "--addr") or eql(a, "--static")) {
            i += 1;
            if (i >= args.len) return usage(a);
            if (eql(a, "--addr")) addr_flag = args[i] else static_flag = args[i];
        } else if (eql(a, "--target")) {
            i += 1;
            if (i >= args.len) return usage(a);
            if (args[i].len == 0) return fail("--target requires a name", 2);
            target_name = args[i];
        } else if (eql(a, "--paginate") or eql(a, "--paginate-max")) {
            i += 1;
            if (i >= args.len) return usage(a);
            const pnum = parseI64(args[i]) orelse {
                var buf: [192]u8 = undefined;
                var fb = Fb{ .buf = &buf, .len = 0 };
                fb.append(a) catch return usage("expects an integer");
                fb.append(" expects an integer, got '") catch return usage("expects an integer");
                fb.append(args[i]) catch return usage("expects an integer");
                fb.append("'") catch return usage("expects an integer");
                return fail(buf[0..fb.len], 2);
            };
            if (pnum < 1) {
                var buf: [128]u8 = undefined;
                var fb = Fb{ .buf = &buf, .len = 0 };
                fb.append(a) catch return usage("expects a positive integer");
                fb.append(" expects a positive integer") catch return usage("expects a positive integer");
                return fail(buf[0..fb.len], 2);
            }
            if (eql(a, "--paginate")) paginate_flag = pnum else paginate_max_flag = pnum;
        } else if (a.len > 1 and a[0] == '-' and !eql(a, "-")) {
            var buf: [256]u8 = undefined;
            var fb = Fb{ .buf = &buf, .len = 0 };
            fb.append("unknown flag '") catch return usage("unknown flag");
            fb.append(a) catch return usage("unknown flag");
            fb.append("' (try --help)") catch return usage("unknown flag");
            return fail(buf[0..fb.len], 2);
        } else {
            // positional
            if (command == null and !isCommand(a) and target == null and db_dir == null) {
                target = .{ .file = a };
            } else if (command == null) {
                command = a;
            } else {
                tryAppend(&pos, &arena, a) catch return oom();
            }
        }
    }

    // `--paginate-max` without a default would silently never apply.
    if (paginate_max_flag != null and paginate_flag == null) {
        return fail("--paginate-max requires --paginate <n>", 2);
    }

    // --collection sets the target as soon as --db has been seen.
    if (collection_flag) |c| {
        const dir = db_dir.?; // validated at parse time
        target = .{ .db = .{ .dir = dir, .coll = c } };
    }

    // `--db <dir> <collection> <command>` — the collection occupies the
    // command slot when no --collection flag was used. Database-level
    // commands (collections, drop <name>) are recognised first.
    if (db_dir != null and target == null) {
        if (command) |c| {
            const dir = db_dir.?;
            if (eql(c, "collections")) {
                target = .{ .db = .{ .dir = dir, .coll = "" } };
            } else if (eql(c, "drop")) {
                if (pos.len == 0) return fail("drop requires a collection name: mosql-file --db <dir> drop <collection>", 2);
                const name = pos.storage[0];
                shift(&pos);
                target = .{ .db = .{ .dir = dir, .coll = name } };
            } else {
                target = .{ .db = .{ .dir = dir, .coll = c } };
                if (pos.len > 0) {
                    command = pos.storage[0];
                    shift(&pos);
                } else {
                    command = null;
                }
            }
        }
    }

    if (stdio and target == null) target = .stdin;

    // `serve` owns the process from here: no target, no store (rust runs it
    // before build_request too).
    if (command) |c| {
        if (eql(c, "serve")) {
            if (pos.len > 0) return fail("unexpected extra argument for 'serve'", 2);
            const addr = addr_flag orelse "127.0.0.1:8787";
            const pg: ?rest.Pagination = if (paginate_flag) |d|
                .{ .default = d, .max = paginate_max_flag }
            else
                null;
            serve_mod.run(addr, static_flag, pg, target_name);
        }
    }

    const tgt = target orelse return fail("missing target: pass a file, `-` for stdin, or --db <dir> <collection>", 2);
    const cmd = command orelse return fail("missing command (find, insert, update, …)", 2);

    // db-level commands need a db target
    if (tgt == .file) {
        if (eql(cmd, "collections") or eql(cmd, "drop")) {
            var buf: [320]u8 = undefined;
            var fb = Fb{ .buf = &buf, .len = 0 };
            fb.append("'") catch return oom();
            fb.append(cmd) catch return oom();
            fb.append("' requires --db <directory> (got file target '") catch return oom();
            fb.append(tgt.file) catch return oom();
            fb.append("')") catch return oom();
            return fail(buf[0..fb.len], 2);
        }
    }

    const cmdargs = pos.slice();

    const sopts = store.Opts{
        .delim = delimiter,
        .no_header = no_header,
        .raw = raw,
        .in_fmt = in_fmt,
        .create_fmt = create_fmt,
        .auto_id = auto_id,
        .no_id = no_id,
        .dry_run = dry_run,
        .allow_delete_all = allow_delete_all,
        .upsert = upsert,
        .returning = returning,
    };

    // returning projection
    var ret_sel: ?exec.Select = null;
    if (returning and !eql(returning_raw, "*")) {
        ret_sel = parseSelect(&arena, returning_raw) catch |e| switch (e) {
            error.BadSelect => return fail(select_err, 2),
            error.OutOfMemory => return oom(),
        };
    }

    // ---------------------------------------------------------- remote --target
    if (target_name) |tname| {
        if (tgt == .db) {
            return fail("--target does not combine with --db; pass a table name instead", 2);
        }
        const table = tgt.file;
        if (eql(cmd, "aggregate") or eql(cmd, "schema") or eql(cmd, "collections") or eql(cmd, "drop")) {
            var buf: [200]u8 = undefined;
            var fb = Fb{ .buf = &buf, .len = 0 };
            fb.append("command '") catch return oom();
            fb.append(cmd) catch return oom();
            fb.append("' is not supported with --target yet") catch return oom();
            return fail(buf[0..fb.len], 1);
        }
        // query / update / select / sort as JSON values (file grammar)
        var qv: json.Val = .{ .obj = &.{} };
        if (cmdargs.len >= 1 and (eql(cmd, "find") or eql(cmd, "find-one") or eql(cmd, "count") or eql(cmd, "delete") or eql(cmd, "delete-one"))) {
            qv = json.parse(&arena, cmdargs[0]) catch return fail(json.perrText(&arena), 2);
        } else if (cmdargs.len >= 1 and (eql(cmd, "distinct"))) {
            qv = .{ .obj = &.{} };
        }
        var uv: ?json.Val = null;
        if (eql(cmd, "update") or eql(cmd, "update-one")) {
            if (cmdargs.len < 2) return fail("update requires <query> <update>", 2);
            if (cmdargs.len > 2) return fail("unexpected extra argument for 'update'", 2);
            qv = json.parse(&arena, cmdargs[0]) catch return fail(json.perrText(&arena), 2);
            uv = json.parse(&arena, cmdargs[1]) catch return fail(json.perrText(&arena), 2);
        }
        if (eql(cmd, "insert") or eql(cmd, "insert-one") or eql(cmd, "insert-many")) {
            if (cmdargs.len < 1) return fail("insert requires a document or an array of documents", 2);
            if (cmdargs.len > 1) return fail("unexpected extra argument for 'insert'", 2);
        }
        if (eql(cmd, "count") and cmdargs.len > 1) return fail("unexpected extra argument for 'count'", 2);
        if (eql(cmd, "distinct") and cmdargs.len > 1) return fail("unexpected extra argument for 'distinct'", 2);
        var select_v: ?json.Val = null;
        if (select_flag) |sf| {
            select_v = parseSelectVal(&arena, sf) catch return fail("invalid select JSON", 2);
        }
        var sort_v: ?json.Val = null;
        if (sort_flag) |sf| {
            sort_v = json.parse(&arena, sf) catch return fail(json.perrText(&arena), 2);
        }
        var returning_v: ?json.Val = null;
        if (returning) {
            returning_v = parseSelectVal(&arena, returning_raw) catch return fail("invalid returning JSON", 2);
        }
        const is_distinct = dedupe or eql(cmd, "distinct");
        const req = stdio_mod.Request{
            .op = cmd,
            .file = table,
            .query = qv,
            .select = select_v,
            .update = uv,
            .sort = sort_v,
            .skip = skip,
            .limit = limit,
            .distinct = is_distinct,
            .field = if (eql(cmd, "distinct") and cmdargs.len >= 1) cmdargs[0] else "",
            .upsert = upsert,
            .allow_delete_all = allow_delete_all,
            .auto_id = auto_id,
            .no_id = no_id,
            .dry_run = dry_run,
            .returning = returning_v,
            .doc = if (cmdargs.len >= 1) json.parse(&arena, cmdargs[0]) catch return fail(json.perrText(&arena), 2) else null,
            .docs = if (cmdargs.len >= 2) json.parse(&arena, cmdargs[1]) catch return fail(json.perrText(&arena), 2) else null,
        };
        const data = remote.execute(&arena, &line_arena, req, tname) catch |e| switch (e) {
            error.Msg => return fail(stdio_mod.err_msg, 1),
            error.OutOfMemory => return oom(),
        };
        return finish(&arena, data, out_fmt, write_to, pretty, dry_run);
    }

    // ---------------------------------------------------------- writes
    if (eql(cmd, "insert") or eql(cmd, "insert-one") or eql(cmd, "insert-many")) {
        if (cmdargs.len < 1) return fail("insert requires a document or an array of documents", 2);
        if (cmdargs.len > 1) return fail("unexpected extra argument for 'insert'", 2);
        const dv = json.parse(&arena, cmdargs[0]) catch return fail(json.perrText(&arena), 2);
        const env = store.insertOp(&arena, &line_arena, tgt, sopts, dv, ret_sel) catch |e| return mapStore(e);
        return finish(&arena, env, out_fmt, write_to, pretty, dry_run);
    }
    if (eql(cmd, "update") or eql(cmd, "update-one")) {
        if (cmdargs.len < 2) return fail("update requires <query> <update>", 2);
        if (cmdargs.len > 2) return fail("unexpected extra argument for 'update'", 2);
        const qv = json.parse(&arena, cmdargs[0]) catch return fail(json.perrText(&arena), 2);
        const uv = json.parse(&arena, cmdargs[1]) catch return fail(json.perrText(&arena), 2);
        const res = store.updateOp(&arena, &line_arena, tgt, sopts, qv, uv, eql(cmd, "update-one"), ret_sel) catch |e| return mapStore(e);
        var env = MemberList2{};
        tryPut(&env, &arena, "matchedCount", .{ .int = @intCast(res.matched) });
        tryPut(&env, &arena, "modifiedCount", .{ .int = @intCast(res.modified) });
        tryPut(&env, &arena, "upsertedCount", .{ .int = @intCast(res.upserted) });
        if (returning) tryPut(&env, &arena, "documents", .{ .arr = res.affected });
        if (res.dry) tryPut(&env, &arena, "dryRun", .{ .boolean = true });
        return finish(&arena, .{ .obj = env.items }, out_fmt, write_to, pretty, dry_run);
    }
    if (eql(cmd, "delete") or eql(cmd, "delete-one")) {
        if (cmdargs.len > 1) return fail("unexpected extra argument for 'delete'", 2);
        var qv: json.Val = .{ .obj = &.{} };
        if (cmdargs.len == 1) qv = json.parse(&arena, cmdargs[0]) catch return fail(json.perrText(&arena), 2);
        const res = store.deleteOp(&arena, &line_arena, tgt, sopts, qv, eql(cmd, "delete-one"), ret_sel) catch |e| return mapStore(e);
        var env = MemberList2{};
        tryPut(&env, &arena, "deletedCount", .{ .int = @intCast(res.deleted) });
        if (returning) tryPut(&env, &arena, "documents", .{ .arr = res.removed });
        if (res.dry) tryPut(&env, &arena, "dryRun", .{ .boolean = true });
        return finish(&arena, .{ .obj = env.items }, out_fmt, write_to, pretty, dry_run);
    }
    if (eql(cmd, "collections")) {
        if (cmdargs.len > 0) return fail("unexpected extra argument for 'collections'", 2);
        const dir = switch (tgt) {
            .db => |d| d.dir,
            else => return fail("'collections' requires --db <directory>", 2),
        };
        const list = store.listCollections(&arena, dir) catch |e| return mapStore(e);
        return finish(&arena, list, out_fmt, write_to, pretty, dry_run);
    }
    if (eql(cmd, "drop")) {
        if (cmdargs.len > 0) return fail("unexpected extra argument for 'drop'", 2);
        const dd = switch (tgt) {
            .db => |d| d,
            else => return fail("'drop' requires --db <directory>", 2),
        };
        const res = store.dropCollection(&arena, dd.dir, dd.coll) catch |e| return mapStore(e);
        return finish(&arena, res, out_fmt, write_to, pretty, dry_run);
    }
    if (eql(cmd, "serve")) {
        return fail("serve is not implemented yet (later milestone)", 2);
    }

    // ---------------------------------------------------------- aggregate
    if (eql(cmd, "aggregate")) {
        if (cmdargs.len < 1) return fail("aggregate requires a pipeline array", 2);
        if (cmdargs.len > 1) return fail("unexpected extra argument for 'aggregate'", 2);
        const pipeline = json.parse(&arena, cmdargs[0]) catch return fail(json.perrText(&arena), 2);
        const loaded = store.load(&arena, &line_arena, tgt, sopts) catch |e| return mapStore(e);
        const dir: ?[]const u8 = switch (tgt) {
            .db => |d| d.dir,
            else => null,
        };
        const out = agg.aggregate(&arena, &line_arena, loaded.docs, pipeline, dir, .{ .delimiter = delimiter, .no_header = no_header, .raw = raw }) catch |e| switch (e) {
            error.Msg => return fail(agg.err_msg, 1),
            error.OutOfMemory => return oom(),
        };
        var shaped: json.Val = .{ .arr = out };
        var agg_sel: ?exec.Select = null;
        if (select_flag) |ssrc| {
            agg_sel = parseSelect(&arena, ssrc) catch |e| switch (e) {
                error.BadSelect => return fail(select_err, 2),
                error.OutOfMemory => return oom(),
            };
        }
        if (agg_sel) |sel| {
            var projected: []json.Val = &.{};
            for (out) |d| {
                const p = exec.applySelect(&arena, d, sel);
                const bytes = arena.alloc(@sizeOf(json.Val) * (projected.len + 1)) catch return oom();
                const grown: []json.Val = @ptrCast(@alignCast(bytes));
                if (projected.len > 0) @memcpy(grown[0..projected.len], projected);
                grown[projected.len] = p;
                projected = grown[0 .. projected.len + 1];
            }
            shaped = .{ .arr = projected };
        }
        return finish(&arena, shaped, out_fmt, write_to, pretty, dry_run);
    }

    // ---------------------------------------------------------- schema
    if (eql(cmd, "schema")) {
        if (cmdargs.len > 0) return fail("unexpected extra argument for 'schema'", 2);
        const r = store.resolve(&arena, tgt, sopts) catch |e| return mapStore(e);
        if (!r.exists) {
            var buf: [320]u8 = undefined;
            var fb = Fb{ .buf = &buf, .len = 0 };
            fb.append("no such file: '") catch return oom();
            fb.append(r.path orelse "") catch return oom();
            fb.append("'") catch return oom();
            return fail(buf[0..fb.len], 1);
        }
        const p = r.path orelse return fail("schema requires a file on disk (not stdin)", 1);
        var sample_n: usize = schema.DEFAULT_SAMPLE;
        if (sample_flag) |n| {
            if (n <= 0) return fail("--sample expects a positive number of rows", 1);
            sample_n = @intCast(n);
        }
        const summary = schema.ofFile(&arena, &line_arena, p, r.fmt, .{ .delimiter = delimiter, .no_header = no_header, .raw = raw }, sample_n) catch |e| switch (e) {
            error.Msg => return fail(schema.err_msg, 1),
            error.OutOfMemory => return oom(),
        };
        // A table by default, JSON when a machine asked (--out json/ndjson
        // or --write).
        const wants_json = (out_fmt == .json) or (out_fmt == .ndjson) or (write_to != null);
        if (wants_json) {
            return finish(&arena, summary.toVal(), out_fmt, write_to, pretty, dry_run);
        }
        _ = sys.write(sys.STDOUT, summary.toText());
        return 0;
    }

    // ---------------------------------------------------------- reads
    const op: exec.Op = if (eql(cmd, "find"))
        .find
    else if (eql(cmd, "find-one"))
        .find_one
    else if (eql(cmd, "count"))
        .count
    else if (eql(cmd, "distinct"))
        .distinct
    else
        return fail("unknown command (try --help)", 2);

    const r = store.resolve(&arena, tgt, sopts) catch |e| return mapStore(e);

    // query
    var q: json.Val = .{ .null = {} };
    if (op == .distinct) {
        if (cmdargs.len < 1) return fail("distinct needs <field>", 2);
        if (cmdargs.len > 2) return fail("unexpected extra argument for 'distinct'", 2);
    } else if (op == .count) {
        if (cmdargs.len > 1) return fail("unexpected extra argument for 'count'", 2);
    } else {
        if (cmdargs.len > 2) {
            var buf: [160]u8 = undefined;
            var fb = Fb{ .buf = &buf, .len = 0 };
            fb.append("unexpected extra argument for '") catch return oom();
            fb.append(cmd) catch return oom();
            fb.append("'") catch return oom();
            return fail(buf[0..fb.len], 2);
        }
    }
    const query_pos: usize = if (op == .distinct) 1 else 0;
    if (cmdargs.len > query_pos) {
        q = json.parse(&arena, cmdargs[query_pos]) catch return fail(json.perrText(&arena), 2);
    }

    // select: positional after query, else --select flag
    var select: ?exec.Select = null;
    const sel_src: ?[]const u8 = blk: {
        if (op == .distinct) break :blk null; // field arg owns projection
        if (cmdargs.len > query_pos + 1) break :blk cmdargs[query_pos + 1];
        break :blk select_flag;
    };
    if (sel_src) |ssrc| {
        select = parseSelect(&arena, ssrc) catch |e| switch (e) {
            error.BadSelect => return fail(select_err, 2),
            error.OutOfMemory => return oom(),
        };
    }

    // sort
    var sort_keys: []const query.SortKey = &.{};
    if (sort_flag) |sf| {
        const spec = json.parse(&arena, sf) catch @as(json.Val, .{ .str = sf }); // argv outlives the run
        sort_keys = query.parseSort(&arena, spec) catch return fail(query.err_msg, 2);
    }

    const opts = exec.Options{
        .skip = skip,
        .limit = limit,
        .dedupe = dedupe,
        .sort = sort_keys,
        .select = select,
        .distinct_field = if (op == .distinct) cmdargs[0] else "",
    };

    // A missing collection file loads as an empty table (count 0, []).
    if (!r.exists) {
        const empty: json.Val = switch (op) {
            .count => .{ .int = 0 },
            .find_one => .{ .null = {} },
            else => .{ .arr = &.{} },
        };
        return finish(&arena, empty, out_fmt, write_to, pretty, dry_run);
    }

    // Fast scanner eligibility: direct file command, compact json/ndjson
    // on stdout (the battle shape). Everything else keeps Outcome.data.
    const fast_ok = r.path != null and !dry_run and write_to == null and !pretty and
        (out_fmt == null or out_fmt.? == .json or out_fmt.? == .ndjson);
    const scan = exec.ScanOpts{
        .fmt = r.fmt,
        .ropts = .{ .raw = raw, .no_header = no_header, .delimiter = delimiter },
        .allow_fast = fast_ok,
    };
    const outcome = exec.run(&arena, &line_arena, r.path orelse "-", op, q, opts, scan) catch |e| switch (e) {
        error.Io => return fail("cannot open file", 1),
        error.Corrupt => return fail(exec.corrupt_msg, 1),
        error.BadQuery => {
            if (query.err_msg.len > 0) return fail(query.err_msg, 1);
            var buf: [256]u8 = undefined;
            const msg = concat3(&buf, "unknown query operator ", query.lastBadOp());
            return fail(msg, 1);
        },
        error.OutOfMemory => return oom(),
    };

    if (outcome.fast) |fo| return emitFast(&arena, fo, out_fmt);
    return finish(&arena, outcome.data, out_fmt, write_to, pretty, dry_run);
}

/// Stream a FastOut to stdout — byte-identical to renderStdout's compact
/// json/ndjson branches (that gate is what made the path eligible).
fn emitFast(arena: *Arena, fo: *exec.FastOut, out_fmt: ?codec.Format) u8 {
    const fmt = out_fmt orelse .json;
    var chunk = Arena.Buf{};
    const flush = struct {
        fn f(b: *Arena.Buf) void {
            if (b.len > 0) {
                _ = sys.write(sys.STDOUT, b.slice());
                b.len = 0;
            }
        }
    };
    const item = struct {
        fn f(b: *Arena.Buf, a: *Arena, it: exec.FastItem, order: []const []const u8) void {
            if (it.raw.len > 0) {
                b.append(a, it.raw) catch return;
            } else if (it.doc) |d| {
                writeInOrder(b, a, d, order) catch return;
            }
        }
    };
    if (fmt == .ndjson) {
        for (fo.items) |it| {
            item.f(&chunk, arena, it, fo.order);
            chunk.appendByte(arena, '\n') catch return oom();
            if (chunk.len >= 1 << 20) flush.f(&chunk);
        }
    } else {
        chunk.appendByte(arena, '[') catch return oom();
        for (fo.items, 0..) |it, idx| {
            if (idx != 0) chunk.appendByte(arena, ',') catch return oom();
            item.f(&chunk, arena, it, fo.order);
            if (chunk.len >= 1 << 20) flush.f(&chunk);
        }
        chunk.appendByte(arena, ']') catch return oom();
        chunk.appendByte(arena, '\n') catch return oom();
    }
    flush.f(&chunk);
    return 0;
}

// ---------------------------------------------------------- write glue

const MemberList2 = struct {
    items: []json.Member = &.{},
};

fn tryPut(env: *MemberList2, arena: *Arena, key: []const u8, val: json.Val) void {
    const bytes = arena.alloc((env.items.len + 1) * @sizeOf(json.Member)) catch return;
    const out: []json.Member = @ptrCast(@alignCast(bytes));
    if (env.items.len > 0) @memcpy(out[0..env.items.len], env.items);
    out[env.items.len] = .{ .key = key, .val = val };
    env.items = out[0 .. env.items.len + 1];
}

fn mapStore(e: anyerror) u8 {
    return switch (e) {
        error.Reject => fail(store.why, 1),
        error.Io => fail("cannot open file", 1),
        error.OutOfMemory => oom(),
        else => fail("operation failed", 1),
    };
}

fn finish(arena: *Arena, data0: json.Val, out_fmt: ?codec.Format, write_to: ?[]const u8, pretty: bool, dry_run: bool) u8 {
    if (out_fmt) |f| {
        if (f == .txt) return fail("--out supports json, ndjson, csv and tsv", 1);
    }
    var data = data0;
    // rust cli: --dry-run tags any object payload (writes already carry it).
    if (dry_run and data == .obj) {
        var has = false;
        for (data.obj) |m| {
            if (eql(m.key, "dryRun")) {
                has = true;
                break;
            }
        }
        if (!has) {
            const bytes = arena.alloc(@sizeOf(json.Member) * (data.obj.len + 1)) catch return oom();
            const grown: []json.Member = @ptrCast(@alignCast(bytes));
            @memcpy(grown[0..data.obj.len], data.obj);
            grown[data.obj.len] = .{ .key = "dryRun", .val = .{ .boolean = true } };
            data = .{ .obj = grown[0 .. data.obj.len + 1] };
        }
    }
    var order = OrderList{};
    buildOrder(&order, arena, data);
    return emit(arena, data, order.slice(), out_fmt, write_to, pretty);
}

fn isCommand(s: []const u8) bool {
    const cmds = [_][]const u8{
        "find",       "find-one",    "count",     "distinct",      "insert",      "insert-one",
        "insert-many", "update",     "update-one", "delete",       "delete-one",  "aggregate",
        "collections", "schema",     "serve",     "drop",
    };
    for (cmds) |c| {
        if (eql(s, c)) return true;
    }
    return false;
}

fn shift(list: *ArrayList) void {
    if (list.len == 0) return;
    var j: usize = 1;
    while (j < list.len) : (j += 1) list.storage[j - 1] = list.storage[j];
    list.len -= 1;
}

// ---------------------------------------------------------- select

var select_err: []const u8 = "";


/// --select / --returning flag → Val form (json when it looks like JSON,
/// otherwise the raw csv/star string — selectOf understands both).
fn parseSelectVal(arena: *Arena, src: []const u8) error{ OutOfMemory }!json.Val {
    const t = trim(src);
    if (t.len == 0) return .{ .str = "*" };
    if (t[0] == '[' or t[0] == '{') {
        return json.parse(arena, t) catch .{ .str = t };
    }
    return .{ .str = t };
}

fn parseSelect(arena: *Arena, src: []const u8) error{ BadSelect, OutOfMemory }!exec.Select {
    const t = trim(src);
    if (t.len == 0) return error.BadSelect;
    if (t[0] == '{') {
        const v = json.parse(arena, t) catch {
            select_err = json.perrText(arena);
            return error.BadSelect;
        };
        switch (v) {
            .obj => |members| {
                if (members.len == 0) {
                    select_err = "select needs at least one field";
                    return error.BadSelect;
                }
                var include = false;
                var mode_set = false;
                for (members) |m| {
                    const truth = truthy(m.val);
                    if (!mode_set) {
                        include = truth;
                        mode_set = true;
                    } else if (include != truth) {
                        select_err = "cannot mix include and exclude in --select";
                        return error.BadSelect;
                    }
                    if (m.key.len > 0 and hasDot(m.key)) {
                        select_err = "nested --select paths land in M2";
                        return error.BadSelect;
                    }
                }
                var keys: []const []const u8 = &.{};
                for (members) |m| {
                    keys = try appendStr(arena, keys, m.key);
                }
                return .{ .mode = if (include) .include else .exclude, .keys = keys };
            },
            else => {
                select_err = "--select must be a JSON object";
                return error.BadSelect;
            },
        }
    }
    // comma list: a,b,c → include
    var keys: []const []const u8 = &.{};
    var start: usize = 0;
    while (start <= t.len) {
        var end = start;
        while (end < t.len and t[end] != ',') end += 1;
        const part = trim(t[start..end]);
        if (part.len > 0) keys = try appendStr(arena, keys, part);
        if (end >= t.len) break;
        start = end + 1;
    }
    if (keys.len == 0) {
        select_err = "select needs at least one field";
        return error.BadSelect;
    }
    return .{ .mode = .include, .keys = keys };
}

fn truthy(v: json.Val) bool {
    return switch (v) {
        .null => false,
        .boolean => |b| b,
        .int => |i| i != 0,
        .float => |f| f.v != 0,
        .str => |s| s.len > 0,
        else => true,
    };
}

fn hasDot(s: []const u8) bool {
    for (s) |c| {
        if (c == '.') return true;
    }
    return false;
}

// ----------------------------------------------------------- output

fn parseFormat(v: []const u8) ?codec.Format {
    if (eql(v, "ndjson")) return .ndjson;
    if (eql(v, "json")) return .json;
    if (eql(v, "csv")) return .csv;
    if (eql(v, "tsv")) return .tsv;
    if (eql(v, "txt")) return .txt;
    if (eql(v, "toon")) return .toon;
    if (eql(v, "yaml")) return .yaml;
    return null;
}

fn emit(arena: *Arena, data: json.Val, order: []const []const u8, out_fmt: ?codec.Format, write_to: ?[]const u8, pretty: bool) u8 {
    if (write_to) |dest| {
        // rust emit(): --write takes its format from the destination's
        // extension and refuses to disagree with an explicit --out.
        const dest_fmt = codec.fromPath(dest) orelse
            return fail("--write needs a known extension, got no extension", 2);
        // rust render_output refuses txt for CLI output — including --write.
        if (dest_fmt == .txt) return fail("--out supports json, ndjson, csv and tsv", 1);
        if (out_fmt) |explicit| {
            if (explicit != dest_fmt) {
                var buf: [256]u8 = undefined;
                const msg = concatWriteConflict(&buf, dest, codec.name(explicit));
                return fail(msg, 2);
            }
        }
        const text = renderFmt(arena, data, order, dest_fmt, pretty);
        codec.saveAtomic(dest, text) catch return fail("cannot write destination", 1);
        return 0;
    }
    return renderStdout(arena, data, order, out_fmt, pretty);
}

fn concatWriteConflict(buf: *[256]u8, dest: []const u8, explicit: []const u8) []const u8 {
    var fbs = Fb{ .buf = buf, .len = 0 };
    fbs.append("--write '") catch return "--write/--out conflict";
    fbs.append(dest) catch return "--write/--out conflict";
    fbs.append("' disagrees with --out ") catch return "--write/--out conflict";
    fbs.append(explicit) catch return "--write/--out conflict";
    fbs.append(": drop one of them") catch return "--write/--out conflict";
    return buf[0..fbs.len];
}

const Fb = struct {
    buf: []u8,
    len: usize,
    fn append(self: *Fb, s: []const u8) error{OutOfMemory}!void {
        if (self.len + s.len > self.buf.len) return error.OutOfMemory;
        @memcpy(self.buf[self.len..][0..s.len], s);
        self.len += s.len;
    }
};

/// The exact bytes a command prints (or writes with --write).
fn renderFmt(arena: *Arena, data: json.Val, order: []const []const u8, fmt: codec.Format, pretty: bool) []const u8 {
    switch (fmt) {
        .json, .ndjson => {
            var out = Arena.Buf{};
            if (fmt == .json and pretty) {
                writePretty(&out, arena, data, order, 0) catch return "";
                out.appendByte(arena, '\n') catch return "";
            } else if (fmt == .ndjson) {
                switch (data) {
                    .arr => |items| {
                        for (items) |item| {
                            writeInOrder(&out, arena, item, order) catch return "";
                            out.appendByte(arena, '\n') catch return "";
                        }
                    },
                    else => {
                        writeInOrder(&out, arena, data, order) catch return "";
                        out.appendByte(arena, '\n') catch return "";
                    },
                }
            } else {
                writeInOrder(&out, arena, data, order) catch return "";
                out.appendByte(arena, '\n') catch return "";
            }
            const cp = arena.dupe(out.slice()) catch return "";
            return cp;
        },
        .toon => {
            const t = toon.stringify(arena, data) catch return "";
            var out = Arena.Buf{};
            out.append(arena, t) catch return "";
            out.appendByte(arena, '\n') catch return "";
            return out.slice();
        },
        .yaml => {
            const t = yamlop.stringify(arena, data) catch return "";
            var out = Arena.Buf{};
            out.append(arena, t) catch return "";
            out.appendByte(arena, '\n') catch return "";
            return out.slice();
        },
        .csv, .tsv, .txt => {
            // Flat output: only an array of documents makes rows; anything
            // else (a count, find-one null) falls back to compact JSON.
            if (data != .arr) {
                var out = Arena.Buf{};
                writeInOrder(&out, arena, data, order) catch return "";
                out.appendByte(arena, '\n') catch return "";
                const cp = arena.dupe(out.slice()) catch return "";
                return cp;
            }
            return codec.encode(arena, data.arr, fmt, &.{}, .{});
        },
    }
}

fn renderStdout(arena: *Arena, data: json.Val, order: []const []const u8, out_fmt: ?codec.Format, pretty: bool) u8 {
    const fmt = out_fmt orelse .json;
    // Compact json/ndjson to stdout streams in ~1 MB chunks. Buffering the
    // whole payload (renderFmt's Buf growth + arena.dupe) costs ~4x the
    // output bytes: a 2M-row `find` peaked past 3.8 GB and got OOM-killed
    // on the battle corpus. --write and --pretty still buffer — rust does
    // too (serde_json renders the whole payload before it writes).
    if (!pretty and (fmt == .json or fmt == .ndjson)) {
        var chunk = Arena.Buf{};
        const flush = struct {
            fn f(b: *Arena.Buf) void {
                if (b.len > 0) {
                    _ = sys.write(sys.STDOUT, b.slice());
                    b.len = 0;
                }
            }
        };
        if (data == .arr and fmt == .json) {
            chunk.appendByte(arena, '[') catch return oom();
            for (data.arr, 0..) |item, idx| {
                if (idx != 0) chunk.appendByte(arena, ',') catch return oom();
                writeInOrder(&chunk, arena, item, order) catch return oom();
                if (chunk.len >= 1 << 20) flush.f(&chunk);
            }
            chunk.appendByte(arena, ']') catch return oom();
            chunk.appendByte(arena, '\n') catch return oom();
        } else if (data == .arr and fmt == .ndjson) {
            for (data.arr) |item| {
                writeInOrder(&chunk, arena, item, order) catch return oom();
                chunk.appendByte(arena, '\n') catch return oom();
                if (chunk.len >= 1 << 20) flush.f(&chunk);
            }
        } else {
            writeInOrder(&chunk, arena, data, order) catch return oom();
            chunk.appendByte(arena, '\n') catch return oom();
        }
        flush.f(&chunk);
        return 0;
    }
    const text = renderFmt(arena, data, order, fmt, pretty);
    _ = sys.write(sys.STDOUT, text);
    return 0;
}

fn emitOld(arena: *Arena, data: json.Val, order: []const []const u8, ndjson: bool, pretty: bool) u8 {
    var out = Arena.Buf{};
    if (pretty) {
        writePretty(&out, arena, data, order, 0) catch return oom();
        out.appendByte(arena, '\n') catch return oom();
    } else if (ndjson) {
        switch (data) {
            .arr => |items| {
                for (items) |item| {
                    writeInOrder(&out, arena, item, order) catch return oom();
                    out.appendByte(arena, '\n') catch return oom();
                }
            },
            else => {
                writeInOrder(&out, arena, data, order) catch return oom();
                out.appendByte(arena, '\n') catch return oom();
            },
        }
    } else {
        writeInOrder(&out, arena, data, order) catch return oom();
        out.appendByte(arena, '\n') catch return oom();
    }
    _ = sys.write(sys.STDOUT, out.slice());
    return 0;
}

/// serialize_in_order: top-level keys follow `order` (first-seen union),
/// everything else falls back to insertion order (json.rs write_value).
fn strLess(a: []const u8, b: []const u8) bool {
    const m = @min(a.len, b.len);
    for (0..m) |i| {
        if (a[i] != b[i]) return a[i] < b[i];
    }
    return a.len < b.len;
}

fn writeInOrder(out: *Arena.Buf, arena: *Arena, v: json.Val, order: []const []const u8) !void {
    switch (v) {
        .arr => |items| {
            try out.appendByte(arena, '[');
            for (items, 0..) |item, idx| {
                if (idx != 0) try out.appendByte(arena, ',');
                try writeInOrder(out, arena, item, order);
            }
            try out.appendByte(arena, ']');
        },
        .obj => |members| {
            try out.appendByte(arena, '{');
            var first = true;
            for (order) |key| {
                for (members) |m| {
                    if (eql(m.key, key)) {
                        if (!first) try out.appendByte(arena, ',');
                        first = false;
                        try json.writeString(out, arena, m.key);
                        try out.appendByte(arena, ':');
                        try writeInOrder(out, arena, m.val, order); // nested: insertion
                    }
                }
            }
            // keys the preferred order missed: rust ordered_keys() emits
            // them sorted (rest.sort_unstable()), not in insertion order.
            var rest_n: usize = 0;
            for (members) |m| {
                if (!inList(order, m.key)) rest_n += 1;
            }
            if (rest_n > 0) {
                const bytes = arena.alloc(@sizeOf(json.Member) * rest_n) catch return error.OutOfMemory;
                const restarr: []json.Member = @ptrCast(@alignCast(bytes));
                var ri: usize = 0;
                for (members) |m| {
                    if (!inList(order, m.key)) {
                        restarr[ri] = m;
                        ri += 1;
                    }
                }
                var rsort: []json.Member = restarr;
                var i: usize = 1;
                while (i < rsort.len) : (i += 1) {
                    const item = rsort[i];
                    var j = i;
                    while (j > 0 and strLess(item.key, rsort[j - 1].key)) : (j -= 1) rsort[j] = rsort[j - 1];
                    rsort[j] = item;
                }
                for (restarr) |m| {
                    if (!first) try out.appendByte(arena, ',');
                    first = false;
                    try json.writeString(out, arena, m.key);
                    try out.appendByte(arena, ':');
                    try writeInOrder(out, arena, m.val, order);
                }
            }
            try out.appendByte(arena, '}');
        },
        else => try json.writeVal(out, arena, v),
    }
}

fn writePretty(out: *Arena.Buf, arena: *Arena, v: json.Val, order: []const []const u8, depth: usize) !void {
    switch (v) {
        .arr => |items| {
            if (items.len == 0) {
                try out.append(arena, "[]");
                return;
            }
            try out.append(arena, "[\n");
            for (items, 0..) |item, idx| {
                try indent(out, arena, depth + 1);
                try writePretty(out, arena, item, order, depth + 1);
                if (idx + 1 < items.len) try out.appendByte(arena, ',');
                try out.appendByte(arena, '\n');
            }
            try indent(out, arena, depth);
            try out.appendByte(arena, ']');
        },
        .obj => |members| {
            if (members.len == 0) {
                try out.append(arena, "{}");
                return;
            }
            try out.append(arena, "{\n");
            var printed: usize = 0;
            const total = members.len;
            for (order) |key| {
                for (members) |m| {
                    if (eql(m.key, key)) {
                        try indent(out, arena, depth + 1);
                        try json.writeString(out, arena, m.key);
                        try out.append(arena, ": ");
                        try writePretty(out, arena, m.val, order, depth + 1);
                        printed += 1;
                        if (printed < total) try out.appendByte(arena, ',');
                        try out.appendByte(arena, '\n');
                    }
                }
            }
            var prest_n: usize = 0;
            for (members) |m| {
                if (!inList(order, m.key)) prest_n += 1;
            }
            if (prest_n > 0) {
                const pbytes = arena.alloc(@sizeOf(json.Member) * prest_n) catch return error.OutOfMemory;
                var prest: []json.Member = @ptrCast(@alignCast(pbytes));
                var pri: usize = 0;
                for (members) |m| {
                    if (!inList(order, m.key)) {
                        prest[pri] = m;
                        pri += 1;
                    }
                }
                var pi: usize = 1;
                while (pi < prest.len) : (pi += 1) {
                    const item = prest[pi];
                    var pj = pi;
                    while (pj > 0 and strLess(item.key, prest[pj - 1].key)) : (pj -= 1) prest[pj] = prest[pj - 1];
                    prest[pj] = item;
                }
                for (prest) |m| {
                    try indent(out, arena, depth + 1);
                    try json.writeString(out, arena, m.key);
                    try out.append(arena, ": ");
                    try writePretty(out, arena, m.val, order, depth + 1);
                    printed += 1;
                    if (printed < total) try out.appendByte(arena, ',');
                    try out.appendByte(arena, '\n');
                }
            }
            try indent(out, arena, depth);
            try out.appendByte(arena, '}');
        },
        else => try json.writeVal(out, arena, v),
    }
}

fn indent(out: *Arena.Buf, arena: *Arena, depth: usize) !void {
    for (0..depth * 2) |_| try out.appendByte(arena, ' ');
}

// ----------------------------------------------------------- helpers

const OrderList = struct {
    items: [256][]const u8 = undefined,
    len: usize = 0,

    fn push(self: *OrderList, k: []const u8) void {
        if (self.len >= self.items.len) return;
        self.items[self.len] = k;
        self.len += 1;
    }

    fn slice(self: *OrderList) []const []const u8 {
        return self.items[0..self.len];
    }
};

fn buildOrder(order: *OrderList, arena: *Arena, data: json.Val) void {
    _ = arena;
    switch (data) {
        .arr => |items| {
            for (items) |item| {
                switch (item) {
                    .obj => |members| {
                        for (members) |m| {
                            if (!orderHas(order, m.key)) order.push(m.key);
                        }
                    },
                    else => {},
                }
            }
        },
        .obj => |members| {
            for (members) |m| {
                if (!orderHas(order, m.key)) order.push(m.key);
            }
        },
        else => {},
    }
}

fn orderHas(order: *OrderList, k: []const u8) bool {
    for (order.slice()) |x| {
        if (eql(x, k)) return true;
    }
    return false;
}

fn inList(list: []const []const u8, k: []const u8) bool {
    for (list) |x| {
        if (eql(x, k)) return true;
    }
    return false;
}

const ArrayList = struct {
    storage: [32][]const u8 = undefined,
    len: usize = 0,

    fn slice(self: *ArrayList) []const []const u8 {
        return self.storage[0..self.len];
    }
};

fn tryAppend(list: *ArrayList, arena: *Arena, s: []const u8) !void {
    _ = arena;
    if (list.len >= list.storage.len) return error.OutOfMemory;
    list.storage[list.len] = s;
    list.len += 1;
}

fn appendStr(arena: *Arena, list: []const []const u8, s: []const u8) ![]const []const u8 {
    const bytes = try arena.alloc((list.len + 1) * @sizeOf([]const u8));
    const out: []const []const u8 = @ptrCast(@alignCast(bytes));
    // const-cast dance: build via non-const view
    const mut: [] []const u8 = @ptrCast(@alignCast(@constCast(out)));
    if (list.len > 0) @memcpy(mut[0..list.len], list);
    mut[list.len] = s;
    return mut[0 .. list.len + 1];
}

fn parseI64(s: []const u8) ?i64 {
    if (s.len == 0) return null;
    var neg = false;
    var i: usize = 0;
    if (s[0] == '-') {
        neg = true;
        i = 1;
        if (s.len == 1) return null;
    }
    var v: i64 = 0;
    while (i < s.len) : (i += 1) {
        const c = s[i];
        if (c < '0' or c > '9') return null;
        v = v * 10 + (c - '0');
        if (v < 0) return null;
    }
    return if (neg) -v else v;
}

fn eql(a: []const u8, b: []const u8) bool {
    if (a.len != b.len) return false;
    for (a, b) |x, y| {
        if (x != y) return false;
    }
    return true;
}

fn trim(s: []const u8) []const u8 {
    var a: usize = 0;
    var b: usize = s.len;
    while (a < b and (s[a] == ' ' or s[a] == '\t' or s[a] == '\n' or s[a] == '\r')) a += 1;
    while (b > a and (s[b - 1] == ' ' or s[b - 1] == '\t' or s[b - 1] == '\n' or s[b - 1] == '\r')) b -= 1;
    return s[a..b];
}

fn concat3(buf: []u8, a: []const u8, b: []const u8) []const u8 {
    if (a.len + b.len > buf.len) return a;
    @memcpy(buf[0..a.len], a);
    @memcpy(buf[a.len..][0..b.len], b);
    return buf[0 .. a.len + b.len];
}

fn usage(what: []const u8) u8 {
    var buf: [256]u8 = undefined;
    const msg = concat3(&buf, "usage: ", what);
    // fall back if concat truncated
    _ = fail(msg, 2);
    return 2;
}

fn fail(message: []const u8, code: u8) u8 {
    var buf: [320]u8 = undefined;
    const prefix = "mosql-file: ";
    var i: usize = 0;
    @memcpy(buf[0..prefix.len], prefix);
    i = prefix.len;
    const n = @min(message.len, buf.len - i - 1);
    @memcpy(buf[i..][0..n], message[0..n]);
    i += n;
    buf[i] = '\n';
    i += 1;
    _ = sys.write(sys.STDERR, buf[0..i]);
    return code;
}

fn oom() u8 {
    _ = fail("out of memory", 1);
    return 1;
}
