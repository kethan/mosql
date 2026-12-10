// CLI — faithful port of mosql-file/src/cli.rs (arg parsing, dispatch, emit).

import type { Val } from "./json.ts";
import { Obj, isObj, parse as jsonParse, loadArg, serializePrettyInOrder, serializeInOrder } from "./json.ts";
import type { Format, Table } from "./codec.ts";
import { formatFromName, extension, formatFromExtension, encode } from "./codec.ts";
import * as sys from "./sys.ts";
import * as fs from "node:fs";
import type { Options, Request, Target } from "./store.ts";
import { defaultOptions, newRequest, executeFull, renderOutputOrdered, payloadOrder } from "./store.ts";

export const HELP = `mosql-file — MongoDB-compatible queries over flat files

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
commas) and \`@file.json\` to read the payload from a file.
`;

/// `--select`/positional projection: JSON (`{"a":1}`, `["a"]`) or `a,b`.
function parseSelectArg(text: string): Val {
  const trimmed = text.trim();
  if (trimmed.startsWith("{") || trimmed.startsWith("[") || trimmed.startsWith("@")) {
    return loadArg(trimmed);
  }
  // An array keeps the order the fields were listed in (BTreeMap would sort).
  const items: Val[] = [];
  for (const part of trimmed.split(",")) {
    const name = part.trim();
    if (name === "") continue;
    if (name.startsWith("-")) items.push(`-${name.slice(1).trim()}`);
    else items.push((name.startsWith("+") ? name.slice(1) : name).trim());
  }
  return items;
}

function parseFormat(name: string): Format {
  const f = formatFromName(name);
  if (f === null) throw new Error(`unknown format '${name}' (expected ndjson|json|csv|tsv|txt)`);
  return f;
}

function parseI64(flagName: string, value: string): number {
  const t = value.trim();
  if (!/^-?\d+$/.test(t)) throw new Error(`${flagName} expects an integer, got '${value}'`);
  return parseInt(t, 10);
}

/// Commands accepted in the command slot.
const COMMANDS = [
  "find",
  "find-one",
  "count",
  "distinct",
  "insert",
  "insert-one",
  "insert-many",
  "update",
  "update-one",
  "delete",
  "delete-one",
  "aggregate",
  "collections",
  "schema",
  "serve",
];

function isCommand(name: string): boolean {
  return COMMANDS.includes(name) || name === "drop";
}

interface Parsed {
  target: Target | null;
  command: string | null;
  positionals: string[];
  opts: Options;
  pretty: boolean;
  stdio: boolean;
  addr: string | null;
  staticDir: string | null;
  paginate: number | null;
  paginateMax: number | null;
  help: boolean;
  version: boolean;
}

function newParsed(): Parsed {
  return {
    target: null,
    command: null,
    positionals: [],
    opts: defaultOptions(),
    pretty: false,
    stdio: false,
    addr: null,
    staticDir: null,
    paginate: null,
    paginateMax: null,
    help: false,
    version: false,
  };
}

function setTarget(parsed: Parsed, target: Target): void {
  if (parsed.target !== null) {
    throw new Error("specify either --db <dir> <collection> or a single file, not both");
  }
  parsed.target = target;
}

