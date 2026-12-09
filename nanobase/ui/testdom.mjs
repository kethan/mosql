/*
 * A very small DOM, for the console's own tests.
 *
 * The console is plain JavaScript that draws into a document, so testing
 * it means giving it a document. This is that document: enough of the
 * DOM for the console to run — elements, attributes, text, events,
 * classes and a handful of selectors — and no more.
 *
 * It is not a browser and does not pretend to be one. What it does is
 * let the console's own code run unchanged, so that a page which throws
 * throws here too.
 *
 *   node --test nanobase/ui/console.test.mjs
 */

/** The tags that never have children. */
const VOID = new Set([
  "area",
  "base",
  "br",
  "col",
  "embed",
  "hr",
  "img",
  "input",
  "link",
  "meta",
  "param",
  "source",
  "track",
  "wbr",
]);

/** An event. */
export class Event {
  constructor(type, options) {
    options = options || {};
    this.type = type;
    this.bubbles = !!options.bubbles;
    this.cancelable = !!options.cancelable;
    this.defaultPrevented = false;
    this.target = null;
  }

  preventDefault() {
    if (this.cancelable) this.defaultPrevented = true;
  }

  stopPropagation() {
    this.stopped = true;
  }
}

/** A text node. */
export class Text {
  constructor(text) {
    this.nodeType = 3;
    this.textContent = String(text);
    this.parentNode = null;
    this.childNodes = [];
  }
}

/** An element. */
export class El {
  constructor(tag, namespace) {
    this.nodeType = 1;
    this.tagName = String(tag).toUpperCase();
    this.localName = String(tag).toLowerCase();
    this.namespaceURI = namespace || null;
    this.childNodes = [];
    this.parentNode = null;
    this.attributes = {};
    this.style = {};
    this.listeners = {};
    this.id = "";
    this.className = "";
    this.checked = false;
    this.disabled = false;
    this.hidden = false;
    this.files = null;
    this.type = "";
  }

  /**
   * The value of the element.
   *
   * A select that nobody set a value on shows its first option, which
   * is what a browser does and what the console relies on.
   */
  get value() {
    if (this._value !== undefined) return this._value;
    if (this.localName === "select") {
      const first = this.children.find((child) => child.localName === "option");
      return first ? first.value : "";
    }
    return "";
  }

  set value(value) {
    this._value = value;
  }

  /** The class names, as a set-ish thing. */
  get classList() {
    const self = this;
    const names = () => String(self.className || "").split(/\s+/).filter(Boolean);
    return {
      add(name) {
        if (names().indexOf(name) < 0) {
          self.className = names().concat([name]).join(" ");
        }
      },
      remove(name) {
        self.className = names()
          .filter((other) => other !== name)
          .join(" ");
      },
      contains(name) {
        return names().indexOf(name) >= 0;
      },
      toggle(name, force) {
        const on = force === undefined ? !self.classList.contains(name) : !!force;
        if (on) self.classList.add(name);
        else self.classList.remove(name);
        return on;
      },
    };
  }

  get firstChild() {
    return this.childNodes[0] || null;
  }

  get children() {
    return this.childNodes.filter((node) => node.nodeType === 1);
  }

  appendChild(child) {
    if (child.parentNode) child.parentNode.removeChild(child);
    child.parentNode = this;
    this.childNodes.push(child);
    return child;
  }

  removeChild(child) {
    const at = this.childNodes.indexOf(child);
    if (at >= 0) {
      this.childNodes.splice(at, 1);
      child.parentNode = null;
    }
    return child;
  }

  remove() {
    if (this.parentNode) this.parentNode.removeChild(this);
  }

  setAttribute(name, value) {
    this.attributes[name] = String(value);
    if (name === "id") this.id = String(value);
    if (name === "class") this.className = String(value);
  }

