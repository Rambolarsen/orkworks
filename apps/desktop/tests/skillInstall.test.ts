import test from "node:test";
import assert from "node:assert/strict";
import {
  chmod,
  mkdtemp,
  mkdir,
  writeFile,
  readFile,
  rm,
  realpath,
  symlink,
} from "node:fs/promises";
import { join } from "node:path";
import { tmpdir } from "node:os";
import {
  SkillInstaller,
  skillProcessEnvironment,
} from "../electron/skillInstall.ts";
const probeEnv = { PATH: "/usr/bin" };
const installEnv = { ...probeEnv, GH_TOKEN: "git auth", APM_CHECK_UPDATES: "0" };

async function fixture(t: any, help = "  --target TEXT\n  --only [apm|mcp]\n  --dry-run\n  --global\n  --trust-bin / --no-trust-bin\n") {
  const root = await realpath(await mkdtemp(join(tmpdir(), "orkworks-add-")));
  t.after(() => rm(root, { recursive: true, force: true }));
  const home = join(root, "home"),
    workspace = join(root, "repo"),
    source = join(root, "example"),
    executable = join(root, "apm");
  for (const path of [home, workspace, source]) await mkdir(path);
  await writeFile(executable, "fixture executable");
  await writeFile(
    join(source, "SKILL.md"),
    "---\nname: example\ndescription: Example.\n---\nUse it.",
  );
  let current: string | null = workspace;
  let confirmed = true;
  let selectedExecutable = executable;
  let confirmations = 0;
  let revision = 0;
  let changeOnConfirm = false;
  let changeOnVersion = false;
  const operations: Array<{ args: string[]; cwd: string; env: NodeJS.ProcessEnv }> = [];
  const installer = new SkillInstaller({
    home,
    env: {
      ...installEnv,
      ORKWORKS_API_TOKEN: "private",
      OPENAI_API_KEY: "synthetic",
      UNRELATED_SECRET: "synthetic",
    },
    workspace: () => current,
    configurationRevision: () => String(revision),
    executable: async () => selectedExecutable,
    confirm: async () => {
      confirmations++;
      if (changeOnConfirm) revision++;
      return confirmed;
    },
    run: async (_file, args, cwd, env) => {
      operations.push({ args, cwd, env });
      if (args[0] === "--version") {
        if (changeOnVersion) revision++;
        return "Agent Package Manager (APM) CLI version 0.35.0 (fixture)";
      }
      if (args[0] === "install" && args[1] === "--help") return help;
      if (args.includes("--dry-run")) {
        assert.notEqual(cwd, workspace);
        assert.notEqual(cwd, home);
        await writeFile(join(cwd, "apm.yml"), "preview writes stay temporary");
        return "Dry run completed: would install 1 APM dependency";
      }
      const destination = args.includes("--global") ? home : cwd;
      await mkdir(join(destination, ".agents/skills/example"), {
        recursive: true,
      });
      await writeFile(
        join(destination, ".agents/skills/example/SKILL.md"),
        "installed",
      );
      return "Installed 1 APM dependency";
    },
  });
  return {
    root,
    home,
    workspace,
    source,
    installer,
    operations,
    setWorkspace: (v: string | null) => (current = v),
    changeExecutableSelection: () => revision++,
    resolveExecutableTo: (path: string) => { selectedExecutable = path; },
    changeSelectionDuringVersion: () => { changeOnVersion = true; },
    changeSelectionDuringConfirmation: () => { changeOnConfirm = true; },
    decline: () => (confirmed = false),
    count: () => confirmations,
  };
}
test("APM children receive only stage-appropriate credentials", {
  skip: process.platform === "win32",
}, async (t) => {
  const { root, home, workspace, source } = await fixture(t);
  const executable = join(root, "apm");
  await writeFile(executable, `#!/bin/sh
set -eu
[ "$HOME" = "\${0%/*}/home" ] || exit 1
[ -z "\${ORKWORKS_API_TOKEN+x}\${OPENAI_API_KEY+x}\${UNRELATED_SECRET+x}" ] || exit 2
case "$1:\${2-}" in
  --version:*) stage=version; echo 'CLI version 0.35.0' ;;
  install:--help) stage=help; printf '  --target TEXT\\n  --only [apm|mcp]\\n  --dry-run\\n  --global\\n  --trust-bin / --no-trust-bin\\n' ;;
  install:*) case " $* " in
    *" --dry-run "*) stage=preview ;;
    *) stage=install ;;
  esac ;;
  *) exit 3 ;;
esac
case "$stage" in
  version|help) [ -z "\${GH_TOKEN+x}" ] || exit 4 ;;
  preview|install) [ "$GH_TOKEN" = "git auth" ] || exit 5 ;;
esac
echo "$stage" >> "$HOME/stages"
`);
  await chmod(executable, 0o700);
  const installer = new SkillInstaller({
    home,
    workspace: () => workspace,
    executable: async () => executable,
    confirm: async () => true,
    env: {
      ...installEnv, HOME: home, ORKWORKS_API_TOKEN: "synthetic",
      OPENAI_API_KEY: "synthetic", UNRELATED_SECRET: "",
    },
  });
  const preview = await installer.preview({ scope: "workspace", source, target: "codex" });
  assert.equal(preview.available, true);
  assert.equal((await installer.install(preview.id)).ok, true);
  assert.equal(await readFile(join(home, "stages"), "utf8"), "version\nhelp\npreview\ninstall\n");
});

