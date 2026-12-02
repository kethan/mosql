# App document — review notes

A companion to [`app-config.md`](app-config.md). That file says what an app
document *is*. This one says what was decided, what is still open, and what
the platform does today as opposed to what the specification says it will
do.

**Read the other one first.** This is the reasoning behind it.

---

## 1. The decisions

These are settled and are written into the specification as they stand.

| decision | why |
|---|---|
| An unknown key is an error, everywhere | A document is executable policy. A key that is quietly ignored is a policy that is quietly wider than it looks. A model that writes `rulez` instead of `rules` has written an open app, and nothing tells it so. |
| A rule's `result` is a separate key from `check` | One rule often wants only one of the two images. "You may change a task that is not done" is about the row as it is; "you may only set it to done" is about the row as it will be. Asking one filter about both images also forbids repairing a row whose owner is wrong. |
| Field rules live inside the ACL rule, and use `read`/`write` | A field's policy is about a collection, but it is also about *who* — and the only place that is written down is the rule. Putting fields in a second, parallel block would mean two places to look and two places to forget. |
| A field's rule is a role word or a check | "Only an admin may read this" is the common case and needs to be one word. "Only your own email is visible to you" is the case that needs a filter. One language that holds both is easier for a model than two that must be chosen between. |
| The strictest rule about a field wins | The same shape as `effect: "deny"`: a rule that closes a field beats a rule that opens it. The opposite — the most permissive wins — would make it impossible to close a field that another rule opens. |
| The Better Auth user defaults are the platform's | An app that stores a user record should not have to know that `role` and `banned` are the platform's business. The platform applies safe defaults to the user collection; an app's own rule about the same field is the stricter of the two. |

---

## 2. What is open

Six things the specification says and the platform does not yet do. They
are listed in the specification at the top, with the section that explains
each.

| # | gap | cost | risk if it stays |
|---|---|---|---|
| 1 | ~~Unknown keys are ignored~~ **closed** | small — one pass over each reader | A typo in a rule key silently widens access |
| 2 | ~~A rule's keys are ignored~~ **closed** | small — the evaluator already parses the rule | The same, one level down |
| 3 | No `result` — only the pre-image is judged | medium — the update path needs the merged row | Mass assignment: a caller may set any field |
| 4 | No field rules | medium — read filtering and write refusal | A field the app meant to protect is readable by anybody |
| 5 | Columns are not enforced at runtime | medium — the type check and the unique index | A document that says `unique: true` does not have one |
| 6 | The `data` block is not written | medium — insert the seed rows | A document that carries rows loses them |

**The order is not arbitrary.** 1 and 2 come first, because they are
cheap and they make every later mistake visible. 3 and 4 are the two
halves of the same idea — a rule that says what the row may *become*, and
a rule that says which of its fields may be touched — and they are worth
doing together, because both need the merged row in hand. 5 and 6 are
about the rows rather than the rules, and can follow.

### 2.1 What "closed" means here

Both gaps are closed at the same door: the document is refused when it is
read, and the refusal names the key.

- **The document** — every block now lists the keys it knows, and a key
  that is not on the list is an issue at its own path:
  `config.acl.rulez: is not a key this platform knows`. The check is in
  `nanobase/src/config.rs::unknown_keys`, and it is applied at the top
  level and in every block under it — `meta`, `app`, `config`, `auth`,
  `providers`, `database`, `storage`, `acl`, `cors`, `schema`, a
  collection and a column.
- **A rule** — `nanobase/src/config.rs::read_acl` checks each rule's
  keys against `uflite::acl::RULE_KEYS`, and
  `uflite::acl::validate_rule` refuses an unknown key as well, so that
  a rule built in code is held to the same contract as one read from a
  file. `result` and `fields` are *known* but not yet enforced: the rule
  is understood, it just does not do what it says yet.

The JSON Schema already said all of this — `additionalProperties: false`
everywhere — so the schema and the platform now agree, which is the
point of the exercise.

### 2.2 Three more the audit turned up

Writing the schema's contract as a test (`nanobase/tests/schema.rs`) turned
up three places where the platform was stricter or looser than the
specification, and the specification won each time.

| what | before | now |
|---|---|---|
| The `config` block | required — a document with only a name was refused | optional; a bare document is an app with the defaults |
| The `config.database` block | required once `config` was there | optional too; an app that says nothing about its engine gets SQLite |
| The `config.auth.secret` | required when auth was on | optional; the platform generates one when the app is made (`AppDoc::ensure_secret`), and a secret that *is* given must be at least 8 characters |
| `app.description` | dropped | stored, and kept through a round trip |
| A rule's `fields` block | not looked at | its shape is checked — a field rule that says nothing is refused |
| A check's operators | any the evaluator had | the twelve the specification names; `$like`, `$expr` and the rest are refused |

### 2.3 The tests that hold it to this

| file | what it holds |
|---|---|
| `nanobase/tests/schema.rs` | The schema against the specification: the `fields` contract, the `check` contract, the rule's seven keys, the column defaults, and the four example documents in the specification itself. |
| `nanobase/tests/golden.rs` | The hand-written cases: the empty app, the full stack, the provider matrix, the clone, the rollback, and the API envelopes. |
| `nanobase/tests/config_matrix.rs` | The generated space: twenty fixed seeds, twenty covering arrays, every property of every row. |
| `nanobase/tests/templates.rs` | The gallery in `templates/`: five apps that somebody can take and use. |
| `nanobase/tests/common/schema.rs` | A small JSON Schema validator, because the repository has no dependencies. It was checked against the reference `jsonschema` implementation on 54 documents, with no disagreements. |

