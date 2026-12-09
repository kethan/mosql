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

Six things the specification says and the platform did not do. They are
listed in the specification at the top, with the section that explains
each. All six are closed now; the table says what each one cost and
what it was worth.

| # | gap | cost | risk it would have been |
|---|---|---|---|
| 1 | ~~Unknown keys are ignored~~ **closed** | small — one pass over each reader | A typo in a rule key silently widens access |
| 2 | ~~A rule's keys are ignored~~ **closed** | small — the evaluator already parses the rule | The same, one level down |
| 3 | ~~No `result` — only the pre-image is judged~~ **closed** | medium — the update path needs the merged row | Mass assignment: a caller may set any field |
| 4 | ~~No field rules~~ **closed** | medium — read filtering and write refusal | A field the app meant to protect is readable by anybody |
| 5 | ~~Columns are not enforced at runtime~~ **closed** | medium — the type check on the way in | A row that does not fit its columns is stored |
| 6 | ~~The `data` block is not written~~ **closed** | medium — insert the seed rows | A document that carries rows loses them |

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
  file. `result` and `fields` are known keys, and they are enforced:
  §2.3 below.

The JSON Schema already said all of this — `additionalProperties: false`
everywhere — so the schema and the platform now agree, which is the
point of the exercise.

### 2.2 The rules that mean something

The two halves of a rule — what the row may *become*, and which of its
fields may be touched — are enforced in `uflite/src/acl.rs`, because that
is where the rules are evaluated, and a rule that means something in one
place means it in every place.

**The roles.** A rule is written against the caller's role, and there
are now five of them: `owner` (the platform's owner, who is above the
rules), `admin` (a credential with the admin scope), `user` (everybody
else with a credential), `public` (a holder of the application's
publishable key — the credential that is in the clear and may be put in
a front end), and `anonymous` (no credential at all). `public` is the
role that says what a browser may read: a rule that names it is a rule
about everybody holding that key, and a key that is in the clear must
not be a key that can do anything.

**`result`.** A rule's `check` is judged against the row before the
change and its `result` against the row after it. The row after it is
the stored row with the changes merged into it, so a `PATCH` that sets
`owner` to somebody else is judged on the row with the new owner in it.
Every matching rule's result must accept the row after the change: a
rule that applies and says the row may only become something else is a
rule the caller has broken, whatever the other rules allow. A **read** is
judged by the check alone — a `result` says what a row may *become*, and
a row that is not being changed is not becoming anything.

**`fields`.** A field's rule is a word or a check, and the words
compose by strictness: `never` beats `owner` beats `admin` beats `user`
beats `everyone`. Every check anybody asked for must accept the row. A
rule with `effect: "deny"` is absolute — its own field rule decides,
whatever another rule grants. A field no rule mentions is not restricted.

The reading is enforced in `nanobase/src/service.rs`: a field the caller
may not read is left out of the answer, and a field the caller may not
write is refused with `400` and the field named.

### 2.3 Three more the audit turned up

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

### 2.4 The promise about secrets

`meta.includesSecrets` is a promise a document makes about itself, and
the specification now holds the document to it.

**The decision.** The flag says what the document holds, and the document
is read again to see whether it says so: a document that carries a secret
and says `includesSecrets: false` is refused, with the path of the secret
named. The default is `false`, so a document that says nothing is taken
at its word — which is the safe reading, and the right one for a
document a model wrote.

**The awkward part.** A secret may come from the environment rather than
from the file. The file says nothing about it, and the platform puts it
in. Two things follow, and they are the whole design:

- The promise is checked against the **file**, before the environment
  fills anything in. A file that lies about its own secrets is refused
  even when the environment happens to supply another one.
- The platform sets the flag when it puts a secret in, so the document
  that comes out — the one that is stored — says true, which is true of
  it.

This is why the check is its own door (`AppDoc::check_secret_promise`)
rather than a line in the ordinary check: the ordinary check runs on
the document that has been overlaid, and the promise is about the one
that has not.

**What it cost.** One method, and the promise checked in three places —
a document read from a file, a document read with an environment, and a
document built in code.

**What it was worth.** The worst thing this platform can do is hand out
a credential it did not mean to. A document that says it holds no
secrets is a document somebody is about to paste into a ticket, and a
flag nobody checks is a flag nobody can rely on.

### 2.5 The configuration foundation: providers, secrets and the cache

The specification describes one configuration; the platform had one
reader for all of it. Three things were added, and each one is a
decision rather than a feature.

**The provider decides what its block may say.** A configuration that
names `resend` may hold Resend's fields and no others; a field of a
provider that was not chosen is refused, with its path, and so is a
provider name nobody knows. The same is true of the storage, database
and mail blocks: a block that names its provider is checked against it.
The reason is the one from §1 — a document is executable policy, and a
permissive object with arbitrary keys is policy that is quietly wider
than it looks. A configuration that holds `smtp` credentials and names
`resend` is not a configuration anybody meant to write.

**A document may point at a secret instead of carrying it.** The exact
text `${SECRET_NAME}` is a pointer, and the pointer is resolved from an
approved source — the environment for the server, and whatever an
embedder hands the API. Three things follow, and they are the whole
design:

- The pointer is resolved inside `config`, and only there. A row may
  hold a `${...}` of its own, and that is the row's business.
- A pointer with no value behind it is refused **before** the apply,
  with the path of the field that names it. A configuration that points
  at a secret that is not there is a configuration that cannot work,
  and saying so is better than storing the pointer and failing later.
- The redaction keeps the **pointer**. An export that holds
  `${SECRET_DATA_DB_TOKEN}` is still a document somebody can use, and
  one that holds an empty credential is not.

A pointer is not a secret value: `meta.includesSecrets` is about
values, so a document that only points at its secrets does not set the
flag. The value the pointer resolves to is the platform's to hold — it
lives in the application's own document, and it is never in a revision,
in a history entry, in a log, in an error or in a diagnostic.

**The platform store stays the source of truth, and the cache is a
copy.** The cache is keyed by the application *and* the revision, so an
entry from an earlier revision is not served after an apply replaces
it; a miss reads the platform again, for the application that was asked
about; and a document that changes — an update, a patch, a removal, or
the platform read from the store once more — is read again. The cache
holds the configuration as the world sees it, so a cache that is dumped
carries nothing that has to be kept.

The key carries the revision rather than the checksum because the
revision is the thing that changes: two configurations may have the
same checksum, and only one of them is in force.

**The change plan is an artefact of its own.** `POST
/api/v1/management/config/plan` answers and forgets: it is the
ephemeral answer, and it writes nothing down. The kept plan
(`POST /api/v1/management/config-plans`) is a proposal written down so
that somebody can look at it, argue about it, and apply it later — so
it is a row in the platform's own store, beside the revisions and
apart from them.

Three things follow from a plan being *kept*, and they are the whole
design:

- The plan holds the configuration **as the world sees it**. A
  resolved secret is never in it, and a reference stays the reference
  it is: the reference is resolved when the plan is applied, not
  before.
- A proposal that would **change** a secret cannot be written down:
  the platform refuses it with `422` and names the field, because a
  plan that cannot be applied without a secret it does not hold is
  not a plan. A secret the application already holds is not a change
  — it stays where it is, and the plan does not carry it.
- The plan holds the **checksum of the configuration it was made
  against**. A plan whose configuration has moved on says `stale`, and
  a stale plan is refused rather than applied to a configuration
  nobody looked at. The plan, the revision and the application are
  written down together, so the three never disagree about what
  happened.
- The plan holds **what answered when it was made**. The connectivity
  check is a step of its own, and it is reported apart from the
  syntax: a document that does not pass is refused with the reason, and
  a service that did not answer is reported, because a configuration
  can be perfectly valid and still point at a database that is not
  there. The check is written into the plan rather than enforced by
  it — a proposal that points at a database that is down is exactly
  the proposal somebody needs to argue about — and it is a snapshot:
  the plan's own guard is still its checksum.

**The check answers "will this work?", and it writes nothing down.**
`POST /api/v1/management/config/check` is the ephemeral answer to the
question the kept plan answers once and writes down. The two verdicts
are kept apart on purpose, and a check is three things rather than
two: the service answered, the service was asked and did not answer,
or the platform could not ask at all — a build without a way to open a
database says so rather than saying the database is fine. The driver's
own message is kept, because it is the only thing anybody can act on,
and the credentials are taken out of it before it is.

### 2.6 The tests that hold it to this

| file | what it holds |
|---|---|
| `nanobase/tests/schema.rs` | The schema against the specification: the `fields` contract, the `check` contract, the rule's seven keys, the column defaults, and the four example documents in the specification itself. |
| `nanobase/tests/golden.rs` | The hand-written cases: the empty app, the full stack, the provider matrix, the clone, the rollback, and the API envelopes. |
| `nanobase/tests/config_matrix.rs` | The generated space: twenty fixed seeds, twenty covering arrays, every property of every row. |
| `nanobase/tests/config.rs` | The document reader: the metadata contract (`configVersion`, `meta.includesSecrets`), the secret paths, the redaction, and the environment's place in both. |
| `nanobase/tests/templates.rs` | The gallery in `templates/`: five apps that somebody can take and use. |
| `nanobase/tests/provider_config.rs` | The typed provider validation: the provider that decides what its block may say, and the refusal of a field that belongs to a provider that was not chosen. |
| `nanobase/tests/secrets.rs` | The secret references: the resolution from an approved source, the refusal of a pointer with nothing behind it, the redaction that keeps the pointer, and the wiring of the source into the API. |
| `nanobase/tests/config_cache.rs` | The cache: the miss that reads the platform again, the stale entry that is not served, the isolation between two applications, the apply that replaces it, the failed write that leaves it alone, and the key that carries the revision. |
| `nanobase/tests/plans.rs` | The kept plan: the plan that changes nothing, the list of them, the isolation between two applications, the apply that records the plan and the revision together, the plan that has gone stale and is not applied, the refusal of a proposal that would change a secret, the plan that holds no secret even when the application already has one, the reference a plan keeps, the check that says whether the database answers, the check that keeps the password out of the driver's own message, and the plan that records what answered. |
| `nanobase/tests/common/schema.rs` | A small JSON Schema validator, because there is no `jsonschema` crate to reach for. It was checked against the reference `jsonschema` implementation on 54 documents, with no disagreements. |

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
corrections, and what became of them:

| the draft said | the truth then | where it stands now |
|---|---|---|
| An unknown key is an error ✅ | it is ignored | **closed** — `nanobase/src/config.rs::unknown_keys` refuses it, with its path, in every block it reads |
| A rule's keys are checked ✅ | they are ignored | **closed** — `uflite/src/acl.rs::validate_rule` refuses them |
| `result` is the row after the change ✅ (in §6) | only the row before it is judged | **closed** — `uflite/src/acl.rs::Acl::decide_write` judges the merged row |
| `fields` limits reads and writes ✅ (in §6) | there are no field rules | **closed** — `uflite/src/acl.rs::Acl::may_use_field` |
| The columns are enforced ◐ | they are checked only against the `data` block | **closed** — `nanobase/src/config.rs::check_row`, called by the service |
| The `data` block is written ✅ | it is counted and reported | **closed** — `nanobase/src/service.rs::Service::create` writes the rows |
| A check may use `$like` ✅ | `$like` is not a check operator | **closed** — the document's reader refuses it |
| A check may only use the thirteen listed operators ✅ | the evaluator also accepts `$regex`, `$expr`, `$type`, `$mod`, `$elemMatch`, `$all`, `$size` | **closed** — the document's reader refuses them |
| `config.database.type` may be `http` or `tcp` | neither is a type; `tcp://` is a URL scheme | **closed** — `nanobase/src/config.rs::DbKind::parse` |
| A provider name the engine does not know is refused ✅ | no name is checked | **closed** — `nanobase/src/config.rs::read_provider` |
| `app.description` is stored ✅ | it is dropped | **closed** — `nanobase/src/config.rs::AppMeta` has the field, and it survives a round trip |
| `meta.configVersion` exists ✅ | there is no such field | **closed** — `nanobase/src/config.rs::Meta`, and a document from a newer platform is refused whole |
| `meta.includesSecrets` defaults to false ✅ | it defaults to true, and is not checked against the document | **closed** — `nanobase/src/config.rs::read_meta`, and the flag is held to the document (§2.4) |
| An app with no rules is warned about ✅ | it is not | **closed** — `nanobase/src/cli.rs::cmd_validate` |
| `nanobase validate` prints the error envelope | it prints one line per problem | **closed** — `nanobase/src/cli.rs::report_config` |
| The reserved names are refused in the document ✅ | they are refused at the API, not in the document | **closed** — `nanobase/src/config.rs` refuses them in the document too |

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
`app-config.md` validates against it. It is not wired into the platform,
and it is not the source of truth for the Rust reader — the two are
written to agree, and the reader is the one that runs.

`nanobase/tests/schema.rs` holds them to that: the schema, the
specification's own examples, and the runtime are checked against each
other, so that a document the schema accepts is a document the platform
accepts, and a document the platform refuses is one the schema refuses
too.

The schema is deliberately strict in the same places the platform will
be: `additionalProperties: false` everywhere, so a typo is a schema
error and not a silently absent field.

**Where they do not agree, and why.** One block is marked ◐ in the
specification, and the platform does not read it yet:

- `config.api` is described by the schema and refused by the platform,
  because the limits it names are not the limits the platform applies.
  The refusal is deliberate: a document that says `maxBodyBytes: 1024`
  and is quietly given the platform's own limit is worse than a
  document that is told its limit is not in effect.

That is the only one, and it is listed in §6. Everywhere else the
schema and the reader say the same thing, and the test says so too.

**The mail block was the second one, and it is closed.** `config.email`
used to be free-form JSON in the platform — stored and handed back as it
was written — while the schema named its fields and refused the others.
The platform now reads it: the provider decides which fields the block
may have, and a field of another provider is refused with its path
(§2.5). The block is kept as it was written, so the export is
lossless; what is added is the reading of it. The two secret fields it
had before (§2.4) are still the platform's, and they are still
redacted.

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

The specification is complete and reviewed, and the six gaps in §2 are
closed. `unique` is enforced at runtime (§5.3), the reserved names are
refused in the document as well as at the API (§9), and the promise in
`meta.includesSecrets` is held to the document (§2.4). What is left is
the ordinary work of keeping it true:

1. The built-in field rules of §6.7 are applied to the user record.
2. `config.api` is read, or refused for the reason it is refused today.
   The schema describes it and the platform does not implement it, so a
   document written to the schema is refused by the platform with
   `config.api: is not a key this platform knows`. Either the platform
   reads it, or the schema stops describing it — but the two must not
   disagree.

The mail block used to be on that list, and it is not any more: the
platform reads it now, and the specification says what it may say
(§2.5, and §4.4 of the specification itself).

Each of them is a small, local change, and each of them is held to the
same contract: the runtime, the schema, the specification and the tests
say the same thing.
