# Templates

Ready-to-use app documents. Each one is a whole app — its engine, its
rules, its tables and its seed rows — in a single file, and each one is
imported the same way:

```bash
nanobase import templates/todo.json
```

They are the useful corners of the space the generated tests walk: the
combinations a person actually reaches for. The templates are checked
by `nanobase/tests/templates.rs`, which holds each one to the same
contract as every other document — it parses, it matches the schema,
it survives a round trip, and the platform will make an app out of it.

| template | what it is |
|---|---|
| `todo.json` | The smallest app there is: one table, no auth, no rules. |
| `blog.json` | Posts anyone may read and only an admin may write, with a deny rule so the admin is not the only one who can. |
| `notes.json` | Private notes: each person sees only their own. |
| `public-prices.json` | A public, read-only catalogue, for an API with no auth at all. |
| `team-tasks.json` | Tasks for a team, on a hosted database, with object storage and two identity providers. |

## Before you use one

The templates carry no credentials at all — a shared file should not
have any in it. The platform fills a *missing* credential from the
environment, so there is nothing to replace:

| what | where |
|---|---|
| `config.auth.secret` | `SECRET_JWT_SECRET` — the platform generates one if there is none |
| `config.auth.providers.<name>.clientId` | `SECRET_<PROVIDER>_CLIENT_ID` |
| `config.auth.providers.<name>.clientSecret` | `SECRET_<PROVIDER>_CLIENT_SECRET` |
| `config.storage.s3.accessKey` | `SECRET_S3_ACCESS_KEY` |
| `config.storage.s3.secretKey` | `SECRET_S3_SECRET_KEY` |
| `config.database.token` | `SECRET_DATA_DB_TOKEN` |

Two things are not filled from the environment, because they are the
app's own identity rather than a credential, and only you can say what
they are:

- `config.database.url` — where the rows are. `team-tasks.json` has a
  placeholder URL; put yours in.
- `config.storage.s3.bucket` — which bucket. `team-tasks.json` has a
  placeholder name; put yours in.

A provider with no credentials in the environment is reported by
`nanobase app show` as incomplete. The app still works; that provider
simply does not sign anybody in until the credentials are there.

## Adding one

Write the document, put it in this directory, and add a line to the
table above. The test will tell you if it does not fit — an unknown
key, a name nobody can type, a secret value in a shared file.