test("previews in private storage and only installs the confirmed workspace destination", async (t) => {
  const f = await fixture(t);
  const preview = await f.installer.preview({
    scope: "workspace",
    source: f.source,
    target: "codex",
  });
  assert.equal(preview.available, true);
  await assert.rejects(readFile(join(f.workspace, "apm.yml")));
  assert.equal((await f.installer.install(preview.id)).ok, true);
  assert.equal(
    await readFile(
      join(f.workspace, ".agents/skills/example/SKILL.md"),
      "utf8",
    ),
    "installed",
  );
  assert.equal(f.count(), 1);
  assert.deepEqual(f.operations.map(op => op.env), [probeEnv, probeEnv, installEnv, installEnv]);
  assert.equal((await f.installer.install(preview.id)).ok, false);
});
test("personal install uses explicit global scope even after workspace navigation", async (t) => {
  const f = await fixture(t);
  const preview = await f.installer.preview({
    scope: "personal",
    source: f.source,
    target: "codex",
  });
  f.setWorkspace(null);
  assert.equal((await f.installer.install(preview.id)).ok, true);
  assert.equal(
    await readFile(join(f.home, ".agents/skills/example/SKILL.md"), "utf8"),
    "installed",
  );
  assert.ok(f.operations.at(-1)?.args.includes("--global"));
  assert.deepEqual(f.operations.map(op => op.env), [probeEnv, probeEnv, installEnv, installEnv]);
});
test("source drift and workspace switches invalidate reviewed additions", async (t) => {
  const f = await fixture(t);
  const preview = await f.installer.preview({
    scope: "workspace",
    source: f.source,
    target: "codex",
  });
  await writeFile(join(f.source, "SKILL.md"), "changed");
  assert.equal((await f.installer.install(preview.id)).ok, false);
  const fresh = await fixture(t);
  const review = await fresh.installer.preview({
    scope: "workspace",
    source: fresh.source,
    target: "codex",
  });
  fresh.setWorkspace(null);
  assert.equal((await fresh.installer.install(review.id)).ok, false);
  assert.equal(fresh.count(), 0);
});
test("declining confirmation cannot deploy files", async (t) => {
  const f = await fixture(t);
  const preview = await f.installer.preview({
    scope: "workspace",
    source: f.source,
    target: "codex",
  });
  f.decline();
  assert.equal((await f.installer.install(preview.id)).ok, false);
  assert.deepEqual(f.operations.map(op => op.env), [probeEnv, probeEnv, installEnv]);
  await assert.rejects(
    readFile(join(f.workspace, ".agents/skills/example/SKILL.md")),
  );
});
test("mixed packages, unrelated existing manifests and unresolved remotes stay unavailable", async (t) => {
  const f = await fixture(t);
  await writeFile(
    join(f.source, "apm.yml"),
    "lifecycle: {post-install: [bad]}",
  );
  assert.equal(
    (
      await f.installer.preview({
        scope: "workspace",
        source: f.source,
        target: "codex",
      })
    ).available,
    false,
  );
  await rm(join(f.source, "apm.yml"));
  await writeFile(
    join(f.workspace, "apm.yml"),
    "name: repo\ntargets: [claude]\ndependencies: {apm: [owner/unrelated]}\n",
  );
  assert.equal(
    (
      await f.installer.preview({
        scope: "workspace",
        source: f.source,
        target: "codex",
      })
    ).available,
    false,
  );
  const remote = await f.installer.preview({
    scope: "personal",
    source: "owner/repo#main",
    target: "codex",
  });
  assert.equal(remote.available, false);
  assert.match(remote.reason || "", /remote|local|resolution/i);
});
test("rejects options and credential-bearing sources", async (t) => {
  const f = await fixture(t);
  for (const source of [
    "--force",
    "https://secret@github.com/org/repo",
    "x; touch /tmp/bad",
  ])
    await assert.rejects(
      f.installer.preview({ scope: "workspace", source, target: "codex" }),
    );
});

