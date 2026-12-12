// End-to-end port of mosql-file/tests/spec.rs — the behaviour oracle for the
// TypeScript drop-in. Run with: scriptc run tests/spec.ts

import * as fs from "node:fs";
import * as path from "node:path";
import { spawnSync } from "node:child_process";

import type { Val } from "../src/json.ts";
import { parse as jsonParse, serialize as jsonSerialize, Obj, isObj } from "../src/json.ts";
import type { Format, ReadOpts } from "../src/codec.ts";
import {
  decode,
  encode,
  loadFile,
  coerceCell,
  defaultReadOpts,
  defaultWriteOpts,
  saveAtomic,
  formatFromExtension,
} from "../src/codec.ts";
import { matches } from "../src/engine.ts";
import type { Options, Request, Target } from "../src/store.ts";
import {
  defaultOptions,
  newRequest,
  execute,
  executeFull,
  renderOutputOrdered,
} from "../src/store.ts";

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

let passed = 0;
let failed = 0;
const failures: string[] = [];

function test(name: string, fn: () => void): void {
  try {
    fn();
    passed += 1;
    console.log(`ok - ${name}`);
  } catch (e) {
    failed += 1;
    const msg = e instanceof Error ? e.message : String(e);
    failures.push(`${name}: ${msg}`);
    console.log(`FAIL - ${name}: ${msg}`);
  }
}

function assert(cond: boolean, msg: string): void {
  if (!cond) throw new Error(msg);
}

function assertEq<T>(got: T, want: T, msg: string): void {
  const g = JSON.stringify(got);
  const w = JSON.stringify(want);
  if (g !== w) throw new Error(`${msg}\n  got:  ${g}\n  want: ${w}`);
}

function parse(text: string): Val {
  return jsonParse(text);
}

function tempDir(tag: string): string {
  const dir = path.join("/tmp", `mosql-file-spec-${tag}-${process.pid}`);
  try {
    fs.rmSync(dir, { recursive: true, force: true });
  } catch {
    /* fresh dir */
  }
  fs.mkdirSync(dir, { recursive: true });
  return dir;
}

function writeFile(p: string, data: string | Buffer): void {
  fs.writeFileSync(p, data);
}

function dbRequest(dir: string, collection: string, op: string): Request {
  return newRequest({ kind: "db", dir, collection }, op);
}

function fileRequest(p: string, op: string): Request {
  return newRequest({ kind: "file", path: p }, op);
}

function execErr(req: Request): string {
  try {
    execute(req);
    return "";
  } catch (e) {
    return e instanceof Error ? e.message : String(e);
  }
}

function asArr(v: Val): Val[] {
  if (!Array.isArray(v)) throw new Error(`expected array, got ${jsonSerialize(v)}`);
  return v;
}

function asObj(v: Val): Obj {
  if (!isObj(v)) throw new Error(`expected object, got ${jsonSerialize(v)}`);
  return v;
}

