import assert from "node:assert/strict";
import { basename, dirname, resolve } from "node:path";
import test from "node:test";

import { getDevUserDataPath } from "../electron/paths.ts";

test("dev user data path is stable per repo root and dev port", () => {
  const base = resolve("base-user-data");
  const electronDir = resolve("checkout", "apps", "desktop", "electron");
  const first = getDevUserDataPath(electronDir, base, "5273");
  const second = getDevUserDataPath(electronDir, base, "5273");

  assert.equal(first, second);
  assert.equal(dirname(first), base);
  assert.notEqual(first, base);
  assert.match(basename(first), /^dev-[0-9a-f]+$/);
});

test("dev user data path differs per dev port", () => {
  const base = resolve("base-user-data");
  const electronDir = resolve("checkout", "apps", "desktop", "electron");
  const one = getDevUserDataPath(electronDir, base, "5273");
  const other = getDevUserDataPath(electronDir, base, "5373");

  assert.notEqual(one, other);
});

test("dev user data path differs per repo root", () => {
  const base = resolve("base-user-data");
  const port = "5273";
  const one = getDevUserDataPath(resolve("checkout-a", "apps", "desktop", "electron"), base, port);
  const other = getDevUserDataPath(resolve("checkout-b", "apps", "desktop", "electron"), base, port);

  assert.notEqual(one, other);
});
