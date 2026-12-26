// The page /android at work: download (or take) Discord's files, have the worker check and patch
// them, hand out the APK. The words are in android-copy.ts, the markup in components/Android.astro.
import { apkName, BUILT, densities, LIBRARY, MAX_KEY, Problem, proxySource, PROXY, trackerLink, versionName, versions, type Built, type Tell } from "./android";
import { ANDROID } from "./android-copy";
import { Keys, openStore, willStay, type Bytes } from "./android-key";
import type { Reply, Request, State } from "./android-worker";
import type { Lang } from "../i18n";

const root = document.getElementById("android")!;
const copy = ANDROID[root.dataset.lang as Lang];
const tried = JSON.parse(root.dataset.tried!) as number[];
const at = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const start = at<HTMLButtonElement>("a-start");
const select = at<HTMLSelectElement>("a-version");
const picker = at<HTMLInputElement>("a-files");
const keyPicker = at<HTMLInputElement>("a-key-file");
const save = at<HTMLAnchorElement>("a-save");

const address = (import.meta.env.DEV && import.meta.env.PUBLIC_ANDROID_PROXY) || PROXY;
const source = address ? proxySource(address) : null;

// ---- The worker ----

const worker = new Worker(new URL("./android-worker.ts", import.meta.url), { type: "module" });
let queue: Promise<unknown> = Promise.resolve();

/** Asks the worker for one thing after the other. */
function ask<T>(request: Request, tell?: (share: number) => void): Promise<T> {
  const answer = queue.then(
    () =>
      new Promise<T>((resolve, reject) => {
        worker.onmessage = ({ data }: MessageEvent<Reply>) => {
          if ("share" in data) tell?.(data.share);
          else if ("result" in data) resolve(data.result as T);
          else reject(new Problem(data.problem, data.detail));
        };
        worker.onerror = (event) => reject(new Problem("patcher", event.message));
        worker.postMessage(request);
      }),
  );
  queue = answer.catch(() => {});
  return answer;
}

let ready: Promise<Built> | null = null;
/** The patcher, loaded once, when it is needed. */
function patcher(): Promise<Built> {
  ready ??= (async () => {
    const answer = await fetch(BUILT, { cache: "no-store" }).catch(() => null);
    if (!answer?.ok) throw new Problem("patcher", `HTTP ${answer?.status}`);
    const built = (await answer.json()) as Built;
    await ask({ do: "load", dir: built.dir });
    return built;
  })();
  ready.catch(() => (ready = null));
  return ready;
}

// ---- What is shown ----

const steps = at<HTMLOListElement>("a-steps");

/** A line with a bar; `tell` moves it. */
function step(text: string) {
  const line = document.createElement("li");
  const [name, bar, note] = [document.createElement("span"), document.createElement("progress"), document.createElement("small")];
  name.textContent = text;
  bar.max = 1;
  bar.setAttribute("aria-label", text);
  line.append(name, note, bar);
  steps.append(line);
  steps.hidden = false;
  const mb = (bytes: number) => Math.round(bytes / 1e6);
  return {
    share: (share: number) => void (bar.value = share),
    bytes: ((done, all) => {
      if (all) bar.value = done / all;
      note.textContent = all ? `${mb(done)} / ${mb(all)} MB` : `${mb(done)} MB`;
    }) as Tell,
    done: () => {
      bar.value = 1;
      line.dataset.state = "done";
    },
    drop: () => line.remove(),
    fail: () => void (line.dataset.state = "failed"),
  };
}

function say(problem: Problem | null, file?: string) {
  const box = at("a-problem");
  box.hidden = !problem;
  if (!problem) return;
  box.querySelector("p")!.textContent = [file && `${file}: `, copy.problems[problem.code] ?? copy.problems.failed].filter(Boolean).join("");
  // For a report; our own words are above.
  box.querySelector("small")!.textContent = problem.message === problem.code ? "" : problem.message;
  box.scrollIntoView({ block: "nearest" });
}

function toProblem(error: unknown): Problem {
  const full = error instanceof DOMException && ["QuotaExceededError", "NotReadableError"].includes(error.name);
  return full ? new Problem("space", error.message) : Problem.of(error);
}

function busy(yes: boolean) {
  root.toggleAttribute("aria-busy", yes);
  for (const control of root.querySelectorAll<HTMLInputElement>("button, input, select")) control.disabled = yes;
  start.textContent = yes ? copy.working : save.hasAttribute("href") ? copy.again : copy.start;
}

