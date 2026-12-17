//! Command-line grammar, flag parsing and dispatch.
//!
//! Recognised shapes:
//!
//! ```text
//! mosql-file <file | -> <command> [args...] [flags...]
//! mosql-file --db <dir> <collection> <command> [args...] [flags...]
//! mosql-file --db <dir> collections
//! mosql-file --db <dir> drop <collection>
//! mosql-file --stdio
//! ```

use alloc::string::String;
use alloc::vec::Vec;

use crate::codec::{self, Format};
use crate::json::{self, Val};
#[cfg(feature = "serve")]
use crate::rest;
#[cfg(feature = "serve")]
use crate::serve;
use crate::stdio;
use crate::store::{self, Options, Request, Target};
use crate::sys;

/// Help text (`mosql-file --help` / `-h`).
pub const HELP: &str = r#"mosql-file — MongoDB-compatible queries over flat files

USAGE
  mosql-file <file | -> <command> [args...] [flags...]
  mosql-file --db <dir> <collection> <command> [args...] [flags...]
  mosql-file --db <dir> collections
  mosql-file --db <dir> drop <collection>
  mosql-file --stdio
  mosql-file serve [--addr ip:port] [--static dir] [--paginate n]

COMMANDS
  find [query] [select]        find documents
  find-one [query] [select]    first matching document (null when none)
  count [query]                number of matching documents
  distinct <field> [query]     distinct values of a field
  insert <doc_or_array>        insert one or many documents
  update <query> <update>      update matching documents
  update-one <query> <update>  update the first match
  delete <query>               delete matching documents
  delete-one <query>           delete the first match
  aggregate <pipeline>         run an aggregation pipeline
  schema                       describe the file: fields, types, ranges, nulls
                               (one streaming pass; --sample <n> sets its depth)
  serve                        HTTP server in-process: POST /query (one JSON
                               body -> engine), GET/HEAD static files from
                               --static; loopback by default

FLAGS
  --db <dir>                database directory (collections are <name>.<ext>)
  --select <json|a,b>       projection
  --sort <json>             sort spec, e.g. {"age":-1}
  --skip <n> --limit <n>    windowing
  --distinct                dedupe results (find / count)
  --upsert                  create the document when update matches nothing
  --allow-delete-all        required to delete with an empty {} query
  --returning [*|f1,f2]     return affected documents (bare = all fields)
  --in <csv|tsv|txt|json|ndjson>   input format override
  --out <json|ndjson|csv|tsv>      output format for results
  --write <path>            write results to <path> (format from its extension)
  -d <char>                 TXT split delimiter
  --no-header               CSV/TSV rows have no header (fields $1,$2,…)
                            TXT is always headerless: fields are $1,$2,…
  --raw                     keep CSV/TSV/TXT cells as strings
  --auto-id                 always inject a generated 24-hex _id
  --no-id                   never inject an _id
  --format <ext>            format for newly created collections
  --dry-run                 compute the mutation without writing to disk
  --sample <n>              rows schema reads before it stops (default 20000)
  --pretty                  pretty-print JSON output
  --stdio                   persistent newline-delimited JSON-RPC on stdin
  --addr <ip:port>          serve listen address (default 127.0.0.1:8787)
  --static <dir>            serve files from <dir> (GET / -> index.html)
  --paginate <n>            REST find returns Feathers pages {total,limit,skip,data}
                            of n rows (default page size = paginate.default)
  --paginate-max <n>        cap the effective $limit (paginate.max; needs --paginate)

JSON arguments accept relaxed syntax (unquoted keys, single quotes, trailing
commas) and `@file.json` to read the payload from a file.
"#;