function parseArgs(args: string[]): Parsed {
  const parsed = newParsed();
  let i = 1; // skip argv[0]
  let dbDir: string | null = null;
  const tv = (flag: string): string => {
    if (i + 1 >= args.length) throw new Error(`${flag} requires a value`);
    i += 1;
    return args[i];
  };
  while (i < args.length) {
    const arg = args[i];
    switch (arg) {
      case "--stdio":
        parsed.stdio = true;
        break;
      case "--addr":
        parsed.addr = tv("--addr");
        break;
      case "--static":
        parsed.staticDir = tv("--static");
        break;
      case "--paginate": {
        const v = tv("--paginate");
        const n = parseI64("--paginate", v);
        if (n < 1) throw new Error("--paginate expects a positive integer");
        parsed.paginate = n;
        break;
      }
      case "--paginate-max": {
        const v = tv("--paginate-max");
        const n = parseI64("--paginate-max", v);
        if (n < 1) throw new Error("--paginate-max expects a positive integer");
        parsed.paginateMax = n;
        break;
      }
      case "--help":
      case "-h":
        parsed.help = true;
        break;
      case "--version":
      case "-V":
        parsed.version = true;
        break;
      case "--db":
        dbDir = tv("--db");
        break;
      case "--collection":
      case "-c": {
        const name = tv("--collection");
        if (dbDir === null) throw new Error("--collection requires --db <dir> before it");
        setTarget(parsed, { kind: "db", dir: dbDir, collection: name });
        dbDir = null;
        break;
      }
      case "--select":
      case "--projection": {
        const v = tv("--select");
        parsed.opts.select = parseSelectArg(v);
        break;
      }
      case "--sort": {
        const v = tv("--sort");
        parsed.opts.sort = loadArg(v);
        break;
      }
      case "--skip": {
        const v = tv("--skip");
        parsed.opts.skip = parseI64("--skip", v);
        break;
      }
      case "--limit": {
        const v = tv("--limit");
        parsed.opts.limit = parseI64("--limit", v);
        break;
      }
      case "--distinct":
        parsed.opts.distinct = true;
        break;
      case "--upsert":
        parsed.opts.upsert = true;
        break;
      case "--allow-delete-all":
        parsed.opts.allowDeleteAll = true;
        break;
      case "--returning": {
        // Bare `--returning` means the whole document.
        let v: string;
        const next = i + 1 < args.length ? args[i + 1] : null;
        if (next !== null && !next.startsWith("-")) {
          i += 1;
          v = next;
        } else {
          v = "*";
        }
        parsed.opts.returning = v === "*" ? "*" : parseSelectArg(v);
        break;
      }
      case "--in": {
        const v = tv("--in");
        parsed.opts.inFormat = parseFormat(v);
        break;
      }
      case "--out": {
        const v = tv("--out");
        parsed.opts.outFormat = parseFormat(v);
        break;
      }
      case "--format": {
        const v = tv("--format");
        parsed.opts.createFormat = parseFormat(v);
        break;
      }
      case "-d":
      case "--delim":
      case "--delimiter": {
        const v = tv("-d");
        if (v.length === 0) throw new Error("-d requires a delimiter character");
        parsed.opts.delimiter = Array.from(v)[0];
        break;
      }
      case "--no-header":
        parsed.opts.noHeader = true;
        break;
      case "--raw":
        parsed.opts.raw = true;
        break;
      case "--auto-id":
        parsed.opts.autoId = true;
        break;
      case "--no-id":
        parsed.opts.noId = true;
        break;
      case "--dry-run":
        parsed.opts.dryRun = true;
        break;
      case "--sample": {
        const v = tv("--sample");
        parsed.opts.sample = parseI64("--sample", v);
        break;
      }
      case "--write": {
        const v = tv("--write");
        parsed.opts.writeTo = v;
        break;
      }
      case "--pretty":
        parsed.pretty = true;
        break;
      default:
        if (arg.startsWith("--") && arg.length > 2) {
          throw new Error(`unknown flag '${arg}' (try --help)`);
        }
        if (arg.startsWith("-") && arg.length > 1 && arg !== "-") {
          throw new Error(`unknown flag '${arg}' (try --help)`);
        }
        if (parsed.command === null && !isCommand(arg) && parsed.target === null && dbDir === null) {
          setTarget(parsed, { kind: "file", path: arg });
        } else if (parsed.command === null) {
          parsed.command = arg;
        } else {
          parsed.positionals.push(arg);
        }
    }
    i += 1;
  }

  // `--db <dir> <collection> <command>` — the collection immediately follows
  // the command slot when no `--collection` flag was used. Database-level
  // commands (`collections`, `drop <name>`) are recognised first.
  if (dbDir !== null) {
    if (parsed.target === null) {
      const cmd = parsed.command;
      parsed.command = null;
      if (cmd === "collections") {
        parsed.target = { kind: "db", dir: dbDir, collection: "" };
        parsed.command = cmd;
      } else if (cmd === "drop") {
        if (parsed.positionals.length === 0) {
          throw new Error(
            "drop requires a collection name: mosql-file --db <dir> drop <collection>"
          );
        }
        const name = parsed.positionals.shift() as string;
        parsed.target = { kind: "db", dir: dbDir, collection: name };
        parsed.command = cmd;
      } else if (cmd !== null) {
        const command = parsed.positionals.length > 0 ? (parsed.positionals.shift() as string) : null;
        parsed.target = { kind: "db", dir: dbDir, collection: cmd };
        parsed.command = command;
      } else {
        throw new Error(
          "--db requires a collection name: mosql-file --db <dir> <collection> <command>"
        );
      }
    }
  }

  // `--paginate-max` without a default would silently never apply.
  if (parsed.paginateMax !== null && parsed.paginate === null) {
    throw new Error("--paginate-max requires --paginate <n>");
  }

  return parsed;
}