test("APM operations preserve scoped authentication and exclude unrelated settings", () => {
  const allowed = {
    ...installEnv,
    HOME: "/profile", LANG: "C", TMPDIR: "/tmp",
    APM_HOME: "/profile/custom", APM_STRICT_HOST_CREDENTIALS: "1",
    GITHUB_HOST: "git.example", GITHUB_TOKEN: "github",
    GITHUB_APM_PAT: "default", GITHUB_APM_PAT_TEAM_1: "scoped",
    ADO_APM_PAT: "ado", APM_ADO_HOSTS: "ado.example",
    GITLAB_APM_PAT: "gitlab", APM_GITLAB_HOSTS: "gitlab.example",
    SSH_AUTH_SOCK: "/agent", GIT_TERMINAL_PROMPT: "0",
    GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: "/dev/null",
    HTTPS_PROXY: "https://proxy.example", no_proxy: "localhost",
    APM_EXTRA_CA_BUNDLE: "/certs", SSL_CERT_FILE: "/cert",
  };
  const excluded = [
    "ORKWORKS_REPORT_TOKEN", "ORKWORKS_API_TOKEN", "OrkWorks_API_TOKEN",
    "APM_POLICY_DISABLE", "APM_NO_SCRIPTS", "APM_ALLOW_PROTOCOL_FALLBACK",
    "APM_LEGACY_SKILL_PATHS", "APM_OTHER_SECRET", "AWS_SECRET_ACCESS_KEY",
    "OPENAI_API_KEY", "NODE_OPTIONS", "PYTHONPATH", "GIT_SSH_COMMAND",
    "GIT_CONFIG_COUNT", "GITHUB_TOKEN_EXTRA", "GITHUB_APM_PAT_", "OTHER_SECRET",
  ];
  const input = Object.freeze({
    ...allowed, ...Object.fromEntries(excluded.map(key => [key, "synthetic"])),
  });
  assert.deepEqual(skillProcessEnvironment(input), allowed);
});

