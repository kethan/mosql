/*
 * The console — the core.
 *
 * One page, no framework, no build step: plain JavaScript talking to
 * the same HTTP API the command line talks to. The console has no
 * privileged path into the platform, so anything it can do, a script
 * can do.
 *
 * This file is the shell — the helpers, the router, the sign-in — and
 * the pieces every page shares. The pages themselves live beside it:
 *
 *   console.js   this file: helpers, the API client, the router, the
 *                shell, and the dialogs every page opens
 *   pages.js     the platform's own pages: the overview, the apps, the
 *                accounts, the keys, the events
 *   app.js       the pages about one application: its database, its
 *                storage, its people, its rows, its rules, its files
 *
 * Everything hangs off one name, `window.Nano`, so the three files can
 * find each other without a module loader and without a bundler.
 *
 * The API it uses:
 *
 *   POST   /api/auth/login                     sign in
 *   GET    /api/auth/me                        who the token belongs to
 *   GET    /api/v1/platform/health             is the platform up
 *   GET    /api/v1/platform/accounts           the people who may manage it
 *   POST   /api/v1/platform/accounts           add one
 *   PATCH  /api/v1/platform/accounts/{id}      change one
 *   DELETE /api/v1/platform/accounts/{id}      remove one
 *   GET    /api/events                         the events the platform knows
 *   GET    /api/apps?search=&page=             the apps, filtered and paged
 *   POST   /api/apps                           create one
 *   GET    /api/apps/{id}                      one app's document
 *   PATCH  /api/apps/{id}                      change part of it
 *   DELETE /api/apps/{id}                      remove it
 *   POST   /api/apps/{id}/clone                 clone it
 *   GET    /api/apps/{id}/keys                 its API keys
 *   POST   /api/apps/{id}/db/test              try a database configuration
 *   GET    /api/apps/{id}/db                   its collections
 *   GET    /api/apps/{id}/db/{collection}      its rows
 *
 *   GET    /api/v1/management/app              the app's document
 *   GET    /api/v1/management/config           its configuration
 *   POST   /api/v1/management/config/plan      what an apply would change
 *   POST   /api/v1/management/config/check     will it work?
 *   POST   /api/v1/management/config/apply     make the change
 *   POST   /api/v1/management/config/rollback  go back to an earlier one
 *   GET    /api/v1/management/config-plans     the plans that were kept
 *   GET    /api/v1/management/config-versions   the history
 *   GET    /api/v1/management/collections      the collections it declares
 *   POST   /api/v1/management/collections      declare one
 *   DELETE /api/v1/management/collections/{n}  undeclare one
 *   GET    /api/v1/management/users             the app's own people
 *   POST   /api/v1/management/users             make one
 *   PATCH  /api/v1/management/users/{id}        change one
 *   DELETE /api/v1/management/users/{id}        remove one
 *   GET    /api/v1/management/keys              its API keys
 *   GET    /api/v1/management/publishable-keys  its publishable keys
 *   GET    /api/v1/management/methods           the methods it answers
 *   POST   /api/v1/management/methods/{name}    call one
 *   GET    /api/v1/storage                     its files
 *   POST   /api/v1/storage                     put a file there
 *   DELETE /api/v1/storage/{key}               take a file away
 */

