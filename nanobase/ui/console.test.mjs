/*
 * The console's own tests.
 *
 * The console is the platform's web interface, and it is the one part
 * of the platform that nothing else checks. These tests load the real
 * page and the real scripts, sign in, and walk every page and every
 * tab: a page that throws throws here.
 *
 *   node --test nanobase/ui/console.test.mjs
 *
 * There is no browser and no dependency: the document is the small one
 * in `testdom.mjs`, and the API is the small model below. What is being
 * tested is the console's own code — the routes it calls, the pages it
 * draws and the way it says when something went wrong.
 */

import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

import { El, Event, parseHtml } from "./testdom.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const read = (name) => fs.readFileSync(path.join(HERE, name), "utf8");

const PAGE = read("index.html");
const CORE = read("console.js");
const PLATFORM_PAGES = read("pages.js");
const APP_PAGES = read("app.js");

// ------------------------------------------------------------- the model --

/** A small platform: an owner, an app, and the things an app holds. */
function model() {
  return {
    user: {
      id: "usr_owner",
      email: "ada@example.com",
      createdAt: "2026-01-01T00:00:00Z",
    },
    accounts: [
      {
        id: "usr_owner",
        email: "ada@example.com",
        createdAt: "2026-01-01T00:00:00Z",
      },
    ],
    apps: [
      {
        id: "app_todos",
        createdAt: "2026-01-02T00:00:00Z",
        secrets: ["config.database.token"],
        doc: {
          meta: { nanobaseVersion: "1.0.0", includesData: false, includesSecrets: false },
          app: { name: "todos", type: "local", description: null },
          config: {
            auth: {
              features: { emailPassword: true },
              providers: { google: { enabled: true, clientId: "abc" } },
              redis: { enabled: false },
              secret: null,
            },
            database: { type: "sqlite", url: null, token: null },
            storage: { type: "local", local: { basePath: "./files" } },
            email: { enabled: true, provider: "smtp", host: "smtp.example.com", from: "a@b.c" },
            acl: {
              enabled: true,
              rules: [
                {
                  id: "r1",
                  name: "a page may read the list",
                  permissions: ["todos:list:*"],
                  effect: "allow",
                },
              ],
            },
            webhooks: {
              enabled: true,
              events: [],
              endpoints: [
                {
                  id: "primary",
                  url: "https://example.com/hook",
                  secret: "hook-secret",
                  signature: "standard",
                  events: ["record.created"],
                },
              ],
            },
            cors: {
              enabled: true,
              origins: ["https://app.example.com"],
              allowCredentials: false,
              maxAge: 600,
            },
          },
          schema: {
            todos: { columns: { title: { type: "string" }, done: { type: "boolean" } } },
          },
        },
      },
    ],
    keys: [
      {
        id: "key_1",
        app: "app_todos",
        name: "the deploy script",
        preview: "nb_ab12",
        scopes: ["rows:read"],
        expiresAt: null,
        revoked: false,
        lastUsedAt: null,
      },
    ],
    publishableKeys: [
      {
        id: "pk_1",
        app: "app_todos",
        name: "the marketing site",
        value: "pk_live_123",
        expiresAt: null,
        revoked: false,
      },
    ],
    users: [
      {
        id: "usr_1",
        email: "grace@example.com",
        role: "user",
        verified: true,
        createdAt: "2026-01-03T00:00:00Z",
        updatedAt: "2026-01-03T00:00:00Z",
      },
    ],
    collections: ["todos"],
    rows: {
      todos: [
        { id: "row_1", title: "write the spec", done: false },
        { id: "row_2", title: "draw the console", done: true },
      ],
    },
    files: [{ key: "notes.txt", contentType: "text/plain", size: 12 }],
    methods: ["count"],
    revisions: [
      {
        id: "rev_1",
        createdAt: "2026-01-04T00:00:00Z",
        author: "owner:usr_owner",
        version: 1,
        summary: "the database changed",
        status: "applied",
        secrets: [],
      },
    ],
    plans: [],
  };
}

/** The calls the console made, so a test may look at them. */
function recorder() {
  const calls = [];
  return {
    calls,
    record: (method, path, body) => calls.push({ method, path, body }),
  };
}