test("a symlinked personal metadata root cannot redirect APM writes", async (t) => {
  const f = await fixture(t);
  await mkdir(join(f.root, "external"));
  await symlink(join(f.root, "external"), join(f.home, ".apm"), "dir");
  const preview = await f.installer.preview({
    scope: "personal",
    source: f.source,
    target: "codex",
  });
  assert.equal(preview.available, false);
  assert.match(preview.reason || "", /symbolic/i);
});
test("manifest drift after preview cannot reach deployment", async (t) => {
  const f = await fixture(t);
  const review = await f.installer.preview({
    scope: "workspace",
    source: f.source,
    target: "codex",
  });
  await writeFile(
    join(f.workspace, "apm.yml"),
    "name: repo\nincludes: ../outside\n",
  );
  assert.equal((await f.installer.install(review.id)).ok, false);
  await assert.rejects(
    readFile(join(f.workspace, ".agents/skills/example/SKILL.md")),
  );
});

test("binary asset changes invalidate a reviewed source byte-for-byte", async (t) => {
  const f = await fixture(t);
  await mkdir(join(f.source, "assets"));
  await writeFile(join(f.source, "assets/blob"), Buffer.from([0xff]));
  const preview = await f.installer.preview({
    scope: "workspace",
    source: f.source,
    target: "codex",
  });
  assert.equal(preview.available, true);
  await writeFile(join(f.source, "assets/blob"), Buffer.from([0xfe]));
  assert.equal((await f.installer.install(preview.id)).ok, false);
});
test("custom includes cannot expand the reviewed install scope", async (t) => {
  const f = await fixture(t);
  await writeFile(
    join(f.workspace, "apm.yml"),
    "name: repo\nincludes: ../outside\n",
  );
  assert.equal(
    (
      await f.installer.preview({
        scope: "workspace",
        source: f.source,
        target: "codex",
      })
    ).available,
    false,
  );
});

test("changing APM selection invalidates an existing installation review", async t => {
  const f = await fixture(t);
  const review = await f.installer.preview({ scope: "personal", source: f.source, target: "codex" });
  assert.equal(review.available, true);
  f.changeExecutableSelection();
  assert.equal((await f.installer.install(review.id)).ok, false);
  assert.equal(f.count(), 0);
  await assert.rejects(readFile(join(f.home, ".agents/skills/example/SKILL.md")));
});

test("changing APM selection during native confirmation prevents deployment", async t => {
  const f = await fixture(t);
  const review = await f.installer.preview({ scope: "personal", source: f.source, target: "codex" });
  assert.equal(review.available, true);
  f.changeSelectionDuringConfirmation();
  assert.equal((await f.installer.install(review.id)).ok, false);
  assert.equal(f.count(), 1);
  assert.equal(f.operations.filter(op => op.args[0] === "install" && !op.args.includes("--dry-run") && !op.args.includes("--help")).length, 0);
  await assert.rejects(readFile(join(f.home, ".agents/skills/example/SKILL.md")));
});

test("a selection change during the version probe cannot produce a stale preview", async t => {
  const f = await fixture(t);
  f.changeSelectionDuringVersion();
  const review = await f.installer.preview({ scope: "personal", source: f.source, target: "codex" });
  assert.equal(review.available, false);
  assert.equal(review.id, null);
});

test("a changed executable resolution invalidates the review even with unchanged settings", async t => {
  const f = await fixture(t);
  const review = await f.installer.preview({ scope: "personal", source: f.source, target: "codex" });
  assert.equal(review.available, true);
  const replacement = join(f.root, "replacement-apm");
  await writeFile(replacement, "replacement executable");
  f.resolveExecutableTo(replacement);
  assert.equal((await f.installer.install(review.id)).ok, false);
  assert.equal(f.count(), 0);
  await assert.rejects(readFile(join(f.home, ".agents/skills/example/SKILL.md")));
});

test("missing install capabilities block preview before dry-run or confirmation", async t => {
  const f = await fixture(t, "  --target TEXT\n  --only [apm|mcp]\n  --dry-run\n  --global\n");
  const preview = await f.installer.preview({ scope: "workspace", source: f.source, target: "codex" });
  assert.equal(preview.available, false);
  assert.match(preview.reason || "", /--no-trust-bin/);
  assert.equal(f.operations.some(op => op.args.includes("--dry-run")), false);
  assert.equal(f.count(), 0);
});
