/*
 * The console, in a real browser.
 *
 * The console's own tests (`console.test.mjs`) run the real page and the
 * real scripts in a document of their own — no browser, no dependency.
 * That is enough for the console's behaviour, and it is not enough for
 * its appearance: a document has no layout, so a rule that hides
 * something by the wrong rule, or a strip of tabs that does not fit,
 * cannot be seen from there. Those are the things this script is for.
 *
 *   npm install --no-save puppeteer-core
 *   node nanobase/ui/browser-review.mjs
 *
 * The browser is whichever one is on the machine, or the one CHROME_PATH
 * names:
 *
 *   CHROME_PATH=/usr/bin/chromium node nanobase/ui/browser-review.mjs
 *
 * The platform it walks is one this script starts itself, on a port of
 * its own, with a file of its own — nothing here touches a real
 * installation. The owner account it signs in with is created for it.
 *
 *   BASE=http://127.0.0.1:8099 node nanobase/ui/browser-review.mjs
 *
 * ...which is how the review is run against a platform somebody else
 * started.
 *
 * Every page and every tab is walked, every console error and every
 * failed request is collected, and a screenshot of each is written. The
 * exit code is the verdict: zero errors and zero failed requests is a
 * pass.
 */

import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const OUT = process.env.OUT || path.join(os.tmpdir(), "nanobase-browser-review");
const EMAIL = "ada@example.com";
const PASSWORD = "correct horse";

/** Where a browser may be found, and where one is looked for. */
const BROWSERS = [
  process.env.CHROME_PATH,
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
  "/usr/bin/google-chrome",
  "/usr/bin/google-chrome-stable",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
].filter(Boolean);

const browser = BROWSERS.find((candidate) => fs.existsSync(candidate));
if (!browser) {
  console.error(
    "No browser found. Point CHROME_PATH at one, or install Chromium:\n" +
      "  " +
      BROWSERS.slice(1, 4).join("\n  ")
  );
  process.exit(2);
}

let puppeteer;
try {
  puppeteer = (await import("puppeteer-core")).default;
} catch (e) {
  // The dependency is often installed where the command was run from,
  // rather than beside this file — `npm install --no-save
  // puppeteer-core` in the repository root is the usual way.
  try {
    const require = createRequire(path.join(process.cwd(), "package.json"));
    puppeteer = (await import(`file://${require.resolve("puppeteer-core")}`)).default;
  } catch (inner) {
    console.error(
      "puppeteer-core is not installed. It is a review tool, not a " +
        "dependency of the console:\n" +
        "  npm install --no-save puppeteer-core"
    );
    process.exit(2);
  }
}

// ------------------------------------------------------- the platform --

/** Start a platform of our own, unless one was named. */
async function startPlatform() {
  if (process.env.BASE) return { base: process.env.BASE, stop: () => {} };

  const binary = path.join(HERE, "..", "target", "release", "nanobase");
  if (!fs.existsSync(binary)) {
    console.error(
      `No binary at ${binary}. Build it first:\n  cargo build --release --manifest-path nanobase/Cargo.toml`
    );
    process.exit(2);
  }

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "nanobase-review-"));
  const data = path.join(dir, "data.db");
  const port = 8137;

  // The platform needs an owner before anybody may sign in to it, and
  // the owner is made by `init` — not by the API.
  const init = spawnSync(
    binary,
    ["init", "--email", EMAIL, "--password", PASSWORD, "--data", data],
    { encoding: "utf8" }
  );
  if (init.status !== 0) {
    console.error(`nanobase init failed:\n${init.stderr || init.stdout}`);
    process.exit(2);
  }

  const child = spawn(binary, ["serve", "--host", "127.0.0.1", "--port", String(port), "--data", data], {
    stdio: ["ignore", "pipe", "pipe"],
  });

  const base = `http://127.0.0.1:${port}`;
  for (let attempt = 0; attempt < 60; attempt += 1) {
    try {
      const answer = await fetch(`${base}/api/v1/platform/health`);
      if (answer.ok) break;
    } catch (e) {
      /* not up yet */
    }
    await new Promise((resolve) => setTimeout(resolve, 200));
  }

  return {
    base,
    stop: () => {
      child.kill();
      fs.rmSync(dir, { recursive: true, force: true });
    },
  };
}

// ------------------------------------------------------------ the walk --

const platform = await startPlatform();
const BASE = platform.base;

fs.rmSync(OUT, { recursive: true, force: true });
fs.mkdirSync(OUT, { recursive: true });

const chrome = await puppeteer.launch({
  executablePath: browser,
  headless: true,
  args: [
    "--no-sandbox",
    "--disable-setuid-sandbox",
    "--disable-dev-shm-usage",
    "--disable-gpu",
    "--disable-gpu-compositing",
    "--disable-software-rasterizer",
  ],
});

