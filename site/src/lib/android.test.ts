import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { apkName, densities, Problem, proxySource, toBlob, triedVersions, versionName, versions } from "./android.ts";
import { ANDROID } from "./android-copy.ts";
import { LANGS } from "../i18n.ts";

test("a screen gets its own density, or the next one up", () => {
  const first = (ratio: number) => densities(ratio)[0];
  assert.equal(first(3), "config.xxhdpi");
  assert.equal(first(2.625), "config.xxhdpi");
  assert.equal(first(2), "config.xhdpi");
  assert.equal(first(3.5), "config.xxxhdpi");
  assert.equal(first(4), "config.xxxhdpi");
  assert.equal(first(5), "config.xxxhdpi");
  assert.equal(first(1), "config.mdpi");
  assert.equal(new Set(densities(3)).size, 6);
});

test("the version PhoeCord was tried on comes first", () => {
  const tried = triedVersions(readFileSync("../signatures/android-tried.txt", "utf8"));
  assert.ok(tried.includes(359024));
  assert.deepEqual(triedVersions("# 1.1: not a line\n359.24 # seen by me\n\n360.7\n"), [360007, 359024]);
  const all = versions([359024], [361205, 360112, 359024]);
  assert.deepEqual(all.map((v) => [v.name, v.tried]), [["359.24 Stable", true], ["360.12 Beta", false], ["361.5 Alpha", false]]);
  assert.equal(versionName(360007), "360.7 Stable");
});

test("the APK's name says both versions", () => {
  assert.equal(apkName("1.6.2", 359024, true), "PhoeCord-1.6.2-Discord-359.24.apk");
  assert.equal(apkName("1.6.2", 360112, false), "PhoeCord-1.6.2-Discord-360.12-Beta-instead.apk");
});

test("the patcher's errors carry a code the page has words for, in every language", () => {
  assert.equal(Problem.of(new Error("stranger: not signed by Discord")).code, "stranger");
  assert.equal(Problem.of(new Error("out of memory")).code, "failed");
  const codes = (file: string) => {
    const text = readFileSync(file, "utf8");
    return [...text.matchAll(/(?:=> |error\(|Problem\()"([a-z-]+)"/g)].map((m) => m[1]);
  };
  const used = [...codes("../crates/phoecord-android-web/src/lib.rs"), ...codes("src/lib/android.ts"), ...codes("src/lib/android-page.ts"), ...codes("src/lib/android-key.ts")];
  assert.ok(used.length > 12, used.join());
  for (const lang of LANGS) {
    for (const code of used) assert.ok(code in ANDROID[lang].problems, `${lang}: ${code}`);
  }
});

test("a file that ends too early is not taken", async () => {
  const told: number[] = [];
  const whole = new Response("12345", { headers: { "Content-Length": "5" } });
  assert.equal(await (await toBlob(whole, (done) => told.push(done))).text(), "12345");
  assert.deepEqual(told, [5]);
  const short = new Response("123", { headers: { "Content-Length": "5" } });
  await assert.rejects(toBlob(short, () => {}), { code: "network" });
  // Too much, as the server says, and as it comes.
  const long = (headers = {}) => new Response("12345", { headers });
  await assert.rejects(toBlob(long({ "Content-Length": "5" }), () => assert.fail(), 4), { code: "too-large" });
  await assert.rejects(toBlob(long(), () => {}, 4), { code: "too-large" });
  assert.equal((await toBlob(long(), () => {}, 5)).size, 5);
});

test("a missing split is no error, a dead tracker is", async (t) => {
  const answers: Record<string, () => Response> = {
    "/tracker/index": () => Response.json({ latest: { stable: 359024, odd: "x" } }),
    "/tracker/download/1/base": () => new Response("apk"),
    "/tracker/download/1/config.none": () => new Response("", { status: 404 }),
    "/tracker/download/1/config.dead": () => new Response("", { status: 502 }),
  };
  t.mock.method(globalThis, "fetch", async (url: string) => {
    const answer = answers[url.slice("https://p.dev".length)];
    if (!answer) throw new TypeError("Failed to fetch");
    return answer();
  });
  const source = proxySource("https://p.dev");
  const split = (name: string) => source.split(1, name, () => {}, new AbortController().signal);
  assert.deepEqual(await source.latest(), [359024]);
  assert.equal(await (await split("base"))?.text(), "apk");
  assert.equal(await split("config.none"), null);
  await assert.rejects(split("config.dead"), { code: "network" });
  await assert.rejects(split("config.unknown"), { code: "network" });
});