/** The API, as the console sees it. */
function api(world, state) {
  const reply = (status, payload) => ({
    ok: status >= 200 && status < 300,
    status,
    headers: { get: (name) => (name === "content-type" ? "application/json" : null) },
    json: async () => payload,
    text: async () => JSON.stringify(payload),
  });

  return async function fetchStub(url, options) {
    options = options || {};
    const method = (options.method || "GET").toUpperCase();
    const target = new URL(String(url), "http://console.test");
    const route = target.pathname;
    const query = target.searchParams;
    let body;
    if (options.body !== undefined && options.body !== null) {
      // A body may be bytes rather than JSON: a file is uploaded as
      // the body of the request.
      try {
        body = JSON.parse(options.body);
      } catch (problem) {
        body = options.body;
      }
    }
    state.record(method, route + target.search, options.body);

    // The sign-in.
    if (route === "/api/auth/login" && method === "POST") {
      if (body.email === world.user.email && body.password === "correct horse") {
        return reply(200, { token: "tok_owner", user: world.user });
      }
      return reply(401, { code: "INVALID_CREDENTIALS", message: "email or password is wrong" });
    }
    if (route === "/api/auth/me") {
      return reply(200, { user: world.user });
    }
    if (route === "/api/auth/logout") return reply(200, true);

    // The platform.
    if (route === "/api/v1/platform/health") {
      return reply(200, { status: "ok", version: "0.1.0" });
    }
    if (route === "/api/v1/platform/accounts") {
      if (method === "GET") {
        return reply(200, { items: world.accounts, total: world.accounts.length });
      }
      if (method === "POST") {
        const account = {
          id: "usr_" + (world.accounts.length + 1),
          email: body.email,
          createdAt: "2026-01-05T00:00:00Z",
        };
        world.accounts.push(account);
        return reply(201, account);
      }
    }
    if (route.startsWith("/api/v1/platform/accounts/")) {
      const id = route.split("/").pop();
      const at = world.accounts.findIndex((account) => account.id === id);
      if (at < 0) return reply(404, { message: "no such account" });
      if (method === "PATCH") {
        if (body.email) world.accounts[at].email = body.email;
        return reply(200, world.accounts[at]);
      }
      if (method === "DELETE") {
        const [gone] = world.accounts.splice(at, 1);
        return reply(200, gone);
      }
    }
    if (route === "/api/events") {
      return reply(200, { events: ["app.created", "app.patched", "app.removed", "app.cloned"] });
    }

    // The applications.
    if (route === "/api/apps") {
      if (method === "GET") {
        const search = (query.get("search") || "").toLowerCase();
        let items = world.apps;
        if (search) {
          items = items.filter(
            (app) => app.id.toLowerCase().includes(search) || app.doc.app.name.includes(search)
          );
        }
        return reply(200, {
          items,
          total: items.length,
          page: Number(query.get("page") || 1),
          perPage: Number(query.get("perPage") || 12),
          pages: 1,
        });
      }
      if (method === "POST") {
        const app = {
          id: "app_" + body.name,
          createdAt: "2026-01-06T00:00:00Z",
          secrets: [],
          doc: {
            app: { name: body.name, type: "local" },
            config: {
              auth: { features: { emailPassword: false }, providers: {}, redis: { enabled: false } },
              database: { type: "sqlite" },
              storage: { type: "local", local: { basePath: "./files" } },
              email: null,
              acl: { enabled: false, rules: [] },
              cors: { enabled: false, origins: [], allowCredentials: false, maxAge: 600 },
            },
            schema: {},
          },
        };
        world.apps.push(app);
        return reply(201, app);
      }
    }

    if (route.startsWith("/api/apps/")) {
      const rest = route.slice("/api/apps/".length).split("/");
      const id = rest[0];
      const app = world.apps.find((one) => one.id === id);
      if (!app) return reply(404, { message: "no such app" });

      if (rest.length === 1) {
        if (method === "GET") {
          if (query.get("includeSecrets") === "true") {
            const copy = JSON.parse(JSON.stringify(app));
            copy.doc.config.auth.secret = "the-signing-secret";
            return reply(200, copy);
          }
          return reply(200, app);
        }
        if (method === "PATCH") {
          if (body.config) {
            for (const [section, value] of Object.entries(body.config)) {
              app.doc.config[section] = Object.assign({}, app.doc.config[section] || {}, value);
            }
          }
          return reply(200, app);
        }
        if (method === "DELETE") return reply(200, app);
      }
      if (rest[1] === "keys") {
        if (method === "GET") {
          return reply(200, {
            items: world.keys.filter((key) => key.app === id),
            total: world.keys.length,
          });
        }
        if (method === "POST") {
          const key = {
            id: "key_" + (world.keys.length + 1),
            app: id,
            name: body.name,
            preview: "nb_new0",
            scopes: body.scopes || [],
            expiresAt: body.expiresAt || null,
            revoked: false,
            lastUsedAt: null,
          };
          world.keys.push(key);
          return reply(201, { key, secret: "nb_the_secret_value" });
        }
        if (rest[2] && method === "DELETE") {
          const at = world.keys.findIndex((key) => key.id === rest[2]);
          if (at < 0) return reply(404, { message: "no such key" });
          const [gone] = world.keys.splice(at, 1);
          return reply(200, gone);
        }
      }
      if (rest[1] === "db") {
        if (rest.length === 2 && method === "GET") {
          return reply(200, { collections: world.collections });
        }
        if (rest[2] === "test" && method === "POST") {
          return reply(200, { ok: true, collections: world.collections });
        }
        if (rest[2]) {
          const rows = world.rows[rest[2]] || [];
          return reply(200, { total: rows.length, limit: 50, skip: 0, data: rows });
        }
      }
      if (rest[1] === "clone" && method === "POST") {
        const clone = JSON.parse(JSON.stringify(app));
        clone.id = "app_" + body.name;
        clone.doc.app.name = body.name;
        world.apps.push(clone);
        return reply(201, { app: clone, inherited: !!body.inheritCredentials });
      }
    }

    // The management surface.
    if (route.startsWith("/api/v1/management/")) {
      const rest = route.slice("/api/v1/management/".length).split("/");
      const app = world.apps.find((one) => one.id === options.headers["x-nanobase-app"]);
      if (!app) return reply(404, { message: "no such app" });

      if (rest[0] === "config" && rest.length === 1 && method === "GET") {
        return reply(200, app.doc.config);
      }
      if (rest[0] === "config" && rest[1] === "validate") {
        return reply(200, { valid: true, issues: [] });
      }
      if (rest[0] === "config" && rest[1] === "plan") {
        return reply(200, { valid: true, changes: [], services: [], summary: "no change" });
      }
      if (rest[0] === "config" && rest[1] === "check") {
        return reply(200, { valid: true, changes: [], services: [], checks: [] });
      }
      if (rest[0] === "config" && rest[1] === "apply") {
        return reply(200, { revision: world.revisions[0], changes: [], app });
      }
      if (rest[0] === "config" && rest[1] === "rollback") {
        return reply(200, { revision: world.revisions[0], changes: [], app });
      }
      if (rest[0] === "config-plans") {
        if (method === "GET") return reply(200, { plans: world.plans });
        if (method === "POST") {
          const plan = {
            id: "plan_1",
            createdAt: "2026-01-07T00:00:00Z",
            status: "pending",
            stale: false,
            summary: "the database changed",
          };
          world.plans.push(plan);
          return reply(201, plan);
        }
      }
      if (rest[0] === "config-versions") {
        return reply(200, { revisions: world.revisions });
      }
      if (rest[0] === "webhooks") {
        if (rest.length === 1) {
          if (method === "GET") {
            return reply(200, {
              app: app.doc.app.name,
              enabled: !!(app.doc.config.webhooks || {}).enabled,
              events: (app.doc.config.webhooks || {}).events || [],
              availableEvents: [
                "record.created",
                "record.updated",
                "record.patched",
                "record.deleted",
              ],
              endpoints: ((app.doc.config.webhooks || {}).endpoints || []).map(
                (endpoint) => ({
                  id: endpoint.id,
                  url: endpoint.url,
                  events: endpoint.events || [],
                  signature: endpoint.signature || "standard",
                  hasSecret: !!endpoint.secret,
                })
              ),
            });
          }
          if (method === "PUT") {
            app.doc.config.webhooks = {
              enabled: !!body.enabled,
              events: body.events || [],
              endpoints: body.endpoints || [],
            };
            return reply(200, {
              revision: world.revisions[0],
              changes: [],
              app,
              webhooks: app.doc.config.webhooks,
            });
          }
        }
        if (rest[1] === "endpoints" && method === "POST") {
          // The endpoint is added to the ones that are there: the
          // platform keeps them, and the secret it holds for one of
          // them.
          const webhooks = app.doc.config.webhooks || (app.doc.config.webhooks = {
            enabled: true,
            events: [],
            endpoints: [],
          });
          const endpoint = body.endpoint || body;
          const endpoints = webhooks.endpoints || (webhooks.endpoints = []);
          const at = endpoints.findIndex((one) => one.id === endpoint.id);
          if (at >= 0) endpoints[at] = endpoint;
          else endpoints.push(endpoint);
          if (typeof body.enabled === "boolean") webhooks.enabled = body.enabled;
          return reply(200, {
            revision: world.revisions[0],
            changes: [],
            app,
            webhooks,
          });
        }
        if (rest[1] === "deliveries") {
          return reply(200, { items: world.deliveries || [], total: (world.deliveries || []).length });
        }
        if (rest[1] === "test" && method === "POST") {
          world.deliveries = world.deliveries || [];
          world.deliveries.unshift({
            id: "primary",
            app: app.doc.app.name,
            event: "webhook.test",
            deliveryId: "evt_1",
            status: 200,
            error: null,
            ok: true,
            at: 1767225600,
          });
          return reply(200, { items: world.deliveries, total: world.deliveries.length });
        }
      }
      if (rest[0] === "collections") {
        if (rest.length === 1) {
          if (method === "GET") return reply(200, { collections: world.collections });
          if (method === "POST") {
            world.collections.push(body.name);
            app.doc.schema[body.name] = { columns: body.columns || {} };
            return reply(200, { revision: world.revisions[0], changes: [] });
          }
        }
        if (rest.length === 2) {
          const name = rest[1];
          if (method === "PATCH") {
            app.doc.schema[name] = { columns: body.columns || {} };
            return reply(200, { revision: world.revisions[0], changes: [] });
          }
          if (method === "DELETE") {
            world.collections = world.collections.filter((one) => one !== name);
            delete app.doc.schema[name];
            return reply(200, { removed: true, name, rows: 2 });
          }
        }
      }
      if (rest[0] === "users") {
        if (rest.length === 1) {
          if (method === "GET") return reply(200, { items: world.users, total: world.users.length });
          if (method === "POST") {
            const user = {
              id: "usr_" + (world.users.length + 1),
              email: body.email,
              role: "user",
              verified: false,
              createdAt: "2026-01-08T00:00:00Z",
              updatedAt: "2026-01-08T00:00:00Z",
            };
            world.users.push(user);
            return reply(201, user);
          }
        }
        if (rest.length === 2) {
          const at = world.users.findIndex((user) => user.id === rest[1]);
          if (at < 0) return reply(404, { message: "no such user" });
          if (method === "PATCH") {
            Object.assign(world.users[at], body);
            return reply(200, world.users[at]);
          }
          if (method === "DELETE") {
            const [gone] = world.users.splice(at, 1);
            return reply(200, gone);
          }
        }
      }
      if (rest[0] === "keys") {
        if (method === "GET") {
          return reply(200, {
            items: world.keys.filter((key) => key.app === app.id),
            total: world.keys.length,
          });
        }
      }
      if (rest[0] === "publishable-keys") {
        if (rest.length === 1) {
          if (method === "GET") {
            return reply(200, {
              items: world.publishableKeys.filter((key) => key.app === app.id),
              total: world.publishableKeys.length,
            });
          }
          if (method === "POST") {
            const key = {
              id: "pk_" + (world.publishableKeys.length + 1),
              app: app.id,
              name: body.name,
              value: "pk_live_new",
              expiresAt: body.expiresAt || null,
              revoked: false,
            };
            world.publishableKeys.push(key);
            return reply(201, key);
          }
        }
        if (rest.length === 2 && method === "DELETE") {
          const at = world.publishableKeys.findIndex((key) => key.id === rest[1]);
          if (at < 0) return reply(404, { message: "no such key" });
          const [gone] = world.publishableKeys.splice(at, 1);
          return reply(200, gone);
        }
      }
      if (rest[0] === "methods") {
        if (rest.length === 1) return reply(200, { methods: world.methods });
        if (method === "POST") return reply(200, { count: 2 });
      }
    }

    // The runtime surface.
    if (route.startsWith("/api/v1/storage")) {
      const rest = route.slice("/api/v1/storage".length).split("/").filter(Boolean);
      if (rest.length === 0) {
        if (method === "GET") return reply(200, { data: world.files, nextCursor: null });
        if (method === "POST") {
          const file = { key: query.get("key"), contentType: "text/plain", size: 3 };
          world.files.push(file);
          return reply(201, file);
        }
      }
      if (rest.length === 1 && method === "DELETE") {
        world.files = world.files.filter((file) => file.key !== rest[0]);
        return reply(200, { removed: true });
      }
      if (rest.length === 1 && method === "GET") {
        return reply(200, { key: rest[0], url: "https://files.test/" + rest[0] });
      }
    }
    if (route.startsWith("/api/v1/auth/")) {
      if (route === "/api/v1/auth/login" && method === "POST") {
        return reply(200, { token: "tok_app", user: world.users[0] });
      }
      if (route === "/api/v1/auth/signup" && method === "POST") {
        const user = {
          id: "usr_" + (world.users.length + 1),
          email: body.email,
          role: "user",
          verified: false,
          createdAt: "2026-01-09T00:00:00Z",
          updatedAt: "2026-01-09T00:00:00Z",
        };
        world.users.push(user);
        return reply(200, { token: "tok_new", user });
      }
    }
    if (route.startsWith("/api/v1/")) {
      const rest = route.slice("/api/v1/".length).split("/").filter(Boolean);
      const rows = world.rows[rest[0]] || [];
      if (rest.length === 1) {
        if (method === "GET") {
          return reply(200, { total: rows.length, limit: 50, skip: 0, data: rows });
        }
        if (method === "POST") {
          const row = Object.assign({ id: "row_new" }, body);
          rows.push(row);
          return reply(200, row);
        }
      }
      if (rest.length === 2) {
        const at = rows.findIndex((row) => row.id === rest[1]);
        if (method === "PATCH") {
          if (at >= 0) Object.assign(rows[at], body);
          return reply(200, rows[at] || { id: rest[1] });
        }
        if (method === "DELETE") {
          rows.splice(at, 1);
          return reply(200, true);
        }
      }
    }

    return reply(404, { code: "NOT_FOUND", message: "no such route: " + route });
  };
}