The generated suite is the interesting one. It does not enumerate the
cross-product — it builds a **pairwise covering array** and checks
**properties** of each document instead of exact bytes:

- a document survives a round trip through the platform's own JSON;
- the two ways of reading a document — `AppDoc::parse` and the
  platform's own reader — agree;
- the rules can be built, and they say the same thing twice;
- a clone differs from its source only in its name, its seed rows and
  its database;
- the same document, in two fresh platforms, gives the same answer.

Twenty fixed seeds run in an ordinary `cargo test`; `nanobase/nightly.sh`
runs five hundred. When a row breaks a property it is shrunk to the
smallest row that still breaks it, and written into `tests/corpus/`,
where it stays: the corpus test fails until the bug is fixed, so a case
that broke once does not quietly start working.

---

## 3. The accuracy review

The first draft of the specification marked things ✅ that the platform
does not do. Every one of them was checked against the source. The
corrections:

| the draft said | the truth | where |
|---|---|---|
| An unknown key is an error ✅ | it is ignored | `nanobase/src/config.rs` — every `read_*` pulls the keys it knows and drops the rest |
| A rule's keys are checked ✅ | they are ignored | `uflite/src/acl.rs::validate_rule` |
| `result` is the row after the change ✅ (in §6) | only the row before it is judged | `nanobase/src/service.rs` — the update path filters on the stored row |
| `fields` limits reads and writes ✅ (in §6) | there are no field rules | `nanobase/src/acl.rs` |
| The columns are enforced ◐ | they are checked only against the `data` block | `nanobase/src/config.rs::check_data` — nothing checks a row written through the API |
| The `data` block is written ✅ | it is counted and reported | `nanobase/src/cli.rs::app_import` — the document is stored; the rows are not inserted |
| A check may use `$like` ✅ | `$like` is not a check operator | `uflite/src/matcher.rs` — `filterOps.$like is not a function` |
| A check may only use the thirteen listed operators ✅ | the evaluator also accepts `$regex`, `$expr`, `$type`, `$mod`, `$elemMatch`, `$all`, `$size` | `uflite/src/matcher.rs::filter_op` |
| `config.database.type` may be `http` or `tcp` | neither is a type; `tcp://` is a URL scheme | `nanobase/src/config.rs::DbKind::parse`, `nanobase/src/db/factory.rs` |
| A provider name the engine does not know is refused ✅ | no name is checked | `nanobase/src/config.rs::read_provider` |
| `app.description` is stored ✅ | it is dropped | **closed** — `nanobase/src/config.rs::AppMeta` has the field, and it survives a round trip |
| `meta.configVersion` exists ✅ | there is no such field | `nanobase/src/config.rs::Meta` |
| `meta.includesSecrets` defaults to false ✅ | it defaults to true, and is not checked against the document | `nanobase/src/config.rs::read_meta` |
| An app with no rules is warned about ✅ | it is not | `nanobase/src/cli.rs::cmd_validate` |
| `nanobase validate` prints the error envelope | it prints one line per problem | `nanobase/src/cli.rs::report_config` |
| The reserved names are refused in the document ✅ | they are refused at the API, not in the document | `nanobase/src/api/v1.rs` |

Two of these were more than a marking error.

**`$like` in a check.** The runtime API's query filter understands
`$like`, and so does the memory engine. The ACL evaluator is a different
filter — a port of the JavaScript matcher — and it has no `$like`. A rule
that reads perfectly well, and works in a query, fails at evaluation time
with `filterOps.$like is not a function`. The specification now says
plainly which operators a check may use, and says that the evaluator's
extra operators (`$expr` among them) will be refused, so that "a check is
data, and data cannot run" is true.

**`$expr`.** The evaluator accepts `$expr`, which is an expression
evaluator — arithmetic, comparison, `$cond`, `$switch`. It is a faithful
port, and that is why it is there. But an app document is something a
model writes and a person reads, and the promise "a check is data" is
worth more than the extra operators. The specification keeps the shorter
list and marks the rest as refused.

---

## 4. The machine-readable half

[`app-config.schema.json`](app-config.schema.json) is the same contract
as a JSON Schema. It is what an editor, a language server or a pipeline
can use, and it is the shortest possible statement of what an app
document is.

It is checked against the specification: every complete document in
`app-config.md` validates against it. It is not yet wired into the
platform, and it is not yet the source of truth for the Rust reader —
the two are written to agree, and the reader is the one that runs.

The schema is deliberately strict in the same places the platform will
be: `additionalProperties: false` everywhere, so a typo is a schema
error and not a silently absent field.

---

## 5. What this document is for

The app document is the product. It is the thing an LLM produces, the
thing a user imports, and the thing two people can compare.

That means three properties, and each one is a constraint on the
design:

1. **It is complete.** Everything the app is — its database, its auth,
   its rules, its storage, its secrets, its rows — is in one file. A
   document that leaves out the rules leaves out the security.
2. **It is checkable.** Every problem is reported at once, with the path
   of the field it is in, so the thing that reads it can be told what
   and where.
3. **It is portable.** Applied to two targets, it makes two apps that
   share nothing — not a database, not an auth secret, not a rule.

The gaps in §2 are all consequences of taking these seriously. An
unknown key that is ignored breaks 2 and 3 at once: the document says
something it does not do, and the model that wrote it is never told.

---

## 6. The next step

The specification is complete and reviewed. The contract is frozen for
the six gaps in §2. The order is the one in §2, and the first pair is
small:

1. Unknown keys are an error — in the document, and in a rule.
2. `result` is judged on the merged row, and `fields` limits reads and
   writes.

Those two turn the document from a description into a promise, and they
are what makes the rest of the specification true.
