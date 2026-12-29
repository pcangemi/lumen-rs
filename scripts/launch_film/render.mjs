// Renders the launch film: opens film.html in a Chrome of its own and saves every image.
//
//   node render.mjs WORK_FOLDER OUT_FOLDER [FROM TO] [--fps 60] [--still SECONDS…]
//
// WORK_FOLDER holds `shots/` (images traced by film_shots) and `app/` (views of the app).
// Images that exist are kept. No package is needed: Node talks to Chrome by its debugging port.
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..", "..");
const args = process.argv.slice(2);
const option = (name, count) => {
    const at = args.indexOf(name);
    return at < 0 ? null : args.splice(at, 1 + (count ?? args.length)).slice(1);
};
const stills = option("--still")?.map(Number);
const fps = Number(option("--fps", 1)?.[0] ?? 60);
const [work, out, from = "0", to = "120"] = args;
mkdirSync(out, { recursive: true });

const kinds = { ".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".json": "application/json", ".png": "image/png", ".jpg": "image/jpeg" };
const server = createServer((request, answer) => {
    const path = normalize(decodeURIComponent(new URL(request.url, "http://x").pathname));
    const file = path.startsWith("/work/") ? join(work, path.slice(6)) : path.startsWith("/root/") ? join(root, path.slice(6)) : join(here, path);
    if (path === "/list") {
        const folder = join(work, new URL(request.url, "http://x").searchParams.get("of"));
        answer.end(JSON.stringify(existsSync(folder) ? readdirSync(folder).sort() : []));
    } else if (existsSync(file)) {
        answer.writeHead(200, { "content-type": kinds[extname(file)] ?? "application/octet-stream", "cache-control": "max-age=600" });
        answer.end(readFileSync(file));
    } else {
        answer.writeHead(404).end();
    }
}).listen(0, "127.0.0.1");
await new Promise((done) => server.once("listening", done));

const chrome = spawn("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", [
    "--headless=new", "--remote-debugging-port=0", `--user-data-dir=${mkdtempSync(join(tmpdir(), "film-"))}`,
    "--window-size=1920,1080", "--hide-scrollbars", "--force-device-scale-factor=1", "--no-first-run",
    "--disable-background-networking", "--disable-component-update", "--disable-sync", "--mute-audio", "--force-color-profile=srgb",
], { stdio: ["ignore", "ignore", "pipe"] });
const stop = (code) => { chrome.kill(); server.close(); process.exit(code); };
const address = await new Promise((done) => {
    let text = "";
    chrome.stderr.on("data", (data) => {
        text += data;
        const found = text.match(/ws:\/\/\S+/);
        if (found) done(found[0]);
    });
});
const port = new URL(address).port;
const [page] = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).filter((p) => p.type === "page");
const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((done) => socket.addEventListener("open", done));
let count = 0;
const waiting = new Map();
socket.addEventListener("message", ({ data }) => {
    const message = JSON.parse(data);
    if (message.id) waiting.get(message.id)?.(message);
    if (message.method === "Runtime.exceptionThrown") console.error(JSON.stringify(message.params.exceptionDetails.exception?.description ?? message.params));
    if (message.method === "Runtime.consoleAPICalled") console.log(message.params.args.map((a) => a.value).join(" "));
});
const ask = (method, params = {}) => new Promise((done, fail) => {
    const id = ++count;
    waiting.set(id, (m) => (waiting.delete(id), m.error ? fail(new Error(m.error.message)) : done(m.result)));
    socket.send(JSON.stringify({ id, method, params }));
});
const run = async (expression) => {
    const { result, exceptionDetails } = await ask("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
};
try {
    await ask("Runtime.enable");
    await ask("Page.enable");
    await ask("Emulation.setDeviceMetricsOverride", { width: 1920, height: 1080, deviceScaleFactor: 1, mobile: false });
    await ask("Page.navigate", { url: `http://127.0.0.1:${server.address().port}/film.html` });
    while (!(await run("window.ready === true"))) await new Promise((done) => setTimeout(done, 100));
    const times = stills ?? Array.from({ length: Math.round((to - from) * fps) }, (_, i) => Number(from) + i / fps);
    const start = Date.now();
    let made = 0;
    for (const time of times) {
        const name = stills ? `still-${time.toFixed(2).padStart(6, "0")}.jpg` : `${String(Math.round(time * fps)).padStart(5, "0")}.jpg`;
        if (!stills && existsSync(join(out, name))) continue;
        await run(`seek(${time})`);
        const { data } = await ask("Page.captureScreenshot", { format: "jpeg", quality: 95, optimizeForSpeed: true });
        writeFileSync(join(out, name), Buffer.from(data, "base64"));
        made++;
    }
    console.log(`${made} images, ${((Date.now() - start) / Math.max(made, 1)).toFixed(0)} ms each`);
    stop(0);
} catch (error) {
    console.error(error);
    stop(1);
}