/// `--select`/positional projection: JSON (`{"a":1}`, `["a"]`) or `a,b`.
fn parse_select_arg(text: &str) -> Result<Val, String> {
    let trimmed = text.trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') || trimmed.starts_with('@') {
        return json::load_arg(trimmed);
    }
    // An array keeps the order the fields were listed in (BTreeMap would sort).
    let mut items: Vec<Val> = Vec::new();
    for part in trimmed.split(',') {
        let name = part.trim();
        if name.is_empty() {
            continue;
        }
        match name.strip_prefix('-') {
            Some(rest) => items.push(Val::Str(alloc::format!("-{}", rest.trim()))),
            None => items.push(Val::Str(String::from(name.strip_prefix('+').unwrap_or(name).trim()))),
        }
    }
    Ok(Val::Arr(items))
}

/// Map a `--in/--out/--format` value to a [`Format`].
fn parse_format(name: &str) -> Result<Format, String> {
    Format::from_name(name).ok_or_else(|| alloc::format!("unknown format '{}' (expected ndjson|json|csv|tsv|txt)", name))
}

fn parse_i64(name: &str, value: &str) -> Result<i64, String> {
    value
        .trim()
        .parse::<i64>()
        .map_err(|_| alloc::format!("{} expects an integer, got '{}'", name, value))
}

/// Commands accepted in the command slot.
const COMMANDS: [&str; 15] = [
    "find", "find-one", "count", "distinct", "insert", "insert-one", "insert-many", "update", "update-one",
    "delete", "delete-one", "aggregate", "collections", "schema", "serve",
];

/// A positional that is not a command is the file target (first one) or an
/// argument of the command.
fn is_command(name: &str) -> bool {
    COMMANDS.contains(&name) || name == "drop"
}

/// Everything parsed from argv before dispatch.
struct Parsed {
    target: Option<Target>,
    command: Option<String>,
    positionals: Vec<String>,
    opts: Options,
    pretty: bool,
    stdio: bool,
    /// `serve`: listen address (`ip:port`).
    addr: Option<String>,
    /// `serve`: static-files directory.
    static_dir: Option<String>,
    /// `serve`: Feathers `paginate.default` — page size for REST finds.
    paginate: Option<i64>,
    /// `serve`: Feathers `paginate.max` — cap on the effective `$limit`.
    paginate_max: Option<i64>,
    /// `--target <name>`: remote serverless-DB target from
    /// `./mosql-targets.json` (feature `remote` only).
    #[cfg(feature = "remote")]
    remote_target: Option<String>,
    help: bool,
    version: bool,
}

impl Parsed {
    fn new() -> Self {
        Parsed {
            target: None,
            command: None,
            positionals: Vec::new(),
            opts: Options::default(),
            pretty: false,
            stdio: false,
            addr: None,
            static_dir: None,
            paginate: None,
            paginate_max: None,
            #[cfg(feature = "remote")]
            remote_target: None,
            help: false,
            version: false,
        }
    }

    fn set_target(&mut self, target: Target) -> Result<(), String> {
        if self.target.is_some() {
            return Err(String::from("specify either --db <dir> <collection> or a single file, not both"));
        }
        self.target = Some(target);
        Ok(())
    }

    fn take_value(&mut self, flag: &str, args: &[String], i: &mut usize) -> Result<String, String> {
        if *i + 1 >= args.len() {
            return Err(alloc::format!("{} requires a value", flag));
        }
        *i += 1;
        Ok(args[*i].clone())
    }
}

