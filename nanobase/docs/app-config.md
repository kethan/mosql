# The app document

An app in nanobase is **one JSON file**. It says what the app is, where its
rows live, who may do what to them, what it stores, and what it looks like.
It is the unit of deployment: the same document, applied to two targets,
gives two apps.

This is the specification of that file. It is written to be read by a
person and by a model: everything that is allowed is written down, and
everything that is not allowed is refused with a message that says why.

**Two marks are used throughout.**

- ✅ — the platform does this today.
- ◐ — this specification says what it will be. The platform does not do it
  yet, and a document that uses it is refused or ignored until it does.

**The gaps, in one place.** A document written to this specification
today is accepted, and these are the things in it that the platform does
not yet do:

| # | what | what happens today |
|---|---|---|
| 1 | ~~an unknown key is an error~~ ✅ | it is refused, with its path — see §1 |
| 2 | ~~a rule's keys are checked~~ ✅ | they are refused, with their path — see §6 |
| 3 | ~~a `result` is judged on the row after the change~~ ✅ | it is refused with `403` — see §6.3 |
| 4 | ~~`fields` limits what may be read and written~~ ✅ | a closed field is left out; a closed write is refused — see §6.4 |
| 5 | ~~the columns are enforced~~ ✅ | a row that does not fit is refused with `400` — see §5.3 |
| 6 | ~~the `data` block is written~~ ✅ | the rows go in when the app is made — see §7 |

Everything else in this document is true of the platform as it stands.
The gaps are in the order they will be closed.

---

## 1. The whole shape

```json
{
  "meta": {
    "nanobaseVersion": "0.1.0",
    "configVersion": 1,
    "includesData": false,
    "includesSecrets": false
  },
  "app": {
    "name": "todos",
    "type": "local",
    "description": "A list of things to do"
  },
  "config": {
    "auth": {
      "features": { "emailPassword": true },
      "providers": {
        "google": { "enabled": true, "clientId": "…", "clientSecret": "…" }
      },
      "secret": "0123456789abcdef0123456789abcdef",
      "database": { "type": "sqlite" },
      "redis": { "enabled": false }
    },
    "database": {
      "type": "postgres",
      "provider": "neon",
      "url": "postgresql://…"
    },
    "storage": {
      "type": "local",
      "local": { "basePath": "./data/files", "publicUrl": "http://localhost:3000/files" }
    },
    "email": {
      "enabled": true,
      "provider": "smtp",
      "host": "smtp.example.com",
      "port": 587,
      "from": "hello@example.com"
    },
    "acl": {
      "enabled": true,
      "rules": [
        {
          "id": "own",
          "permissions": ["user:todos:*"],
          "check": { "owner": "{{user}}" }
        }
      ]
    },
    "cors": {
      "enabled": true,
      "origins": ["https://app.example.com"],
      "allowCredentials": true,
      "maxAge": 600
    },
    "api": {
      "pageSize": 20,
      "maxLimit": 100,
      "maxBodyBytes": 262144
    }
  },
  "schema": {
    "todos": {
      "columns": {
        "title":  { "type": "text",    "notNull": true },
        "done":   { "type": "boolean", "default": false },
        "due":    { "type": "datetime" },
        "owner":  { "type": "text" },
        "rank":   { "type": "integer", "unique": true }
      }
    }
  },
  "data": {
    "todos": [
      { "title": "write the spec", "done": false }
    ]
  }
}
```

Five blocks, and every one of them is optional except `app`:

| block | what it is |
|---|---|
| `meta` | what wrote this file, and what shape it is |
| `app` | the app's name and kind |
| `config` | how the app behaves: auth, database, storage, email, rules, CORS, the API's own limits |
| `schema` | the collections and their columns |
| `data` | the rows to create when the app is made |

**Unknown keys are an error, everywhere.** ✅ — a key the platform does not
know is reported with the path of the key it is in, and the document is
refused. A document is executable policy: a key that is quietly ignored is
a policy that is quietly wider than it looks like.

> ✅ **The platform refuses them.** Every block lists the keys it knows,
> and a key that is not on the list is an issue at its own path:
> `config.acl.rulez: is not a key this platform knows`. The check is in
> `nanobase/src/config.rs::unknown_keys`, and it runs at the top level
> and in every block under it. A document with `config.acl.rulez`
> instead of `config.acl.rules` is refused, rather than being an app
> with no rules — and an app with no rules is open.

---

## 2. `meta` ✅ ◐

```json
"meta": {
  "nanobaseVersion": "0.1.0",
  "configVersion": 1,
  "includesData": false,
  "includesSecrets": false
}
```

| key | type | what it is |
|---|---|---|
| `nanobaseVersion` | string | the platform that wrote this file. It says who wrote it, not what shape it is |
| `configVersion` | integer | ✅ the shape of the document itself. `1` is the shape this specification describes |
| `includesData` | boolean | whether the `data` block holds rows. A document without rows says `false` |
| `includesSecrets` | boolean | whether the document holds a secret **value**. See §10 |

**`configVersion` is how a document travels.** ✅ A document whose
`configVersion` is higher than the platform knows is refused with a
message that says so — not half-loaded. The first shape is `1`, and a
version below it is refused as well: there is no older shape to migrate
from. A document that names no version is a document of the shape the
platform knows.

**`includesSecrets` is checked against the document, not trusted.** ✅ A
document that says `false` and carries a secret is **refused**: the flag
is a promise about the file, and a file that breaks its promise is not
read. The default is `false`, so a document that does not mention it is
treated as carrying no secrets — which is what a document written by a
model should be.

> ✅ **The flag is checked against the document the platform has already
> read.** The platform knows exactly which paths hold a secret — it
> redacts them, and it names them — so it counts them and refuses the
> file when the flag and the paths disagree. A secret that comes from the
> environment is the platform's doing and not the file's, so the platform
> sets the flag when it puts one in.

---

## 3. `app` ✅ ◐

```json
"app": { "name": "todos", "type": "local", "description": "…" }
```

| key | type | what it is |
|---|---|---|
| `name` | string | the app's name. It is also its address: the API takes it in the `x-nanobase-app` header, and the command line takes it in `app show todos` |
| `type` | `local` \| `remote` | `local` — the app's own machine holds it. `remote` — the rows are in a hosted service |
| `description` | string | ✅ what the app is for. Shown in a list of apps, and useful to whoever writes the front end |

> ✅ **`description` is stored.** The platform keeps the name, the kind
> and the description, and shows the description in a list of apps. It is
> here because a document that describes itself is worth more to the
> person reading it than one that does not, and the field costs
> nothing.

