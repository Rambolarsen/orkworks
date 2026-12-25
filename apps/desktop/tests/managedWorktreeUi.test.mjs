import { fileURLToPath } from "node:url";
import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { build } from "esbuild";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createSession, getWorkspaceGitBranches, sessionAction } from "../src/api.ts";
import { createWorkspaceSessionController } from "../src/workspaceSessionController.ts";

const require = createRequire(import.meta.url);

async function loadComponent(relativePath) {
  const compiled = await build({
    entryPoints: [fileURLToPath(new URL(relativePath, import.meta.url))],
    bundle: true,
    write: false,
    platform: "node",
    format: "cjs",
    packages: "external",
  });
  const mod = { exports: {} };
  new Function("require", "module", "exports", compiled.outputFiles[0].text)(require, mod, mod.exports);
  return mod.exports;
}

const sessionListMod = await loadComponent("../src/components/SessionListPanel.tsx");
const sessionDetailMod = await loadComponent("../src/components/SessionDetailPanel.tsx");

function makeSession(overrides = {}) {
  return {
    id: "sess-1",
    label: "Worktree task",
    status: "ended",
    lifecycle: "dead",
    sessionState: "archived",
    sessionActionToken: "tok-1",
    memoryState: "remembered",
    resumeStrategy: "exact",
    cwd: "/tmp/orkworks/worktrees/ws/sess-1",
    repoRoot: "/tmp/orkworks/worktrees/ws/sess-1",
    branch: "orkworks/worktree-task-a1b2c3",
    isWorktree: true,
    created_at: "2026-11-28T10:00:00Z",
    ...overrides,
  };
}

test("SessionListPanel renders managed worktree cleanup badges and memo detects cleanupStatus changes", () => {
  const renderList = (managedWorktree) => renderToStaticMarkup(createElement(sessionListMod.default, {
    workspace: { path: "/tmp/repo", workspaceIdentity: "/tmp/repo" },
    sessions: [makeSession({ sessionState: "closed", managedWorktree })],
    activeSessionId: null,
    unreadIds: new Set(),
    acknowledgedIds: new Set(),
    harnesses: [],
    onSelectSession() {},
    onActivateSession() {},
    onOpenWorkspace() {},
  }));

  const dirtyHtml = renderList({
    root: "/tmp/wt/sess-1",
    branch: "orkworks/task-123456",
    baseRef: "main",
    cleanupStatus: "retained_dirty",
    cleanupNote: "Uncommitted edits kept on disk.",
  });
  assert.match(dirtyHtml, /data-managed-worktree-badge="retained_dirty"/);
  assert.match(dirtyHtml, /Dirty worktree/);

  const failedHtml = renderList({
    root: "/tmp/wt/sess-1",
    branch: "orkworks/task-123456",
    baseRef: "main",
    cleanupStatus: "removal_failed",
    cleanupNote: "Directory locked.",
  });
  assert.match(failedHtml, /data-managed-worktree-badge="removal_failed"/);
  assert.match(failedHtml, /Worktree cleanup failed/);

  const baseProps = {
    session: makeSession({
      managedWorktree: {
        root: "/tmp/wt/sess-1",
        branch: "orkworks/task-123456",
        baseRef: "main",
        cleanupStatus: "active",
      },
    }),
    selected: false,
    isUnread: false,
    acknowledged: false,
    pendingAction: undefined,
    resuming: false,
    menuOpen: false,
    harnesses: [],
    activityTime: "1m",
    archiveCountdown: null,
    itemRefs: new Map(),
    onSelect() {},
    onOpenMenu() {},
  };
  assert.equal(
    sessionListMod.areSessionListRowPropsEqual(baseProps, {
      ...baseProps,
      session: {
        ...baseProps.session,
        managedWorktree: { ...baseProps.session.managedWorktree, cleanupStatus: "retained_dirty" },
      },
    }),
    false,
    "Row memo comparator must re-render when managedWorktree.cleanupStatus changes",
  );
});

