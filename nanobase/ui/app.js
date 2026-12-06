/*
 * The console — the pages about one application.
 *
 * An application is the platform's unit of work: its own database, its
 * own storage, its own people, its own rules, its own keys. Each of
 * those is a page here, and the whole of what the API can do to an
 * application can be done from the browser.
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
  var runtime = Nano.runtime;
  var toast = Nano.toast;
  var fail = Nano.fail;
  var navigate = Nano.navigate;

  /** The tabs an application has, in the order they are shown. */
  var TABS = [
    ["overview", "Overview"],
    ["database", "Database"],
    ["storage", "Storage"],
    ["auth", "Auth"],
    ["users", "Users"],
    ["collections", "Collections"],
    ["rows", "Rows"],
    ["access", "Access"],
    ["cors", "CORS"],
    ["email", "Email"],
    ["webhooks", "Webhooks"],
    ["keys", "Keys"],
    ["pubkeys", "Publishable"],
    ["methods", "Methods"],
    ["files", "Files"],
    ["config", "Config"],
    ["clone", "Clone"],
  ];

  /** The tab renderers, by name. */
  var TAB_RENDERERS = {};

  // ------------------------------------------------------------- the shell --

  Nano.register("app", function (panel, route) {
    var appId = route.key;
    var tab = route.tab;

    panel.appendChild(
      el("div", { class: "breadcrumb" }, [
        el("a", { href: "#apps", text: "Apps" }),
        el("span", { text: "/" }),
        el("span", { class: "mono small", text: appId }),
      ])
    );

    var head = el("div", { class: "page-head" }, [
      el("div", {}, [el("h1", { text: "Loading…" })]),
    ]);
    panel.appendChild(head);

    var tabs = el("div", { class: "tabs" });
    panel.appendChild(tabs);

    var body = el("div", { class: "tab-body" });
    panel.appendChild(body);

    api("GET", "/api/apps/" + encodeURIComponent(appId))
      .then(function (record) {
        var name =
          (record.doc && record.doc.app && record.doc.app.name) || record.id;
        clear(head).appendChild(el("div", {}, [el("h1", { text: name })]));
        head.appendChild(el("div", { class: "spacer" }));
        head.appendChild(
          el("div", { class: "head-actions" }, [
            el("button", {
              class: "button small ghost",
              type: "button",
              text: "Reload",
              on: { click: function () { Nano.render(); } },
            }),
            el("button", {
              class: "button small ghost danger",
              type: "button",
              text: "Delete app",
              on: { click: function () { removeApp(record); } },
            }),
          ])
        );

        clear(tabs);
        TABS.forEach(function (pair) {
          tabs.appendChild(
            el("a", {
              class: "tab" + (pair[0] === tab ? " active" : ""),
              href: "#app/" + encodeURIComponent(appId) + "/" + pair[0],
              text: pair[1],
            })
          );
        });

        // There are sixteen tabs, and on a narrow screen they do not all
        // fit. The strip scrolls, and the scrollbar is hidden, so
        // without this the last two are simply not there. The edge says
        // so: a fade where the strip goes under, and one at the other
        // end once it has been scrolled.
        var edges = function () {
          var over = tabs.scrollWidth - tabs.clientWidth;
          tabs.classList.toggle("scrolls", over > 1);
          tabs.classList.toggle("scrolled", tabs.scrollLeft > 1);
          tabs.classList.toggle("at-end", over - tabs.scrollLeft <= 1);
        };
        tabs.addEventListener("scroll", edges);
        // The width is not known until the strip is in the document.
        setTimeout(edges, 0);
        window.addEventListener("resize", edges);

        var renderer = TAB_RENDERERS[tab] || TAB_RENDERERS.overview;
        renderer(body, record);
      })
      .catch(function (error) {
        clear(head).appendChild(el("h1", { text: "No such app" }));
        clear(body).appendChild(el("p", { class: "error", text: error.message }));
      });
  });

  /** Save a change to the application's document. */
  function saveConfig(record, changes, message) {
    return api("PATCH", "/api/apps/" + encodeURIComponent(record.id), {
      config: changes,
    })
      .then(function () {
        toast(message || "Saved.");
        Nano.render();
      })
      .catch(function (error) {
        fail(error);
      });
  }

  function removeApp(record) {
    var name =
      (record.doc && record.doc.app && record.doc.app.name) || record.id;
    Nano.confirmDialog(
      "Delete " + name + "?",
      "The app, its database, its files and its people go with it. This cannot be undone.",
      function (close, error) {
        api("DELETE", "/api/apps/" + encodeURIComponent(record.id), {
          confirm: record.id,
        })
          .then(function () {
            close();
            toast("The app is gone.");
            navigate("#apps");
          })
          .catch(function (problem) {
            error.textContent = problem.message;
            error.hidden = false;
          });
      },
      "Delete"
    );
  }

  // ---------------------------------------------------------- the overview --

  TAB_RENDERERS.overview = function (panel, record) {
    var doc = record.doc || {};
    var config = doc.config || {};
    var database = config.database || {};
    var storage = config.storage || {};
    var auth = config.auth || {};
    var features = auth.features || {};
    var collections = Object.keys(doc.schema || {});
    var rows = collections.length;

    panel.appendChild(
      Nano.section(
        "Overview",
        "What this app is, as the platform sees it.",
        [
          Nano.facts([
            ["Id", el("span", { class: "mono", text: record.id })],
            [
              "Name",
              el("span", {
                text: (doc.app && doc.app.name) || record.id,
              }),
            ],
            [
              "Type",
              el("span", { text: (doc.app && doc.app.type) || "local" }),
            ],
            [
              "Created",
              el("span", { text: record.createdAt || "—" }),
            ],
            [
              "Database",
              el("span", {
                text:
                  (database.type || "sqlite") +
                  (database.provider ? " · " + database.provider : ""),
              }),
            ],
            [
              "Storage",
              el("span", { text: storage.type || "local" }),
            ],
            [
              "Sign-in",
              el("span", {
                text: features.emailPassword ? "email and password" : "off",
              }),
            ],
            [
              "CORS",
              el("span", { text: config.cors && config.cors.enabled ? "on" : "off" }),
            ],
            [
              "Access rules",
              el("span", { text: config.acl && config.acl.enabled ? "on" : "off" }),
            ],
            [
              "Mail",
              el("span", {
                text:
                  config.email && config.email.enabled
                    ? (config.email.provider || "smtp")
                    : "off",
              }),
            ],
            [
              "Collections",
              el("span", { text: String(collections.length) }),
            ],
            [
              "Secrets held",
              el("span", {
                text: (record.secrets || []).length
                  ? record.secrets.length + " — " + (record.secrets || []).join(", ")
                  : "none",
              }),
            ],
          ]),
        ]
      )
    );

    panel.appendChild(
      Nano.section(
        "Collections",
        "The collections this app declares. Their rows are what the app is for.",
        [
          collections.length
            ? Nano.table(
                ["Collection", "Columns"],
                collections.map(function (name) {
                  var definition = (doc.schema || {})[name] || {};
                  var columns = Object.keys(definition.columns || {});
                  return [
                    el("a", {
                      href:
                        "#app/" +
                        encodeURIComponent(record.id) +
                        "/rows?collection=" +
                        encodeURIComponent(name),
                      text: name,
                    }),
                    el("span", {
                      class: "small muted",
                      text: columns.length ? columns.join(", ") : "any shape",
                    }),
                  ];
                })
              )
            : Nano.empty(
                "No collections yet",
                "Declare one and the app has somewhere to put its rows."
              ),
        ],
        [
          el("a", {
            class: "button small",
            href: "#app/" + encodeURIComponent(record.id) + "/collections",
            text: "Edit collections",
          }),
        ]
      )
    );
  };

  // ---------------------------------------------------------- the database --

  var ENGINES = [
    ["sqlite", "SQLite — a local file"],
    ["memory", "Memory — in-process, gone on restart"],
    ["libsql", "libSQL / Turso — SQLite over HTTP"],
    ["d1", "Cloudflare D1 — over HTTP"],
    ["postgres", "PostgreSQL — needs a driver"],
    ["mysql", "MySQL — needs a driver"],
  ];

  var CLOUDS = [
    ["", "Automatic — read from the URL"],
    ["turso", "Turso — libSQL over HTTP"],
    ["d1", "Cloudflare D1"],
    ["neon", "Neon — PostgreSQL over HTTP"],
    ["tidb", "TiDB Cloud — MySQL over HTTP"],
    ["planetscale", "PlanetScale — MySQL over HTTP"],
  ];

  var ENGINE_OF_CLOUD = {
    turso: "libsql",
    d1: "d1",
    neon: "postgres",
    tidb: "mysql",
    planetscale: "mysql",
  };

  TAB_RENDERERS.database = function (panel, record) {
    var config = (record.doc && record.doc.config) || {};
    var database = config.database || {};
    var secrets = record.secrets || [];

    var type = Nano.select(ENGINES, database.type || "sqlite");
    var provider = Nano.select(CLOUDS, database.provider || "");
    var url = Nano.text(database.url || "", {
      placeholder: "http://127.0.0.1:8091",
    });
    var token = Nano.text(database.token || "", {
      placeholder: "the bearer token, if the database wants one",
    });
    var result = el("div", {});

    var wasUrl = url.value;
    var wasToken = token.value;
    var wasProvider = provider.value;

    provider.addEventListener("change", function () {
      var engine = ENGINE_OF_CLOUD[provider.value];
      if (engine) type.value = engine;
    });

    function candidate() {
      var changes = { type: type.value };
      if (url.value !== wasUrl) changes.url = url.value.trim() || null;
      if (token.value !== wasToken) changes.token = token.value.trim() || null;
      if (provider.value !== wasProvider) {
        changes.provider = provider.value || null;
      }
      return changes;
    }

    panel.appendChild(
      Nano.section(
        "Database",
        "Where this app's rows live. Test the connection before you save it.",
        [
          Nano.field("Engine", type),
          Nano.field(
            "Cloud",
            provider,
            "Which cloud the rows are in. Leave it on automatic and the platform reads it from the URL; name it when the URL cannot say — a console URL, a proxy, or a MySQL host that is neither TiDB nor PlanetScale."
          ),
          Nano.field(
            "URL",
            url,
            secrets.indexOf("config.database.url") >= 0
              ? "The credentials in this URL are not shown. Leave it alone to keep them; type a whole URL to replace it."
              : "A local file needs no URL. A remote engine needs one."
          ),
          Nano.field(
            "Token",
            token,
            secrets.indexOf("config.database.token") >= 0
              ? "A token is stored with this app. It is not shown. Type here to replace it."
              : "Stored with the app. Keep it secret."
          ),
          el("div", { class: "row" }, [
            el("button", {
              class: "button",
              type: "button",
              text: "Test connection",
              on: {
                click: function () {
                  clear(result).appendChild(
                    el("p", { class: "muted small", text: "Testing…" })
                  );
                  api(
                    "POST",
                    "/api/apps/" + encodeURIComponent(record.id) + "/db/test",
                    { database: candidate() }
                  )
                    .then(function (answer) {
                      var box = clear(result);
                      if (answer.ok) {
                        box.appendChild(
                          el("p", { class: "notice" }, [
                            el("span", { class: "dot" }),
                            " Connected. " +
                              (answer.collections && answer.collections.length
                                ? "Collections: " + answer.collections.join(", ")
                                : "No collections yet."),
                          ])
                        );
                      } else {
                        box.appendChild(
                          el("p", {
                            class: "error",
                            text: "Not connected: " + answer.error,
                          })
                        );
                      }
                    })
                    .catch(function (error) {
                      clear(result).appendChild(
                        el("p", { class: "error", text: error.message })
                      );
                    });
                },
              },
            }),
            el("button", {
              class: "button primary",
              type: "button",
              text: "Save",
              on: {
                click: function () {
                  saveConfig(record, { database: candidate() }, "The database is saved.");
                },
              },
            }),
          ]),
          result,
        ]
      )
    );
  };

  // ----------------------------------------------------------- the storage --

  TAB_RENDERERS.storage = function (panel, record) {
    var config = (record.doc && record.doc.config) || {};
    var storage = config.storage || {};
    var local = storage.local || {};
    var s3 = storage.s3 || {};

    var type = Nano.select(
      [
        ["local", "Local disk — files on this machine"],
        ["s3", "S3-compatible — R2, MinIO, B2, Spaces"],
      ],
      storage.type || "local"
    );
    var basePath = Nano.text(local.basePath || "", { placeholder: "./files" });
    var publicUrl = Nano.text(local.publicUrl || "", {
      placeholder: "https://cdn.example.com",
    });
    var endpoint = Nano.text(s3.endpoint || "", {
      placeholder: "https://s3.example.com",
    });
    var bucket = Nano.text(s3.bucket || "", { placeholder: "my-bucket" });
    var region = Nano.text(s3.region || "", { placeholder: "auto" });
    var accessKey = Nano.text(s3.accessKey || "", { placeholder: "the access key" });
    var secretKey = Nano.text(s3.secretKey || "", { placeholder: "the secret key" });
    var pathStyle = el("input", { type: "checkbox", checked: !!s3.forcePathStyle });

    function candidate() {
      var changes = { type: type.value };
      if (type.value === "local") {
        changes.local = {
          basePath: basePath.value.trim(),
          publicUrl: publicUrl.value.trim() || null,
        };
        changes.s3 = null;
      } else {
        changes.s3 = {
          endpoint: endpoint.value.trim() || null,
          bucket: bucket.value.trim() || null,
          region: region.value.trim() || null,
          accessKey: accessKey.value.trim() || null,
          secretKey: secretKey.value.trim() || null,
          forcePathStyle: pathStyle.checked,
        };
        changes.local = null;
      }
      return changes;
    }

    panel.appendChild(
      Nano.section(
        "Storage",
        "Where this app's files live. A file is not a row: it is bytes with a key, and the key is how they are found again.",
        [
          Nano.field("Kind", type),
          el("div", { class: "grid two" }, [
            Nano.field("Base path", basePath, "For the local disk: the folder the files go in."),
            Nano.field("Public URL", publicUrl, "Where the files are served from, if they are served."),
          ]),
          el("div", { class: "grid two" }, [
            Nano.field("Endpoint", endpoint),
            Nano.field("Bucket", bucket),
          ]),
          el("div", { class: "grid two" }, [
            Nano.field("Region", region),
            Nano.field("Access key", accessKey),
          ]),
          Nano.field("Secret key", secretKey),
          Nano.toggle("Use path-style addressing", pathStyle.checked, function () {
            pathStyle.checked = !pathStyle.checked;
          }),
          el("div", { class: "row" }, [
            el("button", {
              class: "button primary",
              type: "button",
              text: "Save",
              on: {
                click: function () {
                  saveConfig(record, { storage: candidate() }, "The storage is saved.");
                },
              },
            }),
            el("a", {
              class: "button",
              href: "#app/" + encodeURIComponent(record.id) + "/files",
              text: "The files",
            }),
          ]),
        ]
      )
    );
  };

  // -------------------------------------------------------------- the auth --

  var AUTH_PROVIDERS = ["google", "github", "facebook", "gitlab", "apple"];

  TAB_RENDERERS.auth = function (panel, record) {
    var config = (record.doc && record.doc.config) || {};
    var auth = config.auth || {};
    var features = auth.features || {};
    var providers = auth.providers || {};
    var redis = auth.redis || {};

    var emailPassword = el("input", {
      type: "checkbox",
      checked: !!features.emailPassword,
    });
    var redisEnabled = el("input", { type: "checkbox", checked: !!redis.enabled });
    var redisUrl = Nano.text(redis.url || "", { placeholder: "redis://localhost:6379" });

    var providerBox = el("div", { class: "grid two" });
    Object.keys(providers).forEach(function (name) {
      providerBox.appendChild(providerCard(record, name, providers[name] || {}));
    });

    panel.appendChild(
      Nano.section(
        "Authentication",
        "How people sign in to this app. The app's own secret signs its tokens, and a token signed by another app is refused here.",
        [
          Nano.toggle(
            "Sign in with an email and a password",
            !!features.emailPassword,
            function (checked) {
              emailPassword.checked = checked;
            }
          ),
          el("p", {
            class: "hint",
            text:
              "With this off, the app's people are made by the owner and sign in with " +
              "a token the app issues. With it on, they may sign up as well.",
          }),
          el("div", { class: "row" }, [
            el("button", {
              class: "button primary",
              type: "button",
              text: "Save",
              on: {
                click: function () {
                  saveConfig(
                    record,
                    {
                      auth: {
                        features: { emailPassword: emailPassword.checked },
                        redis: {
                          enabled: redisEnabled.checked,
                          url: redisUrl.value.trim() || null,
                        },
                      },
                    },
                    "The authentication is saved."
                  );
                },
              },
            }),
            el("button", {
              class: "button ghost",
              type: "button",
              text: "Show the signing secret",
              on: { click: function () { showSecret(record); } },
            }),
          ]),
        ]
      )
    );

    panel.appendChild(
      Nano.section(
        "Identity providers",
        "Sign in with Google, GitHub or another provider. The client secret is stored with the app and is never shown again.",
        [providerBox],
        [
          el("button", {
            class: "button small",
            type: "button",
            text: "Add a provider",
            on: { click: function () { addProvider(record); } },
          }),
        ]
      )
    );
  };

  function providerCard(record, name, provider) {
    var clientId = Nano.text(provider.clientId || "", { placeholder: "the client id" });
    var clientSecret = Nano.text("", {
      type: "password",
      placeholder: provider.clientSecret ? "stored — type to replace" : "the client secret",
    });
    var enabled = el("input", { type: "checkbox", checked: !!provider.enabled });

    return el("div", { class: "card flat" }, [
      el("div", { class: "row" }, [
        el("strong", { text: name }),
        el("span", { class: "spacer", style: "flex:1 1 auto" }),
        Nano.toggle("On", provider.enabled, function (checked) {
          enabled.checked = checked;
        }),
      ]),
      Nano.field("Client id", clientId),
      Nano.field("Client secret", clientSecret),
      el("div", { class: "row" }, [
        el("button", {
          class: "button small primary",
          type: "button",
          text: "Save",
          on: {
            click: function () {
              var changes = {
                enabled: enabled.checked,
                clientId: clientId.value.trim() || null,
              };
              if (clientSecret.value) changes.clientSecret = clientSecret.value;
              var providers = {};
              providers[name] = changes;
              saveConfig(record, { auth: { providers: providers } }, "The provider is saved.");
            },
          },
        }),
        el("button", {
          class: "button small ghost danger",
          type: "button",
          text: "Remove",
          on: {
            click: function () {
              Nano.confirmDialog(
                "Remove " + name + "?",
                "People who sign in with it will not be able to any more.",
                function (close, error) {
                  api(
                    "PATCH",
                    "/api/apps/" + encodeURIComponent(record.id),
                    { config: { auth: { providers: { [name]: null } } } }
                  )
                    .then(function () {
                      close();
                      toast("The provider is removed.");
                      Nano.render();
                    })
                    .catch(function (problem) {
                      error.textContent = problem.message;
                      error.hidden = false;
                    });
                },
                "Remove"
              );
            },
          },
        }),
      ]),
    ]);
  }

  function addProvider(record) {
    var name = Nano.select(
      AUTH_PROVIDERS.map(function (provider) {
        return [provider, provider];
      }),
      AUTH_PROVIDERS[0]
    );
    var clientId = Nano.text("", { placeholder: "the client id" });
    var clientSecret = Nano.text("", { type: "password", placeholder: "the client secret" });

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "Add an identity provider" }));
      body.appendChild(
        el("p", {
          text:
            "The provider signs people in; the app keeps its own account for each of " +
            "them. The client secret is stored with the app and is never shown again.",
        })
      );
      body.appendChild(Nano.field("Provider", name));
      body.appendChild(Nano.field("Client id", clientId));
      body.appendChild(Nano.field("Client secret", clientSecret));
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
          text: "Add",
          on: {
            click: function () {
              error.hidden = true;
              var provider = { enabled: true };
              if (clientId.value.trim()) provider.clientId = clientId.value.trim();
              if (clientSecret.value) provider.clientSecret = clientSecret.value;
              var providers = {};
              providers[name.value] = provider;
              api("PATCH", "/api/apps/" + encodeURIComponent(record.id), {
                config: { auth: { providers: providers } },
              })
                .then(function () {
                  close();
                  toast("The provider is added.");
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

  function showSecret(record) {
    var box = el("div", {}, [el("p", { class: "muted small", text: "Reading…" })]);
    Nano.dialog(function (body, close) {
      body.appendChild(el("h2", { text: "The signing secret" }));
      body.appendChild(
        el("p", {
          text:
            "This secret signs the app's own tokens. It is not a password, and it " +
            "is not shown again — so take it now if you need it.",
        })
      );
      body.appendChild(box);
      return [
        el("button", {
          class: "button primary",
          type: "button",
          text: "Done",
          on: { click: close },
        }),
      ];
    });
    api("GET", "/api/apps/" + encodeURIComponent(record.id) + "?includeSecrets=true")
      .then(function (full) {
        var secret =
          (full.doc && full.doc.config && full.doc.config.auth && full.doc.config.auth.secret) ||
          "";
        clear(box).appendChild(
          secret
            ? Nano.secretBox(secret, "The secret")
            : el("p", {
                class: "muted small",
                text: "This app has no signing secret of its own.",
              })
        );
      })
      .catch(function (error) {
        clear(box).appendChild(el("p", { class: "error", text: error.message }));
      });
  }

  // ------------------------------------------------------------ the people --

  TAB_RENDERERS.users = function (panel, record) {
    var list = el("div", {});
    panel.appendChild(
      Nano.section(
        "People",
        "The app's own people. They sign in to the app, not to the platform, and their tokens are refused everywhere else.",
        [
          el("div", { class: "row" }, [
            el("button", {
              class: "button primary",
              type: "button",
              text: "New person",
              on: { click: function () { addUser(record); } },
            }),
            el("button", {
              class: "button",
              type: "button",
              text: "Try a sign-in",
              on: { click: function () { tryAuth(record, "login"); } },
            }),
            el("button", {
              class: "button",
              type: "button",
              text: "Try a sign-up",
              on: { click: function () { tryAuth(record, "signup"); } },
            }),
          ]),
          list,
        ]
      )
    );
    load();

    function load() {
      clear(list).appendChild(el("p", { class: "muted small", text: "Loading…" }));
      mgmt("GET", "/users", undefined, record.id)
        .then(function (result) {
          var users = result.items || [];
          var box = clear(list);
          if (!users.length) {
            box.appendChild(
              Nano.empty(
                "Nobody yet",
                "Make one, or turn on sign-ups and let people sign up themselves."
              )
            );
            return;
          }
          box.appendChild(
            Nano.table(
              ["Email", "Role", "Verified", "Made", ""],
              users.map(function (user) {
                return [
                  el("span", { text: user.email }),
                  el("span", { class: "mono small", text: user.role || "user" }),
                  user.verified ? Nano.tag("yes", "ok") : Nano.tag("not yet"),
                  el("span", { class: "small muted", text: user.createdAt || "—" }),
                  el("div", { class: "row" }, [
                    el("button", {
                      class: "button small ghost",
                      type: "button",
                      text: "Change",
                      on: { click: function () { changeUser(record, user); } },
                    }),
                    el("button", {
                      class: "button small ghost danger",
                      type: "button",
                      text: "Remove",
                      on: { click: function () { removeUser(record, user); } },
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
  };

  function addUser(record) {
    var email = Nano.text("", { type: "email", placeholder: "ada@example.com" });
    var password = Nano.text("", { type: "password" });

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "New person" }));
      body.appendChild(
        el("p", {
          text:
            "This person signs in to the app with their own email and password. " +
            "They are in the app's own database and nowhere else.",
        })
      );
      body.appendChild(Nano.field("Email", email));
      body.appendChild(Nano.field("Password", password, "At least 8 characters."));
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
              mgmt(
                "POST",
                "/users",
                { email: email.value.trim(), password: password.value },
                record.id
              )
                .then(function () {
                  close();
                  toast("The person is made.");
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

  function changeUser(record, user) {
    var email = Nano.text(user.email, { type: "email" });
    var password = Nano.text("", { type: "password", placeholder: "leave it to keep it" });
    var role = Nano.text(user.role || "user", { placeholder: "user" });
    var verified = el("input", { type: "checkbox", checked: !!user.verified });

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "Change the person" }));
      body.appendChild(Nano.field("Email", email));
      body.appendChild(Nano.field("Password", password, "At least 8 characters."));
      body.appendChild(Nano.field("Role", role, "The role the app's rules are written against."));
      body.appendChild(
        Nano.toggle("The address is verified", user.verified, function (checked) {
          verified.checked = checked;
        })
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
          text: "Save",
          on: {
            click: function () {
              error.hidden = true;
              var changes = {
                email: email.value.trim(),
                role: role.value.trim() || "user",
                verified: verified.checked,
              };
              if (password.value) changes.password = password.value;
              mgmt(
                "PATCH",
                "/users/" + encodeURIComponent(user.id),
                changes,
                record.id
              )
                .then(function () {
                  close();
                  toast("The person is changed.");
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

  function removeUser(record, user) {
    Nano.confirmDialog(
      "Remove " + user.email + "?",
      "Their token stops working at once, and they may sign up again if sign-ups are on.",
      function (close, error) {
        mgmt("DELETE", "/users/" + encodeURIComponent(user.id), undefined, record.id)
          .then(function () {
            close();
            toast("The person is removed.");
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

  /**
   * Try the application's own sign-in, or its sign-up.
   *
   * These are the routes a front end calls, and they are the app's own:
   * the token they answer with is signed by the app's secret and is
   * refused by every other app and by the platform itself. If they do
   * not work here, they do not work anywhere.
   */
  function tryAuth(record, what) {
    var signingIn = what === "login";
    var email = Nano.text("", { type: "email" });
    var password = Nano.text("", { type: "password" });
    var answer = el("div", {});

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: signingIn ? "Try a sign-in" : "Try a sign-up" }));
      body.appendChild(
        el("p", {
          text: signingIn
            ? "The app's own sign-in: the same one a front end calls. It answers with " +
              "the app's token, which no other app accepts."
            : "The app's own sign-up. It is open only when the app takes sign-ups; " +
              "otherwise the owner makes the people instead.",
        })
      );
      body.appendChild(Nano.field("Email", email));
      body.appendChild(Nano.field("Password", password));
      body.appendChild(answer);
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
          text: signingIn ? "Sign in" : "Sign up",
          on: {
            click: function () {
              error.hidden = true;
              clear(answer).appendChild(
                el("p", { class: "muted small", text: signingIn ? "Signing in…" : "Signing up…" })
              );
              runtime(
                "POST",
                signingIn ? "/auth/login" : "/auth/signup",
                { email: email.value.trim(), password: password.value },
                record.id
              )
                .then(function (result) {
                  var box = clear(answer);
                  box.appendChild(
                    el("p", { class: "notice" }, [
                      el("span", { class: "dot" }),
                      " " +
                        (signingIn ? "Signed in as " : "Signed up as ")
                        + (result.user ? result.user.email : "—")
                        + ".",
                    ])
                  );
                  if (result.token) {
                    box.appendChild(Nano.secretBox(result.token, "The token"));
                  }
                  Nano.render();
                })
                .catch(function (problem) {
                  clear(answer).appendChild(
                    el("p", { class: "error", text: problem.message })
                  );
                });
            },
          },
        }),
      ];
    });
  }

  // ------------------------------------------------------- the collections --

  TAB_RENDERERS.collections = function (panel, record) {
    var schema = (record.doc && record.doc.schema) || {};
    var names = Object.keys(schema);
    var list = el("div", {});

    panel.appendChild(
      Nano.section(
        "Collections",
        "The collections this app declares. A declared collection may have columns; an undeclared one may hold any shape.",
        [
          el("div", { class: "row" }, [
            el("button", {
              class: "button primary",
              type: "button",
              text: "New collection",
              on: { click: function () { addCollection(record); } },
            }),
          ]),
          list,
        ]
      )
    );

    clear(list).appendChild(el("p", { class: "muted small", text: "Loading…" }));
    mgmt("GET", "/collections", undefined, record.id)
      .then(function (result) {
        var declared = result.collections || [];
        var box = clear(list);
        if (!declared.length) {
          box.appendChild(
            Nano.empty(
              "No collections declared",
              "A collection with columns is a promise about the shape of the rows."
            )
          );
          return;
        }
        box.appendChild(
          Nano.table(
            ["Collection", "Columns", ""],
            declared.map(function (name) {
              var columns = (schema[name] && schema[name].columns) || {};
              return [
                el("strong", { text: name }),
                el("span", {
                  class: "small muted",
                  text: Object.keys(columns).length
                    ? Object.keys(columns)
                        .map(function (column) {
                          return column + ": " + (columns[column].type || "any");
                        })
                        .join(", ")
                    : "any shape",
                }),
                el("div", { class: "row" }, [
                  el("button", {
                    class: "button small ghost",
                    type: "button",
                    text: "Edit",
                    on: { click: function () { editCollection(record, name, columns); } },
                  }),
                  el("button", {
                    class: "button small ghost danger",
                    type: "button",
                    text: "Remove",
                    on: { click: function () { removeCollection(record, name); } },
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
  };

  function addCollection(record) {
    var name = Nano.text("", { placeholder: "todos" });
    var columns = Nano.textarea("{}", {
      rows: 8,
      placeholder: '{ "title": { "type": "string" } }',
    });

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "New collection" }));
      body.appendChild(
        el("p", {
          text:
            "The columns are a JSON object. A column may say its type, and whether " +
            "it is required, unique or the primary key. An empty object means the " +
            "collection takes any shape.",
        })
      );
      body.appendChild(Nano.field("Name", name));
      body.appendChild(Nano.field("Columns", columns));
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
              var parsed;
              try {
                parsed = JSON.parse(columns.value || "{}");
              } catch (e) {
                error.textContent = "The columns are not JSON: " + e.message;
                error.hidden = false;
                return;
              }
              mgmt(
                "POST",
                "/collections",
                { name: name.value.trim(), columns: parsed },
                record.id
              )
                .then(function () {
                  close();
                  toast("The collection is declared.");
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

  function editCollection(record, name, columns) {
    var text = Nano.textarea(JSON.stringify(columns || {}, null, 2), { rows: 10 });

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "The columns of " + name }));
      body.appendChild(
        el("p", {
          text:
            "A column may say its type, and whether it is required, unique or the " +
            "primary key.",
        })
      );
      body.appendChild(Nano.field("Columns", text));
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
              var parsed;
              try {
                parsed = JSON.parse(text.value || "{}");
              } catch (e) {
                error.textContent = "The columns are not JSON: " + e.message;
                error.hidden = false;
                return;
              }
              mgmt(
                "PATCH",
                "/collections/" + encodeURIComponent(name),
                { columns: parsed },
                record.id
              )
                .then(function () {
                  close();
                  toast("The columns are saved.");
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

  function removeCollection(record, name) {
    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "Remove " + name + "?" }));
      body.appendChild(
        el("p", {
          text:
            "The rows go with it. The declaration is taken away first and the rows " +
            "after, so a store that refuses leaves the app as it was.",
        })
      );
      body.appendChild(
        Nano.field(
          "Say the name",
          Nano.text("", { placeholder: name }),
          "Type the collection's name to confirm."
        )
      );
      var input = body.querySelector("input");
      return [
        el("button", {
          class: "button",
          type: "button",
          text: "Cancel",
          on: { click: close },
        }),
        el("button", {
          class: "button danger",
          type: "button",
          text: "Remove",
          on: {
            click: function () {
              error.hidden = true;
              mgmt(
                "DELETE",
                "/collections/" + encodeURIComponent(name),
                { confirm: input.value.trim() },
                record.id
              )
                .then(function (result) {
                  close();
                  toast(
                    "The collection is removed" +
                      (result && result.rows ? ", and " + result.rows + " rows with it" : "") +
                      "."
                  );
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

  // --------------------------------------------------------------- the rows --

  TAB_RENDERERS.rows = function (panel, record) {
    var picker = Nano.select([], "");
    var body = el("div", {});
    // The page of rows being looked at: the runtime's own paging, which
    // is `$limit` and `$skip`.
    var page = { limit: 50, skip: 0 };
    panel.appendChild(
      Nano.section(
        "Rows",
        "The rows this app holds. What a page of them says, and what may be changed.",
        [
          el("div", { class: "row" }, [
            el("div", { class: "field inline" }, [
              el("span", { text: "Collection" }),
              picker,
            ]),
            el("button", {
              class: "button small",
              type: "button",
              text: "Refresh",
              on: { click: function () { page.skip = 0; loadRows(); } },
            }),
          ]),
          body,
        ],
        [
          el("button", {
            class: "button small primary",
            type: "button",
            text: "New row",
            on: { click: function () { addRow(record, picker.value); } },
          }),
        ]
      )
    );

    picker.addEventListener("change", loadRows);

    api("GET", "/api/apps/" + encodeURIComponent(record.id) + "/db")
      .then(function (result) {
        var names = result.collections || [];
        clear(picker);
        if (!names.length) {
          picker.appendChild(el("option", { value: "", text: "no collections" }));
          clear(body).appendChild(
            el("p", { class: "muted small", text: "This app has no collections yet." })
          );
          return;
        }
        names.forEach(function (name) {
          picker.appendChild(el("option", { value: name, text: name }));
        });
        var wanted = wantedCollection();
        picker.value =
          wanted && names.indexOf(wanted) >= 0 ? wanted : names[0];
        page.skip = 0;
        loadRows();
      })
      .catch(function (error) {
        clear(body).appendChild(el("p", { class: "error", text: error.message }));
      });

    function wantedCollection() {
      var match = /collection=([^&]+)/.exec(location.hash || "");
      return match ? decodeURIComponent(match[1]) : null;
    }

    function loadRows() {
      var name = picker.value;
      if (!name) return;
      clear(body).appendChild(el("p", { class: "muted small", text: "Loading…" }));
      runtime(
        "GET",
        "/" +
          encodeURIComponent(name) +
          "?$limit=" +
          page.limit +
          "&$skip=" +
          page.skip,
        undefined,
        record.id
      )
        .then(function (answer) {
          var box = clear(body);
          var rows = answer.data || [];
          if (!rows.length) {
            box.appendChild(
              Nano.empty(
                page.skip ? "No rows on this page" : "No rows",
                page.skip
                  ? "Go back to see the first ones."
                  : "This collection is empty."
              )
            );
            return;
          }
          var columns = [];
          rows.forEach(function (row) {
            Object.keys(row).forEach(function (key) {
              if (columns.indexOf(key) < 0) columns.push(key);
            });
          });
          var table = el("table", { class: "stackable" });
          var head = el("tr", {});
          columns.forEach(function (key) {
            head.appendChild(el("th", { text: key }));
          });
          head.appendChild(el("th", { text: "" }));
          var tbody = el("tbody", {});
          rows.forEach(function (row) {
            var tr = el("tr", {});
            columns.forEach(function (key) {
              var value = row[key];
              tr.appendChild(
                el("td", {
                  class: "mono",
                  text:
                    value === null || value === undefined
                      ? "—"
                      : typeof value === "object"
                      ? JSON.stringify(value)
                      : String(value),
                })
              );
            });
            var id = row.id;
            tr.appendChild(
              el("td", { class: "actions" }, [
                el("div", { class: "row" }, [
                  el("button", {
                    class: "button small ghost",
                    type: "button",
                    text: "Edit",
                    on: {
                      click: function () { editRow(record, name, row); },
                    },
                  }),
                  el("button", {
                    class: "button small ghost danger",
                    type: "button",
                    text: "Remove",
                    on: {
                      click: function () { removeRow(record, name, id); },
                    },
                  }),
                ]),
              ])
            );
            tbody.appendChild(tr);
          });
          table.appendChild(el("thead", {}, [head]));
          table.appendChild(tbody);
          box.appendChild(el("div", { class: "table-wrap" }, [table]));
          var total = answer.total || 0;
          var from = total === 0 ? 0 : page.skip + 1;
          var to = page.skip + rows.length;
          box.appendChild(
            el("div", { class: "pager" }, [
              el("span", {
                class: "count",
                text: total === 0 ? "No rows" : from + "–" + to + " of " + total,
              }),
              el("span", { class: "spacer" }),
              el("button", {
                class: "button small",
                type: "button",
                disabled: page.skip <= 0,
                text: "Previous",
                on: {
                  click: function () {
                    page.skip = Math.max(0, page.skip - page.limit);
                    loadRows();
                  },
                },
              }),
              el("button", {
                class: "button small",
                type: "button",
                disabled: to >= total,
                text: "Next",
                on: {
                  click: function () {
                    page.skip = page.skip + page.limit;
                    loadRows();
                  },
                },
              }),
            ])
          );
        })
        .catch(function (error) {
          clear(body).appendChild(el("p", { class: "error", text: error.message }));
        });
    }
  };

  function addRow(record, collection) {
    if (!collection) {
      toast("Choose a collection first.", true);
      return;
    }
    var body = Nano.textarea("{}", { rows: 8, placeholder: '{ "title": "write the spec" }' });

    Nano.dialog(function (box, close, error) {
      box.appendChild(el("h2", { text: "New row in " + collection }));
      box.appendChild(
        el("p", {
          text: "The row is JSON. The server owns id, createdAt and updatedAt.",
        })
      );
      box.appendChild(Nano.field("Row", body));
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
          text: "Add",
          on: {
            click: function () {
              error.hidden = true;
              var parsed;
              try {
                parsed = JSON.parse(body.value || "{}");
              } catch (e) {
                error.textContent = "The row is not JSON: " + e.message;
                error.hidden = false;
                return;
              }
              runtime("POST", "/" + encodeURIComponent(collection), parsed, record.id)
                .then(function () {
                  close();
                  toast("The row is added.");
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

  function editRow(record, collection, row) {
    var copy = {};
    Object.keys(row).forEach(function (key) {
      if (key === "id" || key === "createdAt" || key === "updatedAt") return;
      copy[key] = row[key];
    });
    var body = Nano.textarea(JSON.stringify(copy, null, 2), { rows: 10 });

    Nano.dialog(function (box, close, error) {
      box.appendChild(el("h2", { text: "The row" }));
      box.appendChild(
        el("p", {
          text:
            "The fields the server owns are not here: they are not yours to change.",
        })
      );
      box.appendChild(Nano.field("Row", body));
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
              var parsed;
              try {
                parsed = JSON.parse(body.value || "{}");
              } catch (e) {
                error.textContent = "The row is not JSON: " + e.message;
                error.hidden = false;
                return;
              }
              runtime(
                "PATCH",
                "/" + encodeURIComponent(collection) + "/" + encodeURIComponent(row.id),
                parsed,
                record.id
              )
                .then(function () {
                  close();
                  toast("The row is saved.");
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

  function removeRow(record, collection, id) {
    Nano.confirmDialog(
      "Remove the row?",
      "It goes for good. The app's own rules may refuse, and then it stays.",
      function (close, error) {
        runtime(
          "DELETE",
          "/" + encodeURIComponent(collection) + "/" + encodeURIComponent(id),
          undefined,
          record.id
        )
          .then(function () {
            close();
            toast("The row is removed.");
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

  // ------------------------------------------------------------- the access --

  TAB_RENDERERS.access = function (panel, record) {
    var config = (record.doc && record.doc.config) || {};
    var acl = config.acl || {};
    var rules = acl.rules || [];
    var enabled = el("input", { type: "checkbox", checked: !!acl.enabled });

    var list = el("div", {});
    panel.appendChild(
      Nano.section(
        "Access",
        "Who may do what. A permission is collection:action:resource, and * matches a part.",
        [
          Nano.toggle("Turn access control on", acl.enabled, function (checked) {
            enabled.checked = checked;
          }),
          el("div", { class: "row" }, [
            el("button", {
              class: "button primary",
              type: "button",
              text: "Save",
              on: {
                click: function () {
                  saveConfig(
                    record,
                    { acl: { enabled: enabled.checked } },
                    "The rules are turned " + (enabled.checked ? "on" : "off") + "."
                  );
                },
              },
            }),
            el("button", {
              class: "button",
              type: "button",
              text: "Add a rule",
              on: { click: function () { editRule(record, null, -1); } },
            }),
          ]),
          list,
        ]
      )
    );

    clear(list).appendChild(el("p", { class: "muted small", text: "Loading…" }));
    api("GET", "/api/apps/" + encodeURIComponent(record.id))
      .then(function (fresh) {
        var current = (fresh.doc && fresh.doc.config && fresh.doc.config.acl) || {};
        var currentRules = current.rules || [];
        var box = clear(list);
        if (!currentRules.length) {
          box.appendChild(
            Nano.empty(
              "No rules",
              "With access control on and no rules, nothing is allowed in."
            )
          );
          return;
        }
        box.appendChild(
          Nano.table(
            ["Name", "Permissions", "Effect", ""],
            currentRules.map(function (rule, at) {
              return [
                el("span", { text: rule.name || rule.id || "—" }),
                el("span", {
                  class: "mono small",
                  text: (rule.permissions || []).join("  "),
                }),
                rule.effect === "deny" ? Nano.tag("deny", "danger") : Nano.tag("allow", "ok"),
                el("div", { class: "row" }, [
                  el("button", {
                    class: "button small ghost",
                    type: "button",
                    text: "Edit",
                    on: { click: function () { editRule(record, rule, at); } },
                  }),
                  el("button", {
                    class: "button small ghost danger",
                    type: "button",
                    text: "Remove",
                    on: { click: function () { removeRule(record, rule, at); } },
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
  };

  function editRule(record, rule, at) {
    var name = Nano.text((rule && rule.name) || "", { placeholder: "a page may read the list" });
    var permissions = Nano.textarea(
      (rule && rule.permissions ? rule.permissions : []).join("\n"),
      { rows: 4, placeholder: "todos:list:*\n*:read:*" }
    );
    var effect = Nano.select(
      [
        ["allow", "allow"],
        ["deny", "deny"],
      ],
      (rule && rule.effect) || "allow"
    );
    var condition = Nano.textarea(
      (rule && rule.condition) ? JSON.stringify(rule.condition, null, 2) : "",
      { rows: 3, placeholder: '{ "user": "$user.id" }' }
    );

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: rule ? "Change the rule" : "Add a rule" }));
      body.appendChild(
        el("p", {
          text:
            "One permission per line. The condition is JSON, and it says when the " +
            "rule applies: $user.id is the person asking.",
        })
      );
      body.appendChild(Nano.field("Name", name));
      body.appendChild(Nano.field("Permissions", permissions));
      body.appendChild(Nano.field("Effect", effect));
      body.appendChild(Nano.field("Condition (JSON, optional)", condition));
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
              var parsed = null;
              if (condition.value.trim()) {
                try {
                  parsed = JSON.parse(condition.value);
                } catch (e) {
                  error.textContent = "The condition is not JSON: " + e.message;
                  error.hidden = false;
                  return;
                }
              }
              var made = {
                name: name.value.trim() || "a rule",
                permissions: permissions.value
                  .split("\n")
                  .map(function (line) { return line.trim(); })
                  .filter(Boolean),
                effect: effect.value,
              };
              if (parsed) made.condition = parsed;
              // Every rule has an id: the evaluator refuses a rule
              // without one, and a rule that cannot be named cannot be
              // changed or taken away.
              made.id = (rule && rule.id) || newRuleId();
              saveRule(record, rule, at, made);
            },
          },
        }),
      ];
    });
  }

  /** The rules the app has now, from the document it was drawn from. */
  function rulesOf(record) {
    var acl = (record.doc && record.doc.config && record.doc.config.acl) || {};
    return (acl.rules || []).slice();
  }

  /**
   * Save one rule.
   *
   * The rules are read again before they are written. The list on the
   * screen may be old, and a rule that changes another must change
   * *that* rule and not the last one in the list — and a rule that is
   * added must be added to the rules that are already there, not in
   * place of them.
   */
  function saveRule(record, rule, at, made) {
    api("GET", "/api/apps/" + encodeURIComponent(record.id))
      .then(function (fresh) {
        var acl = (fresh.doc && fresh.doc.config && fresh.doc.config.acl) || {};
        var rules = (acl.rules || []).slice();
        var where = placeOf(rules, rule, at);
        if (where >= 0) rules[where] = made;
        else rules.push(made);
        return saveConfig(record, { acl: { rules: rules } }, "The rule is saved.");
      })
      .catch(function (error) {
        fail(error);
      });
  }

  /** Take a rule away. */
  function removeRule(record, rule, at) {
    api("GET", "/api/apps/" + encodeURIComponent(record.id))
      .then(function (fresh) {
        var acl = (fresh.doc && fresh.doc.config && fresh.doc.config.acl) || {};
        var rules = (acl.rules || []).slice();
        var where = placeOf(rules, rule, at);
        if (where < 0) {
          fail(new Error("the rule is not there any more"));
          return;
        }
        rules.splice(where, 1);
        return saveConfig(record, { acl: { rules: rules } }, "The rule is removed.");
      })
      .catch(function (error) {
        fail(error);
      });
  }

  /** An id for a rule that has none. */
  function newRuleId() {
    return (
      "r" +
      Date.now().toString(36) +
      Math.floor(Math.random() * 0x10000).toString(36)
    );
  }

  /**
   * Where a rule is in the list.
   *
   * A rule with an id is found by it: the id is what the rule is. A
   * rule without one is found by the place it was drawn from.
   */
  function placeOf(rules, rule, at) {
    if (!rule) return -1;
    if (rule.id) {
      for (var index = 0; index < rules.length; index += 1) {
        if (rules[index] && rules[index].id === rule.id) return index;
      }
    }
    if (at >= 0 && at < rules.length) return at;
    return -1;
  }

  // --------------------------------------------------------------- the CORS --

  TAB_RENDERERS.cors = function (panel, record) {
    var config = (record.doc && record.doc.config) || {};
    var cors = config.cors || {};

    var enabled = el("input", { type: "checkbox", checked: !!cors.enabled });
    var origins = Nano.textarea((cors.origins || []).join("\n"), {
      rows: 4,
      placeholder: "https://app.example.com",
    });
    var credentials = el("input", {
      type: "checkbox",
      checked: !!cors.allowCredentials,
    });
    var maxAge = Nano.text(cors.maxAge === undefined ? 600 : cors.maxAge, {
      type: "number",
    });

    panel.appendChild(
      Nano.section(
        "CORS",
        "Which browser origins may read this app's answers. An origin that is not on the list gets no allow header, and the browser refuses to hand it the answer.",
        [
          Nano.toggle("Turn CORS on for this app", cors.enabled, function (checked) {
            enabled.checked = checked;
          }),
          Nano.field(
            "Origins",
            origins,
            "One per line. A full origin: scheme, host and port. A single * allows every origin."
          ),
          Nano.toggle("Allow credentials (cookies, authorization)", cors.allowCredentials, function (checked) {
            credentials.checked = checked;
          }),
          Nano.field("Max age", maxAge, "How long a browser may keep the answer, in seconds."),
          el("div", { class: "row" }, [
            el("button", {
              class: "button primary",
              type: "button",
              text: "Save",
              on: {
                click: function () {
                  saveConfig(
                    record,
                    {
                      cors: {
                        enabled: enabled.checked,
                        origins: origins.value
                          .split("\n")
                          .map(function (line) { return line.trim(); })
                          .filter(Boolean),
                        allowCredentials: credentials.checked,
                        maxAge: parseInt(maxAge.value, 10) || 0,
                      },
                    },
                    "The CORS is saved."
                  );
                },
              },
            }),
          ]),
        ]
      )
    );
  };

  // -------------------------------------------------------------- the email --

  var MAIL_PROVIDERS = {
    smtp: ["host", "port", "user", "password", "secure"],
    resend: ["apiKey"],
    postmark: ["apiKey"],
    sendgrid: ["apiKey"],
    mailgun: ["apiKey", "domain"],
    ses: ["apiKey", "region"],
    brevo: ["apiKey"],
  };

  TAB_RENDERERS.email = function (panel, record) {
    var config = (record.doc && record.doc.config) || {};
    var email = config.email || {};
    var provider = email.provider || "smtp";

    var enabled = el("input", { type: "checkbox", checked: !!email.enabled });
    var providerPicker = Nano.select(
      Object.keys(MAIL_PROVIDERS).map(function (name) {
        return [name, name];
      }),
      provider
    );
    var from = Nano.text(email.from || "", { placeholder: "hello@example.com" });
    var replyTo = Nano.text(email.replyTo || "", { placeholder: "reply@example.com" });

    var fieldsBox = el("div", { class: "grid two" });
    var inputs = {};

    function drawFields() {
      clear(fieldsBox);
      inputs = {};
      var names = MAIL_PROVIDERS[providerPicker.value] || [];
      names.forEach(function (name) {
        var input = Nano.text(email[name] === undefined ? "" : email[name], {
          type: name === "password" || name === "apiKey" ? "password" : "text",
          placeholder: name,
        });
        inputs[name] = input;
        fieldsBox.appendChild(Nano.field(name, input));
      });
    }

    drawFields();
    providerPicker.addEventListener("change", drawFields);

    panel.appendChild(
      Nano.section(
        "Email",
        "Where the app's mail comes from. A provider's own fields are the only ones it accepts, and a field of another provider is refused.",
        [
          Nano.toggle("Email is on", email.enabled, function (checked) {
            enabled.checked = checked;
          }),
          Nano.field("Provider", providerPicker),
          Nano.field("From", from, "The address the mail says it is from."),
          Nano.field("Reply to", replyTo),
          fieldsBox,
          el("div", { class: "row" }, [
            el("button", {
              class: "button primary",
              type: "button",
              text: "Save",
              on: {
                click: function () {
                  var changes = {
                    enabled: enabled.checked,
                    provider: providerPicker.value,
                    from: from.value.trim(),
                  };
                  if (replyTo.value.trim()) changes.replyTo = replyTo.value.trim();
                  Object.keys(inputs).forEach(function (name) {
                    var value = inputs[name].value.trim();
                    if (value) changes[name] = value;
                  });
                  saveConfig(record, { email: changes }, "The email is saved.");
                },
              },
            }),
          ]),
        ]
      )
    );
  };

  // ---------------------------------------------------------- the webhooks --

  /**
   * The webhooks of an application: where the news goes.
   *
   * The list is read from the management surface, so it shows what the
   * platform holds rather than what the document says — and the secret
   * is never one of those things.
   */
  TAB_RENDERERS.webhooks = function (panel, record) {
    var appId = record.id;
    var list = el("div", {});
    var deliveries = el("div", {});
    var form = el("div", {});

    panel.appendChild(
      Nano.section(
        "Webhooks",
        "Where this app's changes go. Each endpoint is a URL, a secret, and the events it wants. The body is signed, so the receiver can tell it came from here.",
        [list],
        [
          el("button", {
            class: "button small primary",
            type: "button",
            text: "Add endpoint",
            on: { click: function () { addEndpoint(record); } },
          }),
        ]
      )
    );

    panel.appendChild(
      Nano.section(
        "Deliveries",
        "What was sent, and what the receiver said.",
        [deliveries],
        [
          el("button", {
            class: "button small",
            type: "button",
            text: "Send a test",
            on: {
              click: function () {
                mgmt("POST", "/webhooks/test", null, appId)
                  .then(function () {
                    toast("The test is sent.");
                    loadDeliveries(appId, deliveries);
                  })
                  .catch(function (error) {
                    fail(error);
                  });
              },
            },
          }),
        ]
      )
    );

    clear(list).appendChild(el("p", { class: "muted small", text: "Loading…" }));
    mgmt("GET", "/webhooks", null, appId)
      .then(function (result) {
        var box = clear(list);
        var endpoints = result.endpoints || [];
        box.appendChild(
          Nano.facts([
            ["Webhooks are", result.enabled ? Nano.tag("on", "ok") : Nano.tag("off", "muted")],
            ["Application", el("span", { text: result.app || appId })],
          ])
        );
        if (!endpoints.length) {
          box.appendChild(
            Nano.empty(
              "No endpoints yet",
              "Add one and the app's changes will be carried there."
            )
          );
          return;
        }
        box.appendChild(
          Nano.table(
            ["Name", "URL", "Events", "Signature", "Secret"],
            endpoints.map(function (endpoint) {
              return [
                el("strong", { text: endpoint.id }),
                el("span", { class: "mono small", text: endpoint.url }),
                el("span", {
                  class: "small muted",
                  text: (endpoint.events || []).join(", ") || "every change",
                }),
                el("span", { class: "mono small", text: endpoint.signature }),
                endpoint.hasSecret
                  ? Nano.tag("set", "ok")
                  : Nano.tag("none", "muted"),
              ];
            })
          )
        );
      })
      .catch(function (error) {
        clear(list).appendChild(el("p", { class: "error", text: error.message }));
      });

    loadDeliveries(appId, deliveries);
  };

  /** The deliveries, newest first. */
  function loadDeliveries(appId, box) {
    mgmt("GET", "/webhooks/deliveries", null, appId)
      .then(function (result) {
        var items = result.items || [];
        var out = clear(box);
        if (!items.length) {
          out.appendChild(
            Nano.empty("Nothing sent yet", "The deliveries show up here.")
          );
          return;
        }
        out.appendChild(
          Nano.table(
            ["Endpoint", "Event", "Status", "When"],
            items.map(function (delivery) {
              return [
                el("span", { class: "mono small", text: delivery.id }),
                el("span", { class: "small", text: delivery.event }),
                delivery.ok
                  ? Nano.tag(String(delivery.status || "ok"), "ok")
                  : Nano.tag(delivery.error || "failed", "danger"),
                el("span", {
                  class: "small muted",
                  text: delivery.at
                    ? new Date(delivery.at * 1000).toISOString().slice(0, 19).replace("T", " ")
                    : "—",
                }),
              ];
            })
          )
        );
      })
      .catch(function (error) {
        clear(box).appendChild(el("p", { class: "error", text: error.message }));
      });
  }

  /** Add an endpoint. */
  function addEndpoint(record) {
    var name = Nano.text("primary", { placeholder: "primary" });
    var url = Nano.text("", { placeholder: "https://example.com/hook" });
    var secret = Nano.text("", { type: "password", placeholder: "the shared secret" });
    var signature = Nano.select(
      [
        ["standard", "standard (t=…,v1=…)"],
        ["hmac-sha256", "hmac-sha256 (sha256=…)"],
        ["base64", "base64"],
        ["none", "none"],
      ],
      "standard"
    );
    var events = Nano.text(
      "record.created, record.updated, record.patched, record.deleted",
      { placeholder: "record.created" }
    );

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "Add an endpoint" }));
      body.appendChild(
        el("p", {
          text: "Where the news goes, and how the body is signed.",
        })
      );
      body.appendChild(Nano.field("Name", name, "A name for this endpoint."));
      body.appendChild(
        Nano.field(
          "URL",
          url,
          "An https address. The platform will not reach one that is not."
        )
      );
      body.appendChild(Nano.field("Secret", secret, "The key the body is signed with."));
      body.appendChild(Nano.field("Signature", signature));
      body.appendChild(
        Nano.field("Events", events, "Which changes to carry. Empty means all of them.")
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
          text: "Save",
          on: {
            click: function () {
              error.hidden = true;
              var chosen = events.value
                .split(",")
                .map(function (one) { return one.trim(); })
                .filter(Boolean);
              // The endpoint is added, and the ones that are there are
              // left alone: the platform keeps the endpoints an
              // application has, and a secret it holds for one of them
              // is still held for it afterwards.
              var endpoint = {
                id: name.value.trim() || "primary",
                url: url.value.trim(),
                secret: secret.value,
                signature: signature.value,
                events: chosen,
              };
              mgmt(
                "POST",
                "/webhooks/endpoints",
                { endpoint: endpoint, enabled: true },
                record.id
              )
                .then(function () {
                  close();
                  toast("The endpoint is saved.");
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

  // -------------------------------------------------------------- the keys --

  TAB_RENDERERS.keys = function (panel, record) {
    var list = el("div", {});
    panel.appendChild(
      Nano.section(
        "API keys",
        "A credential a program holds, instead of the owner's password. The key itself is shown once, when it is made.",
        [list],
        [
          el("button", {
            class: "button small primary",
            type: "button",
            text: "New key",
            on: { click: function () { newKey(record); } },
          }),
        ]
      )
    );

    clear(list).appendChild(el("p", { class: "muted small", text: "Loading…" }));
    api("GET", "/api/apps/" + encodeURIComponent(record.id) + "/keys")
      .then(function (result) {
        var keys = result.items || [];
        var box = clear(list);
        if (!keys.length) {
          box.appendChild(
            Nano.empty("No keys yet", "Make one for the programs that talk to this app.")
          );
          return;
        }
        box.appendChild(
          Nano.table(
            ["Name", "Preview", "Scopes", "Expires", "Last used", ""],
            keys.map(function (key) {
              var expired = key.expiresAt && new Date(key.expiresAt) < new Date();
              return [
                el("strong", { text: key.name }),
                el("span", { class: "mono small", text: key.preview }),
                el("span", {
                  class: "mono small",
                  text: (key.scopes || []).join("  ") || "—",
                }),
                key.revoked
                  ? Nano.tag("revoked", "danger")
                  : expired
                  ? Nano.tag("expired", "warn")
                  : el("span", {
                      class: "small muted",
                      text: key.expiresAt
                        ? new Date(key.expiresAt * 1000).toISOString().slice(0, 10)
                        : "never",
                    }),
                el("span", {
                  class: "small muted",
                  text: key.lastUsedAt
                    ? new Date(key.lastUsedAt * 1000).toISOString().slice(0, 10)
                    : "never",
                }),
                el("div", { class: "row" }, [
                  el("button", {
                    class: "button small ghost",
                    type: "button",
                    text: "Revoke" ,
                    on: {
                      click: function () {
                        api(
                          "PATCH",
                          "/api/apps/" +
                            encodeURIComponent(record.id) +
                            "/keys/" +
                            encodeURIComponent(key.id),
                          { revoked: true }
                        )
                          .then(function () {
                            toast("The key is revoked.");
                            Nano.render();
                          })
                          .catch(fail);
                      },
                    },
                  }),
                  el("button", {
                    class: "button small ghost danger",
                    type: "button",
                    text: "Remove",
                    on: { click: function () { removeKey(record, key); } },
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
  };

  function removeKey(record, key) {
    Nano.confirmDialog(
      "Remove the key “" + key.name + "”?",
      "Anything holding it is refused from that moment.",
      function (close, error) {
        api(
          "DELETE",
          "/api/apps/" +
            encodeURIComponent(record.id) +
            "/keys/" +
            encodeURIComponent(key.id)
        )
          .then(function () {
            close();
            toast("The key is removed.");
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

  function newKey(record) {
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
    var scopes = [
      ["rows:read", "Read the rows of an app"],
      ["rows:write", "Write the rows of an app"],
      ["files:read", "Read the files of an app"],
      ["files:write", "Upload and remove the files of an app"],
      ["apps:read", "Read the apps"],
      ["apps:write", "Create, change and remove apps"],
      ["admin", "Everything, including making more keys"],
    ];
    var checks = scopes.map(function (scope) {
      var box = el("input", { type: "checkbox", checked: scope[0] === "rows:read" });
      return { scope: scope[0], box: box, label: scope[1] };
    });

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "New API key" }));
      body.appendChild(
        el("p", {
          text:
            "The key is shown once, when it is made, and not again: what is kept " +
            "is a hash of it.",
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
              var chosen = checks
                .filter(function (entry) { return entry.box.checked; })
                .map(function (entry) { return entry.scope; });
              if (!chosen.length) {
                error.textContent = "A key must be allowed to do something.";
                error.hidden = false;
                return;
              }
              var body_ = { name: name.value.trim(), scopes: chosen };
              if (expires.value) {
                body_.expiresAt =
                  Math.floor(Date.now() / 1000) +
                  parseInt(expires.value, 10) * 24 * 60 * 60;
              }
              api(
                "POST",
                "/api/apps/" + encodeURIComponent(record.id) + "/keys",
                body_
              )
                .then(function (result) {
                  close();
                  Nano.showSecret(result.secret || "", "The key");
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

  // ------------------------------------------------- the publishable keys --

  TAB_RENDERERS.pubkeys = function (panel, record) {
    var list = el("div", {});
    panel.appendChild(
      Nano.section(
        "Publishable keys",
        "The one credential a page may hold: it is in the clear, and it reads. A rule may name the “public” role, and the key may read only what that role may.",
        [list],
        [
          el("button", {
            class: "button small primary",
            type: "button",
            text: "New key",
            on: { click: function () { newPubKey(record); } },
          }),
        ]
      )
    );

    clear(list).appendChild(el("p", { class: "muted small", text: "Loading…" }));
    mgmt("GET", "/publishable-keys", undefined, record.id)
      .then(function (result) {
        var keys = result.items || [];
        var box = clear(list);
        if (!keys.length) {
          box.appendChild(
            Nano.empty("No publishable keys yet", "Make one for the front end.")
          );
          return;
        }
        keys.forEach(function (key) {
          box.appendChild(
            el("div", { class: "card flat" }, [
              el("div", { class: "row" }, [
                el("strong", { text: key.name }),
                el("span", { class: "spacer", style: "flex:1 1 auto" }),
                key.revoked
                  ? Nano.tag("revoked", "danger")
                  : Nano.tag("active", "ok"),
                el("button", {
                  class: "button small ghost danger",
                  type: "button",
                  text: "Remove",
                  on: {
                    click: function () {
                      mgmt(
                        "DELETE",
                        "/publishable-keys/" + encodeURIComponent(key.id),
                        undefined,
                        record.id
                      )
                        .then(function () {
                          toast("The key is removed.");
                          Nano.render();
                        })
                        .catch(fail);
                    },
                  },
                }),
              ]),
              Nano.secretBox(key.value || key.key || key.publicKey || "", "The key"),
            ])
          );
        });
      })
      .catch(function (error) {
        clear(list).appendChild(el("p", { class: "error", text: error.message }));
      });
  };

  function newPubKey(record) {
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
              mgmt("POST", "/publishable-keys", body_, record.id)
                .then(function () {
                  close();
                  toast("The key is made.");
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

  // ----------------------------------------------------------- the methods --

  TAB_RENDERERS.methods = function (panel, record) {
    var list = el("div", {});
    panel.appendChild(
      Nano.section(
        "Methods",
        "The methods this app answers. A method is a piece of the app's own code, named, and callable from here.",
        [list]
      )
    );

    clear(list).appendChild(el("p", { class: "muted small", text: "Loading…" }));
    mgmt("GET", "/methods", undefined, record.id)
      .then(function (result) {
        var names = result.methods || [];
        var box = clear(list);
        if (!names.length) {
          box.appendChild(
            Nano.empty("No methods", "This build registers none for this app.")
          );
          return;
        }
        names.forEach(function (name) {
          box.appendChild(
            el("div", { class: "card flat" }, [
              el("div", { class: "row" }, [
                el("strong", { class: "mono", text: name }),
                el("span", { class: "spacer", style: "flex:1 1 auto" }),
                el("button", {
                  class: "button small",
                  type: "button",
                  text: "Call it",
                  on: { click: function () { callMethod(record, name); } },
                }),
              ]),
            ])
          );
        });
      })
      .catch(function (error) {
        clear(list).appendChild(el("p", { class: "error", text: error.message }));
      });
  };

  function callMethod(record, name) {
    var args = Nano.textarea("{}", { rows: 6, placeholder: '{ "id": "todos" }' });
    var answer = el("div", {});

    Nano.dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: "Call " + name }));
      body.appendChild(
        el("p", { text: "The arguments are JSON. The answer is whatever the method says." })
      );
      body.appendChild(Nano.field("Arguments", args));
      body.appendChild(answer);
      return [
        el("button", {
          class: "button",
          type: "button",
          text: "Close",
          on: { click: close },
        }),
        el("button", {
          class: "button primary",
          type: "button",
          text: "Call",
          on: {
            click: function () {
              error.hidden = true;
              var parsed = {};
              if (args.value.trim()) {
                try {
                  parsed = JSON.parse(args.value);
                } catch (e) {
                  error.textContent = "The arguments are not JSON: " + e.message;
                  error.hidden = false;
                  return;
                }
              }
              clear(answer).appendChild(
                el("p", { class: "muted small", text: "Calling…" })
              );
              mgmt("POST", "/methods/" + encodeURIComponent(name), parsed, record.id)
                .then(function (result) {
                  clear(answer).appendChild(
                    el("pre", { class: "mono small", text: JSON.stringify(result, null, 2) })
                  );
                })
                .catch(function (problem) {
                  clear(answer).appendChild(
                    el("p", { class: "error", text: problem.message })
                  );
                });
            },
          },
        }),
      ];
    });
  }

  // ------------------------------------------------------------ the files --

  TAB_RENDERERS.files = function (panel, record) {
    var list = el("div", {});
    var upload = el("input", { type: "file" });

    panel.appendChild(
      Nano.section(
        "Files",
        "The files this app holds. A file is bytes with a key; the key is how they are found again.",
        [
          el("div", { class: "row" }, [
            upload,
            el("button", {
              class: "button small primary",
              type: "button",
              text: "Upload",
              on: {
                click: function () {
                  var file = upload.files && upload.files[0];
                  if (!file) {
                    toast("Choose a file first.", true);
                    return;
                  }
                  uploadFile(record, file);
                },
              },
            }),
          ]),
          list,
        ]
      )
    );

    load();

    function load() {
      clear(list).appendChild(el("p", { class: "muted small", text: "Loading…" }));
      runtime("GET", "/storage", undefined, record.id)
        .then(function (result) {
          var files = result.data || [];
          var box = clear(list);
          if (!files.length) {
            box.appendChild(Nano.empty("No files", "Upload one above."));
            return;
          }
          box.appendChild(
            Nano.table(
              ["Key", "Type", "Size", ""],
              files.map(function (file) {
                var name = file.key || file.name || file.path || "—";
                return [
                  el("span", { class: "mono small", text: name }),
                  el("span", { class: "small muted", text: file.contentType || "—" }),
                  el("span", {
                    class: "small muted",
                    text: file.size === undefined ? "—" : String(file.size),
                  }),
                  el("div", { class: "row" }, [
                    el("a", {
                      class: "button small ghost",
                      href:
                        "#app/" +
                        encodeURIComponent(record.id) +
                        "/files",
                      text: "Open",
                      on: {
                        click: function (event) {
                          event.preventDefault();
                          openFile(record, name);
                        },
                      },
                    }),
                    el("button", {
                      class: "button small ghost danger",
                      type: "button",
                      text: "Remove",
                      on: {
                        click: function () {
                          runtime(
                            "DELETE",
                            "/storage/" + encodeURIComponent(name),
                            undefined,
                            record.id
                          )
                            .then(function () {
                              toast("The file is removed.");
                              load();
                            })
                            .catch(fail);
                        },
                      },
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
  };

  function uploadFile(record, file) {
    // One request: the bytes go as the body, and the key and the type
    // are in the query string. A request with no body would make an
    // empty file of the same name and then be answered by the real
    // one, which is not a thing a person should have to think about.
    Nano.upload(
      "/storage?key=" + encodeURIComponent(file.name),
      file,
      file.type || "application/octet-stream",
      record.id
    )
      .then(function () {
        toast("The file is uploaded.");
        Nano.render();
      })
      .catch(function (error) {
        fail(error);
      });
  }

  function openFile(record, key) {
    runtime("GET", "/storage/" + encodeURIComponent(key) + "?download=1", undefined, record.id)
      .then(function (result) {
        Nano.dialog(function (body, close) {
          body.appendChild(el("h2", { text: key }));
          if (result && (result.url || result.downloadUrl || result.signedUrl)) {
            body.appendChild(
              el("p", {}, [
                el("a", {
                  href: result.url || result.downloadUrl || result.signedUrl,
                  target: "_blank",
                  rel: "noopener",
                  text: "Open the file",
                }),
              ])
            );
          } else {
            body.appendChild(
              el("pre", { class: "mono small", text: JSON.stringify(result, null, 2) })
            );
          }
          return [
            el("button", {
              class: "button primary",
              type: "button",
              text: "Close",
              on: { click: close },
            }),
          ];
        });
      })
      .catch(fail);
  }

  // ------------------------------------------------------------ the config --

  TAB_RENDERERS.config = function (panel, record) {
    var editor = Nano.textarea(
      JSON.stringify(record.doc ? record.doc.config : {}, null, 2),
      { rows: 16 }
    );
    var answer = el("div", {});

    panel.appendChild(
      Nano.section(
        "The configuration",
        "The whole configuration as one piece of JSON. What the platform does with it is up to the document's own rules.",
        [
          Nano.field("Configuration", editor),
          el("div", { class: "row wrap" }, [
            el("button", {
              class: "button",
              type: "button",
              text: "Validate",
              on: { click: function () { act("config/validate", "The configuration is valid."); } },
            }),
            el("button", {
              class: "button",
              type: "button",
              text: "Plan",
              on: { click: function () { act("config/plan", "Here is what would change."); } },
            }),
            el("button", {
              class: "button",
              type: "button",
              text: "Check",
              on: { click: function () { act("config/check", "Here is what answered."); } },
            }),
            el("button", {
              class: "button",
              type: "button",
              text: "Keep it as a plan",
              on: { click: function () { keepPlan(); } },
            }),
            el("button", {
              class: "button primary",
              type: "button",
              text: "Apply",
              on: { click: function () { applyConfig(); } },
            }),
          ]),
          answer,
        ]
      )
    );

    function parsed() {
      try {
        return JSON.parse(editor.value || "{}");
      } catch (e) {
        throw new Error("The configuration is not JSON: " + e.message);
      }
    }

    function act(path, note) {
      var body;
      try {
        body = parsed();
      } catch (e) {
        clear(answer).appendChild(el("p", { class: "error", text: e.message }));
        return;
      }
      clear(answer).appendChild(el("p", { class: "muted small", text: "Working…" }));
      mgmt("POST", "/" + path, body, record.id)
        .then(function (result) {
          var box = clear(answer);
          box.appendChild(el("p", { class: "notice" }, [el("span", { class: "dot" }), " " + note]));
          box.appendChild(
            el("pre", { class: "mono small", text: JSON.stringify(result, null, 2) })
          );
        })
        .catch(function (error) {
          var box = clear(answer);
          box.appendChild(el("p", { class: "error", text: error.message }));
          if (error.payload) {
            box.appendChild(
              el("pre", { class: "mono small", text: JSON.stringify(error.payload, null, 2) })
            );
          }
        });
    }

    function applyConfig() {
      var body;
      try {
        body = parsed();
      } catch (e) {
        clear(answer).appendChild(el("p", { class: "error", text: e.message }));
        return;
      }
      Nano.confirmDialog(
        "Apply this configuration?",
        "The change is recorded as a revision, and the app is left as it was if it does not pass the document's own checks.",
        function (close, error) {
          mgmt("POST", "/config/apply", body, record.id)
            .then(function (result) {
              close();
              toast("The configuration is applied.");
              var box = clear(answer);
              box.appendChild(
                el("pre", { class: "mono small", text: JSON.stringify(result, null, 2) })
              );
              Nano.render();
            })
            .catch(function (problem) {
              error.textContent = problem.message;
              error.hidden = false;
            });
        },
        "Apply"
      );
    }

    function keepPlan() {
      var body;
      try {
        body = parsed();
      } catch (e) {
        clear(answer).appendChild(el("p", { class: "error", text: e.message }));
        return;
      }
      clear(answer).appendChild(el("p", { class: "muted small", text: "Keeping…" }));
      mgmt("POST", "/config-plans", body, record.id)
        .then(function (result) {
          var box = clear(answer);
          box.appendChild(el("p", { class: "notice" }, [el("span", { class: "dot" }), " The plan is kept."]));
          box.appendChild(
            el("pre", { class: "mono small", text: JSON.stringify(result, null, 2) })
          );
        })
        .catch(function (error) {
          clear(answer).appendChild(el("p", { class: "error", text: error.message }));
        });
    }

    // The history and the plans.
    var history = el("div", {});
    panel.appendChild(
      Nano.section("History", "What has been applied, and what it changed.", [history])
    );
    mgmt("GET", "/config-versions", undefined, record.id)
      .then(function (result) {
        var revisions = result.revisions || [];
        var box = clear(history);
        if (!revisions.length) {
          box.appendChild(
            Nano.empty("No history yet", "The first change starts it.")
          );
          return;
        }
        box.appendChild(
          Nano.table(
            ["When", "What", "By", ""],
            revisions.map(function (revision) {
              return [
                el("span", { class: "small", text: revision.createdAt || "—" }),
                el("span", { text: revision.summary || revision.status || "—" }),
                el("span", { class: "small muted", text: revision.author || "—" }),
                el("button", {
                  class: "button small ghost",
                  type: "button",
                  text: "Roll back to this",
                  on: {
                    click: function () {
                      rollback(record, revision);
                    },
                  },
                }),
              ];
            })
          )
        );
      })
      .catch(function (error) {
        clear(history).appendChild(el("p", { class: "error", text: error.message }));
      });

    var plans = el("div", {});
    panel.appendChild(
      Nano.section(
        "Plans",
        "A proposal that was written down, so that it can be looked at, argued about, and applied later.",
        [plans]
      )
    );
    mgmt("GET", "/config-plans", undefined, record.id)
      .then(function (result) {
        var kept = result.plans || [];
        var box = clear(plans);
        if (!kept.length) {
          box.appendChild(
            Nano.empty("No plans", "Keep one above, and it appears here.")
          );
          return;
        }
        box.appendChild(
          Nano.table(
            ["When", "What", "State", ""],
            kept.map(function (plan) {
              return [
                el("span", { class: "small", text: plan.createdAt || "—" }),
                el("span", { text: plan.summary || "—" }),
                plan.status === "applied"
                  ? Nano.tag("applied", "ok")
                  : plan.stale
                  ? Nano.tag("stale", "warn")
                  : Nano.tag("pending", "accent"),
                plan.status === "applied"
                  ? el("span", { class: "small muted", text: "—" })
                  : el("button", {
                      class: "button small",
                      type: "button",
                      text: "Apply it",
                      on: {
                        click: function () {
                          mgmt(
                            "POST",
                            "/config-plans/" + encodeURIComponent(plan.id) + "/apply",
                            undefined,
                            record.id
                          )
                            .then(function () {
                              toast("The plan is applied.");
                              Nano.render();
                            })
                            .catch(fail);
                        },
                      },
                    }),
              ];
            })
          )
        );
      })
      .catch(function (error) {
        clear(plans).appendChild(el("p", { class: "error", text: error.message }));
      });
  };

  function rollback(record, revision) {
    Nano.confirmDialog(
      "Roll back to this revision?",
      "The configuration becomes what it was then. The rollback is recorded as a revision of its own, so the history is never erased.",
      function (close, error) {
        mgmt(
          "POST",
          "/config/rollback",
          { revision: revision.id },
          record.id
        )
          .then(function () {
            close();
            toast("The app is rolled back.");
            Nano.render();
          })
          .catch(function (problem) {
            error.textContent = problem.message;
            error.hidden = false;
          });
      },
      "Roll back"
    );
  }

  // ------------------------------------------------------------ the clone --

  TAB_RENDERERS.clone = function (panel, record) {
    var name = Nano.text("", { placeholder: (record.doc.app.name || "app") + "-copy" });
    var data = Nano.select(
      [
        ["omit", "Omit — the clone starts empty"],
        ["copy", "Copy — the rows are copied into the clone"],
        ["share", "Share — the clone reads the source's rows"],
      ],
      "omit"
    );
    var inherit = el("input", { type: "checkbox" });
    var database = Nano.text("", { placeholder: "leave it to use the source's" });
    var token = Nano.text("", { type: "password", placeholder: "the token for that database" });
    var provider = Nano.select(CLOUDS, "");
    var answer = el("div", {});

    panel.appendChild(
      Nano.section(
        "Clone",
        "A clone is another application: another id, another audience, another set of rows. By default it gets credentials of its own — a new signing secret, new bucket keys — and none of the source's people or keys.",
        [
          Nano.field("Name", name, "The clone's name. It becomes its id in the API."),
          Nano.field("Rows", data),
          Nano.field(
            "Database",
            database,
            "Leave it empty and the clone uses the source's database. Name one and the clone has a database of its own."
          ),
          Nano.field("Token", token, "The token for that database. The source's own token is never carried over."),
          Nano.field("Cloud", provider),
          el("label", { class: "check" }, [
            inherit,
            el("span", {}, [
              el("strong", { text: "Inherit the source's credentials" }),
              el("span", {
                class: "muted small",
                text:
                  " — the clone speaks as the source: the same signing secret, the same " +
                  "bucket keys, the same people. A clone that shares them is a way to " +
                  "write to production by accident.",
              }),
            ]),
          ]),
          el("div", { class: "row" }, [
            el("button", {
              class: "button primary",
              type: "button",
              text: "Clone",
              on: {
                click: function () {
                  var body = {
                    name: name.value.trim(),
                    data: data.value,
                    inheritCredentials: inherit.checked,
                  };
                  if (database.value.trim()) body.database = database.value.trim();
                  if (token.value) body.token = token.value;
                  if (provider.value) body.provider = provider.value;
                  clear(answer).appendChild(
                    el("p", { class: "muted small", text: "Cloning…" })
                  );
                  api(
                    "POST",
                    "/api/apps/" + encodeURIComponent(record.id) + "/clone",
                    body
                  )
                    .then(function (result) {
                      var box = clear(answer);
                      box.appendChild(
                        el("p", { class: "notice" }, [
                          el("span", { class: "dot" }),
                          " The clone is made.",
                        ])
                      );
                      box.appendChild(
                        el("pre", { class: "mono small", text: JSON.stringify(result, null, 2) })
                      );
                    })
                    .catch(function (error) {
                      clear(answer).appendChild(
                        el("p", { class: "error", text: error.message })
                      );
                    });
                },
              },
            }),
          ]),
          answer,
        ]
      )
    );
  };
})();