fn parse_args(args: &[String]) -> Result<Parsed, String> {
    let mut parsed = Parsed::new();
    let mut i = 1usize; // skip argv[0]
    let mut db_dir: Option<String> = None;
    while i < args.len() {
        let arg = args[i].clone();
        match arg.as_str() {
            "--stdio" => parsed.stdio = true,
            "--addr" => {
                let v = parsed.take_value("--addr", args, &mut i)?;
                parsed.addr = Some(v);
            }
            "--static" => {
                let v = parsed.take_value("--static", args, &mut i)?;
                parsed.static_dir = Some(v);
            }
            "--paginate" => {
                let v = parsed.take_value("--paginate", args, &mut i)?;
                let n = parse_i64("--paginate", &v)?;
                if n < 1 {
                    return Err(String::from("--paginate expects a positive integer"));
                }
                parsed.paginate = Some(n);
            }
            "--paginate-max" => {
                let v = parsed.take_value("--paginate-max", args, &mut i)?;
                let n = parse_i64("--paginate-max", &v)?;
                if n < 1 {
                    return Err(String::from("--paginate-max expects a positive integer"));
                }
                parsed.paginate_max = Some(n);
            }
            "--help" | "-h" => parsed.help = true,
            "--version" | "-V" => parsed.version = true,
            #[cfg(feature = "remote")]
            "--target" => {
                let v = parsed.take_value("--target", args, &mut i)?;
                if v.is_empty() {
                    return Err(String::from("--target requires a name"));
                }
                parsed.remote_target = Some(v);
            }
            "--db" => {
                let dir = parsed.take_value("--db", args, &mut i)?;
                db_dir = Some(dir);
            }
            "--collection" | "-c" => {
                let name = parsed.take_value("--collection", args, &mut i)?;
                let dir = db_dir
                    .clone()
                    .take()
                    .ok_or_else(|| String::from("--collection requires --db <dir> before it"))?;
                parsed.set_target(Target::Db { dir, collection: name })?;
            }
            "--select" | "--projection" => {
                let v = parsed.take_value("--select", args, &mut i)?;
                parsed.opts.select = Some(parse_select_arg(&v)?);
            }
            "--sort" => {
                let v = parsed.take_value("--sort", args, &mut i)?;
                parsed.opts.sort = Some(json::load_arg(&v)?);
            }
            "--skip" => {
                let v = parsed.take_value("--skip", args, &mut i)?;
                parsed.opts.skip = Some(parse_i64("--skip", &v)?);
            }
            "--limit" => {
                let v = parsed.take_value("--limit", args, &mut i)?;
                parsed.opts.limit = Some(parse_i64("--limit", &v)?);
            }
            "--distinct" => parsed.opts.distinct = true,
            "--upsert" => parsed.opts.upsert = true,
            "--allow-delete-all" => parsed.opts.allow_delete_all = true,
            "--returning" => {
                // Bare `--returning` means the whole document.
                let v = match args.get(i + 1) {
                    Some(next) if !next.starts_with('-') => {
                        i += 1;
                        next.clone()
                    }
                    _ => String::from("*"),
                };
                parsed.opts.returning = Some(if v == "*" {
                    Val::Str(String::from("*"))
                } else {
                    parse_select_arg(&v)?
                });
            }
            "--in" => {
                let v = parsed.take_value("--in", args, &mut i)?;
                parsed.opts.in_format = Some(parse_format(&v)?);
            }
            "--out" => {
                let v = parsed.take_value("--out", args, &mut i)?;
                parsed.opts.out_format = Some(parse_format(&v)?);
            }
            "--format" => {
                let v = parsed.take_value("--format", args, &mut i)?;
                parsed.opts.create_format = Some(parse_format(&v)?);
            }
            "-d" | "--delim" | "--delimiter" => {
                let v = parsed.take_value("-d", args, &mut i)?;
                let ch = v.chars().next().ok_or_else(|| String::from("-d requires a delimiter character"))?;
                parsed.opts.delimiter = Some(ch);
            }
            "--no-header" => parsed.opts.no_header = true,
            "--raw" => parsed.opts.raw = true,
            "--auto-id" => parsed.opts.auto_id = true,
            "--no-id" => parsed.opts.no_id = true,
            "--dry-run" => parsed.opts.dry_run = true,
            "--sample" => {
                let v = parsed.take_value("--sample", args, &mut i)?;
                parsed.opts.sample = Some(parse_i64("--sample", &v)?);
            }
            "--write" => {
                let v = parsed.take_value("--write", args, &mut i)?;
                parsed.opts.write_to = Some(v);
            }
            "--pretty" => parsed.pretty = true,
            other if other.starts_with("--") && other.len() > 2 => {
                return Err(alloc::format!("unknown flag '{}' (try --help)", other));
            }
            other if other.starts_with('-') && other.len() > 1 && other != "-" => {
                return Err(alloc::format!("unknown flag '{}' (try --help)", other));
            }
            _ => {
                if parsed.command.is_none() && !is_command(&arg) && parsed.target.is_none() && db_dir.is_none() {
                    parsed.set_target(Target::File { path: arg })?;
                } else if parsed.command.is_none() {
                    parsed.command = Some(arg);
                } else {
                    parsed.positionals.push(arg);
                }
            }
        }
        i += 1;
    }

    // `--db <dir> <collection> <command>` — the collection immediately follows
    // the command slot when no `--collection` flag was used. Database-level
    // commands (`collections`, `drop <name>`) are recognised first.
    if let Some(dir) = db_dir {
        if parsed.target.is_none() {
            match parsed.command.take() {
                Some(cmd) if cmd == "collections" => {
                    parsed.target = Some(Target::Db { dir, collection: String::new() });
                    parsed.command = Some(cmd);
                }
                Some(cmd) if cmd == "drop" => {
                    let name = if parsed.positionals.is_empty() {
                        return Err(String::from(
                            "drop requires a collection name: mosql-file --db <dir> drop <collection>",
                        ));
                    } else {
                        parsed.positionals.remove(0)
                    };
                    parsed.target = Some(Target::Db { dir, collection: name });
                    parsed.command = Some(cmd);
                }
                Some(collection) => {
                    let command = if parsed.positionals.is_empty() {
                        None
                    } else {
                        Some(parsed.positionals.remove(0))
                    };
                    parsed.target = Some(Target::Db { dir, collection });
                    parsed.command = command;
                }
                None => {
                    return Err(String::from(
                        "--db requires a collection name: mosql-file --db <dir> <collection> <command>",
                    ));
                }
            }
        }
    }

    // `--paginate-max` without a default would silently never apply.
    if parsed.paginate_max.is_some() && parsed.paginate.is_none() {
        return Err(String::from("--paginate-max requires --paginate <n>"));
    }

    Ok(parsed)
}

