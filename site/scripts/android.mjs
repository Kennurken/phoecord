// Puts beside the page /android what it runs: the patcher (crates/phoecord-android-web) as
// WebAssembly, and libpcl.so out of our latest release that has one. Run before `astro build`:
//
//   node scripts/android.mjs [--loader <libpcl.so>] [--made-up]
//
// Needs cargo with the target wasm32-unknown-unknown, a clang that knows it (for `ring`) and
// wasm-bindgen of the version in Cargo.lock. Everything lands in public/android/<hash>/, another
// folder for every build, so that a browser never mixes two; public/android/files.json names it.
//
// The page can't read a release on GitHub (no CORS there), so the file is served from our site.
// --made-up is for a try with APKs that are not Discord's (docs/phase-5/ai/android-web-patcher.md).
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseArgs } from "node:util";

/** The release file that holds libpcl.so, at its top (scripts/package/windows-zip.sh). */
const RELEASES = "https://api.github.com/repos/Nanda070/phoecord/releases?per_page=5";
const ASSET = /^phoecord-v[\d.]+-windows-x86_64\.zip$/;
const LOADER = "libpcl.so";
const OUT = "public/android";

const { values: args } = parseArgs({ options: { loader: { type: "string" }, "made-up": { type: "boolean" } } });
const run = (program, ...rest) => execFileSync(program, rest, { stdio: ["ignore", "inherit", "inherit"] });

/** libpcl.so of the newest release that has it, checked against the hash GitHub names. */
async function fromRelease(work) {
  const headers = { Accept: "application/vnd.github+json" };
  if (process.env.GITHUB_TOKEN) headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`;
  const answer = await fetch(RELEASES, { headers });
  if (!answer.ok) throw new Error(`the list of releases: HTTP ${answer.status}`);
  for (const release of await answer.json()) {
    const asset = !release.draft && !release.prerelease && release.assets.find((a) => ASSET.test(a.name));
    if (!asset) continue;
    const file = await fetch(asset.browser_download_url);
    if (!file.ok) throw new Error(`${asset.name}: HTTP ${file.status}`);
    const bytes = Buffer.from(await file.arrayBuffer());
    const digest = `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
    if (digest !== asset.digest) throw new Error(`${asset.name} is not the file of the release`);
    const zip = join(work, "release.zip");
    writeFileSync(zip, bytes);
    const names = execFileSync("unzip", ["-Z1", zip], { encoding: "utf8" }).split(/\r?\n/);
    if (!names.includes(LOADER)) continue;
    const loader = execFileSync("unzip", ["-p", zip, LOADER], { maxBuffer: 256 << 20 });
    return { loader, version: release.tag_name.replace(/^v/, "") };
  }
  return null;
}

const work = mkdtempSync(join(tmpdir(), "phoecord-android-"));
try {
  const target = "wasm32-unknown-unknown";
  const features = args["made-up"] ? ["--features", "made-up"] : [];
  run("cargo", "build", "--release", "--locked", "-p", "phoecord-android-web", "--target", target, "-j", "3", ...features);
  const wasm = `../target/${target}/release/phoecord_android_web.wasm`;
  const pkg = join(work, "pkg");
  run("wasm-bindgen", "--target", "web", "--no-typescript", "--out-name", "patcher", "--out-dir", pkg, wasm);
  const files = ["patcher.js", "patcher_bg.wasm"].map((name) => [name, readFileSync(join(pkg, name))]);
  if (!args["made-up"] && files[0][1].includes("madeUp")) throw new Error("this patcher takes made-up APKs");

  const found = args.loader ? { loader: readFileSync(args.loader), version: "dev" } : await fromRelease(work);
  if (found) files.push([LOADER, found.loader]);
  else console.log(`no release has ${LOADER} yet: the page will say so`);

  const hash = createHash("sha256");
  for (const [, bytes] of files) hash.update(bytes);
  const name = hash.digest("hex").slice(0, 12);
  rmSync(OUT, { recursive: true, force: true });
  mkdirSync(join(OUT, name), { recursive: true });
  for (const [file, bytes] of files) writeFileSync(join(OUT, name, file), bytes);
  writeFileSync(join(OUT, "files.json"), JSON.stringify({ dir: `/android/${name}/`, loader: found?.version ?? null }));
  for (const [file, bytes] of files) console.log(`${OUT}/${name}/${file}: ${bytes.length} bytes`);
} finally {
  rmSync(work, { recursive: true, force: true });
}