**The name is the slug.** ✅ It is matched case-insensitively, and it is
what the platform stores. ◐ A name that is not
`[a-z][a-z0-9_-]{0,62}` is refused — a name is a path segment, a header
value and a table name, and all three want the same characters.

---

## 4. `config` ✅

### 4.1 `config.auth` ✅

```json
"config": {
  "auth": {
    "features": { "emailPassword": true },
    "providers": {
      "google": { "enabled": true, "clientId": "…", "clientSecret": "…" }
    },
    "secret": "0123456789abcdef0123456789abcdef",
    "database": { "type": "sqlite" },
    "redis": { "enabled": false, "url": "…" }
  }
}
```

| key | type | what it is |
|---|---|---|
| `features.emailPassword` | boolean | may a person sign up with an email and a password |
| `providers` | object | the outside identity providers, by name: `google`, `github`, `apple`, … Each is `{ enabled, clientId?, clientSecret? }` |
| `secret` | string | **a secret.** The key the app's session tokens are signed with. If it is absent, the platform generates one. If it is present, it must be at least 8 characters — 32 or more is better |
| `database` | database block | a separate database for identities, when the app's own tables should not hold them. Absent means the app's own database |
| `redis` | object | `{ enabled, url? }` — a shared session cache, for more than one process. Absent means no cache |
| `anonymous` | boolean | ◐ may a caller with no credential at all reach this app |

**The provider names are the ones Better Auth knows** ✅ — `google`,
`github`, `apple`, `facebook`, `discord`, `microsoft`, `twitter`, `linkedin`,
`gitlab`, `spotify`, and the rest.

> ◐ **Today no name is checked.** A provider is a name and three
> settings, and the platform stores whatever name it is given. A typo —
> `gogle` — becomes a provider that is enabled and never signs anybody
> in. The list of names the authentication engine knows is the check.

**An app with no auth is legitimate.** ✅ A public read-only API has no
auth, and must not be forced to configure a secret.

**An app with auth has its own people.** ✅ `features.emailPassword`
opens the sign-up and the sign-in, and the people who come in are the
application's own:

| route | what it does |
|---|---|
| `POST /api/v1/auth/signup` | `{"email": "…", "password": "…"}` — a user, and a token |
| `POST /api/v1/auth/login` | `{"email": "…", "password": "…"}` — a token |
| `GET /api/v1/auth/me` | who the token belongs to |
| `POST /api/v1/auth/logout` | the token is thrown away |

The token is the application's own: it is signed with the application's
`secret`, it names the application that issued it, and it says what it
is. Another application refuses it and so does the platform — which is
what a separate token type is for. The identities live in the
application's own database, or in the one `config.auth.database` names
for them, in a collection the row routes refuse: the only way in is
through the authentication routes.

An application's own user is a `user` to that application's rules, with
their own id: `{{user}}` in a rule is them, and the rules decide what
they may do.

### 4.2 `config.database` ✅

```json
"config": {
  "database": {
    "type": "postgres",
    "provider": "neon",
    "url": "postgresql://…",
    "token": "…"
  }
}
```

| key | type | what it is |
|---|---|---|
| `type` | string | the engine: `sqlite`, `memory`, `libsql`, `d1`, `postgres`, `mysql` |
| `provider` | string | which cloud, when the URL cannot say: `turso`, `d1`, `neon`, `tidb`, `planetscale` |
| `url` | string | where it is. **May be a secret** when it carries a password |
| `token` | string | the credential, when it is not in the URL. **A secret** |

**The block is optional.** ✅ An app that says nothing about its engine
gets the default — a SQLite file — and an app that names one must say
what it is. A block that is there but says nothing is a different thing,
and is refused.

**`type` says the protocol; `provider` says the cloud.** ✅ A
`postgres://` URL names a protocol, not a cloud: Neon, Vercel Postgres and
Supabase all speak it, and their endpoints and their sessions differ. So
the cloud may be named, and the name is what the platform uses. With no
`provider`, the cloud is worked out from the URL as it always was.

**When both name a cloud and disagree, the document is refused** ✅ with a
message that says which two disagreed.

**A socket is a transport, not an engine.** ✅ The scheme of the `url`
picks how the platform talks to the database, not what it talks to:

| url | what it means |
|---|---|
| `postgresql://…` | PostgreSQL over the network |
| `tcp://host:5432` | PostgreSQL over a socket |
| `https://…` | the engine over HTTP |
| `file:./app.db` | SQLite, over the filesystem |

So `type` says what is on the other end and the scheme says how to reach
it. A `tcp://` URL with `type: "postgres"` is a PostgreSQL server on a
socket.

### 4.3 `config.storage` ✅

```json
"config": {
  "storage": {
    "type": "s3",
    "s3": {
      "endpoint": "https://…",
      "bucket": "my-bucket",
      "region": "auto",
      "accessKey": "…",
      "secretKey": "…",
      "forcePathStyle": true
    }
  }
}
```

| key | type | what it is |
|---|---|---|
| `type` | `local` \| `s3` | where the files go |
| `local.basePath` | string | a directory on this machine |
| `local.publicUrl` | string | the URL those files are served at — optional; when it is empty the platform serves them itself |
| `s3.endpoint` | string | the service: R2, MinIO, B2, or any S3-compatible one |
| `s3.bucket` | string | the bucket |
| `s3.region` | string | the region; `us-east-1` when it is not named — the region is part of the signature, so it cannot be left out |
| `s3.accessKey` | string | **a secret** |
| `s3.secretKey` | string | **a secret** |
| `s3.forcePathStyle` | boolean | `true` for MinIO and most self-hosted services |

The storage configuration is not only checked: it is *used*. The platform
turns it into a live storage service — the local disk for a `local`
configuration, and the bucket for an `s3` one, with every request to it
signed with SigV4 — and the route reaches it:

```
GET    /api/v1/storage             the app's files
POST   /api/v1/storage             a new file
GET    /api/v1/storage/{key}       one file
DELETE /api/v1/storage/{key}       the file, removed
```

The key is the rest of the path, so a file may live in a folder. The
bytes of an upload are the body of the request and the key is in the
query string (`?key=holiday/beach.jpg`), so a file that is not text
survives the trip. A bucket is not written to by the platform — the
answer is a signed URL the client uploads to — and the disk takes the
bytes as they are.

The bytes of a file are served too, and the route says where they come
from:

```
GET /api/v1/storage/{key}?raw=1       the file itself
GET /api/v1/storage/{key}?download=1   the grant: where to fetch it
```