/// Turn parsed argv into a [`Request`], applying command-specific rules.
fn build_request(parsed: &mut Parsed) -> Result<Request, String> {
    let target = parsed
        .target
        .clone()
        .ok_or_else(|| String::from("missing target: pass a file, `-` for stdin, or --db <dir> <collection>"))?;
    let command = parsed
        .command
        .clone()
        .ok_or_else(|| String::from("missing command (find, insert, update, …)"))?;
    let mut req = Request::new(target.clone(), &command);
    req.opts = parsed.opts.clone();

    let positionals = parsed.positionals.clone();
    let mut pos = positionals.into_iter();

    // Commands documented with a [query] [select] pair also accept the select
    // list as a second positional argument.
    match command.as_str() {
        "find" | "find-one" => {
            if let Some(q) = pos.next() {
                req.query = json::load_arg(&q)?;
            }
            if let Some(sel) = pos.next() {
                req.opts.select = Some(parse_select_arg(&sel)?);
            }
        }
        "count" => {
            if let Some(q) = pos.next() {
                req.query = json::load_arg(&q)?;
            }
        }
        "distinct" => {
            let field = pos.next().ok_or_else(|| String::from("distinct requires a field name"))?;
            req.field = Some(field);
            if let Some(q) = pos.next() {
                req.query = json::load_arg(&q)?;
            }
        }
        "insert" | "insert-one" | "insert-many" => {
            let doc = pos
                .next()
                .ok_or_else(|| String::from("insert requires a document or an array of documents"))?;
            let v = json::load_arg(&doc)?;
            req.doc = Some(v);
        }
        "update" | "update-one" => {
            let q = pos.next().ok_or_else(|| String::from("update requires <query> <update>"))?;
            let u = pos.next().ok_or_else(|| String::from("update requires <query> <update>"))?;
            req.query = json::load_arg(&q)?;
            req.update = Some(json::load_arg(&u)?);
        }
        "delete" | "delete-one" => {
            let q = pos.next().unwrap_or_else(|| String::from("{}"));
            req.query = json::load_arg(&q)?;
        }
        "aggregate" => {
            let p = pos.next().ok_or_else(|| String::from("aggregate requires a pipeline array"))?;
            req.pipeline = Some(json::load_arg(&p)?);
        }
        "schema" => {
            // Takes no positional argument: it describes the target file.
            if let Target::Db { dir, collection } = &target {
                if collection.is_empty() {
                    return Err(alloc::format!("'schema' needs a collection in '{}'", dir));
                }
            }
        }
        "collections" => {
            if let Target::File { path } = &target {
                return Err(alloc::format!("'collections' requires --db <directory> (got '{}')", path));
            }
        }
        "drop" => {
            if let Target::File { path } = &target {
                return Err(alloc::format!("'drop' requires --db <directory> (got '{}')", path));
            }
        }
        other => return Err(alloc::format!("unknown command '{}' (try --help)", other)),
    }

    if pos.next().is_some() {
        return Err(alloc::format!("unexpected extra argument for '{}'", command));
    }
    Ok(req)
}