// ------------------------------------------------------------ the harness --

/** Load the console into a fresh document and sign in. */
export async function openConsole(options) {
  options = options || {};
  const world = model();
  const state = recorder();
  const document = parseHtml(PAGE);
  const windowTarget = new El("#window");

  const sandbox = {
    document,
    console,
    setTimeout,
    clearTimeout,
    Promise,
    fetch: api(world, state),
    navigator: { clipboard: { writeText: async () => {} } },
    localStorage: {
      store: new Map(),
      getItem(key) {
        return this.store.has(key) ? this.store.get(key) : null;
      },
      setItem(key, value) {
        this.store.set(key, String(value));
      },
      removeItem(key) {
        this.store.delete(key);
      },
    },
    addEventListener: windowTarget.addEventListener.bind(windowTarget),
    removeEventListener: windowTarget.removeEventListener.bind(windowTarget),
    dispatchEvent: windowTarget.dispatchEvent.bind(windowTarget),
  };
  sandbox.window = sandbox;

  let hash = "";
  sandbox.location = {
    get hash() {
      return hash;
    },
    set hash(value) {
      hash = value;
      windowTarget.dispatchEvent(new Event("hashchange"));
    },
  };

  vm.createContext(sandbox);
  vm.runInContext(CORE, sandbox, { filename: "console.js" });
  vm.runInContext(PLATFORM_PAGES, sandbox, { filename: "pages.js" });
  vm.runInContext(APP_PAGES, sandbox, { filename: "app.js" });

  document.readyState = "complete";
  document.dispatchEvent(new Event("DOMContentLoaded"));

  const panel = document.getElementById("panel");
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms || 30));

  if (options.signIn !== false) {
    document.getElementById("login-email").value = "ada@example.com";
    document.getElementById("login-password").value = "correct horse";
    document
      .getElementById("login-form")
      .dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await wait(60);
  }

  return {
    sandbox,
    document,
    panel,
    world,
    state,
    wait,
    text: () => panel.textContent.replace(/\s+/g, " ").trim(),
    errors: () => panel.querySelectorAll(".error").map((node) => node.textContent),
    go: async (route) => {
      sandbox.location.hash = route;
      await wait(120);
    },
  };
}

