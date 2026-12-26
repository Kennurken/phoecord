import { beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import worker from "./apk.js";

const store = new Map();
let asked = [];
globalThis.caches = {
  default: {
    match: async (key) => store.get(key.url)?.clone(),
    put: async (key, answer) => void store.set(key.url, answer),
  },
};
globalThis.fetch = async (url) => {
  asked.push(url);
  if (url.endsWith("config.none")) return new Response("", { status: 404 });
  if (url.endsWith("config.dead")) throw new Error("no answer");
  return new Response("body", { headers: { "Content-Length": "4", "Set-Cookie": "a=b" } });
};
beforeEach(() => {
  store.clear();
  asked = [];
});

const go = (path, { origin = "https://phoecord.dev", method = "GET" } = {}) =>
  worker.fetch(new Request(`https://w.dev${path}`, { method, headers: origin ? { Origin: origin } : {} }), {}, { waitUntil() {} });

test("the two routes answer our page, and a second time without the tracker", async () => {
  for (const path of ["/tracker/index", "/tracker/download/359024/base", "/tracker/download/359024/config.arm64_v8a"]) {
    for (const origin of ["https://phoecord.dev", "http://localhost:4321"]) {
      const answer = await go(path, { origin });
      assert.equal(answer.status, 200);
      assert.equal(await answer.text(), "body");
      assert.equal(answer.headers.get("Access-Control-Allow-Origin"), origin);
      assert.equal(answer.headers.get("Access-Control-Expose-Headers"), "Content-Length");
      assert.equal(answer.headers.get("Content-Length"), "4");
      assert.equal(answer.headers.get("Set-Cookie"), null);
    }
  }
  assert.equal(asked.length, 3);
  assert.ok(asked.every((url) => url.startsWith("https://tracker.vendetta.rocks/tracker/")));
});

test("anything else is refused before the tracker is asked", async () => {
  const refused = [
    [403, "/tracker/index", { origin: "https://example.com" }],
    [403, "/tracker/index", { origin: null }],
    [405, "/tracker/index", { method: "POST" }],
    [404, "/other"],
    [404, "/tracker/download/359024/../../x"],
    [404, "/tracker/download/359024/config.a%2Fb"],
    [404, "/tracker/download/1/base"],
    [404, "/tracker/download/359024/base/x"],
  ];
  for (const [status, path, how] of refused) assert.equal((await go(path, how)).status, status, path);
  assert.deepEqual(asked, []);
});

test("the page learns that a file is missing or the tracker is dead, and that is not kept", async () => {
  assert.equal((await go("/tracker/download/359024/config.none")).status, 404);
  const dead = await go("/tracker/download/359024/config.dead");
  assert.equal(dead.status, 502);
  assert.equal(dead.headers.get("Access-Control-Allow-Origin"), "https://phoecord.dev");
  assert.equal(store.size, 0);
});