/// Entry point shared by the real `main` and tests. Always exits.
pub fn run_and_exit(args: Vec<String>) -> ! {
    // Render `…` correctly on Windows consoles; restored below so the
    // window's code page is the caller's business again afterwards.
    sys::enable_utf8_console();
    let code = run(args);
    sys::restore_utf8_console();
    sys::exit(code)
}

/// Run the CLI once; returns the process exit code.
pub fn run(args: Vec<String>) -> i32 {
    let mut parsed = match parse_args(&args) {
        Ok(p) => p,
        Err(e) => return fail(&e, 2),
    };
    if parsed.help || args.len() <= 1 {
        sys::stdout_write(HELP.as_bytes());
        return if parsed.help { 0 } else { 2 };
    }
    if parsed.version {
        let mut out = String::from("mosql-file ");
        out.push_str(env!("CARGO_PKG_VERSION"));
        out.push('\n');
        sys::stdout_write(out.as_bytes());
        return 0;
    }
    // `--target <name>`: the positionals/commands are the same grammar, but
    // execution runs against a remote serverless DB instead of a file. The
    // placeholder target satisfies `build_request`; remote code reads the
    // table name out of it and never touches the store.
    #[cfg(feature = "remote")]
    if let Some(remote_name) = parsed.remote_target.clone() {
        if parsed.stdio {
            return fail("--target is not supported with --stdio yet", 2);
        }
        // `serve --target <name>` falls through: every HTTP request runs
        // against the target itself (REST routes and POST /query), so the
        // server — not one CLI request — owns the dispatch.
        if parsed.command.as_deref() != Some("serve") {
            if parsed.target.is_none() {
                parsed.target = Some(Target::File { path: String::from("") });
            }
            let req = match build_request(&mut parsed) {
                Ok(r) => r,
                Err(e) => return fail(&e, 2),
            };
            return match crate::remote::run(&remote_name, &req, parsed.pretty) {
                Ok(code) => code,
                Err(e) => fail(&e, 1),
            };
        }
    }

    if parsed.stdio {
        return match stdio::run() {
            Ok(_) => 0,
            Err(e) => fail(&e, 1),
        };
    }
    if parsed.command.as_deref() == Some("serve") {
        #[cfg(feature = "serve")]
        {
            let addr = parsed
                .addr
                .clone()
                .unwrap_or_else(|| String::from("127.0.0.1:8787"));
            // Feathers paginate.default / paginate.max, threaded to REST finds.
            let paginate = parsed.paginate.map(|default| rest::Pagination {
                default,
                max: parsed.paginate_max,
            });
            // The server owns the process from here: no request build, no store.
            // With `--target`, each request executes against the serverless DB.
            #[cfg(feature = "remote")]
            let db_target: Option<&str> = parsed.remote_target.as_deref();
            #[cfg(not(feature = "remote"))]
            let db_target: Option<&str> = None;
            return match serve::run(&addr, parsed.static_dir.as_deref(), paginate, db_target) {
                Ok(()) => 0,
                Err(e) => fail(&e, 1),
            };
        }
        #[cfg(not(feature = "serve"))]
        {
            // The flags still parse in minimal builds; only the server is
            // compiled out. Touch them so the fields stay read (no warnings)
            // and point whoever hit this at the feature that restores it.
            let _ = (
                parsed.addr,
                parsed.static_dir,
                parsed.paginate,
                parsed.paginate_max,
            );
            return fail(
                "serve support is not compiled in (build with --features serve)",
                2,
            );
        }
    }

    let req = match build_request(&mut parsed) {
        Ok(r) => r,
        Err(e) => return fail(&e, 2),
    };

    match store::execute_full(&req) {
        Ok(outcome) if outcome.schema.is_some() => {
            // A table by default, JSON when a machine asked (`--out json`).
            // Choosing JSON for a human here would be technically correct and
            // practically useless.
            let wants_json = matches!(req.opts.out_format, Some(codec::Format::Json))
                || matches!(req.opts.out_format, Some(codec::Format::Ndjson))
                || req.opts.write_to.is_some();
            if wants_json {
                return emit(&outcome.data, &req.opts, parsed.pretty, None);
            }
            let summary = outcome.schema.as_ref().unwrap();
            sys::stdout_write(summary.to_text().as_bytes());
            0
        }
        Ok(outcome) => {
            if req.opts.dry_run {
                let mut payload = outcome.data.clone();
                if let Val::Obj(map) = &mut payload {
                    map.insert(String::from("dryRun"), Val::Bool(true));
                }
                return emit(&payload, &req.opts, parsed.pretty, outcome.order.as_deref());
            }
            emit(&outcome.data, &req.opts, parsed.pretty, outcome.order.as_deref())
        }
        Err(e) => fail(&e, 1),
    }
}