function num(v: Val | undefined): number {
  return typeof v === "number" ? v : NaN;
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

function csv_quoted_commas_and_header_auto_expansion(): void {
  const dir = tempDir("csv");
  const p = path.join(dir, "people.csv");
  writeFile(p, 'name,note\n"Doe, John",greets\nAnn,plain\n');

  const find = fileRequest(p, "find");
  find.query = parse('{"name":"Doe, John"}');
  assertEq(asArr(execute(find)).length, 1, "quoted comma stays in one cell");

  const update = fileRequest(p, "update");
  update.query = parse('{"name":"Ann"}');
  update.update = parse('{"$set":{"city":"Chennai"}}');
  execute(update);
  const written = fs.readFileSync(p, "utf8");
  const lines = written.split("\n");
  assertEq(lines[0], "name,note,city", "header gained the new column");
  assertEq(lines[2], "Ann,plain,Chennai", "row gained the value");

  const find2 = fileRequest(p, "find");
  find2.query = parse('{"name":"Ann"}');
  find2.opts.outFormat = "json";
  const outcome = executeFull(find2);
  assertEq(outcome.order, ["name", "note", "city"], "file column order travels");
  const rendered = renderOutputOrdered(outcome.data, find2.opts, outcome.order);
  assertEq(
    rendered.trim(),
    '[{"name":"Ann","note":"plain","city":"Chennai"}]',
    "output keeps file column order"
  );

  find2.opts.outFormat = "csv";
  const renderedCsv = renderOutputOrdered(outcome.data, find2.opts, outcome.order);
  assertEq(renderedCsv, "name,note,city\nAnn,plain,Chennai\n", "--out csv follows the order");
}

function limit_and_skip_return_the_same_rows_with_early_stop(): void {
  const dir = tempDir("earlystop");
  const p = path.join(dir, "rows.csv");
  let body = "id,v\n";
  for (let i = 0; i < 30; i++) body += `${i},${i * 2}\n`;
  writeFile(p, body);

  const run = (op: string, query: string, limit: number | null, skip: number | null): Val => {
    const req = fileRequest(p, op);
    req.query = parse(query);
    req.opts.limit = limit;
    req.opts.skip = skip;
    return execute(req);
  };

  for (let skip = 0; skip < 5; skip++) {
    for (let limit = 0; limit < 5; limit++) {
      const got = run("find", "{}", limit, skip);
      const ids = asArr(got).map((d) => num(asObj(d).get("id")));
      const want: number[] = [];
      for (let i = skip; i < skip + limit; i++) want.push(i);
      assertEq(ids, want, `skip=${skip} limit=${limit}`);

      const one = run("find-one", '{"id":7}', null, null);
      assertEq(num(asObj(one).get("v")), 14, "find-one unique id");
    }
  }

  const page = run("find", '{"v":{"$lt":10}}', 3, null);
  assertEq(asArr(page).map((d) => num(asObj(d).get("id"))), [0, 1, 2], "filter+limit counts matches");

  const limited = run("count", '{"v":{"$lt":10}}', 3, null);
  assertEq(limited, 3, "count --limit 3 over five matches");
  const unlim = run("count", '{"v":{"$lt":10}}', null, null);
  assertEq(unlim, 5, "count without a limit sees all five");

  const many = run("find", '{"v":{"$gt":0}}', 3, 2);
  assertEq(
    asArr(many).map((d) => num(asObj(d).get("id"))),
    [3, 4, 5],
    "skip counts matches, not file rows"
  );
}

function no_header_queries_use_dollar_fields(): void {
  const dir = tempDir("noheader");
  const p = path.join(dir, "rows.csv");
  writeFile(p, "Ann,42\nBob,7\n");
  const find = fileRequest(p, "find");
  find.opts.noHeader = true;
  find.query = parse('{"$2":{"$lt":10}}');
  const arr = asArr(execute(find));
  assertEq(arr.length, 1, "one row below 10");
  assertEq(asObj(arr[0]).get("$1"), "Bob", "positional field");
}

function empty_delete_is_rejected_unless_allowed(): void {
  const dir = tempDir("guard");
  const insert = dbRequest(dir, "t", "insert");
  insert.docs = parse('[{"a":1},{"a":2}]');
  execute(insert);

  const del = dbRequest(dir, "t", "delete");
  del.query = Obj.new();
  const err = execErr(del);
  assert(err.includes("refusing to delete with an empty query"), `guard error, got: ${err}`);

  del.opts.allowDeleteAll = true;
  const out = asObj(execute(del));
  assertEq(out.get("deletedCount"), 2, "allowed delete removes both");
}

function upsert_returning_and_distinct(): void {
  const dir = tempDir("upsert");
  const update = dbRequest(dir, "players", "update");
  update.query = parse('{"player":"ann"}');
  update.update = parse('{"$set":{"best":9},"$inc":{"runs":2}}');
  update.opts.upsert = true;
  update.opts.returning = parse('["player","best","runs"]');
  const out = asObj(execute(update));
  assertEq(out.get("upsertedCount"), 1, "upserted");
  const docs = asArr(out.get("documents") as Val);
  assertEq(docs.length, 1, "returning has the doc");
  const doc = asObj(docs[0]);
  assertEq(doc.get("player"), "ann", "query prefix applied");
  assertEq(doc.get("best"), 9, "$set applied");
  assertEq(doc.get("runs"), 2, "$inc applied from absent");

  const insert = dbRequest(dir, "players", "insert");
  insert.docs = parse('[{"player":"bob","team":"red"},{"player":"cara","team":"red"}]');
  execute(insert);

  const distinct = dbRequest(dir, "players", "distinct");
  distinct.field = "team";
  assertEq(jsonSerialize(execute(distinct)), '["red"]', "distinct values");
}

function multi_stage_aggregation(): void {
  const dir = tempDir("agg");
  const p = path.join(dir, "sales.ndjson");
  writeFile(
    p,
    '{"region":"east","amount":10,"year":2024}\n{"region":"east","amount":25,"year":2024}\n{"region":"west","amount":40,"year":2024}\n{"region":"east","amount":99,"year":2023}\n'
  );
  const agg = fileRequest(p, "aggregate");
  agg.pipeline = parse(
    '[{"$match":{"year":2024}},{"$group":{"_id":"$region","total":{"$sum":"$amount"},"n":{"$sum":1}}},{"$sort":{"total":-1}},{"$limit":1}]'
  );
  const rows = asArr(execute(agg));
  assertEq(rows.length, 1, "one group survives sort+limit");
  const row = asObj(rows[0]);
  assertEq(row.get("_id"), "west", "west totals more");
  assertEq(row.get("total"), 40, "sum");
  assertEq(row.get("n"), 1, "count via $sum:1");
}

function database_directory_mode_lists_creates_and_drops(): void {
  const dir = tempDir("db");
  const insert = dbRequest(dir, "users", "insert");
  insert.doc = parse('{"name":"Ann"}');
  execute(insert);
  assert(fs.existsSync(path.join(dir, "users.ndjson")), "auto-creates <collection>.ndjson");

  const insert2 = dbRequest(dir, "orders", "insert");
  insert2.doc = parse('{"total":5}');
  insert2.opts.createFormat = "json";
  execute(insert2);
  assert(fs.existsSync(path.join(dir, "orders.json")), "create format honoured");

  const listed = execute(dbRequest(dir, "", "collections"));
  assertEq(jsonSerialize(listed), '["orders","users"]', "collections listed sorted");

  const dropped = execute(dbRequest(dir, "users", "drop"));
  assertEq(jsonSerialize(dropped), '{"dropped":true}', "drop result");
  assert(!fs.existsSync(path.join(dir, "users.ndjson")), "file gone");
}

function binary_cli_contract_when_built(): void {
  const bin = path.resolve("mosql-file");
  if (!fs.existsSync(bin)) {
    console.log("skip - binary not built");
    return;
  }
  const dir = tempDir("bin");
  const db = path.join(dir, "shop");
  const run = (args: string[]): { status: number; stdout: string; stderr: string } => {
    const r = spawnSync(bin, args, { encoding: "utf8" });
    return { status: r.status ?? -1, stdout: r.stdout ?? "", stderr: r.stderr ?? "" };
  };

  const ok = run(["--db", db, "users", "insert", '{"name":"Ann","age":30}']);
  assertEq(ok.status, 0, `insert exit: ${ok.stderr}`);

  const listed = run(["--db", db, "collections"]);
  assertEq(listed.stdout.trim(), '["users"]', "collections via CLI");

  const refused = run(["--db", db, "users", "delete", "{}"]);
  assert(refused.status !== 0, "empty delete must exit non-zero");

  const allowed = run(["--db", db, "users", "delete", "{}", "--allow-delete-all"]);
  assertEq(allowed.status, 0, "allowed delete exits zero");

  const logs = path.join(dir, "logs.ndjson");
  writeFile(
    logs,
    '{"level":"info","ms":3}\n{"level":"warn","ms":11}\n{"level":"info","ms":7}\n'
  );
  const table = run([logs, "schema"]);
  assertEq(table.status, 0, `schema exit: ${table.stderr}`);
  assert(table.stdout.includes("3 rows"), `row count missing: ${table.stdout}`);
  assert(table.stdout.includes("level"), `field missing: ${table.stdout}`);
  assert(table.stdout.includes("always"), `presence column missing: ${table.stdout}`);
  assert(table.stdout.includes("3 … 11"), `numeric range wrong: ${table.stdout}`);
  assert(
    table.stdout.includes('"info" | "warn"'),
    `distinct values wrong: ${table.stdout}`
  );

  const asJson = run([logs, "schema", "--out", "json"]);
  assertEq(asJson.status, 0, "schema --out json exit");
  const v = asObj(parse(asJson.stdout.trim()));
  assertEq(v.get("rows"), 3, "rows count");
  assertEq(v.get("sampled"), false, "not sampled");
}

function codecs_roundtrip_all_formats(): void {
  const rows = [parse('{"a":1,"b":"x"}'), parse('{"a":2,"b":"y,z"}')];
  let table = { docs: rows, header: null, format: "csv" as Format };
  const encoded = encode(table, defaultWriteOpts());
  const decoded = decode(encoded, "csv", defaultReadOpts());
  assertEq(decoded.docs.length, 2, "csv roundtrip rows");
  assertEq(asObj(decoded.docs[1]).get("b"), "y,z", "quoted comma survives");

  table = { docs: decoded.docs, header: null, format: "ndjson" };
  const enc2 = encode(table, defaultWriteOpts());
  const dec2 = decode(enc2, "ndjson", defaultReadOpts());
  assertEq(dec2.docs.length, 2, "ndjson roundtrip");

  table = { docs: dec2.docs, header: null, format: "json" };
  const enc3 = encode(table, defaultWriteOpts());
  assert(enc3.startsWith("[\n"), "json encode is pretty array");
  const dec3 = decode(enc3, "json", defaultReadOpts());
  assertEq(dec3.docs.length, 2, "json roundtrip");
}

function dry_run_never_touches_disk(): void {
  const dir = tempDir("dry");
  const p = path.join(dir, "d.ndjson");
  writeFile(p, '{"_id":"1","v":1}\n');
  const before = fs.readFileSync(p, "utf8");
  const del = fileRequest(p, "delete");
  del.query = parse('{"_id":"1"}');
  del.opts.dryRun = true;
  const out = asObj(execute(del));
  assertEq(out.get("deletedCount"), 1, "dry run reports the deletion");
  assertEq(fs.readFileSync(p, "utf8"), before, "file untouched");
}

function regex_operator_and_expr_field_compare(): void {
  const docs = [parse('{"name":"Ann","spent":120,"budget":100}')];
  const query = parse(
    '{"$and":[{"name":{"$regex":"^an","$options":"i"}},{"$expr":{"$gt":["$spent","$budget"]}}]}'
  );
  const matched = docs.filter((d) => {
    const r = matches(d, query);
    if (!r.ok) throw new Error(r.err);
    return r.val;
  });
  assertEq(matched.length, 1, "regex + $expr both match");
}

const NAMED_FORMATS: Array<[string, Format]> = [
  ["ndjson", "ndjson"],
  ["jsonl", "ndjson"],
  ["json", "json"],
  ["csv", "csv"],
  ["tsv", "tsv"],
];

const ALL_FORMATS: Array<[string, Format]> = [...NAMED_FORMATS, ["txt", "txt"]];

function seed(): Val[] {
  return [
    parse('{"name":"Ann","city":"Paris","age":30}'),
    parse('{"name":"Bob","city":"London","age":15}'),
    parse('{"name":"Cleo","city":"Paris","age":41}'),
  ];
}

function every_format_can_be_written_and_read_back(): void {
  for (const [ext, fmt] of NAMED_FORMATS) {
    const dir = tempDir(`matrix-roundtrip-${ext}`);
    const p = path.join(dir, `people.${ext}`);
    const table = { docs: seed(), header: null, format: fmt };
    writeFile(p, encode(table, defaultWriteOpts()));
    const back = loadFile(p, defaultReadOpts());
    assertEq(back.docs.length, 3, `${ext} lost rows on round-trip`);
    assertEq(asObj(back.docs[0]).get("name"), "Ann", `${ext} lost a field value`);
  }
}

function every_format_answers_the_same_filter(): void {
  for (const [ext, fmt] of NAMED_FORMATS) {
    const dir = tempDir(`matrix-filter-${ext}`);
    const p = path.join(dir, `people.${ext}`);
    writeFile(p, encode({ docs: seed(), header: null, format: fmt }, defaultWriteOpts()));
    const req = fileRequest(p, "find");
    req.query = parse('{"city":"Paris"}');
    assertEq(
      asArr(execute(req)).length,
      2,
      `${ext}: city filter selected the wrong rows`
    );
  }
}

function every_format_compares_numbers_not_strings(): void {
  for (const [ext, fmt] of NAMED_FORMATS) {
    const dir = tempDir(`matrix-numeric-${ext}`);
    const p = path.join(dir, `people.${ext}`);
    writeFile(p, encode({ docs: seed(), header: null, format: fmt }, defaultWriteOpts()));
    const req = fileRequest(p, "find");
    req.query = parse('{"age":{"$gt":9}}');
    assertEq(
      asArr(execute(req)).length,
      3,
      `${ext}: $gt compared text, not numbers`
    );
  }
}

function auto_id_is_injected_only_for_document_formats(): void {
  const cases: Array<[string, string, Format, string, boolean]> = [
    ["a", '[{"name":"Ann"}]', "ndjson", '{"name":"Ann"}', true],
    ["b", '[{"name":"Ann"}]', "json", '{"name":"Ann"}', true],
    ["c", "", "csv", '{"$1":"Ann"}', false],
    ["d", "", "tsv", '{"$1":"Ann"}', false],
    ["e", "", "txt", '{"$1":"Ann"}', false],
  ];
  for (const [tag, body, format, docText, expectId] of cases) {
    const dir = tempDir(`auto-id-${tag}`);
    const p = path.join(dir, `t.${format}`);
    writeFile(p, body);
    const insert = fileRequest(p, "insert");
    insert.doc = parse(docText);
    insert.opts.returning = "*";
    const out = asObj(execute(insert));
    const docs = asArr(out.get("documents") as Val);
    const doc = asObj(docs[0]);
    const hasId = doc.contains("_id");
    assertEq(hasId, expectId, `${format} injected _id = ${hasId}`);
  }
}

function txt_survives_a_mutate_and_persist_cycle(): void {
  const dir = tempDir("txt-mutate");
  const p = path.join(dir, "notes.txt");
  writeFile(p, "alice 30 admin\nbob 41 ops\n");

  const find = fileRequest(p, "find");
  find.query = parse('{"$2":{"$gte":40}}');
  const rows = asArr(execute(find));
  assertEq(rows.length, 1, "one row >= 40");
  assertEq(asObj(rows[0]).get("$1"), "bob", "the second row");

  const del = fileRequest(p, "delete");
  del.query = parse('{"$1":"alice"}');
  execute(del);
  assertEq(
    fs.readFileSync(p, "utf8"),
    "bob 41 ops\n",
    "txt rewrite keeps the surviving line byte-identical"
  );

  const find2 = fileRequest(p, "find");
  find2.query = parse("{}");
  assertEq(asArr(execute(find2)).length, 1, "still one row");
}

function txt_update_of_a_cell_is_persisted(): void {
  const dir = tempDir("txt-set");
  const p = path.join(dir, "log.txt");
  writeFile(
    p,
    "2026-12-05 ERROR 503 /api/checkout\n2026-12-05 INFO 200 /api/health\n"
  );
  const update = fileRequest(p, "update");
  update.query = parse('{"$2":"ERROR"}');
  update.update = parse('{"$set":{"$2":"ACK"}}');
  execute(update);
  assertEq(
    fs.readFileSync(p, "utf8"),
    "2026-12-05 ACK 503 /api/checkout\n2026-12-05 INFO 200 /api/health\n",
    "the $set reached the file"
  );
}

function txt_positional_columns_work_in_aggregation(): void {
  const dir = tempDir("txt-agg");
  const p = path.join(dir, "log.txt");
  writeFile(
    p,
    "2026-12-05 ERROR 503 /api/checkout\n2026-12-05 ERROR 500 /api/orders\n2026-12-05 INFO 200 /api/health\n"
  );
  const agg = fileRequest(p, "aggregate");
  agg.pipeline = parse('[{"$group":{"_id":"$$3","count":{"$count":1}}},{"$sort":{"_id":1}}]');
  const arr = asArr(execute(agg));
  assertEq(arr.length, 3, "$$ addresses a positional column");
  assertEq(
    arr.map((r) => num(asObj(r).get("_id"))),
    [200, 500, 503],
    "grouped by status, ascending"
  );

  const agg2 = fileRequest(p, "aggregate");
  agg2.pipeline = parse('[{"$group":{"_id":"$$1","rows":{"$count":1}}}]');
  const arr2 = asArr(execute(agg2));
  assertEq(arr2.length, 1, "single date group");
  assertEq(num(asObj(arr2[0]).get("rows")), 3, "three rows");
}

function txt_write_rejects_named_fields_instead_of_blanking_the_file(): void {
  const dir = tempDir("txt-guard");
  const p = path.join(dir, "people.txt");
  writeFile(p, "alice 30\n");
  const insert = fileRequest(p, "insert");
  insert.doc = parse('{"name":"bob","age":41}');
  const err = execErr(insert);
  assert(
    err.includes("positional") || err.includes("named fields"),
    `the error must explain why, got: ${err}`
  );
  assertEq(
    fs.readFileSync(p, "utf8"),
    "alice 30\n",
    "a rejected write must leave the file as it was"
  );
}

function txt_round_trips_positionally(): void {
  const body = "alice 30 admin\nbob 41 ops\n";
  const table = decode(body, "txt", defaultReadOpts());
  const out = encode(table, defaultWriteOpts());
  assertEq(out, body, "txt encode is a fixed point");
  const dir = tempDir("txt-roundtrip");
  const p = path.join(dir, "rows.txt");
  fs.writeFileSync(p, "");
  saveAtomic(p, table, defaultWriteOpts());
  assertEq(fs.readFileSync(p, "utf8"), body, "save_atomic keeps it byte-stable");
}

function every_format_survives_its_own_delimiter_in_a_value(): void {
  const cases: Array<[string, Format, string]> = [
    ["csv", "csv", "a,b"],
    ["tsv", "tsv", "a\tb"],
    ["ndjson", "ndjson", "a,b"],
    ["json", "json", "a,b"],
  ];
  for (const [ext, fmt, tricky] of cases) {
    const dir = tempDir(`matrix-delim-${ext}`);
    const p = path.join(dir, `tricky.${ext}`);
    writeFile(p, encode({ docs: [parse(`{"id":1,"text":"${tricky}"}`)], header: null, format: fmt }, defaultWriteOpts()));
    const back = loadFile(p, defaultReadOpts());
    assertEq(
      asObj(back.docs[0]).get("text"),
      tricky,
      `${ext} corrupted a value containing its own delimiter`
    );
  }
}

function jsonl_extension_is_ndjson(): void {
  const dir = tempDir("jsonl-alias");
  const p = path.join(dir, "rows.jsonl");
  writeFile(p, '{"a":1}\n{"a":2}\n');
  const table = loadFile(p, defaultReadOpts());
  assertEq(table.docs.length, 2, "jsonl reads as ndjson");
  assertEq(num(asObj(table.docs[1]).get("a")), 2, "second row");
}

function extension_matching_is_case_insensitive(): void {
  assertEq(formatFromExtension("CSV"), "csv", "CSV");
  assertEq(formatFromExtension("Json"), "json", "Json");
  assertEq(formatFromExtension("NdJson"), "ndjson", "NdJson");
  assertEq(formatFromExtension("TXT"), "txt", "TXT");
  assertEq(formatFromExtension("parquet"), null, "parquet unknown");
}

function every_format_reads_an_empty_file_as_no_rows(): void {
  for (const [ext, fmt] of ALL_FORMATS) {
    const table = decode("", fmt, defaultReadOpts());
    assertEq(table.docs.length, 0, `${ext}: an empty file decodes as zero rows`);
  }
}

function cell_coercion_covers_the_documented_forms(): void {
  assertEq(coerceCell("30"), 30, "number");
  assertEq(coerceCell("-4.5"), -4.5, "negative");
  assertEq(coerceCell("  7  "), 7, "surrounding space");
  assertEq(coerceCell("true"), true, "true");
  assertEq(coerceCell("TRUE"), true, "case-insensitive");
  assertEq(coerceCell("False"), false, "False");
  assertEq(coerceCell("null"), null, "null");
  assertEq(coerceCell(""), null, "empty is null");
  assertEq(coerceCell("   "), null, "blank is null");
  assertEq(coerceCell("12abc"), "12abc", "partial number stays string");
  assertEq(coerceCell("1e"), "1e", "trailing e");
  assertEq(coerceCell("0x10"), "0x10", "hex-ish");
  assertEq(coerceCell("NaN"), "NaN", "not a JSON number");
  assertEq(coerceCell("01234"), 1234, "leading zeros coerce (pinned)");
  const opts = { ...defaultReadOpts(), raw: true };
  const kept = decode("zip\n01234\n", "csv", opts);
  assertEq(asObj(kept.docs[0]).get("zip"), "01234", "--raw preserves a leading zero");
}

function raw_keeps_every_cell_a_string(): void {
  const csv = "id,age,flag\n1,30,true\n";
  const typed = decode(csv, "csv", defaultReadOpts());
  const row = asObj(typed.docs[0]);
  assertEq(row.get("age"), 30, "typed age is a number");
  assertEq(row.get("flag"), true, "typed flag is a bool");
  const raw = decode(csv, "csv", { ...defaultReadOpts(), raw: true });
  const rrow = asObj(raw.docs[0]);
  assertEq(rrow.get("age"), "30", "--raw must not coerce numbers");
  assertEq(rrow.get("flag"), "true", "--raw must not coerce booleans");
}

function raw_input_does_not_make_update_results_strings(): void {
  const dir = tempDir("raw-input-only");
  const p = path.join(dir, "t.csv");
  writeFile(p, "id,age\n1,30\n");
  const req = fileRequest(p, "update");
  req.opts.raw = true;
  req.query = parse('{"id":"1"}');
  req.update = parse('{"$inc":{"age":1}}');
  executeFull(req);
  const back = loadFile(p, defaultReadOpts());
  assertEq(
    num(asObj(back.docs[0]).get("age")),
    31,
    "a $inc over a raw-loaded numeric column adds to it"
  );
}

function unknown_extension_is_rejected_with_a_clear_message(): void {
  const dir = tempDir("unknown-ext");
  const p = path.join(dir, "data.parquet");
  writeFile(p, "whatever");
  let err = "";
  try {
    loadFile(p, defaultReadOpts());
  } catch (e) {
    err = e instanceof Error ? e.message : String(e);
  }
  assert(err.length > 0, "a .parquet must not be silently treated as CSV");
  assert(
    err.includes("parquet") || err.toLowerCase().includes("unsupported") || err.toLowerCase().includes("unknown"),
    `error should name the problem, got: ${err}`
  );
}

function malformed_json_is_an_error_not_silent_truncation(): void {
  let threw = false;
  try {
    decode('[{"a":1},', "json", defaultReadOpts());
  } catch {
    threw = true;
  }
  assert(threw, "truncated JSON must not decode to a partial table");
}

function csv_preserves_quoted_commas_and_quotes(): void {
  const csv = 'name,address\n"Ann","1 Main St, Apt 2"\n"Bob","He said ""hi"""\n';
  const table = decode(csv, "csv", defaultReadOpts());
  assertEq(asObj(table.docs[0]).get("address"), "1 Main St, Apt 2", "quoted comma");
  assertEq(asObj(table.docs[1]).get("address"), 'He said "hi"', "escaped quotes");
  const out = encode(table, defaultWriteOpts());
  const again = decode(out, "csv", defaultReadOpts());
  assertEq(again.docs.length, 2, "fixed point rows");
  assertEq(asObj(again.docs[1]).get("address"), 'He said "hi"', "fixed point value");
}

function utf8_bom_is_stripped_from_the_first_header(): void {
  const csv = "\ufeffid,name\n1,Ann\n";
  const table = decode(csv, "csv", defaultReadOpts());
  assert(asObj(table.docs[0]).contains("id"), "BOM leaked into the first column name");
}

function raw_cells_do_not_participate_in_range_comparisons(): void {
  const csv = "id,age\n1,30\n2,15\n";
  const range = parse('{"age":{"$gt":9}}');
  const typed = decode(csv, "csv", defaultReadOpts());
  const t = matches(typed.docs[0], range);
  if (!t.ok) throw new Error(t.err);
  assert(t.val, "typed: 30 should be greater than 9");
  const raw = decode(csv, "csv", { ...defaultReadOpts(), raw: true });
  assertEq(asObj(raw.docs[0]).get("age"), "30", "raw keeps the cell as text");
  const r = matches(raw.docs[0], range);
  if (!r.ok) throw new Error(r.err);
  assert(!r.val, "current behaviour: a raw numeric string does not satisfy a numeric range");
}

// ---------------------------------------------------------------------------
// Runner
// ---------------------------------------------------------------------------

test("csv_quoted_commas_and_header_auto_expansion", csv_quoted_commas_and_header_auto_expansion);
test("limit_and_skip_return_the_same_rows_with_early_stop", limit_and_skip_return_the_same_rows_with_early_stop);
test("no_header_queries_use_dollar_fields", no_header_queries_use_dollar_fields);
test("empty_delete_is_rejected_unless_allowed", empty_delete_is_rejected_unless_allowed);
test("upsert_returning_and_distinct", upsert_returning_and_distinct);
test("multi_stage_aggregation", multi_stage_aggregation);
test("database_directory_mode_lists_creates_and_drops", database_directory_mode_lists_creates_and_drops);
test("binary_cli_contract_when_built", binary_cli_contract_when_built);
test("codecs_roundtrip_all_formats", codecs_roundtrip_all_formats);
test("dry_run_never_touches_disk", dry_run_never_touches_disk);
test("regex_operator_and_expr_field_compare", regex_operator_and_expr_field_compare);
test("every_format_can_be_written_and_read_back", every_format_can_be_written_and_read_back);
test("every_format_answers_the_same_filter", every_format_answers_the_same_filter);
test("every_format_compares_numbers_not_strings", every_format_compares_numbers_not_strings);
test("auto_id_is_injected_only_for_document_formats", auto_id_is_injected_only_for_document_formats);
test("txt_survives_a_mutate_and_persist_cycle", txt_survives_a_mutate_and_persist_cycle);
test("txt_update_of_a_cell_is_persisted", txt_update_of_a_cell_is_persisted);
test("txt_positional_columns_work_in_aggregation", txt_positional_columns_work_in_aggregation);
test("txt_write_rejects_named_fields_instead_of_blanking_the_file", txt_write_rejects_named_fields_instead_of_blanking_the_file);
test("txt_round_trips_positionally", txt_round_trips_positionally);
test("every_format_survives_its_own_delimiter_in_a_value", every_format_survives_its_own_delimiter_in_a_value);
test("jsonl_extension_is_ndjson", jsonl_extension_is_ndjson);
test("extension_matching_is_case_insensitive", extension_matching_is_case_insensitive);
test("every_format_reads_an_empty_file_as_no_rows", every_format_reads_an_empty_file_as_no_rows);
test("cell_coercion_covers_the_documented_forms", cell_coercion_covers_the_documented_forms);
test("raw_keeps_every_cell_a_string", raw_keeps_every_cell_a_string);
test("raw_input_does_not_make_update_results_strings", raw_input_does_not_make_update_results_strings);
test("unknown_extension_is_rejected_with_a_clear_message", unknown_extension_is_rejected_with_a_clear_message);
test("malformed_json_is_an_error_not_silent_truncation", malformed_json_is_an_error_not_silent_truncation);
test("csv_preserves_quoted_commas_and_quotes", csv_preserves_quoted_commas_and_quotes);
test("utf8_bom_is_stripped_from_the_first_header", utf8_bom_is_stripped_from_the_first_header);
test("raw_cells_do_not_participate_in_range_comparisons", raw_cells_do_not_participate_in_range_comparisons);

console.log(`${passed} passed, ${failed} failed`);
if (failed > 0) {
  for (const f of failures) console.log(`  FAILED: ${f}`);
  process.exit(1);
}
