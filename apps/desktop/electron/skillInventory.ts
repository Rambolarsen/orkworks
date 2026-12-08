import { open, realpath, readdir, lstat, stat } from "node:fs/promises";
import { constants } from "node:fs";
import { createHash } from "node:crypto";
import { join, resolve, dirname, isAbsolute, relative, sep } from "node:path";
import * as yaml from "js-yaml";
import type {
  SkillEntry,
  SkillInventory,
  SkillScope,
  SkillTool,
} from "./skillTypes.ts";

export const record = (value: unknown): Record<string, any> =>
  value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, any>)
    : {};
export async function boundedBytes(
  path: string,
  limit = 65536,
): Promise<Buffer> {
  const handle = await open(
    path,
    constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK,
  );
  try {
    const info = await handle.stat();
    if (!info.isFile() || info.size > limit)
      throw new Error(
        "Expected a bounded regular file (maximum " + limit + " bytes).",
      );
    const buffer = Buffer.alloc(limit + 1);
    const { bytesRead } = await handle.read(buffer, 0, buffer.length, 0);
    if (bytesRead > limit) throw new Error("File exceeds size limit.");
    return buffer.subarray(0, bytesRead);
  } finally {
    await handle.close();
  }
}
export async function boundedText(
  path: string,
  limit = 65536,
): Promise<string> {
  return (await boundedBytes(path, limit)).toString("utf8");
}
// Inventory only needs a bounded prefix; a long instruction body is not invalid metadata.
async function boundedSkillHeader(path: string): Promise<string> {
  const handle = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const info = await handle.stat();
    if (!info.isFile()) throw new Error("Expected a regular skill file.");
    const buffer = Buffer.alloc(Math.min(info.size, 65536));
    let total = 0;
    while (total < buffer.length) {
      const { bytesRead } = await handle.read(buffer, total, buffer.length - total, total);
      if (!bytesRead) break;
      total += bytesRead;
    }
    return buffer.subarray(0, total).toString("utf8");
  } finally {
    await handle.close();
  }
}
export function skillMetadata(text: string): {
  name: string;
  description: string;
} {
  const match = /^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/.exec(text);
  if (!match) throw new Error("Missing YAML frontmatter.");
  const metadata = record(yaml.load(match[1]));
  if (
    typeof metadata.name !== "string" ||
    !metadata.name.trim() ||
    metadata.name.length > 256 ||
    typeof metadata.description !== "string" ||
    !metadata.description.trim() ||
    metadata.description.length > 8192
  ) {
    throw new Error("Skill needs a bounded name and description.");
  }
  return { name: metadata.name, description: metadata.description };
}
const MAX_METADATA_BYTES = 16 * 1024 * 1024;
const MAX_APM_LOCK_BYTES = 2 * 1024 * 1024;

type DiscoveryRoot = {
  path: string;
  scope: SkillScope;
  tools: SkillTool[];
  plugin?: string;
  version?: string;
};
type RootAdder = (
  path: string,
  scope: SkillScope,
  tools: SkillTool[],
  plugin?: string,
  version?: string,
) => void;
type WalkContext = {
  entries: Map<string, SkillEntry>;
  diagnostics: string[];
  directoriesLeft: number;
  metadataBytes: number;
};
type RootWalkState = { root: DiscoveryRoot; seen: Set<string>; remaining: number };
type DigestCheck = { digest?: string; reason?: string };

const missing = (error: unknown) => record(error).code === "ENOENT";

function isContainedPath(base: string, target: string): boolean {
  const child = relative(base, target);
  return !isAbsolute(child) && child !== ".." && !child.startsWith(".." + sep);
}

function mergeUnique<T>(existing: T[], additions: T[]): T[] {
  return Array.from(new Set([...existing, ...additions]));
}

function addDiagnosticOnce(diagnostics: string[], message: string): void {
  if (!diagnostics.includes(message)) diagnostics.push(message);
}

