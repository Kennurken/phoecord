import { test } from "node:test";
import assert from "node:assert/strict";
import { Keys, type Bytes, type Store } from "./android-key.ts";

/** What two tabs of one browser share. */
class Browser implements Store {
  key: Bytes | null = null;
  async read() {
    return this.key;
  }
  async add(key: Bytes) {
    if (this.key) return false;
    this.key = key;
    return true;
  }
  async replace(key: Bytes) {
    this.key = key;
  }
}

let made = 0;
const make = async () => {
  await new Promise((resolve) => setTimeout(resolve, 5));
  return new Uint8Array([++made]);
};

test("a double tap and two tabs all get one key", async () => {
  const browser = new Browser();
  const [one, two] = [new Keys(async () => browser, make), new Keys(async () => browser, make)];
  const keys = await Promise.all([one.get(), one.get(), two.get(), two.get()]);
  for (const key of keys) assert.equal(key, browser.key);
  assert.equal(await one.get(), browser.key);
  // Only the tab whose key it is says that it was made.
  assert.deepEqual([one.made, two.made].sort(), [false, true]);
  assert.ok(one.kept && two.kept);
});

test("a storage that fails is an error, never a reason for a new key", async () => {
  const before = made;
  const broken = new Browser();
  broken.read = async () => {
    throw new Error("disk");
  };
  const keys = new Keys(async () => broken, make);
  await assert.rejects(keys.get(), { code: "storage" });
  await assert.rejects(keys.old(), { code: "storage" });
  assert.equal(made, before);

  const full = new Browser();
  full.add = async () => {
    throw new Error("full");
  };
  const other = new Keys(async () => full, make);
  await assert.rejects(other.get(), { code: "storage" });
  // It is asked anew after that.
  delete (full as Partial<Browser>).add;
  assert.equal(await other.get(), full.key);
});

test("without a storage the key lasts as long as the page", async () => {
  const keys = new Keys(async () => null, make);
  const key = await keys.get();
  assert.equal(await keys.get(), key);
  assert.deepEqual([keys.kept, keys.made], [false, true]);
});

test("a loaded key takes the place, and no key was made then", async () => {
  const browser = new Browser();
  const keys = new Keys(async () => browser, make);
  await keys.get();
  const mine = new Uint8Array([200]);
  await keys.replace(mine);
  assert.equal(await keys.get(), mine);
  assert.equal(keys.made, false);
});
