import { execFile } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import {
  access,
  lstat,
  stat,
  readdir,
  realpath,
  mkdtemp,
  writeFile,
  rm,
} from "node:fs/promises";
import { constants } from "node:fs";
import { join, delimiter, isAbsolute, basename } from "node:path";
import { tmpdir } from "node:os";
import * as yaml from "js-yaml";
import {
  boundedBytes,
  boundedText,
  record,
  skillMetadata,
} from "./skillInventory.ts";
import type {
  ApmStatus,
  SkillAddRequest,
  SkillPreview,
  SkillInstallResult,
} from "./skillTypes.ts";

const REQUIRED_INSTALL_OPTIONS = [
  "--target",
  "--only",
  "--dry-run",
  "--no-trust-bin",
  "--global",
];

const ALLOWED_MANIFEST_KEYS = new Set([
  "name",
  "version",
  "description",
  "author",
  "license",
  "targets",
  "dependencies",
  "includes",
  "scripts",
]);

const PERSONAL_PRIMITIVE_DIRS = [
  "skills",
  "agents",
  "instructions",
  "prompts",
  "hooks",
  "bin",
  ".apm",
];

export function apmExecutablePath(value: unknown): string | null {
  if (value == null || value === "") return null;
  if (typeof value !== "string" || value.length > 4096 || /[\x00-\x1f]/.test(value) || !isAbsolute(value))
    throw new Error("Enter an absolute APM executable path, or leave it empty for automatic detection.");
  return value;
}

export async function findApm(env: NodeJS.ProcessEnv, override: string | null = null): Promise<string> {
  const explicit = apmExecutablePath(override);
  const executable = async (candidate: string) => {
    await access(candidate, constants.X_OK);
    if (!(await stat(candidate)).isFile()) throw new Error("Not an executable file.");
    return realpath(candidate);
  };
  if (explicit) {
    try { return await executable(explicit); }
    catch { throw new Error("The configured APM executable is unavailable. Update its path or clear it for automatic detection."); }
  }
  for (const directory of (env.PATH || "").split(delimiter)) {
    if (!isAbsolute(directory)) continue;
    try { return await executable(join(directory, process.platform === "win32" ? "apm.exe" : "apm")); }
    catch { /* next PATH entry */ }
  }
  throw new Error("APM is not installed on the desktop PATH. Install APM separately or configure its path, then Check again.");
}

function apmProbeMessage(missing: readonly string[]): string {
  if (process.platform === "win32") {
    return "Windows APM installation is not yet qualified. Browsing remains available.";
  }
  if (missing.length > 0) {
    return `APM install is missing required options: ${missing.join(", ")}. Browsing remains available.`;
  }
  return "APM provides the required install options. Each source and destination is checked during preview.";
}

function collectDeclaredHelpOptions(help: string): Set<string> {
  // Only option declaration lines count, not references in descriptive prose.
  const options = new Set<string>();
  for (const line of help.split(/\r?\n/)) {
    if (!/^[ \t]+-/.test(line)) continue;
    for (const match of line.matchAll(/--[a-z][a-z0-9-]*/g)) {
      options.add(match[0]);
    }
  }
  return options;
}

const probeKeys = new Set([
  "PATH", "HOME", "TMPDIR", "TMP", "TEMP", "LANG", "LC_ALL", "LC_CTYPE",
]);
const windowsProbeKeys = new Set([
  ...probeKeys, "SYSTEMROOT", "WINDIR", "SYSTEMDRIVE", "COMSPEC", "PATHEXT",
  "USERPROFILE", "HOMEDRIVE", "HOMEPATH", "APPDATA", "LOCALAPPDATA",
]);

export function apmProbeEnvironment(
  input: NodeJS.ProcessEnv,
  windows = process.platform === "win32",
): NodeJS.ProcessEnv {
  return Object.fromEntries(Object.entries(input).filter(([key]) =>
    windows
      ? /^[a-zA-Z_]+$/.test(key) && windowsProbeKeys.has(key.toUpperCase())
      : probeKeys.has(key),
  ));
}