async function listVisibleSubdirectories(
  dirPath: string,
  budget: { remaining: number },
  diagnostics: string[],
) {
  try {
    const children = (await readdir(dirPath, { withFileTypes: true }))
      .filter((child) => child.isDirectory() && !child.name.startsWith("."))
      .sort((a, b) => a.name.localeCompare(b.name));
    if (children.length > budget.remaining)
      addDiagnosticOnce(diagnostics, "Codex plugin cache discovery limit reached.");
    const selected = children.slice(0, budget.remaining);
    budget.remaining -= selected.length;
    return selected;
  } catch (error) {
    if (!missing(error))
      diagnostics.push(`${dirPath}: Codex plugin cache directory is unreadable.`);
    return [];
  }
}

async function readCodexPluginManifest(packagePath: string): Promise<Record<string, any>> {
  try {
    const manifest = record(JSON.parse(await boundedText(join(packagePath, "plugin.json"))));
    manifest.skills = "./skills"; // Portable packages use the fixed skills root.
    return manifest;
  } catch (error) {
    if (!missing(error)) throw error;
    return record(JSON.parse(await boundedText(join(packagePath, ".codex-plugin/plugin.json"))));
  }
}

async function inspectCodexPluginPackage(
  packagePath: string,
  marketplaceName: string,
  pluginName: string,
  versionName: string,
  diagnostics: string[],
): Promise<{ path: string; plugin: string; version?: string } | null> {
  try {
    const manifest = await readCodexPluginManifest(packagePath);
    if (manifest.name !== pluginName)
      throw new Error("Plugin identity does not match cache directory.");
    const source = manifest.skills;
    if (source === undefined) return null; // A plugin can contain only tools.
    if (typeof source !== "string" || !source.startsWith("./"))
      throw new Error("Unsupported skill directory; expected a package-relative path.");
    const target = resolve(packagePath, source);
    if (!isContainedPath(packagePath, target))
      throw new Error("Skill directory escapes its plugin package.");
    try {
      if (!isContainedPath(await realpath(packagePath), await realpath(target)))
        throw new Error("Skill directory resolves outside its plugin package.");
    } catch (error) {
      if (missing(error)) return null;
      throw error;
    }
    return { path: target, plugin: `${pluginName}@${marketplaceName}`, version: versionName };
  } catch (error) {
    diagnostics.push(
      `${packagePath}: Codex plugin skills could not be inspected (${error instanceof Error ? error.message : "invalid manifest"}).`,
    );
    return null;
  }
}

// Cached packages are filesystem evidence, not proof of activation or version selection.
async function codexPluginRoots(codexHome: string, diagnostics: string[]) {
  const roots: Array<{ path: string; plugin: string; version?: string }> = [];
  const budget = { remaining: 256 };
  const cache = join(codexHome, "plugins/cache");
  for (const marketplace of await listVisibleSubdirectories(cache, budget, diagnostics)) {
    const marketPath = join(cache, marketplace.name);
    for (const plugin of await listVisibleSubdirectories(marketPath, budget, diagnostics)) {
      const pluginPath = join(marketPath, plugin.name);
      for (const version of await listVisibleSubdirectories(pluginPath, budget, diagnostics)) {
        const root = await inspectCodexPluginPackage(
          join(pluginPath, version.name),
          marketplace.name,
          plugin.name,
          version.name,
          diagnostics,
        );
        if (root) roots.push(root);
      }
    }
  }
  if (roots.length)
    diagnostics.push(
      "Codex cached plugin skills are found files; enabled state and active version are not verified. Multiple cached versions remain separate.",
    );
  return roots;
}
// Hash only discovered instruction files; reserve a finite byte budget before reading.
async function hashSkillInstructions(path: string, budget: { remaining: number }): Promise<string> {
  if (await realpath(dirname(path)) !== dirname(path)) throw new Error("Skill directory changed; refresh to retry.");
  if ((await lstat(path)).isSymbolicLink()) throw new Error("SKILL.md became a symbolic link; refresh to retry.");
  const handle = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const before = await handle.stat({ bigint: true });
    if (!before.isFile()) throw new Error("Expected a regular SKILL.md file.");
    if (before.size > 1024n * 1024n) throw new Error("SKILL.md exceeds the 1 MiB comparison limit.");
    const size = Number(before.size);
    if (size + 1 > budget.remaining) throw new Error("The 16 MiB inventory comparison budget was reached.");
    budget.remaining -= size + 1;
    const hash = createHash("sha256");
    const buffer = Buffer.alloc(65536);
    let total = 0;
    while (true) {
      const { bytesRead } = await handle.read(buffer, 0, Math.min(buffer.length, size + 1 - total), null);
      if (!bytesRead) break;
      total += bytesRead;
      if (total > size) throw new Error("SKILL.md changed while reading; refresh to retry.");
      hash.update(buffer.subarray(0, bytesRead));
    }
    const after = await handle.stat({ bigint: true });
    if (total !== size || before.size !== after.size || before.mtimeNs !== after.mtimeNs || before.ctimeNs !== after.ctimeNs)
      throw new Error("SKILL.md changed while reading; refresh to retry.");
    return hash.digest("hex");
  } finally {
    await handle.close();
  }
}

