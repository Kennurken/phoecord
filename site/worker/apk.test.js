import { beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import worker from "./apk.js";

const store = new Map();
let asked = [];
globalThis.caches = {
  default: {
    match: async (key) => store.get(key.url)?.clone(),
    // Keeps what has come, whole or not, as the real one was seen to do.
    put: async (key, answer) => {
      const pieces = [];
      try {
        for await (const piece of answer.body) pieces.push(piece);
      } catch {}
      store.set(key.url, new Response(new Blob(pieces), answer));
    },
  },
};
globalThis.fetch = async (url) => {
  asked.push(url);
  if (url.endsWith("config.none")) return new Response("", { status: 404 });
  if (url.endsWith("config.dead")) throw new Error("no answer");
  if (url.endsWith("config.page")) return new Response("<html>try again later</html>");
  if (url.endsWith("config.cut")) {
    let first = true;
    const pull = (to) => (first ? to.enqueue(new TextEncoder().encode(APK)) : to.error(new Error("cut off")), (first = false));
    return new Response(new ReadableStream({ pull }));
  }
  if (url.endsWith("config.short")) return new Response("PK");
  const body = url.endsWith("index") ? list : APK;
  return new Response(inPieces(body), { headers: { "Content-Length": `${body.length}`, "Set-Cookie": "a=b" } });
};
let list;
const APK = "PK\x03\x04 and the rest of it";
/** As a network gives it: the first bytes one by one. */
const inPieces = (text) => new Blob([text]).stream().pipeThrough(
  new TransformStream({
    transform(chunk, to) {
      for (let at = 0; at < 6; at++) to.enqueue(chunk.slice(at, at + 1));
      to.enqueue(chunk.slice(6));
    },
  }),
);
// Of the Workers' runtime alone; that it holds the length is tried there (see the design note).
globalThis.FixedLengthStream = class extends TransformStream {
  constructor() {
    super();
  }
};
beforeEach(() => {
  store.clear();
  list = '{"latest":{"stable":359024}}';
  asked = [];
});

let later = [];
const go = (path, { origin = "https://phoecord.dev", method = "GET" } = {}) =>
  worker.fetch(new Request(`https://w.dev${path}`, { method, headers: origin ? { Origin: origin } : {} }), {}, {
    waitUntil: (work) => later.push(work),
  });
/** What the worker does after its answer is out. */
const settle = async () => void (await Promise.all(later.splice(0)));

test("the two routes answer our page, and a second time without the tracker", async () => {
  for (const path of ["/tracker/index", "/tracker/download/359024/base", "/tracker/download/359024/config.arm64_v8a"]) {
    for (const origin of ["https://phoecord.dev", "http://localhost:4321"]) {
      const answer = await go(path, { origin });
      assert.equal(answer.status, 200);
      assert.equal(await answer.text(), path.endsWith("index") ? list : APK);
      assert.equal(answer.headers.get("Cache-Control"), "no-store");
      assert.equal(answer.headers.get("Access-Control-Allow-Origin"), origin);
      assert.equal(answer.headers.get("Access-Control-Expose-Headers"), "Content-Length");
      if (!path.endsWith("index")) assert.equal(answer.headers.get("Content-Length"), `${APK.length}`);
      assert.equal(answer.headers.get("Set-Cookie"), null);
      await settle();
    }
  }
  assert.equal(asked.length, 3);
  const kept = [...store].filter(([url]) => !url.endsWith("?whole")).map(([url, answer]) => [url.slice(url.lastIndexOf("/") + 1), answer.headers.get("Cache-Control")]);
  assert.deepEqual(kept, [["index", "public, max-age=300"], ["base", "public, max-age=86400"], ["config.arm64_v8a", "public, max-age=86400"]]);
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

test("a file that broke off is not given to the next one", async () => {
  const answer = await go("/tracker/download/359024/config.cut");
  assert.equal(answer.status, 200);
  await assert.rejects(answer.text());
  await settle();
  // The piece may lie in the cache, but nobody gets it.
  await assert.rejects((await go("/tracker/download/359024/config.cut")).text());
  await settle();
  assert.equal(asked.length, 2);
});

test("the mark of an earlier download does not count for a piece of a later one", async () => {
  const url = "https://w.dev/tracker/download/359024/base";
  assert.equal(await (await go("/tracker/download/359024/base")).text(), APK);
  await settle();
  store.set(url, new Response("PK", { headers: { "X-Download": "another" } }));
  const answer = await go("/tracker/download/359024/base");
  assert.equal(await answer.text(), APK);
  assert.equal(answer.headers.get("X-Download"), null);
  await settle();
  assert.equal(asked.length, 2);
});

test("what is no APK or no list is neither passed on nor kept", async () => {
  for (const name of ["config.page", "config.short"]) {
    const answer = await go(`/tracker/download/359024/${name}`);
    assert.equal(answer.status, 502);
    assert.equal(await answer.text(), "the tracker gave something else");
  }
  for (list of ["<html></html>", "[]", "{}"]) assert.equal((await go("/tracker/index")).status, 502);
  assert.equal(store.size, 0);
});

test("the page learns that a file is missing or the tracker is dead, and that is not kept", async () => {
  assert.equal((await go("/tracker/download/359024/config.none")).status, 404);
  const dead = await go("/tracker/download/359024/config.dead");
  assert.equal(dead.status, 502);
  assert.equal(dead.headers.get("Access-Control-Allow-Origin"), "https://phoecord.dev");
  assert.equal(store.size, 0);
});