`?raw=1` is the file: the bytes, with the file's own content type. On
the disk the platform reads it; in a bucket the bytes are the bucket's
to give, so the answer is a redirect to its signed URL. `?download=1` is
the grant instead — `{ "key": …, "url": …, "method": "GET", "headers": {},
"expiresIn": … }` — and the URL is where the bytes are: the named
`local.publicUrl` if the operator gave one, the platform's own route
when they did not, and the bucket's signed URL when the files are in a
bucket. A `publicUrl` that is not an `http://` or `https://` URL is
refused by the document, and an empty one is left out of it.

A relative `local.basePath` is resolved against the app's own directory,
beside its database, so two apps never share a directory.

Reading and writing files are two scopes of their own — `files:read` and
`files:write` — because a file may be a person's document and the rows
may not be.

### 4.4 `config.email` ✅

```json
"config": {
  "email": {
    "enabled": true,
    "provider": "smtp",
    "host": "smtp.example.com",
    "port": 587,
    "from": "hello@example.com",
    "user": "hello@example.com",
    "password": "…",
    "secure": false
  }
}
```

**The provider decides what the block may say.** `provider` is required,
and it is one of seven:

| provider | its own fields | the one it cannot do without |
|---|---|---|
| `smtp` | `host`, `port`, `user`, `password`, `secure` | `host` |
| `resend` | `apiKey` | — |
| `postmark` | `apiKey` | — |
| `sendgrid` | `apiKey` | — |
| `mailgun` | `apiKey`, `domain` | `domain` |
| `ses` | `apiKey`, `region` | `region` |
| `brevo` | `apiKey` | — |

Every provider also has `enabled`, `provider`, `from` and `replyTo`. A
field of another provider is refused, with its path: a Twilio account
number in a Resend configuration is a credential nobody can use. The
API key is not among the fields a provider cannot do without — it
comes from the environment (`SECRET_EMAIL_API_KEY`), and a document
that leaves it out is complete once the environment has spoken.

> ✅ **Two of its fields are secrets the platform knows.** `apiKey` and
> `password` are named in §10, so they are redacted, named in the list of
> secret paths, and held to the `meta.includesSecrets` promise like any
> other secret. The rest of the block is left as it is written: the
> block is typed, not flattened, so what went in comes back out.

### 4.5 `config.acl` ✅

```json
"config": {
  "acl": {
    "enabled": true,
    "rules": [
      {
        "id": "own",
        "name": "a user may change their own row",
        "permissions": ["user:todos:update"],
        "check": { "owner": "{{user}}" },
        "result": { "owner": "{{user}}" },
        "effect": "allow"
      }
    ]
  }
}
```

`enabled` and `rules` are the whole block. The rules are the whole of §6.

**An app with no rules is open.** ✅ A configuration with no rules, or with
the rules switched off, allows everything: the app has not said otherwise.
⚠️ This is the one default worth being careful with — a document written by
a model that forgets the rules has written an app that anyone may change.

> ◐ **The platform does not warn about it.** `nanobase validate` reports
> what is wrong with a document, and an app with no rules is not wrong —
> a public read-only app is a legitimate app. But a document with an
> `auth` block, and rows with an owner, and no rules at all, is almost
> certainly a mistake, and it is the mistake a model makes. The warning
> will be: an app with auth, with rules switched off, is one nobody
> thought about.

### 4.6 `config.cors` ✅

```json
"config": {
  "cors": {
    "enabled": true,
    "origins": ["https://app.example.com"],
    "allowCredentials": true,
    "maxAge": 600
  }
}
```

| key | type | what it is |
|---|---|---|
| `enabled` | boolean | whether this app has a policy of its own. Off means the platform's policy applies |
| `origins` | string[] | the origins allowed. `"*"` allows any origin |
| `allowCredentials` | boolean | whether a browser may send credentials |
| `maxAge` | integer | how long a browser may cache the preflight answer, in seconds. Ten minutes by default |

An app with CORS switched off inherits the platform's policy. An app with
it switched on and no origins listed allows nothing.

### 4.7 `config.api` ◐

```json
"config": { "api": { "pageSize": 20, "maxLimit": 100, "maxBodyBytes": 262144 } }
```

| key | type | what it is |
|---|---|---|
| `pageSize` | integer | the rows a list returns when the caller does not ask for a number. 20 |
| `maxLimit` | integer | the most rows a list may return. 100 |
| `maxBodyBytes` | integer | the most a request body may be. 262144 (256 KiB) |

---

## 5. `schema` ✅ ◐

```json
"schema": {
  "todos": {
    "columns": {
      "title": { "type": "text", "notNull": true },
      "rank":  { "type": "integer", "primary": true, "autoIncrement": true },
      "email": { "type": "text", "unique": true }
    }
  }
}
```

### 5.1 Collections

The name of a collection must match `[a-z][a-z0-9_]{0,62}` ◐ and must not
be one of the reserved names in §9.

### 5.2 Columns

| key | type | what it is |
|---|---|---|
| `type` | string | one of the six types below. Required |
| `primary` | boolean | the column the row is identified by |
| `autoIncrement` | boolean | the platform gives the column a number |
| `notNull` | boolean | the column may not be empty |
| `unique` | boolean | no two rows may share a value in it |
| `default` | any | ✅ the value a row gets when the caller leaves it out. It has to be a value the column can hold — a `text` column's default is a string, an `integer` column's is a whole number |

### 5.3 The six types ✅

| type | aliases accepted | holds |
|---|---|---|
| `integer` | `int`, `bigint` | a whole number |
| `real` | `number`, `float`, `double`, `numeric`, `decimal` | a number with a fraction |
| `text` | `string`, `varchar`, `char` | words |
| `boolean` | `bool` | true or false |
| `datetime` | `timestamp`, `date` | a moment, written as `2026-11-06T12:30:00Z` |
| `json` | `jsonb` | anything |

The alias is accepted on the way in; the canonical name is what the
platform writes back.

**The columns are a promise the platform keeps.** ✅ The platform stores a
row as a document, and the columns are checked on the way in: the type of
a value, and whether a `notNull` column without a default is missing. A
row that does not fit is refused with `400`, and the refusal names the
field:

```
todos.count: 3 does not fit a integer column
```

The check is made in the service, so it is made whoever writes the row —
through the API, through the CLI, or through the `data` block of a
document. A collection the app does not declare is not checked: the
platform does not know what its rows may hold.

> ✅ **`unique` is a promise the platform keeps too.** A column declared
> `unique` may not have the same value in two rows: the row is looked up
> before it goes in, and a row that would make two the same is refused
> with `409`.
>
> ```
> another row of todos already has that title
> ```

---

## 6. The rules language ✅ ◐

The rules are the app's policy. They say who may do what to which rows,
and what those rows may become.

A rule has **exactly these keys**. A key that is not one of them is an
error — a misspelled `check` that is quietly ignored is a rule that
quietly allows more than it looks like it allows.