test("SessionDetailPanel renders dirty recovery controls, degraded hook note, and post-removal guard", () => {
  const renderDetail = (session) => renderToStaticMarkup(createElement(sessionDetailMod.default, {
    sessions: [session],
    visibleSessionId: session.id,
    harnesses: [],
    onResumeSession() {},
    onApplyDebugAttention() {},
    onOpenSettings() {},
    onReviewChanges() {},
    onSessionAction: async () => {},
    onRemoveManagedWorktree: async () => {},
    workspaceIdentity: "/tmp/repo",
    showDebugMetadata: false,
  }));

  const dirtyHtml = renderDetail(makeSession({
    sessionState: "archived",
    managedWorktree: {
      root: "/tmp/wt/sess-1",
      branch: "orkworks/worktree-task-a1b2c3",
      baseRef: "main",
      cleanupStatus: "retained_dirty",
      cleanupNote: "Kept on disk because uncommitted changes remain.",
      hookNote: "Shared hook file is tracked in Git; running with Peon fallback.",
    },
  }));
  assert.match(dirtyHtml, /data-managed-worktree-banner="retained_dirty"/);
  assert.match(dirtyHtml, /Dirty worktree/);
  assert.match(dirtyHtml, /data-managed-worktree-vscode/);
  assert.match(dirtyHtml, /Open in VS Code/);
  assert.match(dirtyHtml, /data-managed-worktree-changes/);
  assert.match(dirtyHtml, /data-managed-worktree-restore/);
  assert.match(dirtyHtml, /Restore to Closed/);
  assert.match(dirtyHtml, /data-managed-worktree-remove/);
  assert.match(dirtyHtml, /Remove worktree/);
  assert.match(dirtyHtml, /data-managed-worktree-hook-note/);
  assert.match(dirtyHtml, /Peon fallback/);

  const removedHtml = renderDetail(makeSession({
    sessionState: "archived", changedFiles: 7, lineChanges: { additions: 12, deletions: 3 }, dirty: true,
    managedWorktree: {
      root: "/tmp/wt/sess-1",
      branch: "orkworks/worktree-task-a1b2c3",
      baseRef: "main",
      cleanupStatus: "removed",
    },
  }));
  assert.match(removedHtml, /data-managed-worktree-banner="removed"/);
  assert.match(removedHtml, /Managed worktree removed/);
  assert.match(removedHtml, /orkworks\/worktree-task-a1b2c3/);
  assert.match(removedHtml, /data-review-changes[^>]*disabled/);
  assert.match(removedHtml, /Worktree removed; no live Git totals/);
  assert.doesNotMatch(removedHtml, /Worktree changes: 7|class="git-state"/);
});