pub(crate) fn emit(data: &Val, opts: &Options, pretty: bool, order: Option<&[String]>) -> i32 {
    let Some(dest) = opts.write_to.as_deref() else {
        return emit_stdout(data, opts, pretty, order);
    };
    // `--write` takes its format from the destination's extension: asking for
    // `out.csv` while `--out ndjson` was set would write NDJSON into a `.csv`
    // silently, which is the kind of quiet mismatch this tool refuses to ship.
    let ext = sys::extension(dest);
    let format = match codec::Format::from_extension(&ext) {
        Some(f) => f,
        None => {
            return fail(
                &alloc::format!("--write needs a known extension, got '.{}'", ext),
                2,
            )
        }
    };
    if let Some(explicit) = opts.out_format {
        if explicit != format {
            return fail(
                &alloc::format!(
                    "--write '{}' is {} but --out says {}: drop one of them",
                    dest,
                    format.name(),
                    explicit.name()
                ),
                2,
            );
        }
    }
    // Re-render with the destination's own format. `render_output_ordered`
    // emits the same bytes `mosql-file ... --out <fmt>` would print, including
    // the CSV/TSV header, so the written file is byte-identical to the piped
    // form of the same command.
    let emit_opts = Options { out_format: Some(format), ..opts.clone() };
    let text = match store::render_output_ordered(data, &emit_opts, order) {
        Ok(t) => t,
        Err(e) => return fail(&e, 1),
    };
    match write_dest(dest, text.as_bytes()) {
        Ok(()) => 0,
        Err(e) => fail(&e, 1),
    }
}

/// Land `bytes` at `dest` atomically, creating parent directories as needed.
fn write_dest(dest: &str, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = dest_parent(dest) {
        sys::create_dir_all(&parent)?;
    }
    let mut tmp = String::from(dest);
    tmp.push_str(".tmp.");
    sys::push_u64(&mut tmp, sys::pid() as u64);
    sys::write_file(&tmp, bytes)?;
    if sys::rename_file(&tmp, dest).is_err() {
        let _ = sys::remove_file(dest);
        if let Err(e) = sys::rename_file(&tmp, dest) {
            let _ = sys::remove_file(&tmp);
            return Err(e);
        }
    }
    Ok(())
}

