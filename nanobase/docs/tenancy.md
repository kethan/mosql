# Tenancy — organizations, teams and the ownership model

**Status:** a decision record, not an implementation. Nothing here is
built yet; §7 says what exists today and what the first step is.

**Companion:** [architecture.md](architecture.md) — the target
architecture and the implementation contract.

---

## 1. The decision in one page

| Question | Decision |
|---|---|
| Is Nanobase language-independent? | **Yes.** It is a backend service, not a Rust framework an application integrates into its own codebase. |
| Do official SDKs ship? | **Later**, and only as convenience wrappers — never as required dependencies. |
| Organizations | **Yes.** Ownership and collaboration get them. |
| Organization membership and roles | **Yes.** |
| Application-level permissions | **Yes.** |
| Teams | **Not initially.** They solve grouping and delegation, which membership and application permissions already cover. |
| Billing per organization | **Later.** |
| A personal organization for every user | **Yes.** |

The key distinction: **organizations solve ownership and collaboration;
teams solve grouping and permission delegation.** Build the former into
the foundation, and defer the latter.

---

## 2. Language independence

Nanobase is a **language-independent backend service**. A Go backend, a
Node.js application, a Zig program and a browser front end all talk to
the same Nanobase, and none of them needs Nanobase in its own language:

```
GET /api/v1/users
X-Nanobase-App: app_001
Authorization: Bearer <token>
```

The client language does not matter.

**Rust is an implementation choice for Nanobase, not a requirement for
its users.** The public contract is language-neutral:

- HTTP/HTTPS and JSON.
- The standard REST methods and status codes.
- Documented authentication and authorization.
- Consistent pagination and error envelopes.
- Stable API versioning.
- An OpenAPI specification.

SDKs may come later. They are wrappers over that contract, and an
application that prefers raw HTTP is not doing anything wrong.

**One distinction to keep.** This makes Nanobase's *APIs*
language-independent. It does not make server-side custom methods
executable in Go, Node.js or Zig. That would need its own execution and
runtime design — a sandbox, a resource budget, a language-neutral
intermediate representation — and it is a separate decision from the one
recorded here.

---

## 3. Why organizations, and why not teams yet

There are three possible models for who owns an application.

### Option A — simple ownership

```text
User
└── Applications
```

Simple, and it becomes restrictive the moment two people have to
manage the same applications.

### Option B — organization-based ownership

```text
User
└── Organization
    ├── Members
    ├── Roles
    ├── Settings
    └── Applications
```

**This is the recommendation.** It supports the individual developer, the
company and the shared client alike, without a second hierarchy.

### Option C — organizations and teams

```text
Organization
├── Team A
│   ├── Members
│   └── Applications
└── Team B
    ├── Members
    └── Applications
```

Useful for a large organization that needs groups — engineering,
marketing, operations, external contractors — but it brings team
membership, application assignment, inherited permissions and
permission-conflict rules with it.

### Why organizations earn their place

Someone who builds Nanobase applications for three purposes — personal
projects, a startup, a client's business — should not own all of them
as one person. Without organizations, every application belongs to one
user, and sharing ownership, transferring an application and managing
access all become awkward. With organizations:

- A personal organization holds the personal applications.
- A startup organization holds the company's applications.
- A client's organization holds that client's applications.
- Several people collaborate in one organization.
- **The organization owns the application, not the employee.**

### Why teams wait

Teams are a grouping and permission-management feature. They earn their
place when an organization has many applications and needs groups that
own subsets of them. The first version does not need them, because
organization membership and application-level permissions already
cover the work:

| Role | Organization permissions |
|---|---|
| Owner | Full control of the organization |
| Admin | Manage the members and the applications |
| Developer | Manage the applications assigned to them |
| Viewer | Read only |

Teams arrive later as a way of granting these roles collectively, and
they do not change who owns an application.

---

## 4. The ownership model

```text
Platform
├── Users              the platform identities
└── Organizations
    ├── Membership
    ├── Roles
    ├── Ownership
    ├── Settings
    └── Applications
        └── Application services
            Database · Auth · Storage · KV · Email · SMS · …
```

The decisions:

1. **Every user receives a personal organization** automatically.
2. **A user may belong to several organizations.**
3. **An organization owns its applications.**
4. **An application keeps its own database, configuration, keys and
   runtime isolation.** It does not inherit the organization's database
   and never shares one.
5. **Organization membership and application-level permissions are
   separate concepts.** Membership says who may reach the organization;
   an application permission says who may reach that application.
6. **Teams can be introduced later without changing application
   ownership.**

---

## 5. The shape of the API

The organization resources live on the platform surface, because an
organization is a platform object:

```text
GET    /api/v1/platform/orgs
POST   /api/v1/platform/orgs
GET    /api/v1/platform/orgs/:id
PATCH  /api/v1/platform/orgs/:id
DELETE /api/v1/platform/orgs/:id
```

Application management keeps using the header:

```http
X-Nanobase-App: app_001
```

The server resolves the owning organization from the selected
application, and checks the principal's membership in it. The
application is not nested under the organization in the path, for the
same reason the application is not in every path today: one selector,
one place.

---

## 6. What is not decided yet

- **Billing per organization.** Later, and only when there is something
  to bill.
- **Teams.** Later, and only when membership and application
  permissions have proved insufficient.
- **How an application moves between organizations.** The model says
  ownership lives with the organization; the transfer rules — who may
  move an application, and what happens to its keys and its secrets —
  are a separate decision that is not made here.

---

## 7. Where the tree stands

The platform has **one owner** today. The store keeps a `users` list,
but the model allows one user — `create_owner_with` refuses a second
owner, and `Platform::owner()` is simply the first — and the API's
`/api/apps` list is the whole set of applications. There is no
membership and no role.

**The first step is not the organizations.** It is to make sure the
ownership relationship is *reserved* rather than foreclosed:

1. The platform record keeps the application's owning organization id,
   even while there is exactly one organization and one owner.
2. The authorization decision for an application is made through a
   membership check, not through "is this the owner".
3. The application id stays immutable, and the organization id — like
   it — is never taken from a request body as a substitute for the
   resolved context.

Retrofitting ownership, memberships and access control after
applications have accumulated is considerably harder than reserving
the relationship now: the migrations for it touch every row that has
an owner, every key that was issued to one, and every rule that
compared an application to a user.

**The order of work stays the one in
[architecture.md](architecture.md) §17**: the API surfaces first, then
the manifest and configuration foundation, then the application-user
identity — which is the same identity an organization membership
attaches to — and the organizations themselves follow it.