/** Runs one piece of work with everything else switched off, and says what went wrong. */
async function run(work: () => Promise<void>) {
  busy(true);
  say(null);
  steps.replaceChildren();
  at("a-done").hidden = true;
  // The screen going dark would slow the work down or stop it.
  const awake = await navigator.wakeLock?.request("screen").catch(() => null);
  try {
    await work();
  } catch (error) {
    const problem = toProblem(error);
    for (const line of steps.querySelectorAll<HTMLElement>("li:not([data-state])")) line.dataset.state = "failed";
    if (problem.code === "network") manual(copy.manual.blocked);
    say(problem);
  } finally {
    await awake?.release().catch(() => {});
    busy(false);
  }
}

// ---- The key ----

const keys = new Keys(openStore, () => ask<Bytes>({ do: "newKey" }));

async function saveKey() {
  say(null);
  await patcher().then(() => keys.get()).then(
    (bytes) => {
      at("a-key-lost").hidden = keys.kept;
      const link = document.createElement("a");
      link.href = URL.createObjectURL(new Blob([bytes], { type: "application/octet-stream" }));
      // The name the desktop installer gives the same file.
      link.download = "android-signing.jks";
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
    },
    (error) => say(toProblem(error)),
  );
}
for (const button of ["a-key-save", "a-key-now"]) at(button).addEventListener("click", () => void saveKey());

keyPicker.addEventListener("change", async () => {
  const file = keyPicker.files?.[0];
  if (!file) return;
  at("a-key-loaded").hidden = true;
  try {
    say(null);
    if (file.size > MAX_KEY) throw new Problem("key", `${file.size} bytes`);
    const bytes = new Uint8Array(await file.arrayBuffer());
    await patcher();
    await ask({ do: "checkKey", key: bytes });
    const old = await keys.old();
    const same = old?.length === bytes.length && old.every((byte, i) => byte === bytes[i]);
    if (old && !same && !confirm(copy.key.replace)) return;
    await keys.replace(bytes);
    at("a-key-lost").hidden = keys.kept;
    at("a-key-loaded").hidden = false;
    // An APK made before has the other key.
    if (!same) at("a-done").hidden = true;
  } catch (error) {
    say(toProblem(error));
  } finally {
    keyPicker.value = "";
  }
});

// ---- The files ----

const beside = () => root.querySelector<HTMLInputElement>('input[name="a-way"]:checked')!.value === "beside";
const [density, ...otherDensities] = densities(devicePixelRatio);
/** Discord's own texts come with its main file; this split only adds Android's in the language. */
const language = `config.${(navigator.language || "en").split("-")[0].toLowerCase()}`;

async function check(name: string, file: Blob): Promise<State> {
  const line = step(copy.steps.check.replace("{name}", name));
  const state = await ask<State>({ do: "add", file }, line.share);
  line.done();
  return state;
}

async function build(built: Built, version: number) {
  const line = step(copy.steps.build);
  const answer = await fetch(`${built.dir}libpcl.so`).catch(() => null);
  if (!answer?.ok) throw new Problem("patcher", `libpcl.so: HTTP ${answer?.status}`);
  const way = beside();
  const apk = await ask<Blob>({ do: "build", loader: await answer.arrayBuffer(), key: await keys.get(), beside: way }, line.share);
  line.done();

  if (save.href) URL.revokeObjectURL(save.href);
  save.href = URL.createObjectURL(apk);
  save.download = apkName(built.loader, version, way);
  at("a-size").textContent = copy.done.size.replace("{n}", String(Math.round(apk.size / 1e6)));
  at("a-uninstall").hidden = way;
  at("a-key-made").hidden = !keys.made;
  at("a-key-keep").hidden = !keys.made && (await willStay());
  at("a-key-lost").hidden = keys.kept;
  at("a-done").hidden = false;
  at("a-done").scrollIntoView({ behavior: "smooth", block: "start" });
}