| key | required | what it is |
|---|---|---|
| `id` | yes | the rule's own name. Unique in the app |
| `name` | no | what the rule is for, in words. Shown to whoever reads the app |
| `permissions` | yes | what the rule is about. At least one |
| `check` | no | the row **as it is** — which rows this caller may touch |
| `result` | no | ✅ the row **as it will be** — what the caller may make of it |
| `fields` | no | ✅ which fields of the row the caller may read and write |
| `effect` | no | `allow` (the default) or `deny` |

> ✅ **The rule's keys are checked.** `uflite`, the evaluator, refuses
> a rule with a key it does not know, and so does the document reader,
> which checks each rule against the same list: a rule with `chek`
> instead of `check` is refused, rather than being a rule with no
> condition — which matches every row. `result` and `fields` are known
> but not yet enforced: the rule is understood, it just does not do what
> it says yet.

### 6.1 `permissions` ✅

Each permission is three parts, separated by colons:

```
role:resource:method
```

| part | values |
|---|---|
| role | `owner` · `admin` · `user` · `public` · `*` |
| resource | a collection name, or `*` for all of them |
| method | `list` · `view` · `create` · `update` · `delete` · `*` |

- **`list`** — the rows of a collection, as a list.
- **`view`** — one row.
- **`create`** — a row that does not exist yet.
- **`update`** — a row that does.
- **`delete`** — taking a row out.

`*` matches any one part. `user:*:*` is every method on every collection
for a user; `*:todos:*` is every method on one collection for everybody.

**The roles are the caller's roles.** `owner` is the platform's owner — the
person who wrote the rules, and who is above them. `admin` is a
credential with the platform's `admin` scope. `user` is everybody else:
a person signed in to the app, or a key limited to the app. `public` is
a holder of the app's **publishable key** — the key that is in the
clear and may be put in a front end, which reads the rows and writes
nothing. ◐ `anonymous` is a caller with no credential at all.

> ✅ **The owner and an admin are above the rules entirely.** They are
> not "allowed by a rule" — they are not subject to the rules at all,
> and no rule can refuse them. A rule that says `owner` in its
> permissions is therefore a rule that never fires. `*` is the way to
> mean "everybody, including the owner and an admin", and it does not
> fire for them either.
>
> ◐ **A caller with no credential is `anonymous` today**, and the rules
> see it as a fourth role. What is missing is the route: there is no
> per-app sign-in, so there is no anonymous caller to speak of yet.

### 6.2 `check` — the row as it is ✅

A check is a filter over the row, so it is written in the same shape as a
query filter:

```json
"check": { "owner": "{{user}}" }
```

`{{user}}` and `{{role}}` are replaced with the caller's own values before
the check is read, so the check is a plain filter over the row by the time
it is judged.

> ✅ **Two placeholders, and only two.** `{{user}}` is the caller's
> identifier — the id of the person signed in, or of the key. `{{role}}`
> is the caller's role: `owner`, `admin`, `user`, `public` or
> `anonymous`. A
> placeholder is the *whole* value: `"owner": "{{user}}"` becomes
> `"owner": "u_42"`, and `"owner": "x{{user}}"` is left alone.
>
> ◐ **There is no `{{app}}`.** An app has one document, one set of
> rules, and one database, so a rule cannot name the app it belongs to.
> That is the point of the app being the unit of deployment — but it
> means a rule cannot be written once and used twice, and it means
> there is no way to write a rule that says "the row must belong to this
> app".

### 6.3 `result` — the row as it will be ✅

`result` is the same shape as `check`, and is judged against the row
**after** the change:

```json
"result": { "owner": "{{user}}" }
```

This is the half that makes a rule a validation and not only a
permission. A rule with `check` but no `result` says "you may touch these
rows". A rule with a `result` says "…and the row may only become this".

> **Why it is a separate key.** One rule often wants only one of the two:
> "you may change a task that is not done" is a `check`; "you may only set
> it to done" is a `result`. Asking one check about both images would also
> forbid repairing a row whose owner is wrong.

**When each is judged.** ✅

| operation | `check` is judged against | `result` is judged against |
|---|---|---|
| create | the row being created | the row being created |
| update / patch | the row **before** the change | the row **after** the change |
| delete | the row before it is removed | — |
| list / view | each row, one decision per row | — |

The post-image for an update is the row as it will be: the stored row
merged with the changes. A `PATCH` that sets `owner` to somebody else is
judged on the row with the new owner in it.

> ✅ **The platform judges the merged row.** A rule's `check` is read
> against the row before the change and its `result` against the row
> after it — the stored row with the changes merged into it. A `PATCH`
> that sets `owner` to somebody else is judged on the row with the new
> owner in it, and a write that breaks a `result` is refused with `403`.
>
> A read is judged by the `check` alone: a `result` says what a row may
> *become*, and a row that is not being changed is not becoming
> anything.

### 6.4 `fields` — which fields ✅

```json
"fields": {
  "email":  { "read": "user", "write": "never" },
  "role":   { "write": "never" },
  "banned": "admin"
}
```

A field's rule is either a single word, meaning *both* read and write, or
an object with `read` and/or `write`.

| word | who |
|---|---|
| `everyone` | any caller, including one with no credential |
| `user` | any caller who is not the owner or an admin |
| `admin` | a credential with the platform's `admin` scope |
| `owner` | the platform's owner |
| `never` | nobody |

A field's rule may also be a **check**, in the same shape as `check`:

```json
"fields": { "email": { "read": { "id": "{{user}}" } } }
```

→ anybody who may see the row may see it, but only your own email is
visible to you.

**The fields the platform keeps for itself.** ✅ A field the caller may not
read is left out of the answer. A field the caller may not write is
refused with `400`, and the refusal names the field:

```
the app's rules do not allow the field "cost" to be written
```

A field no rule mentions is not restricted: the rules are about what
they say, not about everything they do not say.

> ✅ **The shape of a field rule is checked, and so is its meaning.** A
> field rule that says nothing — `{}` — is refused; a field the platform
> keeps for itself — `id`, `createdAt`, `updatedAt` — may not be closed
> by the app; and a word that is not one of the five is refused.
>
> **How the rules about one field compose.** The strictest wins: a rule
> that says a field is `never` beats a rule that says everybody may read
> it. A rule with `effect: "deny"` is absolute — its own field rule
> decides, whatever any other rule grants. Every check anybody asked
> for must accept the row.

**When several rules speak about one field, the strictest wins.** ✅ This
is the same rule as `effect: "deny"`: a rule that says a field is
`never` beats a rule that says everybody may read it. A field that no
rule mentions is not restricted — the rules are about what they say, not
about everything they do not say.