// Dry runs receive these settings before confirmation. Keep credentials
// together with their host restrictions, without admitting whole prefixes.
const installKeys = new Set([
  "APM_HOME", "APM_CHECK_UPDATES", "APM_STRICT_HOST_CREDENTIALS",
  "APM_GITHUB_AUTH_FIRST", "APM_GIT_CREDENTIAL_TIMEOUT",
  "GITHUB_APM_PAT", "GITHUB_TOKEN", "GITHUB_HOST", "GH_TOKEN", "GH_HOST",
  "GH_CONFIG_DIR", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN",
  "GITLAB_APM_PAT", "GITLAB_TOKEN", "GITLAB_HOST", "APM_GITLAB_HOSTS",
  "ADO_APM_PAT", "ADO_HOST", "APM_ADO_HOSTS",
  "SSH_AUTH_SOCK", "GIT_ASKPASS", "SSH_ASKPASS", "GIT_TERMINAL_PROMPT",
  "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM",
  "GIT_CONFIG_NOSYSTEM",
  "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY",
  "http_proxy", "https_proxy", "all_proxy", "no_proxy",
  "APM_EXTRA_CA_BUNDLE", "SSL_CERT_FILE", "SSL_CERT_DIR", "REQUESTS_CA_BUNDLE",
  "CURL_CA_BUNDLE", "GIT_SSL_CAINFO", "GIT_SSL_CAPATH",
]);

export function skillProcessEnvironment(input: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const env = apmProbeEnvironment(input);
  for (const [key, value] of Object.entries(input)) {
    if (installKeys.has(key) || /^GITHUB_APM_PAT_[A-Z0-9_]+$/.test(key)) {
      env[key] = value;
    }
  }
  return env;
}

// Inventory and preview share these checks. Only actual install operations
// (including dry runs) use the broader skillProcessEnvironment.
async function probeApm(file: string, input: NodeJS.ProcessEnv, runner = runApm) {
  const env = apmProbeEnvironment(input);
  const run = (args: string[]) => runner(file, args, tmpdir(), env);
  let version: string | null;
  let help: string;
  try {
    version = /CLI version (\d+\.\d+\.\d+)\b/.exec(await run(["--version"]))?.[1] || null;
    help = await run(["install", "--help"]);
  } catch {
    throw new Error("APM capabilities could not be checked. Verify the executable and Check again. Browsing remains available.");
  }
  const options = collectDeclaredHelpOptions(help);
  const missing = REQUIRED_INSTALL_OPTIONS.filter(option => !options.has(option));
  const compatible = missing.length === 0 && process.platform !== "win32";
  return { version, compatible, message: apmProbeMessage(missing) };
}

export async function inspectApm(env: NodeJS.ProcessEnv, override: string | null = null): Promise<ApmStatus> {
  const result: ApmStatus = { available: false, compatible: false, path: null, version: null, executableOverride: override, message: "" };
  try {
    const file = await findApm(env, override);
    result.path = file;
    result.available = true;
    Object.assign(result, await probeApm(file, env));
  } catch (error) {
    result.message = error instanceof Error ? error.message : "APM could not be checked.";
  }
  return result;
}

export function runApm(
  file: string,
  args: string[],
  cwd: string,
  env: NodeJS.ProcessEnv,
): Promise<string> {
  return new Promise((resolve, reject) =>
    execFile(
      file,
      args,
      { cwd, env, timeout: 60000, maxBuffer: 256 * 1024, windowsHide: true },
      (error, stdout) => {
        if (error)
          reject(
            new Error(
              "APM failed or exceeded its time/output limit. Inspect the destination for partial changes before trying again.",
            ),
          );
        else resolve(stdout);
      },
    ),
  );
}