async function download() {
  const code = Number(select.value);
  const stop = new AbortController();
  const get = async (label: string, name: string) => {
    const line = step(copy.steps.download.replace("{name}", label));
    const file = await source!.split(code, name, line.bytes, stop.signal);
    if (file) line.done();
    else line.drop();
    return file && { label, file };
  };
  const { names } = copy.steps;
  const must = async (label: string, wanted: string[]) => {
    for (const name of wanted) {
      const got = await get(label, name);
      if (got) return got;
    }
    throw new Problem("network", `${wanted[0]}: HTTP 404`);
  };
  try {
    const [, ...files] = await Promise.all([
      // Before hundreds of MB come: a key that can't be read stops it all.
      patcher().then(() => keys.get()),
      must(names.base, ["base"]),
      must(names.library, [LIBRARY]),
      must(names.density, [density, ...otherDensities]),
      get(names.language, language),
    ]);
    await ask({ do: "forget" });
    let state: State | null = null;
    for (const got of files) {
      if (!got) continue;
      state = await check(got.label, got.file);
      // What the tracker calls a version has to be that one.
      if (state.version !== code) throw new Problem("other-version", `${state.version}, not ${code}`);
    }
    if (state?.lacks) throw new Problem(state.lacks);
    await build(await patcher(), code);
  } finally {
    // One that broke off takes the others with it.
    stop.abort();
  }
}

// ---- By hand ----

function links() {
  const names = [["base", copy.manual.parts.base], [LIBRARY, copy.manual.parts.library], [density, copy.manual.parts.density]];
  at("a-links").replaceChildren(
    ...names.map(([name]) => {
      const [item, link] = [document.createElement("li"), document.createElement("a")];
      link.href = trackerLink(Number(select.value), name);
      link.rel = "noopener noreferrer";
      link.className = "btn btn-ghost";
      link.textContent = `${name}.apk`;
      item.append(link);
      return item;
    }),
  );
}

function manual(why?: string) {
  links();
  at("a-manual").hidden = false;
  at("a-manual-open").hidden = true;
  at("a-blocked").hidden = !why;
}

/** Files chosen earlier count too, so that the missing one can be added alone. */
picker.addEventListener("change", () => {
  const files = [...(picker.files ?? [])];
  if (!files.length) return;
  void run(async () => {
    const missing = at("a-missing");
    const about = at("a-picked");
    missing.hidden = about.hidden = true;
    const built = await patcher();
    let state: State | null = null;
    for (const file of files) {
      try {
        state = await check(file.name, file);
      } catch (error) {
        // All of them again: a wrong one may have been meant as any of them.
        await ask({ do: "forget" });
        const { code, message } = toProblem(error);
        throw new Problem(code, message.startsWith(file.name) ? message : `${file.name}: ${message}`);
      }
    }
    if (state?.version && state.lacks !== "versions") {
      const known = tried.includes(state.version);
      about.textContent = `${copy.manual.version.replace("{v}", versionName(state.version))} ${known ? "" : copy.untriedNote}`;
      about.hidden = false;
    }
    const part = state?.lacks && copy.manual.parts[state.lacks as keyof typeof copy.manual.parts];
    if (part) {
      missing.textContent = `${copy.manual.missing} ${part}`;
      missing.hidden = false;
      return;
    }
    if (state?.lacks) {
      await ask({ do: "forget" });
      throw new Problem(state.lacks);
    }
    await build(built, state!.version!);
  }).finally(() => (picker.value = ""));
});

// ---- The page ----

at("a-manual-open").addEventListener("click", () => manual());
start.addEventListener("click", () => {
  if (!source) return manual();
  void run(download);
});
select.addEventListener("change", () => {
  at("a-untried").hidden = tried.includes(Number(select.value));
  // Files of another version do not go with these.
  void patcher().then(() => ask({ do: "forget" }), () => {});
  at("a-missing").hidden = at("a-picked").hidden = true;
  if (!at("a-manual").hidden) links();
});

const option = (v: { code: number; name: string; tried: boolean }) =>
  new Option(v.tried ? v.name : `${v.name} (${copy.untried})`, String(v.code));
select.replaceChildren(...versions(tried, []).map(option));
// The other channels only add to the list; without them the tried version is there all the same.
void source?.latest().then(
  (latest) => select.append(...versions(tried, latest).slice(tried.length).map(option)),
  () => {},
);

busy(false);
void fetch(BUILT, { cache: "no-store" })
  .then((answer) => (answer.ok ? (answer.json() as Promise<Built>) : null))
  .then((built) => {
    // Until a release has libpcl.so there is nothing to put into Discord.
    if (built && !built.loader) {
      at("a-soon").hidden = false;
      for (const control of [start, picker]) control.disabled = true;
      at("a-manual-open").hidden = true;
    }
  })
  .catch(() => {});