function createRootAdder(roots: DiscoveryRoot[], diagnostics: string[]): RootAdder {
  return (path, scope, tools, plugin, version) => {
    if (roots.length >= 128) {
      addDiagnosticOnce(diagnostics, "Discovery root limit reached.");
      return;
    }
    const existing = roots.find(
      (r) => r.path === path && r.scope === scope && r.plugin === plugin,
    );
    if (existing) existing.tools = mergeUnique(existing.tools, tools);
    else roots.push({ path, scope, tools, plugin, version });
  };
}

function addConventionalRoots(add: RootAdder, base: string, scope: SkillScope): void {
  add(join(base, ".agents/skills"), scope, ["codex", "copilot", "opencode"]);
  add(join(base, ".claude/skills"), scope, [
    "claude",
    "opencode",
    ...(scope === "workspace" ? ["copilot" as const] : []),
  ]);
  add(
    join(base, scope === "personal" ? ".copilot/skills" : ".github/skills"),
    scope,
    ["copilot"],
  );
  add(
    join(base, scope === "personal" ? ".config/opencode/skills" : ".opencode/skills"),
    scope,
    ["opencode"],
  );
}

function addPersonalEnvRoots(
  add: RootAdder,
  codexHome: string,
  env: NodeJS.ProcessEnv,
  diagnostics: string[],
): void {
  // Older/local Codex installs are visible without claiming current native discovery.
  add(join(codexHome, "skills"), "personal", []);
  // This explicit hidden root is materialized by Codex; other hidden trees stay excluded.
  add(join(codexHome, "skills/.system"), "personal", ["codex"]);
  if (env.CLAUDE_CONFIG_DIR)
    add(join(env.CLAUDE_CONFIG_DIR, "skills"), "personal", ["claude"]);
  if (env.XDG_CONFIG_HOME)
    add(join(env.XDG_CONFIG_HOME, "opencode/skills"), "personal", ["opencode"]);
  if (env.COPILOT_HOME)
    add(join(env.COPILOT_HOME, "skills"), "personal", ["copilot"]);
  for (const path of (env.COPILOT_SKILLS_DIRS || "").split(",").filter(Boolean)) {
    if (isAbsolute(path)) add(path, "personal", ["copilot"]);
    else
      diagnostics.push(
        "Relative COPILOT_SKILLS_DIRS is not resolved without a native session context.",
      );
  }
}

async function addWorkspaceRoots(
  add: RootAdder,
  workspace: string,
  home: string,
  diagnostics: string[],
): Promise<void> {
  addConventionalRoots(add, workspace, "workspace");
  // Copilot explicitly documents inherited parent .github/skills roots.
  let parent = dirname(workspace);
  for (
    let n = 0;
    n < 16 && parent !== dirname(parent) && parent !== home;
    n++, parent = dirname(parent)
  )
    add(join(parent, ".github/skills"), "workspace", ["copilot"]);
  try {
    const config = record(JSON.parse(await boundedText(join(workspace, "opencode.json"))));
    const paths = record(config.skills).paths;
    if (!Array.isArray(paths)) return;
    for (const path of paths.slice(0, 32)) {
      if (typeof path === "string") add(resolve(workspace, path), "workspace", ["opencode"]);
    }
  } catch (error) {
    if (!missing(error))
      diagnostics.push(
        "OpenCode configuration could not be read as bounded JSON; configured skill coverage is incomplete.",
      );
  }
}