// ------------------------------------------------------------- the tests --

test("the console signs in with an email and a password", async () => {
  const console_ = await openConsole();
  assert.equal(console_.document.getElementById("login").hidden, true);
  assert.match(console_.text(), /Overview/);
  assert.equal(console_.document.getElementById("who").textContent, "ada@example.com");
});

test("the console says when the password is wrong", async () => {
  const console_ = await openConsole({ signIn: false });
  console_.document.getElementById("login-email").value = "ada@example.com";
  console_.document.getElementById("login-password").value = "wrong";
  console_
    .document.getElementById("login-form")
    .dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  await console_.wait(60);
  const error = console_.document.getElementById("login-error");
  assert.equal(error.hidden, false);
  assert.match(error.textContent, /email or password is wrong/);
  assert.equal(console_.document.getElementById("login").hidden, false);
});

test("every page of the platform is drawn", async () => {
  const console_ = await openConsole();
  const pages = [
    ["#overview", "Overview"],
    ["#apps", "Apps"],
    ["#accounts", "Accounts"],
    ["#keys", "API keys"],
    ["#pubkeys", "Publishable keys"],
    ["#events", "Events"],
  ];
  for (const [route, heading] of pages) {
    await console_.go(route);
    assert.match(console_.text(), new RegExp(heading), route + " is drawn");
    assert.deepEqual(console_.errors(), [], route + " has no error on it");
  }
});