(function () {
  "use strict";

  var Nano = (window.Nano = window.Nano || {});

  // ------------------------------------------------------------- helpers --

  /**
   * Build an element.
   *
   * `props` may hold `class`, `text`, `on` (event handlers), `attrs`,
   * `value`, `checked`, `disabled`, `hidden` and anything else that goes
   * on the element. Children are elements or strings.
   */
  function el(tag, props, children) {
    var node = document.createElement(tag);
    props = props || {};
    Object.keys(props).forEach(function (key) {
      var value = props[key];
      if (value === undefined || value === null || value === false) return;
      if (key === "class") node.className = value;
      else if (key === "text") node.textContent = value;
      else if (key === "on") {
        Object.keys(value).forEach(function (event) {
          node.addEventListener(event, value[event]);
        });
      } else if (key === "attrs") {
        Object.keys(value).forEach(function (name) {
          node.setAttribute(name, value[name]);
        });
      } else if (key === "value") node.value = value;
      else if (key === "checked") node.checked = !!value;
      else if (key === "disabled") node.disabled = !!value;
      else if (key === "hidden") node.hidden = !!value;
      else node[key] = value;
    });
    (Array.isArray(children) ? children : children ? [children] : []).forEach(
      function (child) {
        if (child === null || child === undefined || child === false) return;
        node.appendChild(
          typeof child === "string" || typeof child === "number"
            ? document.createTextNode(String(child))
            : child
        );
      }
    );
    return node;
  }

  function clear(node) {
    while (node && node.firstChild) node.removeChild(node.firstChild);
    return node;
  }

  /** An inline SVG icon from the sprite the shell uses. */
  function icon(paths, size) {
    var svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("aria-hidden", "true");
    if (size) {
      svg.style.width = size + "px";
      svg.style.height = size + "px";
    }
    paths.forEach(function (d) {
      var node = document.createElementNS("http://www.w3.org/2000/svg", "path");
      node.setAttribute("d", d);
      svg.appendChild(node);
    });
    return svg;
  }

  var ICONS = {
    plus: ["M12 5v14M5 12h14"],
    trash: ["M4 7h16", "M9 7V5h6v2", "M6 7l1 13h10l-1-13"],
    check: ["M4 12l5 5L20 6"],
    bolt: ["M13 3 5 14h6l-1 7 8-11h-6z"],
    copy: ["M9 9h10v10H9z", "M5 15V5h10"],
    chevronLeft: ["M15 6l-6 6 6 6"],
    chevronRight: ["M9 6l6 6-6 6"],
    eye: ["M2 12s4-7 10-7 10 7 10 7-4 7-10 7-10-7-10-7z", "M12 15a3 3 0 100-6 3 3 0 000 6z"],
    eyeOff: ["M3 3l18 18", "M10.6 10.6a3 3 0 004.2 4.2", "M9.4 5.3A9.7 9.7 0 0112 5c6 0 10 7 10 7a17 17 0 01-2.7 3.6", "M6.2 6.7A17 17 0 002 12s4 7 10 7a9.8 9.8 0 003.8-.8"],
    download: ["M12 4v10", "M8 11l4 4 4-4", "M5 19h14"],
    upload: ["M12 20V10", "M8 13l4-4 4 4", "M5 5h14"],
    refresh: ["M20 12a8 8 0 11-2.3-5.6", "M20 4v5h-5"],
    key: ["M14 10a4 4 0 11-3.5 2H8v3H5v3H2v-3l9-9z"],
    user: ["M12 12a4 4 0 100-8 4 4 0 000 8z", "M4 21a8 8 0 0116 0"],
    users: ["M9 12a4 4 0 100-8 4 4 0 000 8z", "M2 21a7 7 0 0114 0", "M17 4.5a4 4 0 010 7.5", "M18 21h4a6 6 0 00-4-5.7"],
    database: ["M12 3c4.4 0 8 1.3 8 3s-3.6 3-8 3-8-1.3-8-3 3.6-3 8-3z", "M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6", "M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3"],
    folder: ["M3 6h6l2 2h10v10H3z"],
    table: ["M3 5h18v14H3z", "M3 10h18", "M9 10v9"],
    shield: ["M12 3l8 3v6c0 5-3.4 8-8 9-4.6-1-8-4-8-9V6z"],
    mail: ["M3 5h18v14H3z", "M3 6l9 7 9-7"],
    globe: ["M12 3a9 9 0 100 18 9 9 0 000-18z", "M3 12h18", "M12 3c3 3.5 3 14 0 18-3-4-3-14.5 0-18z"],
    code: ["M9 7l-5 5 5 5", "M15 7l5 5-5 5"],
    copy2: ["M8 8h11v11H8z", "M5 16V5h11"],
    history: ["M12 7v5l3 2", "M3 12a9 9 0 109-9 9 9 0 00-6.4 2.6L3 8", "M3 4v4h4"],
    puzzle: ["M10 4h4v3a2 2 0 104 0h3v4h-3a2 2 0 100-4v-3z", "M4 10h4a2 2 0 10-4 0z"],
  };

  // --------------------------------------------------------------- state --

  var state = {
    token: null,
    user: null,
    route: { name: "overview", key: null, tab: "overview" },
    list: { search: "", page: 1, perPage: 12, total: 0, pages: 1 },
    apps: [],
    keys: [],
    keyApp: "",
    pubKeys: [],
    pubKeyApp: "",
    version: "",
  };

  var dom = {};

  /** The pages that have been registered, by name. */
  var pages = {};

  /** Register a page. A page is a function of the panel and the route. */
  function register(name, render) {
    pages[name] = render;
  }

  // ----------------------------------------------------------------- api --

  /**
   * Talk to the API.
   *
   * `app` names the application the request is about, and it goes in
   * the header: the header says *which* app, the credential says whether
   * the caller may touch it.
   */
  function api(method, path, body, app) {
    var headers = {};
    // A body only when there is one to send. A GET or a HEAD carries
    // none — the browser refuses a request that has one — and a null
    // body is no body at all, only the word "null".
    var carries =
      body !== undefined &&
      body !== null &&
      method !== "GET" &&
      method !== "HEAD";
    if (carries) headers["content-type"] = "application/json";
    if (state.token) headers["authorization"] = "Bearer " + state.token;
    if (app) headers["x-nanobase-app"] = app;
    return fetch(path, {
      method: method,
      headers: headers,
      body: carries ? JSON.stringify(body) : undefined,
    }).then(function (response) {
      var isJson = (response.headers.get("content-type") || "").indexOf("json") >= 0;
      return (isJson ? response.json() : response.text()).then(function (payload) {
        if (!response.ok) {
          var message =
            payload && payload.message
              ? payload.message
              : "the server said " + response.status;
          var error = new Error(message);
          error.status = response.status;
          error.code = payload && payload.code;
          error.payload = payload;
          throw error;
        }
        return payload;
      });
    });
  }

  /** The management surface of one app, named by the header. */
  function mgmt(method, path, body, app) {
    return api(method, "/api/v1/management" + path, body, app);
  }

  /** The runtime surface of one app, named by the header. */
  function runtime(method, path, body, app) {
    return api(method, "/api/v1" + path, body, app);
  }

  /**
   * Send bytes to the runtime surface of one app.
   *
   * The body is not JSON: a file is bytes with a key, and the key and
   * the type are in the query string. The headers are the ones every
   * other request carries, plus the type of the bytes.
   */
  function upload(path, body, type, app) {
    var headers = {};
    if (state.token) headers["authorization"] = "Bearer " + state.token;
    if (app) headers["x-nanobase-app"] = app;
    if (type) headers["content-type"] = type;
    return fetch("/api/v1" + path, {
      method: "POST",
      headers: headers,
      body: body,
    }).then(function (response) {
      var isJson = (response.headers.get("content-type") || "").indexOf("json") >= 0;
      return (isJson ? response.json() : response.text()).then(function (payload) {
        if (!response.ok) {
          var message =
            payload && payload.message
              ? payload.message
              : "the server said " + response.status;
          var error = new Error(message);
          error.status = response.status;
          error.code = payload && payload.code;
          error.payload = payload;
          throw error;
        }
        return payload;
      });
    });
  }

  function toast(message, bad) {
    dom.toast.textContent = message;
    dom.toast.className = "toast" + (bad ? " bad" : "");
    dom.toast.hidden = false;
    clearTimeout(toast.timer);
    toast.timer = setTimeout(function () {
      dom.toast.hidden = true;
    }, bad ? 7000 : 3000);
  }

  function fail(error) {
    toast(error && error.message ? error.message : String(error), true);
  }

  // --------------------------------------------------------------- login --

  function showLogin(message) {
    dom.app.hidden = true;
    dom.login.hidden = false;
    if (message) {
      dom.loginError.textContent = message;
      dom.loginError.hidden = false;
    }
    setTimeout(function () {
      dom.loginEmail.focus();
    }, 0);
  }

  function showConsole() {
    dom.login.hidden = true;
    dom.app.hidden = false;
    dom.who.textContent = state.user ? state.user.email : "";
    render();
  }

  function signIn(event) {
    event.preventDefault();
    dom.loginError.hidden = true;
    dom.loginSubmit.disabled = true;
    api("POST", "/api/auth/login", {
      email: dom.loginEmail.value.trim(),
      password: dom.loginPassword.value,
    })
      .then(function (result) {
        state.token = result.token;
        state.user = result.user;
        try {
          localStorage.setItem("nanobase.token", state.token);
        } catch (e) {
          /* a private window: the token lasts until the tab closes */
        }
        dom.loginPassword.value = "";
        showConsole();
      })
      .catch(function (error) {
        dom.loginError.textContent = error.message;
        dom.loginError.hidden = false;
      })
      .finally(function () {
        dom.loginSubmit.disabled = false;
      });
  }

  function signOut() {
    api("POST", "/api/auth/logout")
      .catch(function () {
        /* the token is thrown away by the client either way */
      })
      .finally(function () {
        state.token = null;
        state.user = null;
        try {
          localStorage.removeItem("nanobase.token");
        } catch (e) {
          /* nothing to remove */
        }
        location.hash = "#overview";
        showLogin();
      });
  }

  // -------------------------------------------------------------- router --

  function parseRoute() {
    var hash = (location.hash || "#overview").replace(/^#\/?/, "");
    var parts = hash.split("/").filter(Boolean);
    if (parts[0] === "app" && parts[1]) {
      return {
        name: "app",
        key: decodeURIComponent(parts[1]),
        tab: parts[2] || "overview",
      };
    }
    var known = ["overview", "apps", "accounts", "keys", "pubkeys", "events"];
    if (known.indexOf(parts[0]) >= 0) {
      return { name: parts[0], key: null, tab: "overview" };
    }
    return { name: "overview", key: null, tab: "overview" };
  }

  function navigate(hash) {
    if (location.hash === hash) render();
    else location.hash = hash;
  }

  function onRouteChanged() {
    state.route = parseRoute();
    closeNav();
    markNav();
    render();
  }

  /** Mark the sidebar item for the page we are on. */
  function markNav() {
    var wanted = state.route.name === "app" ? "apps" : state.route.name;
    Array.prototype.forEach.call(
      document.querySelectorAll(".nav-item[data-route]"),
      function (item) {
        item.classList.toggle("active", item.getAttribute("data-route") === wanted);
      }
    );
  }

  // -------------------------------------------------------------- render --

  function render() {
    var panel = dom.panel;
    clear(panel);
    var route = state.route;
    var page = pages[route.name];
    if (!page) {
      panel.appendChild(
        el("div", { class: "empty" }, [
          el("h3", { text: "Nothing here" }),
          el("p", { text: "That page does not exist." }),
        ])
      );
      return;
    }
    try {
      page(panel, route);
    } catch (error) {
      clear(panel).appendChild(
        el("div", { class: "empty" }, [
          el("h3", { text: "The page could not be drawn" }),
          el("p", { text: error.message }),
        ])
      );
    }
  }

  // ------------------------------------------------------- shared pieces --

  /** The head of a page: a title, a line about it, and some actions. */
  function pageHead(title, note, actions) {
    return el("div", { class: "page-head" }, [
      el("div", {}, [
        el("h1", { text: title }),
        note ? el("p", { text: note }) : null,
      ]),
      el("div", { class: "spacer" }),
      el("div", { class: "head-actions" }, actions || []),
    ]);
  }

  /** A titled block of content. */
  function section(title, note, children, extra) {
    var head = title
      ? el("div", { class: "section-head" }, [
          el("h2", { text: title }),
          extra ? el("div", { class: "head-actions" }, extra) : null,
        ])
      : null;
    return el("section", { class: "section" }, [
      head,
      note ? el("p", { class: "section-note", text: note }) : null,
    ].concat(children || []));
  }

  /** A labelled form field. */
  function field(label, control, hint) {
    return el("label", { class: "field" }, [
      el("span", { text: label }),
      control,
      hint ? el("span", { class: "hint", text: hint }) : null,
    ]);
  }

  /** A text input. */
  function text(value, options) {
    options = options || {};
    var input = el("input", {
      type: options.type || "text",
      value: value === undefined || value === null ? "" : String(value),
      placeholder: options.placeholder || "",
      attrs: {
        autocomplete: options.autocomplete || "off",
        spellcheck: "false",
      },
    });
    if (options.disabled) input.disabled = true;
    if (options.id) input.id = options.id;
    if (options.on) {
      Object.keys(options.on).forEach(function (name) {
        input.addEventListener(name, options.on[name]);
      });
    }
    return input;
  }

  /** A multi-line box. */
  function textarea(value, options) {
    options = options || {};
    var box = el("textarea", {
      value: value === undefined || value === null ? "" : String(value),
      attrs: { rows: options.rows || 4, spellcheck: "false" },
    });
    if (options.placeholder) box.setAttribute("placeholder", options.placeholder);
    if (options.id) box.id = options.id;
    if (options.on) {
      Object.keys(options.on).forEach(function (name) {
        box.addEventListener(name, options.on[name]);
      });
    }
    return box;
  }

  /** A drop-down. `options` is a list of `[value, label]` or plain strings. */
  function select(options, value, onChange) {
    var box = el("select", {});
    (options || []).forEach(function (option) {
      var pair = Array.isArray(option) ? option : [option, option];
      box.appendChild(el("option", { value: pair[0], text: pair[1] }));
    });
    // An empty value is left alone: a drop-down that nobody chose from
    // shows its first entry, and a browser asked to show an entry that
    // is not there shows none at all.
    if (value !== undefined && value !== null && value !== "") {
      box.value = String(value);
    }
    if (onChange) box.addEventListener("change", onChange);
    return box;
  }

  /** A switch: a checkbox with a label beside it. */
  function toggle(label, checked, onChange) {
    var box = el("input", { type: "checkbox", checked: !!checked });
    box.addEventListener("change", function () {
      onChange(box.checked);
    });
    return el("label", { class: "switch" }, [box, el("span", { text: label })]);
  }

  /** A definition list of facts. */
  function facts(pairs) {
    var list = el("dl", { class: "kv" });
    pairs.forEach(function (pair) {
      if (!pair) return;
      list.appendChild(el("dt", { text: pair[0] }));
      list.appendChild(el("dd", {}, [pair[1]]));
    });
    return list;
  }

  /** A table of rows. `columns` is a list of names; `rows` a list of arrays. */
  function table(columns, rows) {
    var head = el("tr", {});
    columns.forEach(function (name) {
      head.appendChild(el("th", { text: name }));
    });
    var body = el("tbody", {});
    rows.forEach(function (cells) {
      var tr = el("tr", {});
      cells.forEach(function (cell) {
        tr.appendChild(
          el("td", {}, [
            cell === null || cell === undefined
              ? el("span", { class: "muted", text: "—" })
              : typeof cell === "string" || typeof cell === "number"
              ? el("span", { text: String(cell) })
              : cell,
          ])
        );
      });
      body.appendChild(tr);
    });
    return el("div", { class: "table-wrap" }, [
      el("table", {}, [el("thead", {}, [head]), body]),
    ]);
  }

  /** The empty state of a list. */
  function empty(title, note, action) {
    return el("div", { class: "empty" }, [
      el("h3", { text: title }),
      note ? el("p", { text: note }) : null,
      action || null,
    ]);
  }

  /** A small tag saying what something is. */
  function tag(text, kind) {
    return el("span", { class: "tag" + (kind ? " " + kind : ""), text: text });
  }

  /** A button that copies a value to the clipboard. */
  function copyButton(value, label) {
    return el("button", {
      class: "button small ghost",
      type: "button",
      title: "Copy",
      on: {
        click: function () {
          if (navigator.clipboard && navigator.clipboard.writeText) {
            navigator.clipboard.writeText(value);
            toast("Copied.");
          } else {
            toast("The value is " + value);
          }
        },
      },
    }, [icon(ICONS.copy), label ? label : null]);
  }

  /**
   * A secret, shown only when it is asked for.
   *
   * The value is in the page either way — it came from the API in the
   * clear — so the switch is a convenience and not a boundary. It is
   * still worth having: a shoulder-reader should not be shown a token
   * because a page happened to be open.
   */
  function secretBox(value, label) {
    var shown = false;
    var code = el("code", { class: "mono secret" });
    var button = el("button", {
      class: "button small ghost",
      type: "button",
      on: { click: function () { shown = !shown; draw(); } },
    });

    function draw() {
      code.textContent = shown ? value : "•".repeat(Math.min(String(value).length, 24));
      clear(button).appendChild(icon(shown ? ICONS.eyeOff : ICONS.eye));
      button.appendChild(document.createTextNode(shown ? " Hide" : " Show"));
    }

    draw();
    return el("div", { class: "secret-row" }, [
      el("div", {}, [label ? el("span", { class: "secret-label", text: label }) : null, code]),
      el("div", { class: "row" }, [button, copyButton(value)]),
    ]);
  }

  // ------------------------------------------------------------- dialogs --

  /**
   * Open a dialog.
   *
   * `build` is given the body of the dialog and a `close` function, and
   * returns the buttons. It is the one place a dialog is made, so every
   * dialog looks the same and every one of them closes the same way.
   */
  function dialog(build) {
    var backdrop = el("div", { class: "dialog-backdrop" });
    var body = el("div", { class: "dialog" });
    var error = el("p", { class: "error", role: "alert", hidden: true });

    function close() {
      if (backdrop.parentNode) backdrop.parentNode.removeChild(backdrop);
      document.removeEventListener("keydown", onKey);
    }

    function onKey(event) {
      if (event.key === "Escape") close();
    }

    var buttons = build(body, close, error) || [];
    body.appendChild(error);
    body.appendChild(el("div", { class: "dialog-actions" }, buttons));
    backdrop.appendChild(body);
    backdrop.addEventListener("click", function (event) {
      if (event.target === backdrop) close();
    });
    document.addEventListener("keydown", onKey);
    document.body.appendChild(backdrop);
    var first = body.querySelector("input, select, textarea");
    if (first) first.focus();
    return { close: close, error: error, body: body };
  }

  /**
   * Ask before something that cannot be undone.
   *
   * The note says what will happen and what will not, because "are you
   * sure?" is not a warning.
   */
  function confirmDialog(title, note, onYes, yesLabel) {
    dialog(function (body, close, error) {
      body.appendChild(el("h2", { text: title }));
      if (note) body.appendChild(el("p", { text: note }));
      return [
        el("button", { class: "button", type: "button", text: "Cancel", on: { click: close } }),
        el("button", {
          class: "button danger",
          type: "button",
          text: yesLabel || "Remove",
          on: {
            click: function () {
              onYes(close, error);
            },
          },
        }),
      ];
    });
  }

  // --------------------------------------------------------------- shell --

  function closeNav() {
    document.body.classList.remove("nav-open");
    dom.menuToggle.setAttribute("aria-expanded", "false");
  }

  function toggleNav() {
    var open = document.body.classList.toggle("nav-open");
    dom.menuToggle.setAttribute("aria-expanded", open ? "true" : "false");
  }

  function start() {
    dom.app = document.getElementById("app");
    dom.login = document.getElementById("login");
    dom.panel = document.getElementById("panel");
    dom.toast = document.getElementById("toast");
    dom.who = document.getElementById("who");
    dom.version = document.getElementById("version");
    dom.loginEmail = document.getElementById("login-email");
    dom.loginPassword = document.getElementById("login-password");
    dom.loginError = document.getElementById("login-error");
    dom.loginSubmit = document.getElementById("login-submit");
    dom.menuToggle = document.getElementById("menu-toggle");
    dom.scrim = document.getElementById("scrim");
    dom.search = document.getElementById("global-search");
    dom.searchInput = document.getElementById("search-input");

    document.getElementById("login-form").addEventListener("submit", signIn);
    document.getElementById("logout").addEventListener("click", signOut);
    document.getElementById("new-app").addEventListener("click", function () {
      navigate("#apps");
      setTimeout(function () {
        // The dialog is written in the platform's own pages, which are
        // a separate file with a scope of their own. It is reached
        // through `Nano`, the name the files share.
        Nano.openCreateAppDialog();
      }, 0);
    });
    dom.menuToggle.addEventListener("click", toggleNav);
    dom.scrim.addEventListener("click", closeNav);

    // The search box filters the apps. It is the one thing a person
    // reaches for first, so it works from anywhere.
    var searchTimer = null;
    dom.search.addEventListener("submit", function (event) {
      event.preventDefault();
      state.list.search = dom.searchInput.value.trim();
      state.list.page = 1;
      navigate("#apps");
      render();
    });
    dom.searchInput.addEventListener("input", function () {
      clearTimeout(searchTimer);
      searchTimer = setTimeout(function () {
        state.list.search = dom.searchInput.value.trim();
        state.list.page = 1;
        if (state.route.name === "apps") render();
      }, 200);
    });

    window.addEventListener("hashchange", onRouteChanged);

    // The token, if there is one.
    var saved = null;
    try {
      saved = localStorage.getItem("nanobase.token");
    } catch (e) {
      saved = null;
    }
    if (!saved) {
      showLogin();
      return;
    }
    state.token = saved;
    api("GET", "/api/auth/me")
      .then(function (result) {
        state.user = result.user || result;
        showConsole();
      })
      .catch(function () {
        state.token = null;
        try {
          localStorage.removeItem("nanobase.token");
        } catch (e) {
          /* nothing to remove */
        }
        showLogin();
      });
  }

  // ---------------------------------------------------------- the exports --

  Nano.el = el;
  Nano.clear = clear;
  Nano.icon = icon;
  Nano.ICONS = ICONS;
  Nano.state = state;
  Nano.pages = pages;
  Nano.register = register;
  Nano.api = api;
  Nano.mgmt = mgmt;
  Nano.runtime = runtime;
  Nano.upload = upload;
  Nano.toast = toast;
  Nano.fail = fail;
  Nano.navigate = navigate;
  Nano.render = render;
  Nano.pageHead = pageHead;
  Nano.section = section;
  Nano.field = field;
  Nano.text = text;
  Nano.textarea = textarea;
  Nano.select = select;
  Nano.toggle = toggle;
  Nano.facts = facts;
  Nano.table = table;
  Nano.empty = empty;
  Nano.tag = tag;
  Nano.copyButton = copyButton;
  Nano.secretBox = secretBox;
  Nano.dialog = dialog;
  Nano.confirmDialog = confirmDialog;
  Nano.openCreateAppDialog = function () {};

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", start);
  } else {
    start();
  }
})();