  getAttribute(name) {
    if (name === "id") return this.id || null;
    if (name === "class") return this.className || null;
    return Object.prototype.hasOwnProperty.call(this.attributes, name)
      ? this.attributes[name]
      : null;
  }

  hasAttribute(name) {
    return this.getAttribute(name) !== null;
  }

  addEventListener(type, handler) {
    if (!this.listeners[type]) this.listeners[type] = [];
    this.listeners[type].push(handler);
  }

  removeEventListener(type, handler) {
    const list = this.listeners[type];
    if (!list) return;
    const at = list.indexOf(handler);
    if (at >= 0) list.splice(at, 1);
  }

  dispatchEvent(event) {
    event.target = this;
    const list = (this.listeners[event.type] || []).slice();
    for (const handler of list) {
      handler.call(this, event);
      if (event.defaultPrevented) break;
    }
    if (event.bubbles && this.parentNode && !event.stopped) {
      this.parentNode.dispatchEvent(event);
    }
    return !event.defaultPrevented;
  }

  click() {
    this.dispatchEvent(new Event("click", { bubbles: true, cancelable: true }));
  }

  focus() {
    /* there is no caret in a document that is not on screen */
  }

  get textContent() {
    if (this.nodeType === 3) return this.textContent;
    return this.childNodes
      .map((node) => (node.nodeType === 3 ? node.textContent : node.textContent))
      .join("");
  }

  set textContent(value) {
    for (const child of this.childNodes) child.parentNode = null;
    this.childNodes = [];
    if (value === "" || value === null || value === undefined) return;
    this.appendChild(new Text(String(value)));
  }

  get innerHTML() {
    return this.textContent;
  }

  /** Every descendant, in order. */
  descendants() {
    const out = [];
    const walk = (node) => {
      for (const child of node.childNodes) {
        out.push(child);
        if (child.nodeType === 1) walk(child);
      }
    };
    walk(this);
    return out;
  }

  querySelectorAll(selector) {
    const groups = String(selector)
      .split(",")
      .map((part) => part.trim())
      .filter(Boolean);
    const out = [];
    for (const node of this.descendants()) {
      if (node.nodeType !== 1) continue;
      if (groups.some((group) => matches(node, group))) out.push(node);
    }
    return out;
  }

  querySelector(selector) {
    const found = this.querySelectorAll(selector);
    return found.length ? found[0] : null;
  }
}

/** Does an element match one selector? */
function matches(node, selector) {
  // A selector is a chain of steps separated by spaces: each step may be
  // a tag, a class, an id, or an attribute test.
  const steps = selector.split(/\s+/).filter(Boolean);
  if (!steps.length) return false;
  if (!matchesStep(node, steps[steps.length - 1])) return false;
  // The ancestors, from the closest outwards.
  let ancestor = node.parentNode;
  for (let index = steps.length - 2; index >= 0; index -= 1) {
    let found = false;
    while (ancestor && ancestor.nodeType === 1) {
      if (matchesStep(ancestor, steps[index])) {
        found = true;
        ancestor = ancestor.parentNode;
        break;
      }
      ancestor = ancestor.parentNode;
    }
    if (!found) return false;
  }
  return true;
}

/** Does an element match one step of a selector? */
function matchesStep(node, step) {
  if (step === "*") return true;
  if (step.startsWith("#")) return node.id === step.slice(1);
  if (step.startsWith(".")) return node.classList.contains(step.slice(1));
  const attribute = /^\[([a-zA-Z-]+)(?:=["']?([^"'\]]*)["']?)?\]$/.exec(step);
  if (attribute) {
    const name = attribute[1];
    if (attribute[2] === undefined) return node.getAttribute(name) !== null;
    return node.getAttribute(name) === attribute[2];
  }
  if (step.includes(":")) {
    // A pseudo-class: only `:last-child` is used, and it is enough.
    const [base, pseudo] = step.split(":");
    if (pseudo !== "last-child") return false;
    if (base && !matchesStep(node, base)) return false;
    const siblings = node.parentNode ? node.parentNode.children : [node];
    return siblings[siblings.length - 1] === node;
  }
  return node.localName === step.toLowerCase();
}