function addClaudePluginRegistration(
  add: RootAdder,
  workspace: string | null,
  plugin: string,
  entry: unknown,
): void {
  const registration = record(entry);
  if (typeof registration.installPath !== "string" || !isAbsolute(registration.installPath))
    return;
  if (registration.scope === "user")
    add(join(registration.installPath, "skills"), "personal", ["claude"], plugin);
  if (
    workspace &&
    ["project", "local"].includes(registration.scope) &&
    registration.projectPath === workspace
  )
    add(join(registration.installPath, "skills"), "workspace", ["claude"], plugin);
}

async function addClaudePluginRoots(
  add: RootAdder,
  workspace: string | null,
  home: string,
  env: NodeJS.ProcessEnv,
  diagnostics: string[],
): Promise<void> {
  try {
    const pluginFile = join(
      env.CLAUDE_CONFIG_DIR || join(home, ".claude"),
      "plugins/installed_plugins.json",
    );
    const config = record(JSON.parse(await boundedText(pluginFile)));
    for (const [plugin, registrations] of Object.entries(record(config.plugins))) {
      if (!Array.isArray(registrations)) continue;
      for (const entry of registrations)
        addClaudePluginRegistration(add, workspace, plugin, entry);
    }
  } catch (error) {
    if (!missing(error))
      diagnostics.push("Claude plugin registrations could not be inspected.");
  }
}

async function collectDiscoveryRoots(
  workspace: string | null,
  home: string,
  env: NodeJS.ProcessEnv,
  diagnostics: string[],
): Promise<DiscoveryRoot[]> {
  const roots: DiscoveryRoot[] = [];
  const add = createRootAdder(roots, diagnostics);
  addConventionalRoots(add, home, "personal");
  const codexHome = env.CODEX_HOME || join(home, ".codex");
  addPersonalEnvRoots(add, codexHome, env, diagnostics);
  if (workspace) await addWorkspaceRoots(add, workspace, home, diagnostics);
  await addClaudePluginRoots(add, workspace, home, env, diagnostics);
  for (const root of await codexPluginRoots(codexHome, diagnostics))
    add(root.path, "personal", ["codex"], root.plugin, root.version);
  diagnostics.push(
    "Known filesystem roots only. Native loading, precedence, disabled skills, session overrides, enterprise/remote skills and unregistered plugin roots are not verified.",
    "OpenCode JSONC/global custom paths and the Copilot plugin registry are not yet covered. Legacy Codex roots have unknown tool discovery.",
  );
  return roots;
}

function upsertDiscoveredSkill(
  entries: Map<string, SkillEntry>,
  root: DiscoveryRoot,
  path: string,
  canonical: string,
  metadata: { name: string; description: string },
): void {
  const key = root.scope + "\0" + canonical;
  const existing = entries.get(key);
  if (!existing) {
    entries.set(key, {
      id: createHash("sha256").update(key).digest("hex"),
      ...metadata,
      scope: root.scope,
      paths: [path],
      resolvedPath: canonical,
      tools: [...root.tools],
      management: root.plugin ? "plugin" : "local",
      ...(root.plugin ? { plugins: [root.plugin] } : {}),
      ...(root.version ? { version: root.version } : {}),
    });
    return;
  }
  existing.paths = mergeUnique(existing.paths, [path]);
  if (root.plugin) {
    existing.plugins = mergeUnique(existing.plugins || [], [root.plugin]).sort(
      (a, b) => a.localeCompare(b),
    );
    existing.management = "plugin";
    if (root.version) existing.version = root.version;
  }
  existing.tools = mergeUnique(existing.tools, root.tools);
}

async function resolveWalkDirectory(
  path: string,
  seen: Set<string>,
  diagnostics: string[],
): Promise<string | null> {
  let canonical: string;
  try {
    canonical = await realpath(path);
    if (!(await stat(canonical)).isDirectory()) return null;
  } catch (error) {
    if (!missing(error)) diagnostics.push(`${path}: directory is unreadable.`);
    return null;
  }
  if (seen.has(canonical)) {
    diagnostics.push(`${path}: cycle or repeated alias skipped.`);
    return null;
  }
  seen.add(canonical);
  return canonical;
}

