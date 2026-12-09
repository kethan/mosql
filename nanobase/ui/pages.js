/*
 * The console — the platform's own pages.
 *
 * The installation, and not any one application: what it is, who may
 * manage it, the applications it holds, the credentials those
 * applications answer to, and the events it knows about.
 *
 * Every page here talks to the same API a script would talk to.
 */

(function () {
  "use strict";

  var Nano = window.Nano;
  var el = Nano.el;
  var clear = Nano.clear;
  var icon = Nano.icon;
  var ICONS = Nano.ICONS;
  var state = Nano.state;
  var api = Nano.api;
  var mgmt = Nano.mgmt;
  var toast = Nano.toast;
  var fail = Nano.fail;
  var navigate = Nano.navigate;

  // ---------------------------------------------------------- the overview --

  Nano.register("overview", function (panel) {
    panel.appendChild(
      Nano.pageHead(
        "Overview",
        "What this installation is, and what it holds.",
        []
      )
    );

    var body = el("div", { class: "grid two" });
    panel.appendChild(body);

    var health = el("div", { class: "card" }, [
      el("h2", { text: "The platform" }),
      el("p", { class: "muted small", text: "Checking…" }),
    ]);
    var counts = el("div", { class: "card" }, [
      el("h2", { text: "What is here" }),
      el("p", { class: "muted small", text: "Counting…" }),
    ]);
    body.appendChild(health);
    body.appendChild(counts);

    api("GET", "/api/v1/platform/health")
      .then(function (result) {
        clear(health).appendChild(el("h2", { text: "The platform" }));
        health.appendChild(
          Nano.facts([
            ["Status", Nano.tag(result.status || "unknown", "ok")],
            ["Version", el("span", { class: "mono", text: result.version || "—" })],
            ["Signed in as", el("span", { text: state.user ? state.user.email : "—" })],
            ["Account id", el("span", { class: "mono small", text: state.user ? state.user.id : "—" })],
          ])
        );
      })
      .catch(function (error) {
        clear(health).appendChild(
          el("p", { class: "error", text: error.message })
        );
      });

    Promise.all([
      api("GET", "/api/apps?perPage=1").catch(function () {
        return { total: 0 };
      }),
      api("GET", "/api/v1/platform/accounts").catch(function () {
        return { total: 0 };
      }),
    ]).then(function (results) {
      clear(counts).appendChild(el("h2", { text: "What is here" }));
      counts.appendChild(
        Nano.facts([
          [
            "Applications",
            el("a", { href: "#apps", text: String(results[0].total || 0) }),
          ],
          [
            "Accounts",
            el("a", { href: "#accounts", text: String(results[1].total || 0) }),
          ],
          [
            "API keys",
            el("a", { href: "#keys", text: "per application" }),
          ],
          [
            "Publishable keys",
            el("a", { href: "#pubkeys", text: "per application" }),
          ],
        ])
      );
    });
  });

  // -------------------------------------------------------------- the apps --

  Nano.register("apps", function (panel) {
    panel.appendChild(
      Nano.pageHead(
        "Apps",
        "Every application on this platform. Each one has its own database, its own rules and its own people.",
        [
          el("button", {
            class: "button primary",
            type: "button",
            on: { click: openCreateAppDialog },
          }, [icon(ICONS.plus), "New app"]),
        ]
      )
    );

    var grid = el("div", { class: "app-grid" });
    panel.appendChild(
      Nano.section(
        null,
        null,
        [grid],
        [
          el("input", {
            type: "search",
            value: state.list.search,
            placeholder: "Search apps",
            attrs: { "aria-label": "Search apps" },
            on: {
              input: function (event) {
                state.list.search = event.target.value.trim();
                state.list.page = 1;
                load();
              },
            },
          }),
        ]
      )
    );

    function load() {
      clear(grid).appendChild(el("p", { class: "muted small", text: "Loading…" }));
      api(
        "GET",
        "/api/apps?page=" +
          state.list.page +
          "&perPage=" +
          state.list.perPage +
          (state.list.search ? "&search=" + encodeURIComponent(state.list.search) : "")
      )
        .then(function (result) {
          state.list.total = result.total || 0;
          state.list.pages = result.pages || 1;
          state.apps = result.items || [];
          draw();
        })
        .catch(function (error) {
          clear(grid).appendChild(el("p", { class: "error", text: error.message }));
        });
    }

    function draw() {
      var box = clear(grid);
      if (!state.apps.length) {
        box.appendChild(
          Nano.empty(
            state.list.search ? "No app matches that" : "No apps yet",
            state.list.search
              ? "Try a different name."
              : "Make one: it gets its own database, its own rules and its own people.",
            el("button", {
              class: "button primary",
              type: "button",
              text: "New app",
              on: { click: openCreateAppDialog },
            })
          )
        );
        return;
      }
      state.apps.forEach(function (app) {
        box.appendChild(appCard(app));
      });
    }

    function appCard(app) {
      var doc = app.doc || {};
      var config = doc.config || {};
      var name = (doc.app && doc.app.name) || app.id;
      var database = (config.database && config.database.type) || "—";
      var collections = Object.keys(doc.schema || {}).length;
      var auth =
        config.auth && config.auth.features && config.auth.features.emailPassword
          ? "email/password"
          : "no sign-in";
      return el("article", { class: "app-card" }, [
        el("div", { class: "app-card-head" }, [
          el("h3", { text: name }),
          el("span", { class: "spacer", style: "flex:1 1 auto" }),
          Nano.tag(database, "accent"),
        ]),
        el("p", { class: "id mono", text: app.id }),
        el("div", { class: "row wrap" }, [
          Nano.tag(collections + (collections === 1 ? " collection" : " collections")),
          Nano.tag(auth),
          config.acl && config.acl.enabled ? Nano.tag("acl on", "warn") : null,
          config.cors && config.cors.enabled ? Nano.tag("cors on", "warn") : null,
        ]),
        el("div", { class: "app-card-foot" }, [
          el("a", {
            class: "button small",
            href: "#app/" + encodeURIComponent(app.id) + "/overview",
            text: "Open",
          }),
          el("span", { class: "spacer", style: "flex:1 1 auto" }),
          el("button", {
            class: "button small ghost",
            type: "button",
            title: "Copy the id",
            on: {
              click: function () {
                Nano.copyButton(app.id);
                if (navigator.clipboard && navigator.clipboard.writeText) {
                  navigator.clipboard.writeText(app.id);
                  toast("Copied " + app.id);
                }
              },
            },
          }, [icon(ICONS.copy)]),
        ]),
      ]);
    }

    load();
    panel.appendChild(pager());
  });

  function pager() {
    var list = state.list;
    var from = list.total === 0 ? 0 : (list.page - 1) * list.perPage + 1;
    var to = Math.min(list.page * list.perPage, list.total);
    return el("div", { class: "pager" }, [
      el("span", {
        class: "count",
        text: list.total === 0 ? "No apps" : from + "–" + to + " of " + list.total,
      }),
      el("span", { class: "spacer" }),
      el("button", {
        class: "button small",
        type: "button",
        disabled: list.page <= 1,
        text: "Previous",
        on: {
          click: function () {
            state.list.page = Math.max(1, list.page - 1);
            navigate("#apps");
            Nano.render();
          },
        },
      }),
      el("span", { class: "count", text: "Page " + list.page + " of " + list.pages }),
      el("button", {
        class: "button small",
        type: "button",
        disabled: list.page >= list.pages,
        text: "Next",
        on: {
          click: function () {
            state.list.page = Math.min(list.pages, list.page + 1);
            navigate("#apps");
            Nano.render();
          },
        },
      }),
    ]);
  }

  /** The dialog that makes an app. */
  function openCreateAppDialog() {
    var name = Nano.text("", {
      placeholder: "todos",
      on: { input: function () {} },
    });
    name.setAttribute("maxlength", "60");
    var error = null;

    Nano.dialog(function (body, close, err) {
      error = err;
      body.appendChild(el("h2", { text: "New app" }));
      body.appendChild(
        el("p", {
          text:
            "An app gets its own database, its own auth setup and its own rules. " +
            "Nothing is shared with any other app unless you say so.",
        })
      );
      body.appendChild(
        Nano.field(
          "Name",
          name,
          "Letters, digits, spaces, - and _. The name is also its id in the API."
        )
      );
      return [
        el("button", {
          class: "button",
          type: "button",
          text: "Cancel",
          on: { click: close },
        }),
        el("button", {
          class: "button primary",
          type: "button",
          text: "Create",
          on: {
            click: function () {
              err.hidden = true;
              api("POST", "/api/apps", { name: name.value.trim() })
                .then(function (result) {
                  close();
                  var made = result.doc && result.doc.app ? result.doc.app.name : "the app";
                  toast("Created " + made);
                  navigate("#app/" + encodeURIComponent(result.id) + "/overview");
                })
                .catch(function (problem) {
                  err.textContent = problem.message;
                  err.hidden = false;
                });
            },
          },
        }),
      ];
    });
    setTimeout(function () {
      name.focus();
    }, 0);
    if (error) error.hidden = true;
  }

  Nano.openCreateAppDialog = openCreateAppDialog;

  // --------------------------------------------------------- the accounts --

  Nano.register("accounts", function (panel) {
    panel.appendChild(
      Nano.pageHead(
        "Accounts",
        "The people who may sign in and manage this platform. Each one has their own email, their own password and their own session.",
        [
          el("button", {
            class: "button primary",
            type: "button",
            on: { click: openAddAccountDialog },
          }, [icon(ICONS.plus), "New account"]),
        ]
      )
    );

    var list = el("div", {});
    panel.appendChild(Nano.section(null, null, [list]));
    load();

    function load() {
      clear(list).appendChild(el("p", { class: "muted small", text: "Loading…" }));
      api("GET", "/api/v1/platform/accounts")
        .then(function (result) {
          var accounts = result.items || [];
          var box = clear(list);
          if (!accounts.length) {
            box.appendChild(Nano.empty("No accounts", "Nobody may sign in."));
            return;
          }
          box.appendChild(
            Nano.table(
              ["Email", "Id", "Made", ""],
              accounts.map(function (account) {
                return [
                  el("span", { text: account.email }),
                  el("span", { class: "mono small", text: account.id }),
                  el("span", { class: "small muted", text: account.createdAt || "—" }),
                  el("div", { class: "row" }, [
                    el("button", {
                      class: "button small ghost",
                      type: "button",
                      text: "Change",
                      on: { click: function () { openChangeAccountDialog(account); } },
                    }),
                    el("button", {
                      class: "button small ghost danger",
                      type: "button",
                      text: "Remove",
                      on: { click: function () { removeAccount(account); } },
                    }),
                  ]),
                ];
              })
            )
          );
        })
        .catch(function (error) {
          clear(list).appendChild(el("p", { class: "error", text: error.message }));
        });
    }
  });

  function openAddAccountDialog() {
    var email = Nano.text("", { type: "email", placeholder: "grace@example.com" });
    var password = Nano.text("", { type: "password" });
    var again = Nano.text("", { type: "password" });

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "New account" }));
      body.appendChild(
        el("p", {
          text:
            "This person signs in with their own email and password, and may do " +
            "everything the platform does. The address must be one nobody has.",
        })
      );
      body.appendChild(Nano.field("Email", email));
      body.appendChild(Nano.field("Password", password, "At least 8 characters."));
      body.appendChild(Nano.field("Password again", again));
      return [
        el("button", {
          class: "button",
          type: "button",
          text: "Cancel",
          on: { click: close },
        }),
        el("button", {
          class: "button primary",
          type: "button",
          text: "Create",
          on: {
            click: function () {
              error.hidden = true;
              if (password.value !== again.value) {
                error.textContent = "The two passwords are not the same.";
                error.hidden = false;
                return;
              }
              api("POST", "/api/v1/platform/accounts", {
                email: email.value.trim(),
                password: password.value,
              })
                .then(function () {
                  close();
                  toast("The account is made.");
                  Nano.render();
                })
                .catch(function (problem) {
                  error.textContent = problem.message;
                  error.hidden = false;
                });
            },
          },
        }),
      ];
    });
  }

  function openChangeAccountDialog(account) {
    var email = Nano.text(account.email, { type: "email" });
    var password = Nano.text("", { type: "password" });

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "Change the account" }));
      body.appendChild(
        el("p", {
          text:
            "Leave the password empty to keep it. The password is changed at once, " +
            "so a session that was signed in with the old one stops working.",
        })
      );
      body.appendChild(Nano.field("Email", email));
      body.appendChild(Nano.field("New password", password, "At least 8 characters."));
      return [
        el("button", {
          class: "button",
          type: "button",
          text: "Cancel",
          on: { click: close },
        }),
        el("button", {
          class: "button primary",
          type: "button",
          text: "Save",
          on: {
            click: function () {
              error.hidden = true;
              var changes = {};
              if (email.value.trim() !== account.email) {
                changes.email = email.value.trim();
              }
              if (password.value) changes.password = password.value;
              if (!Object.keys(changes).length) {
                close();
                return;
              }
              api("PATCH", "/api/v1/platform/accounts/" + encodeURIComponent(account.id), changes)
                .then(function () {
                  close();
                  toast("The account is changed.");
                  Nano.render();
                })
                .catch(function (problem) {
                  error.textContent = problem.message;
                  error.hidden = false;
                });
            },
          },
        }),
      ];
    });
  }

  function removeAccount(account) {
    Nano.confirmDialog(
      "Remove " + account.email + "?",
      "They will not be able to sign in again. Their session stops working at once.",
      function (close, error) {
        api("DELETE", "/api/v1/platform/accounts/" + encodeURIComponent(account.id))
          .then(function () {
            close();
            toast("The account is removed.");
            Nano.render();
          })
          .catch(function (problem) {
            error.textContent = problem.message;
            error.hidden = false;
          });
      },
      "Remove"
    );
  }

  // --------------------------------------------------------- the API keys --

  var SCOPES = [
    ["rows:read", "Read the rows of an app"],
    ["rows:write", "Write the rows of an app"],
    ["files:read", "Read the files of an app"],
    ["files:write", "Upload and remove the files of an app"],
    ["apps:read", "Read the apps"],
    ["apps:write", "Create, change and remove apps"],
    ["admin", "Everything, including making more keys"],
  ];

  Nano.register("keys", function (panel) {
    panel.appendChild(
      Nano.pageHead(
        "API keys",
        "A credential a program holds, instead of the owner's password.",
        [
          el("button", {
            class: "button primary",
            type: "button",
            on: { click: openCreateKeyDialog },
          }, [icon(ICONS.plus), "New key"]),
        ]
      )
    );

    var picker = Nano.select([], "");
    var list = el("div", { id: "key-list" });
    panel.appendChild(
      Nano.section(
        "Keys",
        "A key belongs to one app: it may only see that app, it may be limited to what it may do, and it may be made to expire on its own. The key itself is shown once, when it is made.",
        [
          Nano.field("App", picker),
          list,
        ]
      )
    );

    picker.addEventListener("change", function () {
      state.keyApp = picker.value;
      loadKeys();
    });

    api("GET", "/api/apps?perPage=200")
      .then(function (result) {
        state.keyApps = result.items || [];
        clear(picker);
        if (!state.keyApps.length) {
          picker.appendChild(el("option", { value: "", text: "no apps yet" }));
          state.keyApp = "";
          clear(list).appendChild(
            el("p", {
              class: "muted small",
              text: "Make an app first: a key belongs to one.",
            })
          );
          return;
        }
        state.keyApps.forEach(function (item) {
          var label =
            (item.doc && item.doc.app && item.doc.app.name) || item.id;
          picker.appendChild(el("option", { value: item.id, text: label }));
        });
        if (!state.keyApp) state.keyApp = state.keyApps[0].id;
        picker.value = state.keyApp;
        loadKeys();
      })
      .catch(function (error) {
        clear(list).appendChild(el("p", { class: "error", text: error.message }));
      });
  });

  function loadKeys() {
    drawKeys(document.getElementById("key-list"), state.keyApp);
  }

  function drawKeys(target, app) {
    if (!target || !app) return;
    clear(target).appendChild(el("p", { class: "muted small", text: "Loading…" }));
    api("GET", "/api/apps/" + encodeURIComponent(app) + "/keys")
      .then(function (result) {
        state.keys = result.items || [];
        var box = clear(target);
        if (!state.keys.length) {
          box.appendChild(
            el("p", {
              class: "muted small",
              text: "No keys yet. Make one for the programs that talk to this app.",
            })
          );
          return;
        }
        state.keys.forEach(function (key) {
          var expired = key.expiresAt && new Date(key.expiresAt) < new Date();
          box.appendChild(
            el("div", { class: "card flat" }, [
              el("div", { class: "row" }, [
                el("strong", { text: key.name }),
                el("span", { class: "mono small muted", text: key.preview }),
                el("span", { class: "spacer", style: "flex:1 1 auto" }),
                key.revoked
                  ? Nano.tag("revoked", "danger")
                  : expired
                  ? Nano.tag("expired", "warn")
                  : Nano.tag("active", "ok"),
                el("button", {
                  class: "button small ghost",
                  type: "button",
                  title: "Remove",
                  on: { click: function () { removeKey(key, app); } },
                }, [icon(ICONS.trash)]),
              ]),
              el("p", {
                class: "mono small muted",
                text: (key.scopes || []).join("  ") || "no scopes",
              }),
              el("p", {
                class: "small muted",
                text:
                  "expires: " + (key.expiresAt || "never") +
                  " · last used: " + (key.lastUsedAt || "never"),
              }),
            ])
          );
        });
      })
      .catch(function (error) {
        clear(target).appendChild(el("p", { class: "error", text: error.message }));
      });
  }

  function removeKey(key, app) {
    Nano.confirmDialog(
      "Remove the key “" + key.name + "”?",
      "Anything holding it is refused from that moment. There is no way to get it back.",
      function (close, error) {
        api(
          "DELETE",
          "/api/apps/" + encodeURIComponent(app) + "/keys/" + encodeURIComponent(key.id)
        )
          .then(function () {
            close();
            toast("The key is removed.");
            loadKeys();
          })
          .catch(function (problem) {
            error.textContent = problem.message;
            error.hidden = false;
          });
      },
      "Remove"
    );
  }

  function openCreateKeyDialog() {
    if (!state.keyApp) {
      toast("Choose an app first: a key belongs to one.", true);
      return;
    }
    var name = Nano.text("", { placeholder: "the deploy script" });
    var expires = Nano.select(
      [
        ["", "never"],
        ["1", "in a day"],
        ["7", "in 7 days"],
        ["30", "in 30 days"],
        ["90", "in 90 days"],
      ],
      ""
    );
    var checks = SCOPES.map(function (scope) {
      var box = el("input", { type: "checkbox", checked: scope[0] === "rows:read" });
      return { scope: scope[0], box: box, label: scope[1] };
    });

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "New API key" }));
      body.appendChild(
        el("p", {
          text:
            "The key is shown once, when it is made, and not again: what is kept " +
            "is a hash of it. Anything that needs it must take it now.",
        })
      );
      body.appendChild(Nano.field("Name", name, "What this key is for."));
      body.appendChild(Nano.field("Expires", expires));
      body.appendChild(el("p", { class: "section-note", text: "What it may do" }));
      checks.forEach(function (entry) {
        body.appendChild(
          el("label", { class: "check" }, [
            entry.box,
            el("span", {}, [
              el("span", { class: "mono small", text: entry.scope }),
              el("span", { class: "muted small", text: " — " + entry.label }),
            ]),
          ])
        );
      });
      return [
        el("button", {
          class: "button",
          type: "button",
          text: "Cancel",
          on: { click: close },
        }),
        el("button", {
          class: "button primary",
          type: "button",
          text: "Create",
          on: {
            click: function () {
              error.hidden = true;
              var scopes = checks
                .filter(function (entry) { return entry.box.checked; })
                .map(function (entry) { return entry.scope; });
              if (!scopes.length) {
                error.textContent = "A key must be allowed to do something.";
                error.hidden = false;
                return;
              }
              var body_ = { name: name.value.trim(), scopes: scopes };
              if (expires.value) {
                body_.expiresAt =
                  Math.floor(Date.now() / 1000) +
                  parseInt(expires.value, 10) * 24 * 60 * 60;
              }
              api("POST", "/api/apps/" + encodeURIComponent(state.keyApp) + "/keys", body_)
                .then(function (result) {
                  close();
                  showSecret(result.secret || result.key || "", "The key");
                  loadKeys();
                })
                .catch(function (problem) {
                  error.textContent = problem.message;
                  error.hidden = false;
                });
            },
          },
        }),
      ];
    });
  }

  /** Show a secret that is shown only once. */
  function showSecret(secret, label) {
    Nano.dialog(function (body, close) {
      body.appendChild(el("h2", { text: label + " — shown once" }));
      body.appendChild(
        el("p", {
          text:
            "This is the only time it is shown. The platform keeps a hash of it, " +
            "so it cannot be shown again — if it is lost, make another one.",
        })
      );
      body.appendChild(Nano.secretBox(secret));
      return [
        el("button", {
          class: "button primary",
          type: "button",
          text: "Done",
          on: { click: close },
        }),
      ];
    });
  }

  Nano.showSecret = showSecret;

  // ------------------------------------------------ the publishable keys --

  Nano.register("pubkeys", function (panel) {
    panel.appendChild(
      Nano.pageHead(
        "Publishable keys",
        "The one credential a page may hold: it is in the clear, and it reads.",
        [
          el("button", {
            class: "button primary",
            type: "button",
            on: { click: openCreatePubKeyDialog },
          }, [icon(ICONS.plus), "New key"]),
        ]
      )
    );

    var picker = Nano.select([], "");
    var list = el("div", { id: "pubkey-list" });
    panel.appendChild(
      Nano.section(
        "Keys",
        "A publishable key belongs to one app and may only read that app's rows. What it may read is what the app's own rules say a “public” caller may read, so a rule may name that role: {\"permissions\": [\"public:products:list\"]}. It may not write, and it may not reach the platform's own surfaces.",
        [Nano.field("App", picker), list]
      )
    );

    picker.addEventListener("change", function () {
      state.pubKeyApp = picker.value;
      loadPubKeys();
    });

    api("GET", "/api/apps?perPage=200")
      .then(function (result) {
        var apps = result.items || [];
        clear(picker);
        if (!apps.length) {
          picker.appendChild(el("option", { value: "", text: "no apps yet" }));
          state.pubKeyApp = "";
          return;
        }
        apps.forEach(function (item) {
          var label =
            (item.doc && item.doc.app && item.doc.app.name) || item.id;
          picker.appendChild(el("option", { value: item.id, text: label }));
        });
        if (!state.pubKeyApp) state.pubKeyApp = apps[0].id;
        picker.value = state.pubKeyApp;
        loadPubKeys();
      })
      .catch(function (error) {
        clear(list).appendChild(el("p", { class: "error", text: error.message }));
      });
  });

  function loadPubKeys() {
    var list = document.getElementById("pubkey-list");
    if (!list || !state.pubKeyApp) return;
    clear(list).appendChild(el("p", { class: "muted small", text: "Loading…" }));
    mgmt("GET", "/publishable-keys", undefined, state.pubKeyApp)
      .then(function (result) {
        state.pubKeys = result.items || [];
        var box = clear(list);
        if (!state.pubKeys.length) {
          box.appendChild(
            el("p", {
              class: "muted small",
              text: "No publishable keys yet. Make one for the front end.",
            })
          );
          return;
        }
        state.pubKeys.forEach(function (key) {
          var expired = key.expiresAt && new Date(key.expiresAt) < new Date();
          box.appendChild(
            el("div", { class: "card flat" }, [
              el("div", { class: "row" }, [
                el("strong", { text: key.name }),
                el("span", { class: "spacer", style: "flex:1 1 auto" }),
                key.revoked
                  ? Nano.tag("revoked", "danger")
                  : expired
                  ? Nano.tag("expired", "warn")
                  : Nano.tag("active", "ok"),
                el("button", {
                  class: "button small ghost",
                  type: "button",
                  title: "Remove",
                  on: { click: function () { revokePubKey(key); } },
                }, [icon(ICONS.trash)]),
              ]),
              Nano.secretBox(key.value || key.key || key.publicKey || "", "The key"),
              el("p", {
                class: "small muted",
                text: "expires: " + (key.expiresAt || "never"),
              }),
            ])
          );
        });
      })
      .catch(function (error) {
        clear(list).appendChild(el("p", { class: "error", text: error.message }));
      });
  }

  function revokePubKey(key) {
    Nano.confirmDialog(
      "Remove the publishable key “" + key.name + "”?",
      "A front end that still holds it is refused from that moment. The key is in the clear, so there is nothing else to change.",
      function (close, error) {
        mgmt(
          "DELETE",
          "/publishable-keys/" + encodeURIComponent(key.id),
          undefined,
          state.pubKeyApp
        )
          .then(function () {
            close();
            toast("The key is removed.");
            loadPubKeys();
          })
          .catch(function (problem) {
            error.textContent = problem.message;
            error.hidden = false;
          });
      },
      "Remove"
    );
  }

  function openCreatePubKeyDialog() {
    if (!state.pubKeyApp) {
      toast("Choose an app first: a key belongs to one.", true);
      return;
    }
    var name = Nano.text("", { placeholder: "the marketing site" });
    var expires = Nano.select(
      [
        ["", "never"],
        ["30", "in 30 days"],
        ["90", "in 90 days"],
        ["365", "in a year"],
      ],
      ""
    );

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "New publishable key" }));
      body.appendChild(
        el("p", {
          text:
            "The key is in the clear — that is what makes it publishable — so it " +
            "is shown here and in every answer after it.",
        })
      );
      body.appendChild(Nano.field("Name", name, "What this key is for."));
      body.appendChild(Nano.field("Expires", expires));
      return [
        el("button", {
          class: "button",
          type: "button",
          text: "Cancel",
          on: { click: close },
        }),
        el("button", {
          class: "button primary",
          type: "button",
          text: "Create",
          on: {
            click: function () {
              error.hidden = true;
              var body_ = { name: name.value.trim() };
              if (expires.value) {
                body_.expiresAt =
                  Math.floor(Date.now() / 1000) +
                  parseInt(expires.value, 10) * 24 * 60 * 60;
              }
              mgmt("POST", "/publishable-keys", body_, state.pubKeyApp)
                .then(function () {
                  close();
                  toast("The key is made.");
                  loadPubKeys();
                })
                .catch(function (problem) {
                  error.textContent = problem.message;
                  error.hidden = false;
                });
            },
          },
        }),
      ];
    });
  }

  // ---------------------------------------------------------- the events --

  Nano.register("events", function (panel) {
    panel.appendChild(
      Nano.pageHead(
        "Events",
        "What the platform knows about happening. A program may listen to these and do something when one fires.",
        []
      )
    );

    var list = el("div", {});
    panel.appendChild(Nano.section(null, null, [list]));

    api("GET", "/api/events")
      .then(function (result) {
        var events = result.events || [];
        var box = clear(list);
        if (!events.length) {
          box.appendChild(Nano.empty("No events", "This build knows of none."));
          return;
        }
        box.appendChild(
          Nano.table(
            ["Event", "When"],
            events.map(function (name) {
              return [
                el("span", { class: "mono", text: name }),
                el("span", { class: "small muted", text: "whenever it happens" }),
              ];
            })
          )
        );
      })
      .catch(function (error) {
        clear(list).appendChild(el("p", { class: "error", text: error.message }));
      });
  });
})();