/** The document. */
export class Document extends El {
  constructor() {
    super("#document");
    this.nodeType = 9;
    this.readyState = "loading";
    this.documentElement = new El("html");
    this.body = new El("body");
    this.documentElement.appendChild(this.body);
    this.appendChild(this.documentElement);
  }

  createElement(tag) {
    return new El(tag);
  }

  createElementNS(namespace, tag) {
    return new El(tag, namespace);
  }

  createTextNode(text) {
    return new Text(text);
  }

  getElementById(id) {
    for (const node of this.descendants()) {
      if (node.nodeType === 1 && node.id === id) return node;
    }
    return null;
  }
}

/**
 * Parse a page of HTML into a document.
 *
 * The parser is small on purpose: the console's own page is well
 * formed, and the tests are about the console's code and not about the
 * corners of HTML.
 */
export function parseHtml(html) {
  const document = new Document();
  const stack = [document.body];
  let index = 0;

  while (index < html.length) {
    const next = html.indexOf("<", index);
    if (next < 0) {
      addText(stack[stack.length - 1], html.slice(index));
      break;
    }
    if (next > index) addText(stack[stack.length - 1], html.slice(index, next));

    if (html.startsWith("<!--", next)) {
      const end = html.indexOf("-->", next);
      index = end < 0 ? html.length : end + 3;
      continue;
    }
    if (html.startsWith("<!", next)) {
      const end = html.indexOf(">", next);
      index = end < 0 ? html.length : end + 1;
      continue;
    }
    if (html.startsWith("</", next)) {
      const end = html.indexOf(">", next);
      const name = html.slice(next + 2, end).trim().toLowerCase();
      for (let depth = stack.length - 1; depth > 0; depth -= 1) {
        if (stack[depth].localName === name) {
          stack.length = depth;
          break;
        }
      }
      index = end + 1;
      continue;
    }

    const end = findTagEnd(html, next);
    const raw = html.slice(next + 1, end);
    const selfClosing = raw.trimEnd().endsWith("/");
    const body = selfClosing ? raw.trimEnd().slice(0, -1) : raw;
    const name = body.match(/^[a-zA-Z][a-zA-Z0-9-]*/);
    if (!name) {
      index = end + 1;
      continue;
    }
    const tag = name[0].toLowerCase();
    const node = new El(tag);
    for (const [key, value] of attributesOf(body.slice(tag.length))) {
      node.setAttribute(key, value);
    }
    stack[stack.length - 1].appendChild(node);
    if (!selfClosing && !VOID.has(tag)) stack.push(node);
    index = end + 1;
  }

  return document;
}

/** Where does a tag end? */
function findTagEnd(html, start) {
  let quote = null;
  for (let index = start + 1; index < html.length; index += 1) {
    const c = html[index];
    if (quote) {
      if (c === quote) quote = null;
      continue;
    }
    if (c === '"' || c === "'") {
      quote = c;
      continue;
    }
    if (c === ">") return index;
  }
  return html.length;
}

/** The attributes of a tag. */
function attributesOf(text) {
  const out = [];
  const pattern = /([a-zA-Z_:@][-a-zA-Z0-9_:.]*)\s*(?:=\s*("([^"]*)"|'([^']*)'|([^\s"'>]+)))?/g;
  let match;
  while ((match = pattern.exec(text))) {
    const name = match[1];
    const value = match[3] !== undefined ? match[3] : match[4] !== undefined ? match[4] : match[5] !== undefined ? match[5] : "";
    out.push([name, value]);
  }
  return out;
}

/** A text node, unless it is only whitespace between two tags. */
function addText(parent, text) {
  parent.appendChild(new Text(text));
}