/// Turn parsed argv into a Request, applying command-specific rules.
function buildRequest(parsed: Parsed): Request {
  const target = parsed.target;
  if (target === null) {
    throw new Error("missing target: pass a file, `-` for stdin, or --db <dir> <collection>");
  }
  const command = parsed.command;
  if (command === null) throw new Error("missing command (find, insert, update, …)");
  const req = newRequest(target, command);
  req.opts = parsed.opts;

  const pos = parsed.positionals.slice();

  switch (command) {
    case "find":
    case "find-one": {
      if (pos.length > 0) req.query = loadArg(pos[0]);
      if (pos.length > 1) req.opts.select = parseSelectArg(pos[1]);
      break;
    }
    case "count": {
      if (pos.length > 0) req.query = loadArg(pos[0]);
      break;
    }
    case "distinct": {
      if (pos.length === 0) throw new Error("distinct requires a field name");
      req.field = pos[0];
      if (pos.length > 1) req.query = loadArg(pos[1]);
      break;
    }
    case "insert":
    case "insert-one":
    case "insert-many": {
      if (pos.length === 0) throw new Error("insert requires a document or an array of documents");
      req.doc = loadArg(pos[0]);
      break;
    }
    case "update":
    case "update-one": {
      if (pos.length < 2) throw new Error("update requires <query> <update>");
      req.query = loadArg(pos[0]);
      req.update = loadArg(pos[1]);
      break;
    }
    case "delete":
    case "delete-one": {
      req.query = pos.length > 0 ? loadArg(pos[0]) : loadArg("{}");
      break;
    }
    case "aggregate": {
      if (pos.length === 0) throw new Error("aggregate requires a pipeline array");
      req.pipeline = loadArg(pos[0]);
      break;
    }
    case "schema": {
      if (target.kind === "db" && target.collection === "") {
        throw new Error(`'schema' needs a collection in '${target.dir}'`);
      }
      break;
    }
    case "collections": {
      if (target.kind === "file") {
        throw new Error(`'collections' requires --db <directory> (got '${target.path}')`);
      }
      break;
    }
    case "drop": {
      if (target.kind === "file") {
        throw new Error(`'drop' requires --db <directory> (got '${target.path}')`);
      }
      break;
    }
    default:
      throw new Error(`unknown command '${command}' (try --help)`);
  }

  const consumed =
    command === "find" || command === "find-one" || command === "distinct"
      ? 2
      : command === "update" || command === "update-one"
        ? 2
        : command === "count" ||
            command === "delete" ||
            command === "delete-one" ||
            command === "insert" ||
            command === "insert-one" ||
            command === "insert-many" ||
            command === "aggregate"
          ? 1
          : 0;
  if (pos.length > consumed) {
    throw new Error(`unexpected extra argument for '${command}'`);
  }
  return req;
}

/// Entry point shared by the real `main`. Always exits.
export function runAndExit(args: string[]): never {
  sys.enableUtf8Console();
  const code = run(args);
  sys.restoreUtf8Console();
  return sys.exit(code);
}