fn dest_parent(path: &str) -> Option<String> {
    let at = path.rfind(['/', '\\'])?;
    if at == 0 {
        return None;
    }
    Some(String::from(&path[..at]))
}

fn emit_stdout(data: &Val, opts: &Options, pretty: bool, order: Option<&[String]>) -> i32 {
    let text = if pretty {
        let order = order.map(|o| o.to_vec()).unwrap_or_else(|| store::payload_order(data));
        let mut s = json::serialize_pretty_in_order(data, &order, 0);
        s.push('\n');
        Ok(s)
    } else {
        store::render_output_ordered(data, opts, order)
    };
    match text {
        Ok(text) => {
            sys::stdout_write(text.as_bytes());
            0
        }
        Err(e) => fail(&e, 1),
    }
}

pub(crate) fn fail(message: &str, code: i32) -> i32 {
    let mut line = String::from("mosql-file: ");
    line.push_str(message);
    line.push('\n');
    sys::stderr_write(line.as_bytes());
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn run_ok(args: &[&str]) -> i32 {
        let mut v = vec![String::from("mosql-file")];
        v.extend(args.iter().map(|s| String::from(*s)));
        run(v)
    }

    #[test]
    fn help_and_version_exit_zero() {
        assert_eq!(run_ok(&["--help"]), 0);
        assert_eq!(run_ok(&["--version"]), 0);
    }

    #[test]
    fn rejects_unknown_flags_and_commands() {
        assert_eq!(run_ok(&["data.ndjson", "find", "--nope"]), 2);
        assert_eq!(run_ok(&["data.ndjson", "frobnicate"]), 2);
        assert_eq!(run_ok(&["data.ndjson"]), 2);
    }

    #[test]
    fn write_flag_lands_results_in_the_destination() {
        let dir = std::env::temp_dir().join(alloc::format!("mosql-file-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.ndjson");
        std::fs::write(&src, "{\"a\":1}\n{\"a\":2}\n").unwrap();
        let out = dir.join("out.csv");

        let code = run_ok(&[
            &src.to_string_lossy(),
            "find",
            r#"{"a":{"$gte":1}}"#,
            "--write",
            &out.to_string_lossy(),
        ]);
        assert_eq!(code, 0);
        let text = std::fs::read_to_string(&out).unwrap();
        assert!(text.starts_with("a\n"), "got {:?}", text);
        assert_eq!(text.trim_end().lines().count(), 3, "header + 2 rows");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_rejects_extensionless_and_conflicting_out() {
        let dir = std::env::temp_dir().join(alloc::format!("mosql-file-write-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.ndjson");
        std::fs::write(&src, "{\"a\":1}\n").unwrap();
        let s = src.to_string_lossy().into_owned();

        // Both cases are rejected before anything is opened, so the paths do
        // not need to exist -- but they are built under `temp_dir` rather than
        // hardcoded, so the test asserts the same thing on Windows.
        let noext = dir.join("noext");
        let csv = dir.join("x.csv");
        assert_eq!(run_ok(&[&s, "find", "{}", "--write", &noext.to_string_lossy()]), 2);
        // `--write x.csv` with `--out ndjson` is a contradiction.
        assert_eq!(
            run_ok(&[&s, "find", "{}", "--out", "ndjson", "--write", &csv.to_string_lossy()]),
            2
        );
        // Neither refusal may leave a file behind.
        assert!(!noext.exists());
        assert!(!csv.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn schema_describes_a_file_and_refuses_stdin() {
        let dir = std::env::temp_dir().join(alloc::format!("mosql-file-schema-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.ndjson");
        std::fs::write(&src, "{\"a\":1}\n{\"a\":2}\n").unwrap();
        let s = src.to_string_lossy().into_owned();

        // Table by default: exit 0, and the pass happened (stdout is not
        // capturable in-process, so the assertions live in tests/spec.rs).
        assert_eq!(run_ok(&[&s, "schema"]), 0);
        // `--sample 0` is a mistake, not an instruction to read nothing.
        assert_eq!(run_ok(&[&s, "schema", "--sample", "0"]), 1);
        // stdin has no file to describe.
        assert_eq!(run_ok(&["-", "schema"]), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_db_collection_command_shape() {
        let args = vec![
            String::from("mosql-file"),
            String::from("--db"),
            String::from("./shop"),
            String::from("users"),
            String::from("find"),
            String::from("{age:30}"),
        ];
        let mut parsed = parse_args(&args).unwrap();
        let req = build_request(&mut parsed).unwrap();
        match req.target {
            Target::Db { dir, collection } => {
                assert_eq!(dir, "./shop");
                assert_eq!(collection, "users");
            }
            _ => panic!("expected db target"),
        }
        assert_eq!(req.op, "find");
        assert_eq!(req.query.to_json(), r#"{"age":30}"#);
    }

    #[test]
    fn parses_db_drop_shape() {
        let args = vec![
            String::from("mosql-file"),
            String::from("--db"),
            String::from("./shop"),
            String::from("drop"),
            String::from("users"),
        ];
        let mut parsed = parse_args(&args).unwrap();
        assert_eq!(parsed.command.as_deref(), Some("drop"));
        let req = build_request(&mut parsed).unwrap();
        assert_eq!(req.op, "drop");
        match req.target {
            Target::Db { dir, collection } => {
                assert_eq!(dir, "./shop");
                assert_eq!(collection, "users");
            }
            _ => panic!("expected db target"),
        }
    }

    #[test]
    fn find_accepts_positional_select() {
        let args = vec![
            String::from("mosql-file"),
            String::from("users.ndjson"),
            String::from("find"),
            String::from("{active:true}"),
            String::from("name,age"),
        ];
        let mut parsed = parse_args(&args).unwrap();
        let req = build_request(&mut parsed).unwrap();
        // Field order follows the CLI list, so an array is used.
        assert_eq!(req.opts.select.unwrap().to_json(), r#"["name","age"]"#);
    }

    #[test]
    fn delete_requires_allow_flag_via_cli() {
        let dir = std::env::temp_dir().join(alloc::format!("mosql-file-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.ndjson");
        std::fs::write(&path, "{\"_id\":\"1\"}\n").unwrap();
        let p = path.to_string_lossy().into_owned();

        assert_eq!(run_ok(&[&p, "delete", "{}"]), 1);
        assert_eq!(run_ok(&[&p, "delete", "{}", "--allow-delete-all"]), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--paginate` / `--paginate-max` validation. parse_args only — `serve`
    /// itself owns the process, so the flags are never dispatched here.
    #[test]
    fn parses_paginate_flags() {
        let mk = |rest: &[&str]| {
            let mut v = vec![String::from("mosql-file"), String::from("serve")];
            v.extend(rest.iter().map(|s| String::from(*s)));
            v
        };

        let p = parse_args(&mk(&["--paginate", "10", "--paginate-max", "50"])).unwrap();
        assert_eq!(p.paginate, Some(10));
        assert_eq!(p.paginate_max, Some(50));

        let p = parse_args(&mk(&["--paginate", "25"])).unwrap();
        assert_eq!(p.paginate, Some(25));
        assert_eq!(p.paginate_max, None);

        // max without a default would never apply.
        assert!(parse_args(&mk(&["--paginate-max", "50"])).is_err());
        // Non-positive / non-integer page sizes are refused.
        assert!(parse_args(&mk(&["--paginate", "0"])).is_err());
        assert!(parse_args(&mk(&["--paginate", "-3"])).is_err());
        assert!(parse_args(&mk(&["--paginate", "ten"])).is_err());
        // Values are required.
        assert!(parse_args(&mk(&["--paginate"])).is_err());
    }
}