So the rules compose like this, for one field and one direction:

| | a rule says `never` | a rule says `admin` | a rule says `user` |
|---|---|---|---|
| the result | nobody | the owner and an admin | everybody but the owner and an admin |

and a rule with `effect: "deny"` makes its field rule absolute: the field
is not readable, or not writable, no matter what any other rule grants.

> ✅ **The built-in defaults are the platform's, not the app's.** The
> defaults in §6.7 are applied by the platform to the user record, and an
> app's own rule about the same field is the *stricter* of the two — the
> platform never opens a field an app has closed, and an app may close
> one the platform has open.

### 6.5 `effect` ✅

`allow` or `deny`. A rule with `"effect": "deny"` refuses whatever the
other rules say: **a deny beats every allow**, and nothing matching means
denied.

### 6.6 The operators a check may use ✅ ◐

A check is a filter, so it is written with the operators the query
filter understands:

```
$eq  $ne  $gt  $gte  $lt  $lte  $in  $nin  $exists
$and  $or  $not
```

Nothing else. There is no `$where`, no function and no expression: a check
is data, and data cannot run.

> ✅ **The platform refuses the others.** A check that names an
> operator outside the list is refused, with the path of the operator
> that is not allowed — `config.acl.rules[0].check.n.$like: is not an
> operator a check may use`. The same rule is applied to a `result`.
>
> ◐ **Two corrections to what the platform used to do.**
>
> **1. `$like` is not a check operator.** It is a *query* operator — the
> runtime API understands it, and `?name[$like]=ali%` works. The ACL
> evaluator is a different filter, and it has no `$like`: a check with
> `$like` fails with `filterOps.$like is not a function`. The two
> languages are close but not the same, and a check that works in the
> query language is not automatically a check that works in a rule.
>
> **2. The evaluator understands more than this list.** It also accepts
> `$regex`, `$expr`, `$type`, `$mod`, `$elemMatch`, `$all` and `$size`,
> because it is a faithful port of the JavaScript matcher. `$expr` is an
> expression evaluator and `$where` is refused outright with
> `filterOps.$where requires a JavaScript function and cannot run in
> Rust`.
>
> The list above is what this specification **permits**. The platform
> will refuse the others, so that a rule means the same thing on every
> engine and that "a check is data, and data cannot run" is true rather
> than aspirational.

### 6.7 The built-in field rules ◐

The authentication engine's user record has a fixed shape:

```
id  name  email  emailVerified  image  username  displayUsername
isAnonymous  twoFactorEnabled  role  banned  banReason  banExpires
createdAt  updatedAt
```

Four of those are the platform's business, not the app's, and the platform
has rules for them ready:

| field | default |
|---|---|
| `banned`, `banReason`, `banExpires` | `admin` |
| `twoFactorEnabled` | `admin` |
| `role` | readable, **never writable** through the API |
| `email` | your own row, or an admin |
| everything else | whoever may see the row |

So the common case needs no configuration at all. The rules in the
document are for the exceptions.

---

## 7. `data` ✅

```json
"data": { "todos": [ { "title": "write the spec", "done": false } ] }
```

The rows to create when the app is made. A document that carries rows
says so in `meta.includesData`.

A document is **a recipe, not a copy**. Applying it to a target creates
the app, its tables, its rules and its rows. Removing a row from the
document does not remove it from the database — a document only ever
adds.

> ✅ **The rows are written when the app is made.** The `data` block is
> checked against the `schema` — the types, the `notNull` columns — and
> then written, collection by collection, into the app's own database.
> The rows go in before the platform is saved, so that a row the
> database refuses does not leave an app behind with half its rows: the
> app is taken away again and the refusal is reported.

---

## 8. The API an app exposes ✅ ◐

The document above describes the app; the app answers on
`/api/v1`. The app is named by a header, and the collection by the path:

```
x-nanobase-app: todos
```

| route | what it does |
|---|---|
| `GET /api/v1/{collection}` | the rows — `?$limit=…&$skip=…&field=…&field[$op]=…` |
| `POST /api/v1/{collection}` | put a row in. `201`, with a `Location` |
| `GET /api/v1/{collection}/{id}` | one row |
| `PUT /api/v1/{collection}/{id}` | the row, replaced |
| `PATCH /api/v1/{collection}/{id}` | the fields given, changed |
| `DELETE /api/v1/{collection}/{id}` | the row, removed |
| `GET /api/v1/health` | open. `{ok, version, timestamp}` |

A list is `{"total": 42, "limit": 20, "skip": 0, "data": []}`, where
`total` counts the rows the caller may see — after the app's rules, before
the page is cut.

An error is
`{"name": "NotFound", "message": "…", "code": 404, "className": "not-found", "errors": {}}`.

> ◐ **`/api/v1/auth` is not there yet.** The app's own sign-in belongs
> under the same prefix, beside the collections it protects, and the
> platform's authentication engine is ready to answer it — but it is not
> mounted, and there is no per-app signup or sign-in route today.
>
> ◐ **The list has no `$sort` and no `$select`.** A list is in the order
> the database gave it, and it is every column. Both are wanted, and
> both are small.
>
> ◐ **`PUT` replaces the whole row.** A `PATCH` changes the fields it
> is given and leaves the rest; a `PUT` is the row, and the fields the
> body does not name are gone. The row keeps its id, and the fields
> the server owns — the id, and the times the row was made and changed
> — are carried over, because a caller may not set them. The row as it
> will be is the row the app's rules are judged against, and it is the
> row that is checked against the columns the app declares: a
> `notNull` column the body leaves out is a column the row will not
> have.

---

## 9. The reserved names ✅

Some names belong to the platform and may not be a collection's or a
column's:

| name | why |
|---|---|
| `auth` | the app's own sign-in lives at `/api/v1/auth` |
| `storage` | the app's files live at `/api/v1/storage` |
| `health` | the health check lives at `/api/v1/health` |
| `platform` | the platform's own surface lives at `/api/v1/platform` |
| `management` | the management surface lives at `/api/v1/management` |
| `id` | the platform gives every row one |
| `createdAt` | the platform writes it |
| `updatedAt` | the platform writes it |

A document that uses one is refused, with the reason in the message.

> ✅ **They are refused in the document too.** A document may not declare
> a collection called `auth`, `storage`, `health`, `platform` or
> `management`, and it may not
> declare a column called `createdAt` or `updatedAt`:
>
> ```
> schema.auth: is a name the platform keeps: a collection may not be called "auth"
> schema.todos.columns.createdAt: is a field the platform keeps: a column may not be called "createdAt"
> ```
>
> The one exception is a column called `id` that is the collection's
> **primary key**: that one *is* the platform's id, and saying so is how
> a document asks for a numbered key:
>
> ```json
> "schema": { "todos": { "columns": { "id": { "type": "integer", "primary": true } } } }
> ```
>
> They are refused at the API as well: a request for `/api/v1/auth` is a
> `404`, and a write that carries `id`, `createdAt` or `updatedAt` is a
> `400` — the server owns those fields, and a caller does not set them.