test("api client routes worktreeMode='new' through desktop IPC, parses branch list, and reads preservedWorktreePath on Delete", async () => {
  const originalFetch = globalThis.fetch;
  const originalWindow = globalThis.window;
  let desktopCreateCalls = [];
  globalThis.window = {
    orkworks: {
      createManagedWorktreeSession: async (baseUrl, opts) => {
        desktopCreateCalls.push({ baseUrl, opts });
        return makeSession({ id: "created-wt" });
      },
    },
  };
  try {
    const created = await createSession("http://127.0.0.1:9999", {
      harnessId: "codex",
      worktreeMode: "new",
      baseRef: "main",
      expectedWorkspacePath: "/tmp/repo",
    });
    assert.equal(created.id, "created-wt");
    assert.equal(desktopCreateCalls.length, 1);
    assert.equal(desktopCreateCalls[0].opts.worktreeMode, "new");

    globalThis.fetch = async (url) => {
      if (String(url).endsWith("/workspace/git/branches")) {
        return new Response(JSON.stringify({
          eligible: true,
          defaultRef: "origin/main",
          defaultFullRef: "refs/remotes/origin/main",
          refs: [
            { name: "main", fullRef: "refs/heads/main", kind: "local" },
            { name: "origin/main", fullRef: "refs/remotes/origin/main", kind: "remote" },
          ],
        }), { status: 200 });
      }
      if (String(url).endsWith("/sessions/s-dirty/state")) {
        return new Response(JSON.stringify({
          preservedWorktreePath: "/tmp/wt/s-dirty",
          reason: "Uncommitted changes remain in the managed worktree.",
        }), { status: 200 });
      }
      return new Response("", { status: 200 });
    };

    const branches = await getWorkspaceGitBranches("http://127.0.0.1:9999");
    assert.equal(branches.eligible, true);
    assert.equal(branches.defaultRef, "origin/main");
    assert.equal(branches.defaultFullRef, "refs/remotes/origin/main");
    assert.equal(branches.refs.length, 2);
    assert.equal(branches.refs[1].fullRef, "refs/remotes/origin/main");

    const dirtyNotice = await sessionAction("http://127.0.0.1:9999", "s-dirty", "delete", "tok");
    assert.deepEqual(dirtyNotice, {
      preservedWorktreePath: "/tmp/wt/s-dirty",
      reason: "Uncommitted changes remain in the managed worktree.",
    });

    const cleanNotice = await sessionAction("http://127.0.0.1:9999", "s-clean", "delete", "tok");
    assert.equal(cleanNotice, undefined);
  } finally {
    globalThis.fetch = originalFetch;
    globalThis.window = originalWindow;
  }
});

test("workspaceSessionController rethrows worktree creation errors, returns delete notices, and refreshes after removeManagedWorktree", async () => {
  let listCalls = 0;
  let removedArgs = [];
  const controller = createWorkspaceSessionController({
    deps: {
      getBackendUrl: async () => "http://127.0.0.1:9999",
      listSessions: async () => {
        listCalls += 1;
        return [];
      },
      createSession: async () => {
        throw new Error("Base branch not found.");
      },
      sessionAction: async () => ({
        preservedWorktreePath: "/tmp/wt/s-1",
        reason: "Dirty worktree kept.",
      }),
      removeManagedWorktree: async (workspaceIdentity, id, token) => {
        removedArgs.push({ workspaceIdentity, id, token });
        return {
          managedWorktree: {
            root: "/tmp/wt/s-2",
            branch: "orkworks/s-2",
            baseRef: "main",
            cleanupStatus: "retained_dirty",
            cleanupNote: "Still dirty.",
          },
        };
      },
    },
  });

  await controller.adoptRestoredWorkspace({
    path: "/tmp/repo",
    workspaceIdentity: "/tmp/repo",
    repo_root: "/tmp/repo",
    branch: "main",
    dirty: false,
    activeHarnessIds: ["codex"],
    activeHarnessRevision: 1,
    sessionReadProtocol: 1,
  });

  await assert.rejects(
    () => controller.createSession({
      harnessId: "codex",
      worktreeMode: "new",
      baseRef: "missing",
      expectedWorkspacePath: "/tmp/repo",
    }),
    /Base branch not found\./,
  );

  const notice = await controller.sessionAction("s-1", "delete", "tok-1");
  assert.deepEqual(notice, {
    preservedWorktreePath: "/tmp/wt/s-1",
    reason: "Dirty worktree kept.",
  });

  const beforeRemoveListCalls = listCalls;
  const removeResult = await controller.removeManagedWorktree("s-2", "tok-2");
  assert.deepEqual(removedArgs, [{ workspaceIdentity: "/tmp/repo", id: "s-2", token: "tok-2" }]);
  assert.equal(removeResult?.managedWorktree?.cleanupStatus, "retained_dirty");
  assert.ok(listCalls > beforeRemoveListCalls, "removeManagedWorktree must refresh sessions");
  controller.dispose();
});