/// Run the CLI once; returns the process exit code.
export function run(args: string[]): number {
  let parsed: Parsed;
  try {
    parsed = parseArgs(args);
  } catch (e) {
    return fail((e as Error).message, 2);
  }
  if (parsed.help || args.length <= 1) {
    sys.stdoutWrite(HELP);
    return parsed.help ? 0 : 2;
  }
  if (parsed.version) {
    sys.stdoutWrite(`mosql-file ${VERSION}\n`);
    return 0;
  }
  if (parsed.stdio) {
    // TODO(port): stdio JSON-RPC loop.
    return fail("--stdio is not implemented yet", 1);
  }
  if (parsed.command === "serve") {
    // TODO(port): in-process HTTP server.
    return fail("serve is not implemented yet", 1);
  }

  let req: Request;
  try {
    req = buildRequest(parsed);
  } catch (e) {
    return fail((e as Error).message, 2);
  }

  try {
    const outcome = executeFull(req);
    if (outcome.schema !== null) {
      const wantsJson =
        req.opts.outFormat === "json" || req.opts.outFormat === "ndjson" || req.opts.writeTo !== null;
      if (wantsJson) return emit(outcome.data, req.opts, parsed.pretty, null);
      sys.stdoutWrite(outcome.schema.toText());
      return 0;
    }
    if (req.opts.dryRun) {
      let payload = outcome.data;
      if (isObj(payload)) payload.insert("dryRun", true);
      return emit(payload, req.opts, parsed.pretty, outcome.order);
    }
    return emit(outcome.data, req.opts, parsed.pretty, outcome.order);
  } catch (e) {
    return fail((e as Error).message, 1);
  }
}

const VERSION = "0.6.0";

function emit(data: Val, opts: Options, pretty: boolean, order: string[] | null): number {
  const dest = opts.writeTo;
  if (dest === null) return emitStdout(data, opts, pretty, order);
  // `--write` takes its format from the destination's extension.
  const ext = extension(dest);
  const format = formatFromExtension(ext);
  if (format === null) return fail(`--write needs a known extension, got '.${ext}'`, 2);
  if (opts.outFormat !== null && opts.outFormat !== format) {
    return fail(
      `--write '${dest}' is ${format} but --out says ${opts.outFormat}: drop one of them`,
      2
    );
  }
  // Re-render with the destination's own format.
  const emitOpts: Options = { ...opts, outFormat: format };
  let text: string;
  try {
    text = renderOutputOrdered(data, emitOpts, order);
  } catch (e) {
    return fail((e as Error).message, 1);
  }
  try {
    writeDest(dest, text);
    return 0;
  } catch (e) {
    return fail((e as Error).message, 1);
  }
}

/// Land `text` at `dest` atomically, creating parent directories as needed.
function writeDest(dest: string, text: string): void {
  const parent = destParent(dest);
  if (parent !== null) sys.createDirAll(parent);
  const tmp = dest + ".tmp." + sys.pid();
  try {
    fs.writeFileSync(tmp, text);
    try {
      fs.renameSync(tmp, dest);
    } catch {
      try {
        fs.unlinkSync(dest);
      } catch {
        /* target may not exist */
      }
      fs.renameSync(tmp, dest);
    }
  } catch (e) {
    try {
      fs.unlinkSync(tmp);
    } catch {
      /* best effort */
    }
    throw e;
  }
}

function destParent(path: string): string | null {
  const at = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  if (at <= 0) return null;
  return path.slice(0, at);
}

function emitStdout(data: Val, opts: Options, pretty: boolean, order: string[] | null): number {
  try {
    let text: string;
    if (pretty) {
      const base = order ? order.slice() : payloadOrder(data);
      text = serializePrettyInOrder(data, base, 0) + "\n";
    } else {
      text = renderOutputOrdered(data, opts, order);
    }
    sys.stdoutWrite(text);
    return 0;
  } catch (e) {
    return fail((e as Error).message, 1);
  }
}

function fail(message: string, code: number): number {
  sys.stderrWrite(`mosql-file: ${message}\n`);
  return code;
}