const absent = (error: unknown) => record(error).code === "ENOENT";

async function optionalText(path: string): Promise<string> {
  try {
    return await boundedText(path);
  } catch (error) {
    if (absent(error)) return "";
    throw error;
  }
}

async function assertAbsent(path: string, message: string): Promise<void> {
  try {
    await lstat(path);
    throw new Error(message);
  } catch (error) {
    if (!absent(error)) throw error;
  }
}

// Fingerprint bounded trees without following links, including executable identity
// (stat), source bytes and existing deployment/configuration bytes.
async function treeDigest(paths: string[]): Promise<string> {
  const digest = createHash("sha256");
  let count = 0,
    bytes = 0;
  const visit = async (path: string, depth: number): Promise<void> => {
    if (++count > 4000 || depth > 10)
      throw new Error(
        "Review exceeds the file/depth limit. Use APM in a terminal.",
      );
    digest.update(path + "\0");
    let info;
    try {
      info = await lstat(path);
    } catch (error) {
      if (absent(error)) {
        digest.update("absent");
        return;
      }
      throw error;
    }
    if (info.isSymbolicLink())
      throw new Error(
        "A reviewed source or destination uses a symbolic link. Use APM in a terminal.",
      );
    if (info.isDirectory())
      for (const name of (await readdir(path)).sort())
        await visit(join(path, name), depth + 1);
    else {
      if (!info.isFile() || info.nlink > 1)
        throw new Error("Review requires ordinary files without hard links.");
      bytes += info.size;
      if (bytes > 16 * 1024 * 1024)
        throw new Error(
          "Review exceeds the 16 MiB limit. Use APM in a terminal.",
        );
      digest.update(await boundedBytes(path, 1024 * 1024));
    }
  };
  for (const path of paths) await visit(path, 0);
  return digest.digest("hex");
}

async function pureSkill(source: string): Promise<void> {
  if (!isAbsolute(source) || (await realpath(source)) !== source)
    throw new Error("Select a canonical local skill directory.");
  skillMetadata(await boundedText(join(source, "SKILL.md")));
  const allowed = new Set([
    "SKILL.md",
    "README.md",
    "LICENSE",
    "LICENSE.md",
    "scripts",
    "references",
    "assets",
  ]);
  for (const name of await readdir(source))
    if (!allowed.has(name))
      throw new Error(
        "This package contains metadata or primitives beyond the qualified single-skill profile. Use APM in a terminal.",
      );
}

async function assertNoDestinationSymlinks(destination: string): Promise<void> {
  const roots = [
    join(destination, ".agents"),
    join(destination, ".agents/skills"),
    join(destination, ".codex"),
    join(destination, ".apm"),
    join(destination, "apm_modules"),
  ];
  for (const target of roots) {
    try {
      if ((await lstat(target)).isSymbolicLink()) {
        throw new Error(
          "A destination root is a symbolic link. Use APM in a terminal.",
        );
      }
    } catch (error) {
      if (!absent(error)) throw error;
    }
  }
}

async function validateExistingManifest(manifest: string): Promise<string[]> {
  const config = record(manifest ? yaml.load(manifest) : {});
  const hasInvalidTopLevel =
    (config.includes !== undefined && config.includes !== "auto") ||
    Object.keys(config).some((key) => !ALLOWED_MANIFEST_KEYS.has(key)) ||
    Object.keys(record(config.scripts)).length > 0 ||
    (Boolean(config.targets) &&
      JSON.stringify(config.targets) !== JSON.stringify(["codex"]));
  if (hasInvalidTopLevel) {
    throw new Error(
      "Existing manifest has broader configuration or targets. Review it through APM in a terminal.",
    );
  }
  const deps = record(config.dependencies);
  const hasInvalidDeps =
    Object.keys(deps).some((key) => key !== "apm" && key !== "mcp") ||
    (Boolean(deps.mcp) && JSON.stringify(deps.mcp) !== "[]") ||
    (Boolean(deps.apm) && !Array.isArray(deps.apm));
  if (hasInvalidDeps) {
    throw new Error(
      "Existing manifest requires unrelated service/configuration changes.",
    );
  }
  const sources: string[] = [];
  for (const source of deps.apm || []) {
    if (typeof source !== "string" || !isAbsolute(source)) {
      throw new Error(
        "Existing manifest has unresolved or remote dependencies. Use APM in a terminal.",
      );
    }
    await pureSkill(source);
    sources.push(source);
  }
  return sources;
}