---

## 10. Secrets ✅

**A document may hold a secret, but it should not.** A secret is a
password, a token, a client secret or a key. The fields that may hold one:

| path | what it is |
|---|---|
| `config.database.url` | when it carries a password |
| `config.database.token` | the credential, when it is not in the URL |
| `config.auth.database.url` | when it carries a password |
| `config.auth.database.token` | the credential, when it is not in the URL |
| `config.auth.secret` | the key the app's sessions are signed with |
| `config.auth.providers.<name>.clientSecret` | the provider's secret |
| `config.storage.s3.accessKey` | the bucket's key |
| `config.storage.s3.secretKey` | the bucket's secret |
| `config.email.apiKey` | the mail key |
| `config.email.password` | the mail password |

The two mail fields are the only secrets in a block the platform does not
read: `config.email` is free-form JSON today (§4.4), and the platform
still knows which of its fields are credentials.

**The way to write a document that holds no secret** is to leave the field
empty and let the environment fill it. The names are fixed:

| variable | fills |
|---|---|
| `SECRET_JWT_SECRET` | `config.auth.secret` |
| `SECRET_DATA_DB_URL` | `config.database.url` |
| `SECRET_DATA_DB_TOKEN` | `config.database.token` |
| `SECRET_AUTH_DB_URL` | `config.auth.database.url` |
| `SECRET_AUTH_DB_TOKEN` | `config.auth.database.token` |
| `SECRET_S3_ENDPOINT` | `config.storage.s3.endpoint` |
| `SECRET_S3_ACCESS_KEY` | `config.storage.s3.accessKey` |
| `SECRET_S3_SECRET_KEY` | `config.storage.s3.secretKey` |
| `SECRET_EMAIL_API_KEY` | `config.email.apiKey` |
| `SECRET_<PROVIDER>_CLIENT_ID` | `config.auth.providers.<provider>.clientId` |
| `SECRET_<PROVIDER>_CLIENT_SECRET` | `config.auth.providers.<provider>.clientSecret` |

**What the platform does with a secret:**

- **It redacts it.** An export and the API answer leave the value out and
  say which paths hold one. The owner may ask for them with
  `?includeSecrets=true`; a program holding a key may not.
- **It says so in the file.** `meta.includesSecrets` is true when the
  document holds one, and false when it does not.

> ✅ **The file is held to it.** A document that carries a secret and
> says `includesSecrets: false` is **refused**, and the refusal names
> the path: `config.auth.secret: is a secret, and the document says
> meta.includesSecrets is false`. The platform already knows every secret
> path in the document — it redacts them, and it names them — so the
> check is: read the document, count its secret paths, and refuse the
> file if the flag and the paths disagree.
>
> A secret that comes from the environment is not the file's to answer
> for: the file says nothing about it, and the platform sets the flag
> when it puts one in.

**A configuration applied through the management surface keeps the
secrets it cannot show.** `PUT /api/v1/management/config` lays the
caller's configuration over the application's own: the sections the
caller names are theirs, the sections they do not name stay, and a
secret the caller does not change stays too — the platform never shows
a secret, so a caller cannot send it back, and one that sends back what
it was shown is taken at its word. A client that reads the configuration
and writes it back does not lose the password it was never given.

### 10.1 A reference to a secret ✅

A document may **point at** a secret instead of carrying it. The
pointer is the exact text `${SECRET_NAME}` — the name of a variable in
an approved source, and nothing else:

```json
{
  "config": {
    "database": {
      "type": "postgres",
      "url": "postgres://host/db",
      "token": "${SECRET_DATA_DB_TOKEN}"
    }
  }
}
```

- The pointer is resolved **inside `config`**, and only there: a row
  may hold a `${...}` of its own, and that is the row's business.
- The name must begin with `SECRET_`. A pointer to anything else —
  `${TOKEN}`, `${config.auth.secret}` — is **refused**, and the refusal
  names the field it is in.
- The value comes from an **approved source**: the environment for the
  server (`Secrets::from_env()`), and whatever an embedder hands the
  API (`Api::with_secrets`). There is no other source.
- A pointer with no value behind it is **refused before the apply**,
  with the path of the field that names it. A configuration that points
  at a secret that is not there is a configuration that cannot work,
  and saying so is better than storing the pointer and failing later.
- The redaction keeps the **pointer**: an export that holds
  `${SECRET_DATA_DB_TOKEN}` is still a document somebody can use, and
  one that holds an empty credential is not.
- The resolved value is the platform's to hold. It lives in the
  application's own document, and it is never in a revision, in a
  history entry, in a log, in an error or in a diagnostic.

**A reference is not a secret value.** `meta.includesSecrets` is about
values: a document that only points at its secrets does not set the
flag, and the platform does not add the path of a pointer to the list
of the secret paths. The pointer is a name, and a name is not a
secret.

The document the platform **holds** is a different matter: when the
pointer is followed, the value is in it, and the platform says so. The
file told the truth about itself, and the platform is honest about what
it is holding.

---

## 11. The history of a configuration ✅

Every apply is recorded as a revision. A revision holds:

| field | what it is |
|---|---|
| `id` | its own name |
| `app` | the application it belongs to |
| `createdAt` | when it was made |
| `author` | who made it |
| `version` | the version of the configuration |
| `checksum` | a digest of the configuration it holds |
| `summary` | what the change was, in a line |
| `status` | `applied`, or `rolled-back` |
| `config` | the configuration as the world sees it |
| `secrets` | the paths that held a secret |

**A revision holds no secret.** The configuration it holds is redacted
the way the rest of the world sees it, and `secrets` is a list of
*paths* — `config.database.token`, `config.database.url` — not values.
The secret stays in the application's own document, where it was, and
the path is the only thing remembered about it.

### 11.1 The plan

`POST /api/v1/management/config/plan` answers what an apply would do,
and writes nothing down. It says whether the configuration is valid, and
if it is not, why. If it is, it says the paths that would change, the
values as the world sees them, and the services the change would touch.

### 11.2 The check

`POST /api/v1/management/config/check` asks two questions about a
proposed configuration, and it answers them apart on purpose:

| question | the answer |
|---|---|
| is the configuration valid? | `valid`, and `issues` when it is not |
| do the services it touches answer? | `checks` — one entry per service |