test("the accounts page lists the people who may sign in", async () => {
  const console_ = await openConsole();
  await console_.go("#accounts");
  assert.match(console_.text(), /ada@example\.com/);
  assert.match(console_.text(), /usr_owner/);
});

test("the apps page lists the apps", async () => {
  const console_ = await openConsole();
  await console_.go("#apps");
  assert.match(console_.text(), /todos/);
  assert.match(console_.text(), /app_todos/);
});

test("every tab of an application is drawn", async () => {
  const console_ = await openConsole();
  const tabs = [
    "overview",
    "database",
    "storage",
    "auth",
    "users",
    "collections",
    "rows",
    "access",
    "cors",
    "email",
    "webhooks",
    "keys",
    "pubkeys",
    "methods",
    "files",
    "config",
    "clone",
  ];
  await console_.go("#app/app_todos/overview");
  assert.match(console_.text(), /todos/);
  // Every tab is offered.
  const offered = console_.panel
    .querySelectorAll(".tab")
    .map((node) => node.textContent.trim());
  assert.equal(offered.length, tabs.length);

  for (const tab of tabs) {
    await console_.go("#app/app_todos/" + tab);
    assert.notEqual(console_.text(), "", tab + " says something");
    assert.deepEqual(console_.errors(), [], tab + " has no error on it");
  }
});