async function assertNoScopePrimitives(
  scope: SkillAddRequest["scope"],
  destination: string,
  metadata: string,
): Promise<void> {
  if (scope === "workspace") {
    await assertAbsent(
      join(destination, ".apm"),
      "Project-owned .apm primitives require a broader install review.",
    );
    return;
  }
  for (const primitive of PERSONAL_PRIMITIVE_DIRS) {
    await assertAbsent(
      join(metadata, primitive),
      "Personal APM primitives require a broader terminal review.",
    );
  }
}

async function assertNoLifecyclePolicies(
  home: string,
  env: NodeJS.ProcessEnv,
): Promise<string> {
  const userManifest = await optionalText(
    join(env.APM_HOME || join(home, ".apm"), "apm.yml"),
  );
  if (record(userManifest ? yaml.load(userManifest) : {}).lifecycle) {
    throw new Error(
      "Personal APM lifecycle commands require a broader terminal review.",
    );
  }
  const policyDirectory =
    process.platform === "win32"
      ? join(env.PROGRAMDATA || String.raw`C:\ProgramData`, "APM/policy.d")
      : "/etc/apm/policy.d";
  try {
    if ((await readdir(policyDirectory)).some((name) => name.endsWith(".json"))) {
      throw new Error(
        "Administrator APM lifecycle policy requires terminal review.",
      );
    }
  } catch (error) {
    if (!absent(error)) throw error;
  }
  return userManifest;
}

function assertPreviewEligibility(
  request: SkillAddRequest,
  destination: string | null,
  busy: ReadonlySet<string>,
): asserts destination is string {
  if (!destination) throw new Error("Open a workspace first.");
  if (!isAbsolute(request.source)) {
    throw new Error(
      "Remote dependency resolution cannot yet be completely previewed. Select a local single-skill directory or use the terminal command.",
    );
  }
  if (process.platform === "win32") {
    throw new Error(
      "Windows APM installation is not yet qualified; use the terminal command.",
    );
  }
  if (busy.has(destination)) {
    throw new Error(
      "An installation is already in progress for this destination.",
    );
  }
}

