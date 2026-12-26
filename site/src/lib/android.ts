// What the page /android has to know about Discord's files: which there are, which a phone needs, and
// where they come from. No DOM here, so that it can be tested (android.test.ts).

/**
 * Our Cloudflare Worker before the tracker (site/worker/apk.js). Empty: the page shows links to the
 * tracker and takes the files from the phone's storage, as it does when the worker does not answer.
 */
export const PROXY = "https://phoecord-apk.nanda-lawleit.workers.dev";
export const TRACKER = "https://tracker.vendetta.rocks";
/** What the build put beside the page (site/scripts/android.mjs): the patcher and libpcl.so. */
export const BUILT = "/android/files.json";

export interface Built {
  /** The folder with patcher.js, patcher_bg.wasm and libpcl.so; another one for every build. */
  dir: string;
  /** The release libpcl.so is from; null when none has it yet. */
  loader: string | null;
}

export const LIBRARY = "config.arm64_v8a";
export const DENSITIES = [
  ["config.ldpi", 120],
  ["config.mdpi", 160],
  ["config.hdpi", 240],
  ["config.xhdpi", 320],
  ["config.xxhdpi", 480],
  ["config.xxxhdpi", 640],
] as const;

/** Every density, the best one for a screen with this many CSS pixels to the inch of 96 first. */
export function densities(ratio: number): string[] {
  const dpi = ratio * 160;
  // Android draws a larger picture smaller rather than a smaller one larger.
  const far = ([, d]: (typeof DENSITIES)[number]) => (d >= dpi * 0.95 ? d - dpi : (dpi - d) * 2);
  return [...DENSITIES].sort((a, b) => Math.abs(far(a)) - Math.abs(far(b))).map(([name]) => name);
}

export interface Version {
  code: number;
  /** As Discord names it, such as "359.24 Stable". */
  name: string;
  tried: boolean;
}

/** 359024 → "359.24 Stable": the version, the channel (0, 1, 2) and the build in one number. */
export function versionName(code: number): string {
  const channel = ["Stable", "Beta", "Alpha"][Math.floor((code % 1000) / 100)];
  return `${Math.floor(code / 1000)}.${code % 100}${channel ? ` ${channel}` : ""}`;
}

/**
 * What the finished APK is called: `PhoeCord-1.6.2-Discord-359.24.apk`. Only a try on a PC has no
 * release its libpcl.so is from, and says `dev`.
 */
export function apkName(release: string | null, code: number, beside: boolean): string {
  const discord = versionName(code).replace(" Stable", "").replace(" ", "-");
  return `PhoeCord-${release ?? "dev"}-Discord-${discord}${beside ? "" : "-instead"}.apk`;
}

/** The versions in signatures/android-tried.txt, newest first; the Play Store names Stable alone. */
export function triedVersions(text: string): number[] {
  return text
    .split("\n")
    .map((line) => /^(\d+)\.(\d+)$/.exec(line.split("#")[0].trim()))
    .filter((m) => m !== null)
    .map((m) => Number(m[1]) * 1000 + Number(m[2]))
    .sort((a, b) => b - a);
}

/** What can be chosen: the newest version PhoeCord was tried on first, then what else is out. */
export function versions(tried: number[], latest: number[]): Version[] {
  const rest = latest.filter((code) => !tried.includes(code)).sort((a, b) => a - b);
  return [...tried, ...new Set(rest)].map((code) => ({ code, name: versionName(code), tried: tried.includes(code) }));
}

/** What went wrong, as a code the page has words for. */
export class Problem extends Error {
  readonly code: string;
  constructor(code: string, detail = "") {
    super(detail || code);
    this.code = code;
  }

  /** The patcher's errors are `<code>: <text>`. */
  static of(error: unknown): Problem {
    if (error instanceof Problem) return error;
    const text = error instanceof Error ? error.message : String(error);
    const [, code, detail] = /^([a-z-]+): ([^]*)$/.exec(text) ?? [];
    return code ? new Problem(code, detail) : new Problem("failed", text);
  }
}

export type Tell = (done: number, all: number) => void;

/** Where Discord's files come from by themselves. Whatever it gives is checked afterwards. */
export interface Source {
  /** The newest build of each channel; empty when that can't be told. */
  latest(): Promise<number[]>;
  /** One split, or null when this version has none of that name. */
  split(code: number, name: string, tell: Tell, signal: AbortSignal): Promise<Blob | null>;
}

const PIECE = 8 << 20;
/** A key file has about 1 KB. */
export const MAX_KEY = 1 << 20;
/** Discord's largest file has some 120 MB. */
export const MAX_DOWNLOAD = 600e6;

/** The body of an answer as a Blob, in pieces the browser can put on the disk as they come. */
export async function toBlob(answer: Response, tell: Tell, most = MAX_DOWNLOAD): Promise<Blob> {
  const all = Number(answer.headers.get("Content-Length")) || 0;
  const reader = answer.body!.getReader();
  const refuse = async () => {
    await reader.cancel().catch(() => {});
    throw new Problem("too-large", `more than ${most} bytes`);
  };
  if (all > most) await refuse();
  const pieces: Blob[] = [];
  let open: Uint8Array<ArrayBuffer>[] = [];
  let [size, done] = [0, 0];
  for (;;) {
    const { value, done: end } = await reader.read();
    if (value) {
      open.push(value as Uint8Array<ArrayBuffer>);
      size += value.length;
      done += value.length;
      if (done > most) await refuse();
      tell(done, all);
    }
    if (size >= PIECE || end) {
      pieces.push(new Blob(open));
      [open, size] = [[], 0];
    }
    if (end) break;
  }
  if (all && done !== all) throw new Problem("network", `${done} of ${all} bytes`);
  return new Blob(pieces);
}

export function proxySource(address: string): Source {
  const get = async (path: string, signal: AbortSignal) => {
    const answer = await fetch(address + path, { signal }).catch((error: unknown) => {
      if (signal.aborted) throw error;
      throw new Problem("network", String(error));
    });
    if (!answer.ok && answer.status !== 404) throw new Problem("network", `HTTP ${answer.status}`);
    return answer;
  };
  return {
    async latest() {
      const answer = await get("/tracker/index", AbortSignal.timeout(10_000));
      const index = (await answer.json()) as { latest?: Record<string, unknown> };
      return Object.values(index.latest ?? {}).filter((code) => typeof code === "number");
    },
    async split(code, name, tell, signal) {
      const answer = await get(`/tracker/download/${code}/${name}`, signal);
      if (answer.status === 404) {
        await answer.body?.cancel();
        return null;
      }
      try {
        return await toBlob(answer, tell);
      } catch (error) {
        if (signal.aborted) throw error;
        throw error instanceof Problem ? error : new Problem("network", String(error));
      }
    },
  };
}

/** The address of a file at the tracker, for a link the user taps. */
export const trackerLink = (code: number, name: string) => `${TRACKER}/tracker/download/${code}/${name}`;
