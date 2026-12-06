// Prepare only the dedicated validation profile on the installed Chrome Stable.
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const readline = require("node:readline");

const [profileArg, extensionArg, rootArg, mode, ready] = process.argv.slice(2);
if (!profileArg || !extensionArg || !rootArg) throw new Error("usage: node load_m3_chrome_extension.cjs PROFILE EXTENSION QA_ROOT");
const profile = fs.realpathSync(profileArg);
const extension = fs.realpathSync(extensionArg);
const root = fs.realpathSync(rootArg);
const relative = path.relative(root, profile);
if (!relative || relative === ".." || relative.startsWith(`..${path.sep}`) || path.isAbsolute(relative)
    || !fs.lstatSync(path.join(root, ".memex-validation"), { throwIfNoEntry: false })?.isFile()
    || !fs.existsSync(path.join(profile, "NativeMessagingHosts", "dev.memexinbrowser.relay.json"))) {
  throw new Error("Expected a closed, registered Chrome QA profile");
}
const lock = path.join(profile, "SingletonLock");
if (fs.lstatSync(lock, { throwIfNoEntry: false })) {
  const match = fs.readlinkSync(lock).match(/-(\d+)$/);
  if (!match) throw new Error("Unrecognized Chrome QA lock");
  try {
    process.kill(Number(match[1]), 0);
    throw new Error("The Chrome QA profile is still open");
  } catch (error) {
    if (error.code !== "ESRCH") throw error;
    // Chrome itself will recover the stale singleton for this dedicated profile.
  }
}
const hold = mode === "--hold";
if (mode && !hold) throw new Error("Unknown Chrome QA mode");
if (hold && !ready) throw new Error("Chrome hold mode needs an absolute readiness path");

const chrome = spawn("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", [
  `--user-data-dir=${profile}`, "--no-default-browser-check", "--no-first-run",
  "--disable-background-networking", "--no-startup-window",
  "--remote-debugging-pipe", "--enable-unsafe-extension-debugging",
  ...(hold ? ["--remote-debugging-address=127.0.0.1", "--remote-debugging-port=0",
    "--host-resolver-rules=MAP *.fixture.test ~NOTFOUND",
    // CDP displays the side panel document as a tab while the fixture stays active.
    "--disable-background-timer-throttling", "--disable-renderer-backgrounding",
    "--disable-backgrounding-occluded-windows"] : []),
], { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] });

const replies = new Map();
let nextId = 0;
let content = "";

chrome.stdio[4].setEncoding("utf8").on("data", chunk => {
  const lines = (content + chunk).split("\0");
  content = lines.pop();
  for (const line of lines) {
    const message = JSON.parse(line);
    const reply = replies.get(message.id);
    if (reply) {
      replies.delete(message.id);
      clearTimeout(reply.timeout);
      if (message.error) reply.reject(new Error(message.error.message));
      else reply.resolve(message.result);
    }
  }
});

function call(method, params = {}) {
  const id = ++nextId;
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error(`${method} timed out`)), 15_000);
    replies.set(id, { resolve, reject, timeout });
    chrome.stdio[3].write(JSON.stringify({ id, method, params }) + "\0");
  });
}

(async () => {
  const version = await call("Browser.getVersion");
  const installed = await call("Extensions.loadUnpacked", { path: extension });
  if (hold) {
    await call("Target.createTarget", { url: "about:blank", background: true });
  }
  console.log(JSON.stringify({ chrome: version.product, extension_id: installed.id }));
  if (hold) {
    fs.writeFileSync(ready, JSON.stringify({ chrome: version.product, extension_id: installed.id }), { mode: 0o600 });
    const input = readline.createInterface({ input: process.stdin });
    input.once("line", () => {
      input.close();
      call("Browser.close").catch(() => chrome.kill("SIGTERM"));
    });
    chrome.once("exit", () => input.close());
  } else {
    await call("Browser.close");
  }
})().catch(error => {
  console.error(error.message);
  process.exitCode = 1;
  chrome.kill("SIGTERM");
});

chrome.once("exit", () => {
  for (const reply of replies.values()) clearTimeout(reply.timeout);
});