**A configuration can be valid and still not work.** A document that
points at a database that is not there passes every check the platform
can make on the document itself, and the answer says so: the check is
`{"service":"database","ok":false,"detail":"could not connect to
postgres://db.example.com/todos"}`. Nothing is refused for that — the
caller asked whether it would work, and the answer is no. The storage
is asked in the same way: `{"service":"storage","ok":false,"detail":
"the bucket photos did not answer"}`.

A check is three things, and the three are kept apart:

| `ok` | what it means |
|---|---|
| `true` | the service answered |
| `false` | the service was asked and did not answer; `detail` says why |
| `null` | the platform could not ask — this build cannot open a database |

**A check holds no secret.** The driver says what it was given, and
what it was given may be a password, so the credentials are taken out
of the message before it is kept. The same goes for the storage: the
message a bucket sends back may carry the key it was given, so the
secrets the proposed configuration holds — the database token, the
bucket's access key and secret key — are taken out of every answer
before it is shown.

**The host opens the service.** The platform does not know where an
app's files live, so it asks the host: the host opens the proposed
configuration — in the app's own directory — and says whether it
answered, and with how many objects. A build with no way to open a
storage says that it cannot say, rather than saying the storage is
fine.

Nothing is written down: the check is the answer to "will this work?",
asked before anybody commits to it.

### 11.3 The apply

`POST /api/v1/management/config/apply` — and `PUT /config`, which is the
same apply — makes the change and records it. The application and the
revision are written together: a store that cannot take them leaves the
application exactly as it was, and the answer says the apply failed. A
half-applied configuration is not a state this platform is in.

### 11.4 The rollback

`POST /api/v1/management/config/rollback` applies an earlier revision
again. It is a revision of its own, so the history is never erased.

The revision holds the configuration as the world sees it, so laying it
over the application's own keeps the secrets the application still has —
a rollback does not take the credentials away. The secrets the revision
held and the application no longer has cannot be restored, because the
value was never written down. The answer says so, in `missingSecrets`:
the paths the caller has to give again.

### 11.5 The history

`GET /api/v1/management/config-versions` lists the revisions of the
selected application, newest first. `GET
/api/v1/management/config-versions/{id}` reads one of them. One
application's history is never another's.

---

## 12. The change plan that is kept ✅

`POST /api/v1/management/config/plan` answers and forgets. A plan that
is **kept** is a proposal: it says what an apply would change, it is
written down, somebody else can look at it, and it is applied later or
not at all.

| route | what it does |
|---|---|
| `POST /api/v1/management/config-plans` | make a plan out of a proposed configuration |
| `GET /api/v1/management/config-plans` | the plans of the selected application, newest first |
| `GET /api/v1/management/config-plans/{id}` | one plan, with the configuration it proposes |
| `POST /api/v1/management/config-plans/{id}/apply` | apply the plan, and record it |

A plan holds:

| field | what it is |
|---|---|
| `id` | its own name |
| `app` | the application it belongs to |
| `createdAt` | when it was made |
| `author` | who made it |
| `status` | `pending`, or `applied` |
| `stale` | whether the configuration it was made against is still in force |
| `summary` | what it would change, in a line |
| `services` | the services it would touch |
| `changes` | the paths it would change, and what they would change from and to |
| `baseChecksum` | a digest of the configuration that was in force when it was made |
| `targetChecksum` | a digest of the configuration it proposes |
| `config` | the configuration it proposes, as the world sees it |
| `secrets` | the paths that hold a secret in it |
| `checks` | what was checked when it was made, and what answered |
| `revision` | the revision the apply made, once it has been applied |

**A plan holds no secret.** The configuration it holds is redacted the
way the rest of the world sees it, and `secrets` is a list of *paths* —
`config.database.token`, `config.database.url` — not values. A
proposal that would *change* a secret — that would put a new password,
a new token, a new URL with a password in it — cannot be written down
at all: the platform refuses it with `422` and names the field,
because a plan that cannot be applied without a secret it does not
hold is not a plan. A secret the application already holds is not a
change: it stays where it is, and the plan does not carry it. Give
the secret by reference (`${SECRET_NAME}`) instead: the plan keeps the
reference — a name, not a secret — and the reference is resolved when
the plan is applied.

**A plan says what answered when it was made.** The `checks` are the
connectivity check of the change, kept beside it: the same check
`POST /config/check` makes, made once and written down. A proposal
that points at a database that is not there is still a proposal — a
plan is not refused for a service that did not answer — and this is
where the reader finds out that it did not. The check is a snapshot:
it says what answered when the plan was made, and the plan's own guard
is still its checksum, because a configuration that has moved on is a
plan about something that is no longer there.

**`changes` says what would happen; `config` says what is proposed.**
The changes are the paths that would change and the values as the
world sees them — the same answer `POST /config/plan` gives, and the
same answer the apply of the plan gives. The configuration is the
proposal itself: it is what the plan lays over the application's own
when it is applied, and a reference to a secret stays the reference it
is, because it is resolved at that moment and not before.

**A plan that has gone stale is not applied.** A plan is made against
the configuration that is in force at the time. When the configuration
in force has moved on, the plan is about something that is no longer
there: it says `stale`, and applying it is refused with `409`.

**The apply of a plan is an apply.** The proposal is laid over the
application's own, the way the caller's own proposal would have been,
and the result is recorded as a revision of its own: the application,
the revision and the plan are written down together, so they never
disagree about what happened. The plan then says `applied` and names
the revision it made. A plan is applied once: applying it again is
refused with `409`.

One application's plans are never another's: the plan is the
application's own, and the header that names the application names the
plans too.

---

## 13. The configuration cache ✅

The platform store stays the source of truth. The cache is a copy of
what the store last said, and it is never the authority.

**The key carries the application and the revision.** An entry is read
at one revision and is only served at that revision: after an apply,
the entry from the earlier revision describes a configuration that is
no longer in force, and it is not served.

| what | what it does |
|---|---|
| `nanobase/src/cache.rs` | the cache: one entry per application and revision, the configuration as the world sees it, and its checksum |
| `nanobase/src/service.rs` | the reading of it: a miss reads the platform, and an apply replaces what was kept |
| `nanobase/tests/config_cache.rs` | the tests: the miss, the stale entry, the isolation, the apply, the failed write and the revision key |

**A miss reads the platform again**, for the application that was
asked about and no other: the key is the application's own id, so one
application's configuration is never served for another's.

**An apply replaces what was kept.** The configuration that was applied
is put in the cache under the revision that applied it, so the next
read is a hit and the read of an earlier revision is not.

**A write that fails leaves nothing behind.** The apply is taken back,
the revision is removed, and the cached configuration is forgotten: the
configuration in force is the one that was there before, and a cache
that served the one that was never applied would be lying.

