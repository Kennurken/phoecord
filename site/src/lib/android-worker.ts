// The patcher (crates/phoecord-android-web) in a worker: it reads files with FileReaderSync, which
// exists only here, and the page stays alive while it works.
import { Problem } from "./android";

export type Request =
  | { do: "load"; dir: string }
  | { do: "add"; file: Blob }
  | { do: "forget" }
  | { do: "build"; loader: ArrayBuffer; key: Uint8Array<ArrayBuffer>; beside: boolean }
  | { do: "newKey" }
  | { do: "checkKey"; key: Uint8Array<ArrayBuffer> };

export interface State {
  /** What is missing or wrong with all files together, as a code; null when they are enough. */
  lacks: string | null;
  splits: string[];
  /** Discord's build number in the first file; `lacks` says when another has a different one. */
  version: number | null;
}

export type Reply = { share: number } | { result: unknown } | { problem: string; detail: string };

interface Discord {
  add(file: Blob, progress: (share: number) => void): void;
  lacks(): string | undefined;
  splits(): string[];
  version(): number | undefined;
  build(loader: Uint8Array, key: Uint8Array, beside: boolean, progress: (share: number) => void): Blob;
  free(): void;
  madeUp?(certificate: string): void;
}

interface Patcher {
  default(options: { module_or_path: string }): Promise<unknown>;
  Discord: new () => Discord;
  newKey(): Uint8Array;
  checkKey(key: Uint8Array): void;
}

const scope = self as unknown as { onmessage: (event: MessageEvent<Request>) => void; postMessage(reply: Reply): void };
let patcher: Patcher;
let discord: Discord;

function fresh() {
  discord?.free();
  discord = new patcher.Discord();
  // A try with made-up APKs, which the build for the site can't do: `npm run dev` alone.
  if (import.meta.env.DEV && import.meta.env.PUBLIC_MADE_UP) discord.madeUp?.(import.meta.env.PUBLIC_MADE_UP);
}

async function work(request: Request): Promise<unknown> {
  const tell = (share: number) => scope.postMessage({ share });
  switch (request.do) {
    case "load":
      try {
        patcher = await import(/* @vite-ignore */ new URL(`${request.dir}patcher.js`, self.location.origin).href);
        await patcher.default({ module_or_path: `${request.dir}patcher_bg.wasm` });
      } catch (error) {
        throw new Problem("patcher", String(error));
      }
      return fresh();
    case "add":
      discord.add(request.file, tell);
      return { lacks: discord.lacks() ?? null, splits: discord.splits(), version: discord.version() ?? null } satisfies State;
    case "forget":
      return fresh();
    case "build":
      return discord.build(new Uint8Array(request.loader), request.key, request.beside, tell);
    case "newKey":
      return patcher.newKey();
    case "checkKey":
      return patcher.checkKey(request.key);
  }
}

// One at a time: the page waits for each reply.
scope.onmessage = async ({ data }) => {
  try {
    scope.postMessage({ result: await work(data) });
  } catch (error) {
    const { code, message } = Problem.of(error);
    scope.postMessage({ problem: code, detail: message });
  }
};