test("the webhooks tab shows where the news goes", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/webhooks");
  const text = console_.text();
  assert.match(text, /Webhooks/);
  assert.match(text, /primary/);
  assert.match(text, /https:\/\/example\.com\/hook/);
  // The secret is never on the page.
  assert.ok(!text.includes("hook-secret"), "the secret is on the page");
  assert.deepEqual(console_.errors(), [], "the tab has no error on it");
});

test("an endpoint that is added does not take the others away", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/webhooks");
  await console_.wait(120);

  console_.panel
    .querySelectorAll("button")
    .find((button) => button.textContent.trim() === "Add endpoint")
    .click();
  await console_.wait(60);

  const dialog = console_.document.querySelector(".dialog-backdrop");
  const inputs = dialog.querySelectorAll("input");
  inputs[0].value = "secondary";
  inputs[1].value = "https://example.com/other";
  inputs[2].value = "other-secret";
  dialog
    .querySelectorAll("button")
    .find((button) => button.textContent.trim() === "Save")
    .click();
  await console_.wait(150);

  // Both endpoints are there: the one that was there, and the new one.
  const endpoints = console_.world.apps[0].doc.config.webhooks.endpoints;
  assert.equal(endpoints.length, 2, `two endpoints, not ${endpoints.length}`);
  assert.equal(endpoints[0].id, "primary", "the endpoint that was there is still there");
  assert.equal(endpoints[1].id, "secondary", "and the new one is beside it");
  assert.equal(endpoints[0].secret, "hook-secret", "and its secret is still there");
  assert.equal(
    console_.world.apps[0].doc.config.webhooks.enabled,
    true,
    "and the webhooks are on"
  );
});