async function tryCollectSkillAtDirectory(
  path: string,
  canonical: string,
  root: DiscoveryRoot,
  context: WalkContext,
): Promise<boolean> {
  try {
    const text = await boundedSkillHeader(join(canonical, "SKILL.md"));
    context.metadataBytes += Buffer.byteLength(text);
    if (context.metadataBytes > MAX_METADATA_BYTES)
      throw new Error("Inventory metadata budget reached.");
    upsertDiscoveredSkill(context.entries, root, path, canonical, skillMetadata(text));
    return true;
  } catch (error) {
    if (missing(error)) return false;
    context.diagnostics.push(`${path}: invalid or unreadable SKILL.md.`);
    return true;
  }
}

async function listWalkSubdirectories(
  canonical: string,
  path: string,
  diagnostics: string[],
) {
  try {
    const children = await readdir(canonical, { withFileTypes: true });
    return children
      .filter(
        (child) =>
          !child.name.startsWith(".") && (child.isDirectory() || child.isSymbolicLink()),
      )
      .sort((a, b) => a.name.localeCompare(b.name));
  } catch {
    diagnostics.push(`${path}: directory entries are unreadable.`);
    return [];
  }
}

async function walkSkillDirectory(
  path: string,
  depth: number,
  state: RootWalkState,
  context: WalkContext,
): Promise<void> {
  if (--context.directoriesLeft < 0 || --state.remaining < 0 || depth > 8) {
    if (state.remaining === -1 || depth > 8)
      context.diagnostics.push(`${state.root.path}: discovery limit reached.`);
    return;
  }
  const canonical = await resolveWalkDirectory(path, state.seen, context.diagnostics);
  if (!canonical) return;
  if (await tryCollectSkillAtDirectory(path, canonical, state.root, context)) return;
  const children = await listWalkSubdirectories(canonical, path, context.diagnostics);
  for (const child of children) {
    if (state.remaining < 0) break;
    await walkSkillDirectory(join(path, child.name), depth + 1, state, context);
  }
}

async function walkSkillRoots(
  roots: DiscoveryRoot[],
  result: SkillInventory,
  entries: Map<string, SkillEntry>,
): Promise<void> {
  const context: WalkContext = {
    entries,
    diagnostics: result.diagnostics,
    directoriesLeft: 4000,
    metadataBytes: 0,
  };
  for (const root of roots) {
    if (context.directoriesLeft <= 0 || context.metadataBytes >= MAX_METADATA_BYTES) {
      result.diagnostics.push("Inventory budget reached; remaining roots were not inspected.");
      break;
    }
    result.roots.push({ path: root.path, scope: root.scope, tools: root.tools });
    const state: RootWalkState = { root, seen: new Set(), remaining: 2000 };
    await walkSkillDirectory(root.path, 0, state, context);
  }
}

function buildSkillPathIndex(entries: Map<string, SkillEntry>): Map<string, SkillEntry> {
  const index = new Map<string, SkillEntry>();
  for (const skill of entries.values()) {
    for (const dir of [skill.resolvedPath, ...skill.paths]) {
      const key = `${skill.scope}\0${join(dir, "SKILL.md")}`;
      if (!index.has(key)) index.set(key, skill);
    }
  }
  return index;
}

function applyApmSkillMetadata(
  match: SkillEntry,
  entry: Record<string, any>,
  file: string,
  apmHashes: Map<SkillEntry, Set<string>>,
): void {
  match.management = "apm";
  const hashes = apmHashes.get(match) || new Set<string>();
  const recorded = record(entry.deployed_file_hashes)[file];
  hashes.add(
    typeof recorded === "string" && /^sha256:[0-9a-f]{64}$/i.test(recorded)
      ? recorded.slice(7).toLowerCase()
      : "",
  );
  apmHashes.set(match, hashes);
  if (typeof entry.local_path === "string") match.packageSource = entry.local_path;
  else if (typeof entry.repo_url === "string") match.packageSource = entry.repo_url;
  if (typeof entry.version === "string") match.version = entry.version;
}

function recordApmDependency(
  scope: SkillScope,
  base: string,
  dependency: unknown,
  pathIndex: Map<string, SkillEntry>,
  apmHashes: Map<SkillEntry, Set<string>>,
): void {
  const entry = record(dependency);
  if (!Array.isArray(entry.deployed_files)) return;
  for (const file of entry.deployed_files) {
    if (typeof file !== "string" || !file.endsWith("/SKILL.md")) continue;
    const match = pathIndex.get(`${scope}\0${resolve(base, file)}`);
    if (match) applyApmSkillMetadata(match, entry, file, apmHashes);
  }
}