**A document that changes is a document that is read again.** Changing
an application, patching it, removing it, or reading the platform from
the store again all forget what was cached: the copy is of something
that may no longer be true.

**The cache holds no secret.** It holds the configuration as the world
sees it — the redacted one — so a cache that is dumped, logged or
shared carries nothing that has to be kept.

---

## 14. Worked examples

### 13.1 A todo app

The smallest useful app: one collection, one rule, nothing hidden.

```json
{
  "meta": { "configVersion": 1, "includesData": false, "includesSecrets": false },
  "app": { "name": "todos", "type": "local" },
  "config": {
    "auth": { "features": { "emailPassword": true } },
    "database": { "type": "sqlite" },
    "storage": { "type": "local" },
    "acl": {
      "enabled": true,
      "rules": [
        {
          "id": "own",
          "name": "a user may do everything to their own tasks",
          "permissions": ["user:todos:*"],
          "check": { "owner": "{{user}}" }
        },
        {
          "id": "anybody-may-read",
          "name": "anybody may read a task",
          "permissions": ["*:todos:list", "*:todos:view"],
          "effect": "allow"
        }
      ]
    }
  },
  "schema": {
    "todos": {
      "columns": {
        "title": { "type": "text", "notNull": true },
        "done": { "type": "boolean", "default": false },
        "owner": { "type": "text" }
      }
    }
  }
}
```

### 13.2 A multi-tenant app

Several organisations, each with its own rows, and a field that only the
owner of a row may see.

```json
{
  "meta": { "configVersion": 1, "includesData": false, "includesSecrets": false },
  "app": { "name": "crm", "type": "remote" },
  "config": {
    "auth": {
      "features": { "emailPassword": true },
      "database": { "type": "postgres", "provider": "neon", "url": "" }
    },
    "database": { "type": "postgres", "provider": "neon", "url": "" },
    "acl": {
      "enabled": true,
      "rules": [
        {
          "id": "member",
          "name": "a member may work on the rows of their own organisation",
          "permissions": ["user:invoices:*"],
          "check": { "org": "{{user}}" },
          "result": { "org": "{{user}}" }
        },
        {
          "id": "no-moving-between-orgs",
          "name": "a member may not move a row to another organisation",
          "permissions": ["user:invoices:update"],
          "check": { "org": "{{user}}" },
          "result": { "org": "{{user}}" },
          "effect": "deny"
        },
        {
          "id": "owner-only",
          "name": "the cost of a row is for the organisation's owner",
          "permissions": ["user:invoices:list", "user:invoices:view"],
          "check": { "org": "{{user}}" },
          "fields": { "cost": { "read": "admin" }, "margin": { "read": "admin" } }
        }
      ]
    }
  },
  "schema": {
    "invoices": {
      "columns": {
        "org":     { "type": "text", "notNull": true },
        "total":   { "type": "real" },
        "cost":    { "type": "real" },
        "margin":  { "type": "real" }
      }
    }
  }
}
```

Note the `result` in the first rule — a member may change a row of their
own organisation, and may not move it to another one — and the explicit
`deny` rule, which is not needed here but shows the shape.

### 13.3 A public read-only app

No auth, no rules, one table. The simplest app there is, and the one that
shows why an app with no rules is open.

```json
{
  "meta": { "configVersion": 1, "includesData": false, "includesSecrets": false },
  "app": { "name": "prices", "type": "local" },
  "config": {
    "database": { "type": "sqlite" },
    "acl": { "enabled": false, "rules": [] }
  },
  "schema": {
    "prices": { "columns": { "sku": { "type": "text" }, "price": { "type": "real" } } }
  }
}
```

---

## 15. Writing one

The rules, in order:

1. **Start from the name.** The name is the address; keep it short and
   lower-case.
2. **Choose the database.** `sqlite` for a local app, `memory` for
   nothing at all, and a serverless provider for an app that runs
   somewhere else. If the URL cannot say which cloud, say it in
   `provider`.
3. **Leave the secrets empty.** Put the name in the environment, not the
   value in the file. A document with a secret in it says
   `meta.includesSecrets: true` — and a document that says false and has
   one is refused.
4. **Declare the collections.** The columns are the promise the platform
   makes about the rows.
5. **Write the rules last, and read them as sentences.** "A user may
   change a task that is not done" is a `check`. "…and it may only become
   done" is a `result`. "…and the cost is not in the answer" is a
   `fields`.
6. **Check it.** `nanobase validate app.json` reports every problem at
   once, each with the path of the field it is in.

**A document to hand to a model.** The model writes the document; the
user imports it. Four things make that work:

- **The whole policy is in the document.** A model that cannot express
  the rule cannot write it down, and a rule that is not written down is
  not a rule. So `check`, `result` and `fields` are the vocabulary, and
  they are the only ones.
- **The document is checked before it is applied.** Every problem is
  reported at once, with the path of the field it is in, so a model that
  gets one wrong is told exactly what and where.
- **A mistake is refused, not absorbed.** An unknown key is an error, and
  a rule with a misspelled key is an error. The document says what it
  means, or it is not read.
- **The document is portable.** It carries its own database, its own
  auth, its own secrets and its own rules, so the same file applied
  twice makes two apps that share nothing.

**The one thing to be careful of.** An app with no rules is open. A
model asked for "a todo app with users" and given no rules to write
will produce a document where every user may read and change every
row. The rules are the part of the document that needs the most care,
and §6 is the part to read before writing them.

---

## 16. Checking one

```console
$ nanobase validate todos.json
```

Every problem is reported at once, with the path of the field it is in:

```console
todos.json: ok
  app       todos (local)
  database  postgres (neon)
  storage   local
  auth      enabled
  schema    1 collection(s)
```

and, when there are problems:

```console
$ nanobase validate todos.json
nanobase: 3 problem(s)
  config.database.provider: unknown provider "neon-postgres"
  schema.todos.columns.due.type: unknown type "date-time"
  app.name: is required
```

The same problems, in the platform's own envelope, are what the API
answers with:

```json
{
  "name": "Unprocessable",
  "message": "3 problems",
  "code": 422,
  "className": "unprocessable",
  "errors": {
    "config.database.provider": "unknown provider \"neon-postgres\"",
    "schema.todos.columns.due.type": "unknown type \"date-time\"",
    "app.name": "is required"
  }
}
```

The same check runs on the way in: `nanobase app import`, `POST /api/apps`
and a clone all refuse a document that does not pass it.

> ◐ **The command line does not print the envelope.** It prints a
> summary of the app and, when there is something wrong, one line per
> problem — readable, but not the machine-readable form an editor or a
> pipeline wants. `--json` will print the envelope instead.