const page = await chrome.newPage();
await page.setViewport({ width: 1440, height: 1000 });

const errors = [];
const failed = [];
page.on("console", (message) => {
  if (message.type() === "error") errors.push(`console.error: ${message.text()}`);
});
page.on("pageerror", (error) => errors.push(`pageerror: ${error.message}`));
page.on("requestfailed", (request) =>
  failed.push(`request failed: ${request.method()} ${request.url()} — ${request.failure()?.errorText}`)
);
page.on("response", (response) => {
  if (response.status() >= 400) {
    failed.push(`http ${response.status()}: ${response.request().method()} ${response.url()}`);
  }
});

const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const shots = [];

async function capture(label) {
  const file = path.join(
    OUT,
    `${String(shots.length + 1).padStart(2, "0")}-${label.replace(/[^a-z0-9]+/gi, "-").toLowerCase()}.png`
  );
  await page.screenshot({ path: file, fullPage: true });
  shots.push({ label, file });
}

console.log(`the console: ${BASE}`);
console.log(`the browser: ${browser}`);
console.log(`the shots:   ${OUT}`);

// The sign-in card, before anybody has signed in.
await page.goto(`${BASE}/`, { waitUntil: "networkidle2" });
await wait(500);
const before = await page.evaluate(() => ({
  app: getComputedStyle(document.getElementById("app")).display,
  login: getComputedStyle(document.getElementById("login")).display,
}));
console.log(`before the sign-in: the console is ${before.app}, the card is ${before.login}`);
if (before.app !== "none" || before.login === "none") {
  errors.push("the sign-in card and the console are shown at the same time");
}
await capture("sign-in");

// In.
await page.type("#login-email", EMAIL, { delay: 5 });
await page.type("#login-password", PASSWORD, { delay: 5 });
await page.click("#login-submit");
await page.waitForFunction(() => !document.getElementById("app").hidden, { timeout: 15000 });
await wait(600);

// The tabs of an application are walked below, so there has to be an
// application. One is made through the API, the way a person would
// make one through the console's own dialog.
const token = await page.evaluate(() => localStorage.getItem("nanobase.token"));
const made = await fetch(`${BASE}/api/v1/platform/apps`, {
  method: "POST",
  headers: { "Content-Type": "application/json", Authorization: `Bearer ${token}` },
  body: JSON.stringify({ name: "review" }),
});
if (!made.ok) {
  errors.push(`the application could not be made: ${made.status} ${await made.text()}`);
}
const after = await page.evaluate(() => ({
  app: getComputedStyle(document.getElementById("app")).display,
  login: getComputedStyle(document.getElementById("login")).display,
}));
console.log(`after the sign-in:  the console is ${after.app}, the card is ${after.login}`);
if (after.login !== "none" || after.app === "none") {
  errors.push("the sign-in card is still on the page after the sign-in");
}

// The platform's own pages.
const globals = await page.$$eval(".nav-item[data-route]", (els) =>
  els.map((el) => el.getAttribute("data-route"))
);
console.log(`\nthe ${globals.length} global pages`);
for (const route of globals) {
  const mark = errors.length;
  await page.click(`.nav-item[data-route="${route}"]`);
  await wait(1000);
  await capture(`global-${route}`);
  console.log(`  ${errors.length > mark ? "✗" : "✓"} ${route}`);
}

// An application, and its tabs.
await page.click('.nav-item[data-route="apps"]');
await wait(1200);
const opened = await page.evaluate(() => {
  const link = document.querySelector('#panel a[href^="#app/"]');
  if (!link) return null;
  link.click();
  return link.getAttribute("href");
});
await wait(1500);
console.log(`\nthe tabs of ${opened || "(no application)"}`);
const tabs = await page.$$eval("#panel .tab", (els) => els.map((el) => el.textContent.trim()));
for (const tab of tabs) {
  const mark = errors.length;
  await page.evaluate((name) => {
    const el = [...document.querySelectorAll("#panel .tab")].find(
      (candidate) => candidate.textContent.trim() === name
    );
    if (el) el.click();
  }, tab);
  await wait(1000);
  await capture(`tab-${tab.replace(/[^a-z0-9]+/gi, "-").toLowerCase()}`);
  console.log(`  ${errors.length > mark ? "✗" : "✓"} ${tab}`);
}

// The verdict.
console.log("\n--- the verdict ---");
console.log(`screenshots:     ${shots.length}`);
console.log(`console errors:  ${errors.length}`);
errors.forEach((error) => console.log(`  ${error}`));
console.log(`failed requests: ${failed.length}`);
failed.forEach((entry) => console.log(`  ${entry}`));

fs.writeFileSync(path.join(OUT, "report.json"), JSON.stringify({ shots, errors, failed }, null, 2));

await chrome.close();
platform.stop();
process.exit(errors.length || failed.length ? 1 : 0);
