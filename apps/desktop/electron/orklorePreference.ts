// A local expression of interest only. Never use it to authorize a study.
import { createHash, randomUUID } from "node:crypto";
import { lstatSync, readFileSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { lstat } from "node:fs/promises";
import { join } from "node:path";
import type { ReadyNavigationIdentity } from "./workspaceRuntime.ts";

function digest(...parts: (string | number)[]): string {
  return createHash("sha256").update(JSON.stringify(parts)).digest("hex");
}

async function directoryIdentity(path: string, git = false) {
  const stat = await lstat(path, { bigint: true });
  if ((!stat.isDirectory() && !(git && stat.isFile())) || !stat.ino || !stat.birthtimeNs) {
    throw new Error("Checkout identity unavailable");
  }
  // A linked worktree can rewrite its .git pointer without replacing the file.
  // Ordinary changes inside a .git directory must leave the choice alone.
  const id = [stat.dev, stat.ino, stat.birthtimeNs];
  if (stat.isFile()) id.push(stat.size, stat.mtimeNs);
  return id.join(":");
}

function selected(file: string, marker: string) {
  const info = lstatSync(file, { throwIfNoEntry: false });
  if (!info) return false;
  if (!info.isFile() || info.nlink !== 1) throw new Error("Invalid preference file");
  return info.size === marker.length && readFileSync(file, "utf8") === marker;
}

function save(file: string, marker: string) {
  const temporary = file + "." + randomUUID();
  try {
    writeFileSync(temporary, marker, { flag: "wx", mode: 0o600 });
    renameSync(temporary, file);
  } catch (error) {
    try { unlinkSync(temporary); } catch { /* No published preference. */ }
    throw error;
  }
}

export async function workspaceInterest(
  profile: string, ready: ReadyNavigationIdentity, expected: unknown, change?: unknown,
) {
  const { workspaceIdentity: path, generation } = ready;
  if (expected !== path) throw new Error("Workspace changed");
  const [root, git] = await Promise.all([
    directoryIdentity(path), directoryIdentity(join(path, ".git"), true),
  ]);
  // Recheck after filesystem work. Only the main process chooses the location.
  if (!ready.isCurrent()) throw new Error("Workspace changed");
  const file = join(profile, "orklore-interest-" + digest(path));
  const marker = "interest-v1:" + digest(path, root, git);
  const binding = digest(marker, generation);
  const interested = selected(file, marker);
  if (change === undefined) return { binding, interested };
  if (!change || typeof change !== "object" || !("binding" in change) || change.binding !== binding
      || !("interested" in change) || typeof change.interested !== "boolean") {
    throw new Error("Invalid or stale preference");
  }
  if (change.interested !== interested) {
    if (change.interested) save(file, marker);
    else unlinkSync(file);
  }
  return { binding, interested: change.interested };
}
