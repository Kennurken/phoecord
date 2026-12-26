// The Android page of phoecord.dev reads Discord's own APKs through this Cloudflare Worker (5.4.8):
// the tracker leads to Google's servers, which do not let another site read their answer. Only the
// two routes below, only for our page. Nothing is logged. The page checks Discord's signature; here
// only what is an APK by its first bytes goes on and is kept, so that a page of the tracker's about
// some trouble does not stay in the cache.
// How to deploy it: docs/phase-5/ai/android-web-patcher.md.
const UPSTREAM = "https://tracker.vendetta.rocks";
const ORIGINS = ["https://phoecord.dev", "http://localhost:4321"];
const INDEX = "/tracker/index";
const SPLIT = /^\/tracker\/download\/\d{6,9}\/(base|config\.[a-z0-9_]{2,20})$/;

/** The start of every zip file, so of every APK. */
const ZIP = [0x50, 0x4b, 0x03, 0x04];
const DAY = 86400;
/** The number of one download, in what is kept of it and in the mark that all of it came. */
const NUMBER = "X-Download";

/** The first bytes of a stream, at least as many as asked for if there are so many. */
async function start(body, count) {
  const reader = body.getReader();
  let bytes = new Uint8Array();
  while (bytes.length < count) {
    const { value, done } = await reader.read();
    if (done) break;
    const both = new Uint8Array(bytes.length + value.length);
    both.set(bytes);
    both.set(value, bytes.length);
    bytes = both;
  }
  reader.releaseLock();
  return bytes;
}

/** The tracker's split as an answer to keep and a promise that all of it came; null for no APK. */
async function apk(upstream) {
  const first = await start(upstream.body, ZIP.length);
  if (!ZIP.every((byte, at) => first[at] === byte)) {
    await upstream.body.cancel();
    return null;
  }
  const headers = { "Content-Type": "application/octet-stream", "Cache-Control": `public, max-age=${DAY}` };
  const length = upstream.headers.get("Content-Length");
  if (length) headers["Content-Length"] = length;
  // The runtime moves the rest by itself; with the length it also refuses a file that ends early.
  const { readable, writable } = length ? new FixedLengthStream(Number(length)) : new TransformStream();
  const pass = async () => {
    const writer = writable.getWriter();
    await writer.write(first);
    writer.releaseLock();
    await upstream.body.pipeTo(writable);
  };
  return { answer: new Response(readable, { headers }), whole: pass() };
}

/** The tracker's list as an answer to keep for five minutes, or null when it is none. */
async function index(upstream) {
  const text = await upstream.text();
  try {
    if (typeof JSON.parse(text).latest !== "object") return null;
  } catch {
    return null;
  }
  const headers = { "Content-Type": "application/json", "Cache-Control": "public, max-age=300" };
  return { answer: new Response(text, { headers }), whole: Promise.resolve() };
}

/** What the cache has whole. It was seen to keep a file that broke off as if it were one. */
async function kept(key, mark) {
  const [answer, whole] = await Promise.all([caches.default.match(key), caches.default.match(mark)]);
  return answer && whole && (await whole.text()) === answer.headers.get(NUMBER) ? answer : null;
}

/** Keeps an answer, and marks it once its last byte has come. */
async function keep(key, mark, answer, whole) {
  const number = crypto.randomUUID();
  const copy = new Response(answer.body, answer);
  copy.headers.set(NUMBER, number);
  const put = caches.default.put(key, copy);
  await Promise.all([whole, put]);
  await caches.default.put(mark, new Response(number, { headers: { "Cache-Control": `public, max-age=${DAY}` } }));
}

export default {
  async fetch(request, env, context) {
    const origin = request.headers.get("Origin");
    if (!ORIGINS.includes(origin)) return new Response("only for phoecord.dev", { status: 403 });
    const cors = {
      "Access-Control-Allow-Origin": origin,
      "Access-Control-Expose-Headers": "Content-Length",
      Vary: "Origin",
    };
    const say = (text, status) => new Response(text, { status, headers: cors });
    if (request.method !== "GET") return say("GET only", 405);
    const { pathname } = new URL(request.url);
    const split = SPLIT.test(pathname);
    if (!split && pathname !== INDEX) return say("not found", 404);

    const key = new Request(new URL(pathname, request.url));
    const mark = new Request(`${key.url}?whole`);
    let answer = await kept(key, mark);
    if (!answer) {
      let upstream;
      try {
        upstream = await fetch(UPSTREAM + pathname);
      } catch {
        return say("the tracker does not answer", 502);
      }
      if (!upstream.ok) {
        await upstream.body?.cancel();
        return say("the tracker has no such file", upstream.status === 404 ? 404 : 502);
      }
      const found = split ? await apk(upstream) : await index(upstream);
      if (!found) return say("the tracker gave something else", 502);
      answer = found.answer;
      context.waitUntil(keep(key, mark, answer.clone(), found.whole).catch(() => {}));
    }
    const headers = new Headers(answer.headers);
    // The browser asks again each time: what it kept, nobody could take back.
    headers.set("Cache-Control", "no-store");
    headers.delete(NUMBER);
    for (const [name, value] of Object.entries(cors)) headers.set(name, value);
    return new Response(answer.body, { status: 200, headers });
  },
};
