// The Android page of phoecord.dev reads Discord's own APKs through this Cloudflare Worker (5.4.8):
// the tracker leads to Google's servers, which do not let another site read their answer. Only the
// two routes below, only for our page. Nothing is logged. The page checks Discord's signature.
// How to deploy it: docs/phase-5/ai/android-web-patcher.md.
const UPSTREAM = "https://tracker.vendetta.rocks";
const ORIGINS = ["https://phoecord.dev", "http://localhost:4321"];
const INDEX = "/tracker/index";
const SPLIT = /^\/tracker\/download\/\d{6,9}\/(base|config\.[a-z0-9_]{2,20})$/;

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
    let answer = await caches.default.match(key);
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
      const headers = {
        "Content-Type": split ? "application/octet-stream" : "application/json",
        // A split of one version never changes.
        "Cache-Control": split ? "public, max-age=31536000, immutable" : "public, max-age=300",
      };
      const length = upstream.headers.get("Content-Length");
      if (length) headers["Content-Length"] = length;
      answer = new Response(upstream.body, { headers });
      context.waitUntil(caches.default.put(key, answer.clone()));
    }
    const headers = new Headers(answer.headers);
    for (const [name, value] of Object.entries(cors)) headers.set(name, value);
    return new Response(answer.body, { status: 200, headers });
  },
};