test("a request that reads carries no body", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/webhooks");
  const reads = console_.state.calls.filter((call) => call.method === "GET");
  assert.ok(reads.length, "the tab asked for something");
  for (const call of reads) {
    // A GET with a body is refused by the browser, so the console
    // must not send one.
    assert.equal(call.body, undefined, call.path + " carries a body");
  }
});

test("the rows tab shows the rows", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/rows");
  assert.match(console_.text(), /write the spec/);
  assert.match(console_.text(), /draw the console/);
});

test("the people tab shows the app's own people", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/users");
  assert.match(console_.text(), /grace@example\.com/);
});

test("the access tab shows the rules", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/access");
  assert.match(console_.text(), /a page may read the list/);
});

test("the history tab shows the revisions", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/config");
  assert.match(console_.text(), /the database changed/);
});

test("making an app goes through the API and opens it", async () => {
  const console_ = await openConsole();
  await console_.go("#apps");
  console_.sandbox.Nano.openCreateAppDialog();
  const dialog = console_.document.querySelector(".dialog-backdrop");
  assert.ok(dialog, "the dialog is open");
  const input = dialog.querySelector("input");
  input.value = "notes";
  const buttons = dialog.querySelectorAll("button");
  const create = buttons.find((button) => button.textContent.trim() === "Create");
  create.click();
  await console_.wait(80);
  assert.ok(
    console_.state.calls.some((call) => call.method === "POST" && call.path === "/api/apps"),
    "the app was made through the API"
  );
  assert.match(console_.sandbox.location.hash, /^#app\//);
});

test("the people tab may try the application's own sign-in", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/users");
  const trySignIn = console_.panel
    .querySelectorAll("button")
    .find((button) => button.textContent.includes("Try a sign-in"));
  assert.ok(trySignIn, "the button is there");
  trySignIn.click();
  await console_.wait(60);

  const dialog = console_.document.querySelector(".dialog-backdrop");
  assert.ok(dialog, "the dialog is open");
  const inputs = dialog.querySelectorAll("input");
  inputs[0].value = "grace@example.com";
  inputs[1].value = "correct horse battery";
  dialog
    .querySelectorAll("button")
    .find((button) => button.textContent.trim() === "Sign in")
    .click();
  await console_.wait(80);

  const said = dialog.textContent.replace(/\s+/g, " ");
  assert.match(said, /Signed in as grace@example\.com/);
  assert.match(said, /The token/, "and the token is shown");
});

test("the people tab may try the application's own sign-up", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/users");
  console_.panel
    .querySelectorAll("button")
    .find((button) => button.textContent.includes("Try a sign-up"))
    .click();
  await console_.wait(60);
  const dialog = console_.document.querySelector(".dialog-backdrop");
  const inputs = dialog.querySelectorAll("input");
  inputs[0].value = "newcomer@example.com";
  inputs[1].value = "correct horse battery";
  dialog
    .querySelectorAll("button")
    .find((button) => button.textContent.trim() === "Sign up")
    .click();
  await console_.wait(80);
  assert.match(
    dialog.textContent.replace(/\s+/g, " "),
    /Signed up as newcomer@example\.com/
  );
});

test("the new-app button opens the dialog that makes an app", async () => {
  const console_ = await openConsole();
  // The header's own button: it must reach the dialog that makes an
  // app, wherever that dialog is written.
  console_.document.getElementById("new-app").click();
  await console_.wait(120);
  const dialog = console_.document.querySelector(".dialog-backdrop");
  assert.ok(dialog, "the dialog is open");
  assert.match(dialog.textContent, /New app/);
});

test("a file is uploaded in one request", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/files");
  await console_.wait(80);

  const upload = console_.panel.querySelectorAll("input").find(
    (node) => node.type === "file"
  );
  assert.ok(upload, "there is a file chooser");
  upload.files = [{ name: "notes-2.txt", type: "text/plain" }];
  console_.panel
    .querySelectorAll("button")
    .find((button) => button.textContent.trim() === "Upload")
    .click();
  await console_.wait(120);

  // One request, with the bytes in it. Two would make an empty file
  // of the same name first.
  const uploads = console_.state.calls.filter(
    (call) => call.method === "POST" && call.path.startsWith("/api/v1/storage")
  );
  assert.equal(uploads.length, 1, `one upload, not ${uploads.length}`);
  assert.match(uploads[0].path, /key=notes-2\.txt/);
  assert.equal(console_.world.files.length, 2, "and the file is there");
  assert.equal(console_.world.files[1].key, "notes-2.txt");
});