function validateRequest(value: unknown): SkillAddRequest {
  const input = record(value);
  if (
    !["workspace", "personal"].includes(input.scope) ||
    input.target !== "codex" ||
    typeof input.source !== "string" ||
    input.source.length > 2048 ||
    /[\x00-\x1f;`$]/.test(input.source) ||
    input.source.startsWith("-") ||
    /https?:\/\/[^/]*@/.test(input.source)
  )
    throw new Error(
      "Choose a valid scope and a local directory or GitHub package reference without credentials or CLI options.",
    );
  if (
    !isAbsolute(input.source) &&
    !/^(?:https:\/\/github\.com\/)?[A-Za-z0-9_.-]+\/[A-Za-z0-9_./-]+(?:#[A-Za-z0-9_./-]+)?$/.test(
      input.source,
    )
  )
    throw new Error("Invalid GitHub package reference.");
  return input as SkillAddRequest;
}

const command = (request: SkillAddRequest) =>
  [
    "apm",
    "install",
    request.source,
    "--target",
    "codex",
    "--only",
    "apm",
    "--no-trust-bin",
    ...(request.scope === "personal" ? ["--global"] : []),
  ]
    .map((arg) => "'" + arg.replaceAll("'", "'\"'\"'") + "'")
    .join(" ");

interface Dependencies {
  home: string;
  env: NodeJS.ProcessEnv;
  workspace(): string | null;
  workspaceRevision?(): string;
  configurationRevision?(): string;
  executable?(): Promise<string>;
  run?(
    file: string,
    args: string[],
    cwd: string,
    env: NodeJS.ProcessEnv,
  ): Promise<string>;
  confirm(preview: SkillPreview): Promise<boolean>;
}

type Review = {
  view: SkillPreview;
  request: SkillAddRequest;
  executable: string;
  fingerprint: string;
  expires: number;
};

export class SkillInstaller {
  private readonly deps: Dependencies;
  private readonly reviews = new Map<string, Review>();
  private readonly busy = new Set<string>();

  constructor(deps: Dependencies) {
    this.deps = deps;
  }

  private run(file: string, args: string[], cwd: string) {
    return (this.deps.run || runApm)(
      file,
      args,
      cwd,
      skillProcessEnvironment(this.deps.env),
    );
  }

  private async runDryRunPreview(
    executable: string,
    source: string,
    manifest: string,
  ): Promise<void> {
    const stage = await mkdtemp(join(tmpdir(), "orkworks-skill-preview-"));
    try {
      if (manifest) await writeFile(join(stage, "apm.yml"), manifest);
      await this.run(
        executable,
        [
          "install",
          source,
          "--target",
          "codex",
          "--only",
          "apm",
          "--no-trust-bin",
          "--dry-run",
        ],
        stage,
      );
    } finally {
      await rm(stage, { recursive: true, force: true });
    }
  }

  private storeReview(id: string, review: Review): void {
    // Only a bounded set of short-lived, single-use reviews is retained.
    const now = Date.now();
    for (const [existingId, existing] of this.reviews) {
      if (existing.expires < now) this.reviews.delete(existingId);
    }
    if (this.reviews.size >= 16) {
      this.reviews.delete(this.reviews.keys().next().value!);
    }
    this.reviews.set(id, review);
  }

  private async check(
    request: SkillAddRequest,
    destination: string,
    executable: string,
  ): Promise<{ fingerprint: string; manifest: string }> {
    if (request.scope === "workspace" && this.deps.workspace() !== destination)
      throw new Error("Workspace changed. Preview again.");
    if ((await realpath(destination)) !== destination)
      throw new Error(
        "Destination changed or is not canonical. Reopen the workspace.",
      );
    await pureSkill(request.source);
    await assertNoDestinationSymlinks(destination);
    const metadata =
      request.scope === "personal" ? join(destination, ".apm") : destination;
    const manifest = await optionalText(join(metadata, "apm.yml"));
    const sources = await validateExistingManifest(manifest);
    await assertNoScopePrimitives(request.scope, destination, metadata);
    const userManifest = await assertNoLifecyclePolicies(
      this.deps.home,
      this.deps.env,
    );
    // Every target ancestor is checked too: a symlinked .agents must not redirect writes.
    const fingerprint = await treeDigest([
      ...new Set([
        request.source,
        ...sources,
        join(metadata, "apm.yml"),
        join(metadata, "apm.lock.yaml"),
        join(destination, ".agents"),
        join(destination, ".codex/hooks.json"),
        join(destination, ".codex/config.toml"),
        join(destination, ".gitignore"),
      ]),
    ]);
    const binary = await lstat(executable);
    return {
      manifest,
      fingerprint: createHash("sha256")
        .update(fingerprint)
        .update(this.deps.configurationRevision?.() || "")
        .update(userManifest)
        .update(JSON.stringify(this.deps.env))
        .update(
          request.scope === "workspace"
            ? this.deps.workspaceRevision?.() || destination
            : "personal",
        )
        .update(
          `${executable}:${binary.dev}:${binary.ino}:${binary.size}:${binary.mtimeMs}`,
        )
        .digest("hex"),
    };
  }

  async preview(value: unknown): Promise<SkillPreview> {
    const request = validateRequest(value);
    const configurationRevision = this.deps.configurationRevision?.();
    const destination =
      request.scope === "personal" ? this.deps.home : this.deps.workspace();
    const view: SkillPreview = {
      id: null,
      scope: request.scope,
      destination: destination || "Open a workspace first",
      source: request.source,
      target: "codex",
      available: false,
      summary: "",
      paths: [],
      command: command(request),
    };
    try {
      assertPreviewEligibility(request, destination, this.busy);
      const executable = await (this.deps.executable
        ? this.deps.executable()
        : findApm(this.deps.env));
      const capabilities = await probeApm(executable, this.deps.env, this.deps.run);
      if (!capabilities.compatible) throw new Error(capabilities.message);
      const before = await this.check(request, destination, executable);
      await this.runDryRunPreview(executable, request.source, before.manifest);
      const after = await this.check(request, destination, executable);
      if (after.fingerprint !== before.fingerprint || this.deps.configurationRevision?.() !== configurationRevision)
        throw new Error("Inputs changed during preview. Preview again.");
      const metadata =
        request.scope === "personal" ? join(destination, ".apm") : destination;
      view.paths = [
        join(metadata, "apm.yml"),
        join(metadata, "apm.lock.yaml"),
        join(metadata, "apm_modules"),
        join(destination, ".agents/skills", basename(request.source)),
        join(destination, ".gitignore"),
      ];
      view.summary =
        "Add this local skill with APM for Codex. Other tools may also discover the shared .agents/skills directory. APM may reconcile existing declared local skills and ownership metadata. This is a bounded operation review, not an exact file diff. No session is restarted.";
      view.available = true;
      view.id = randomUUID();
      this.storeReview(view.id, {
        view,
        request,
        executable,
        fingerprint: after.fingerprint,
        expires: Date.now() + 5 * 60_000,
      });
    } catch (error) {
      view.reason =
        error instanceof Error ? error.message : "Preview unavailable.";
    }
    return view;
  }

  async install(id: unknown): Promise<SkillInstallResult> {
    const review = typeof id === "string" ? this.reviews.get(id) : undefined;
    if (!review)
      return {
        ok: false,
        message: "Review expired or was already used. Preview again.",
      };
    this.reviews.delete(id as string);
    const destination = review.view.destination;
    if (this.busy.has(destination))
      return { ok: false, message: "An installation is already in progress." };
    this.busy.add(destination);
    let started = false;
    try {
      const valid = async () => {
        const executable = await (this.deps.executable ? this.deps.executable() : findApm(this.deps.env));
        if (executable !== review.executable) throw new Error("APM executable changed. Preview again.");
        if (
          review.expires < Date.now() ||
          (await this.check(review.request, destination, review.executable))
            .fingerprint !== review.fingerprint
        )
          throw new Error(
            "Source, destination or configuration changed. Preview again.",
          );
      };
      await valid();
      if (!(await this.deps.confirm(review.view)))
        return { ok: false, message: "Installation cancelled." };
      await valid();
      started = true;
      await this.run(
        review.executable,
        [
          "install",
          review.request.source,
          "--target",
          "codex",
          "--only",
          "apm",
          "--no-trust-bin",
          ...(review.request.scope === "personal" ? ["--global"] : []),
        ],
        destination,
      );
      return {
        ok: true,
        message:
          "Skill installed. Refresh or start a new coding-tool session if it does not appear; installation does not prove loading or use.",
      };
    } catch (error) {
      return {
        ok: false,
        message:
          (error instanceof Error ? error.message : "Installation failed.") +
          (started
            ? " Partial changes may remain; inspect the destination before retrying."
            : ""),
      };
    } finally {
      this.busy.delete(destination);
    }
  }
}