async function applyApmLockForScope(
  scope: SkillScope,
  base: string,
  pathIndex: Map<string, SkillEntry>,
  apmHashes: Map<SkillEntry, Set<string>>,
  diagnostics: string[],
): Promise<void> {
  const lockFile = scope === "personal" ? ".apm/apm.lock.yaml" : "apm.lock.yaml";
  try {
    // Deployment hashes make ordinary lock files much larger than skill metadata.
    const lock = record(yaml.load(await boundedText(join(base, lockFile), MAX_APM_LOCK_BYTES)));
    if (!Array.isArray(lock.dependencies)) return;
    for (const dependency of lock.dependencies)
      recordApmDependency(scope, base, dependency, pathIndex, apmHashes);
  } catch (error) {
    if (!missing(error)) diagnostics.push(`${scope}: APM lock provenance could not be read.`);
  }
}

async function checkSkillDigest(
  path: string,
  hashBudget: { remaining: number },
  checked: Map<string, DigestCheck>,
): Promise<DigestCheck> {
  const cached = checked.get(path);
  if (cached) return cached;
  let check: DigestCheck;
  try {
    check = { digest: await hashSkillInstructions(path, hashBudget) };
  } catch (error) {
    check = {
      reason:
        error instanceof Error && !("code" in error)
          ? error.message
          : "SKILL.md could not be read; refresh to retry.",
    };
  }
  checked.set(path, check);
  return check;
}

async function verifyApmIntegrity(apmHashes: Map<SkillEntry, Set<string>>): Promise<void> {
  const hashBudget = { remaining: MAX_METADATA_BYTES };
  const checked = new Map<string, DigestCheck>();
  for (const [skill, hashes] of apmHashes) {
    if (hashes.has("") || hashes.size !== 1) {
      skill.apmIntegrity = {
        status: "unavailable",
        reason: hashes.has("")
          ? "A recorded SHA-256 baseline is missing or unsupported."
          : "Conflicting recorded SHA-256 hashes.",
      };
      continue;
    }
    const check = await checkSkillDigest(join(skill.resolvedPath, "SKILL.md"), hashBudget, checked);
    skill.apmIntegrity = check.digest
      ? { status: check.digest === [...hashes][0] ? "matches" : "differs" }
      : { status: "unavailable", reason: check.reason };
  }
}

export async function discoverSkills(options: {
  workspace: string | null;
  home: string;
  env: NodeJS.ProcessEnv;
}): Promise<SkillInventory> {
  const { workspace, home, env } = options;
  const result: SkillInventory = { workspace, skills: [], diagnostics: [], roots: [] };
  const roots = await collectDiscoveryRoots(workspace, home, env, result.diagnostics);
  const entries = new Map<string, SkillEntry>();
  await walkSkillRoots(roots, result, entries);
  const pathIndex = buildSkillPathIndex(entries);
  const apmHashes = new Map<SkillEntry, Set<string>>();
  if (workspace)
    await applyApmLockForScope("workspace", workspace, pathIndex, apmHashes, result.diagnostics);
  await applyApmLockForScope("personal", home, pathIndex, apmHashes, result.diagnostics);
  await verifyApmIntegrity(apmHashes);
  result.skills = [...entries.values()].sort(
    (a, b) => a.name.localeCompare(b.name) || a.scope.localeCompare(b.scope),
  );
  return result;
}
export async function readSkillDetail(
  inventory: SkillInventory,
  id: unknown,
): Promise<string> {
  const skill = inventory.skills.find((entry) => entry.id === id);
  if (!skill)
    throw new Error("Unknown skill or inventory no longer available.");
  if ((await realpath(skill.resolvedPath)) !== skill.resolvedPath)
    throw new Error("Skill directory changed. Refresh the inventory.");
  const file = join(skill.resolvedPath, "SKILL.md");
  if ((await lstat(file)).isSymbolicLink())
    throw new Error(
      "Skill file changed to a symbolic link. Refresh the inventory.",
    );
  return boundedText(file);
}