test("a rule that is added does not take the rules that are there away", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/access");
  await console_.wait(120);
  assert.match(console_.text(), /a page may read the list/);

  console_.panel
    .querySelectorAll("button")
    .find((button) => button.textContent.trim() === "Add a rule")
    .click();
  await console_.wait(60);

  const dialog = console_.document.querySelector(".dialog-backdrop");
  const inputs = dialog.querySelectorAll("input");
  const areas = dialog.querySelectorAll("textarea");
  inputs[0].value = "a page may write the list";
  areas[0].value = "todos:create:*";
  dialog
    .querySelectorAll("button")
    .find((button) => button.textContent.trim() === "Save")
    .click();
  await console_.wait(150);

  // Both rules are there: the one that was there, and the new one.
  const rules = console_.world.apps[0].doc.config.acl.rules;
  assert.equal(rules.length, 2, `two rules, not ${rules.length}`);
  assert.equal(rules[0].id, "r1", "the old rule is still first");
  assert.equal(rules[1].name, "a page may write the list");
});

test("a rule that is changed replaces the rule it was drawn from", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/access");
  await console_.wait(120);

  console_.panel
    .querySelectorAll("button")
    .find((button) => button.textContent.trim() === "Edit")
    .click();
  await console_.wait(60);

  const dialog = console_.document.querySelector(".dialog-backdrop");
  const inputs = dialog.querySelectorAll("input");
  inputs[0].value = "a changed rule";
  dialog
    .querySelectorAll("button")
    .find((button) => button.textContent.trim() === "Save")
    .click();
  await console_.wait(150);

  const rules = console_.world.apps[0].doc.config.acl.rules;
  assert.equal(rules.length, 1, `one rule, not ${rules.length}`);
  assert.equal(rules[0].id, "r1", "the same rule");
  assert.equal(rules[0].name, "a changed rule");
});

test("a rule that is removed takes only that rule away", async () => {
  const console_ = await openConsole();
  await console_.go("#app/app_todos/access");
  await console_.wait(120);

  console_.panel
    .querySelectorAll("button")
    .find((button) => button.textContent.trim() === "Remove")
    .click();
  await console_.wait(150);

  const rules = console_.world.apps[0].doc.config.acl.rules;
  assert.equal(rules.length, 0, "the rule is gone");
});

test("the console asks the API for the accounts and the app's people", async () => {
  const console_ = await openConsole();
  await console_.go("#accounts");
  await console_.go("#app/app_todos/users");
  const paths = console_.state.calls.map((call) => call.path);
  assert.ok(paths.includes("/api/v1/platform/accounts"), "the accounts are asked for");
  assert.ok(paths.includes("/api/v1/management/users"), "the people are asked for");
});

test("the stylesheet keeps the hidden attribute working", () => {
  // The console is two things that swap: the sign-in card and the
  // console itself. The swap is the `hidden` attribute — and a rule
  // that sets `display` beats the browser's own `[hidden] { display:
  // none }`, because a stylesheet always wins over the default one.
  //
  // The document in `testdom.mjs` has no layout, so it cannot see this:
  // the property is set either way. A real browser can, and did — the
  // sign-in card stayed on the page after the sign-in, and the console
  // was drawn behind it before one. So the rule is checked here, in the
  // one place that can check it without a browser.
  const css = read("console.css");
  const rule = css.match(/\[hidden\]\s*\{([^}]*)\}/);
  assert.ok(rule, "the stylesheet has a rule for the hidden attribute");
  assert.match(rule[1], /display\s*:\s*none/, "the hidden attribute hides");

  // And the two rules that would defeat it are still there, which is
  // why the rule above has to be `!important`.
  for (const selector of [".app", ".login"]) {
    const own = css.match(
      new RegExp(`^\\s*${selector.replace(".", "\\.")}\\s*\\{([^}]*)\\}`, "m")
    );
    assert.ok(own, `${selector} has a rule of its own`);
    assert.match(own[1], /display\s*:/, `${selector} sets a display, so it needs the guard`);
  }
});
