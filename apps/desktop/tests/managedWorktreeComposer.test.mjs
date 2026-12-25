import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { progress, runComposerSubprocess, trackComposerExit } from "./fixtures/composerSubprocess.mjs";

const longBranchName = "origin/feature/prepare-a-separate-worktree-for-session-navigation-and-workspace-setup-improvements";
const longBranchRef = `refs/remotes/${longBranchName}`;

if (process.versions.electron) {
  progress("importing Electron");
  const { app, BrowserWindow } = await import("electron");
  trackComposerExit(app);
  app.disableHardwareAcceleration();
  app.setPath("userData", `${process.env.ORKWORKS_WT_UI_DIR}/profile`);
  progress("waiting for app ready");
  app.whenReady().then(async () => {
    progress("creating window");
    const win = new BrowserWindow({
      show: false, width: 1200, height: 860,
      webPreferences: { partition: "orkworks-composer-test" },
    });
    const evaluate = async (source) => {
      try {
        return await win.webContents.executeJavaScript(source);
      } catch (error) {
        throw new Error(`Renderer evaluation failed: ${source}`, { cause: error });
      }
    };
    const wait = async (source) => {
      const deadline = Date.now() + 6000;
      while (Date.now() < deadline) {
        if (await evaluate(`Boolean(${source})`)) return;
        await new Promise((resolve) => setTimeout(resolve, 20));
      }
      throw new Error(`Timed out: ${source}\n${await evaluate("document.body.innerText")}`);
    };
    const capture = async (name) => {
      const folder = process.env.ORKWORKS_COMPOSER_ARTIFACT_DIR;
      if (!folder) return;
      const { mkdirSync, writeFileSync } = await import("node:fs");
      const { join } = await import("node:path");
      mkdirSync(folder, { recursive: true });
      await evaluate("new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))");
      writeFileSync(join(folder, name + ".png"), (await win.webContents.capturePage()).toPNG());
    };
    try {
      assert.equal(win.webContents.session.isPersistent(), false, "composer fixture must use an in-memory renderer session");
      progress("loading fixture");
      await win.loadFile(`${process.env.ORKWORKS_WT_UI_DIR}/index.html`);
      progress("waiting for renderer");
      const eligibleBranches = await evaluate("fixture.branchResponse");
      progress("evaluate: worktree defaults");
      // 1) Eligible repo: defaults to Current workspace, reveals base branch on New worktree.
      const location = 'document.querySelector("#nsd-location")';
      const staticLocation = '[...document.querySelectorAll(".new-session-introduction span")].find(span=>span.textContent==="working in the current workspace.")';
      const startButton = 'document.querySelector(".new-session-confirm")';
      const branchStatus = 'document.querySelector("#nsd-branch-status")';
      const assertCurrentWorkspaceText = async () => {
        assert.match(await evaluate('document.querySelector(".new-session-introduction").textContent'), /,\s+working in the current workspace\.$/);
        assert.equal(await evaluate(staticLocation + '?.title'), "/tmp/selected-wt-workspace");
        assert.equal(await evaluate('!!' + location), false, "plain text does not present an unavailable choice");
      };
      await wait('typeof fixture.finishBranchResponse === "function"');
      await wait(branchStatus + '?.textContent.includes("Checking which branches are available")');
      assert.equal(await evaluate(branchStatus + '.tagName'), "OUTPUT");
      await assertCurrentWorkspaceText();
      await wait('!' + startButton + '.disabled');
      assert.deepEqual(await evaluate(`(() => {
        const tool = document.querySelector("#nsd-harness");
        return { value: tool.value, label: tool.getAttribute("aria-label"), title: tool.title, disabled: tool.disabled,
          chevron: !!tool.parentElement.querySelector("svg"), padding: getComputedStyle(tool).paddingInlineEnd };
      })()`), {value: "generic-shell", label: "Coding tool", title: "Shell", disabled: true, chevron: false, padding: "10px"});
      await evaluate(startButton + '.click()');
      await wait('fixture.submitted.length === 1');
      assert.equal(await evaluate('fixture.submitted[0].harnessId'), "generic-shell");
      assert.equal(await evaluate('Object.hasOwn(fixture.submitted.pop(), "worktreeMode")'), false);
      await evaluate('fixture.deferBranchResponse = false; fixture.finishBranchResponse(200); fixture.finishBranchResponse = null');
      await wait('document.querySelector("[data-worktree-controls]")');
      assert.equal(await evaluate(branchStatus + '.textContent'), "");
      assert.equal(await evaluate('document.querySelector(".new-session-introduction select[aria-label=Location]")?.value'), "current");
      assert.equal(await evaluate(location + '.title'), "/tmp/selected-wt-workspace");
      assert.equal(await evaluate('document.querySelector(".new-session-workspace-context")?.textContent'), "Workspace: /tmp/selected-wt-workspace");
      assert.equal(await evaluate('!!(' + staticLocation + ')'), false);
      assert.equal(await evaluate('!!document.querySelector("#nsd-base-ref")'), false);
      assert.equal(await evaluate(startButton + '.textContent.trim()'), "Start session");

      progress("evaluate: delete warning");
      // Check the managed worktree Delete warning before resizing, which dismisses the menu.
      await evaluate('document.querySelector("[data-session-id=wt-session] .session-row-more").click()');
      await wait('document.querySelector("[role=menu]")');
      await evaluate('Array.from(document.querySelectorAll("[role=menuitem]")).find(b => b.textContent.startsWith("Delete")).click()');
      await wait("fixture.confirmations.length === 1");
      assert.match(await evaluate("fixture.confirmations[0]"), /\/tmp\/orkworks\/worktrees\/ws\/wt-session/);
      assert.match(await evaluate("fixture.confirmations[0]"), /uncommitted changes.*not be deleted/i);

      await evaluate('document.querySelector(".new-session-composer-card").style.maxWidth = "260px"');
      const locationDisplay = () => evaluate(`(() => {
        const select = document.querySelector("#nsd-location");
        const bounds = select.getBoundingClientRect();
        const sentence = select.closest(".new-session-introduction").getBoundingClientRect();
        const phrase = select.closest("[data-worktree-controls]");
        return {
          fits: bounds.left >= sentence.left && bounds.right <= sentence.right + 1,
          wholePhrase: phrase.getBoundingClientRect().height <= bounds.height + 2,
          overflow: getComputedStyle(select).textOverflow,
          endsWithPeriod: phrase.textContent.endsWith("."),
          option: select.selectedOptions[0].textContent,
        };
      })()`);
      assert.deepEqual(await locationDisplay(), {
        fits: true, wholePhrase: true, overflow: "ellipsis", endsWithPeriod: true, option: "the current workspace",
      });
      await evaluate('fixture.choose("#nsd-location", "new")');
      await wait('document.querySelector("#nsd-base-ref")?.value === "refs/remotes/origin/main"');
      assert.equal(await evaluate('document.querySelector("#nsd-base-ref").disabled'), false);
      assert.equal(await evaluate('!!document.querySelector("#nsd-base-ref + svg")'), true);
      assert.deepEqual(await locationDisplay(), {
        fits: true, wholePhrase: true, overflow: "ellipsis", endsWithPeriod: false, option: "a new worktree",
      });
      await evaluate('document.querySelector(".new-session-composer-card").style.maxWidth = ""');
      assert.equal(await evaluate(location + '.getAttribute("title")'), null);
      assert.equal(await evaluate('document.querySelector(".new-session-workspace-context")?.textContent'), "Base workspace: /tmp/selected-wt-workspace");
      assert.equal(await evaluate(startButton + '.textContent.trim()'), "Start in new worktree");
      assert.deepEqual(await evaluate(`(() => {
        const controls = [...document.querySelectorAll(".new-session-introduction select")];
        const appearance = control => {
          const { fontSize, fontWeight, lineHeight, backgroundColor, borderRadius } = getComputedStyle(control);
          return [fontSize, fontWeight, lineHeight, backgroundColor, borderRadius, control.getBoundingClientRect().height].join("/");
        };
        const workspace = document.querySelector(".new-session-workspace-context");
        return {
          controlCount: controls.length,
          consistent: new Set(controls.map(appearance)).size === 1,
          workspaceSecondary: parseFloat(getComputedStyle(workspace).fontSize) < parseFloat(getComputedStyle(controls[0]).fontSize),
        };
      })()`), { controlCount: 4, consistent: true, workspaceSecondary: true });
      progress("evaluate: worktree appearance");
      // Hidden Electron windows may omit :focus-visible; force only its paint state.
      const debuggerClient = win.webContents.debugger;
      debuggerClient.attach("1.3");
      try {
        await debuggerClient.sendCommand("DOM.enable");
        await debuggerClient.sendCommand("CSS.enable");
        const { root } = await debuggerClient.sendCommand("DOM.getDocument");
        const { nodeId } = await debuggerClient.sendCommand("DOM.querySelector", { nodeId: root.nodeId, selector: "#nsd-base-ref" });
        assert.ok(nodeId);
        await debuggerClient.sendCommand("CSS.forcePseudoState", { nodeId, forcedPseudoClasses: ["focus-visible"] });
        assert.deepEqual(await evaluate(`(() => {
          const select = document.querySelector("#nsd-base-ref");
          const phrase = select.closest(".new-session-joined-phrase");
          const range = document.createRange();
          range.selectNodeContents(phrase.firstChild);
          const prefix = range.getBoundingClientRect();
          range.selectNodeContents(phrase.lastChild);
          const suffix = range.getBoundingClientRect();
          const bounds = select.getBoundingClientRect();
          const style = getComputedStyle(select);
          const ring = parseFloat(style.outlineWidth) + parseFloat(style.outlineOffset);
          return {
            visibleFocus: style.outlineStyle === "solid" && ring > 0,
            clearsPrefix: bounds.left - prefix.right >= ring,
            clearsSuffix: suffix.left - bounds.right >= ring,
          };
        })()`), { visibleFocus: true, clearsPrefix: true, clearsSuffix: true });
        await capture("managed-worktree-default-branch");
        await debuggerClient.sendCommand("CSS.forcePseudoState", { nodeId, forcedPseudoClasses: [] });
      } finally {
        debuggerClient.detach();
      }
      await evaluate('fixture.choose("#nsd-location", "current")');
      await wait(startButton + '.textContent.trim() === "Start session"');
      assert.equal(await evaluate(location + '.title'), "/tmp/selected-wt-workspace");
      await evaluate('fixture.choose("#nsd-location", "new")');
      await wait(startButton + '.textContent.trim() === "Start in new worktree"');
      assert.equal(await evaluate('document.querySelector(".new-session-introduction #nsd-base-ref")?.getBoundingClientRect().height'), await evaluate('document.querySelector("#nsd-location").getBoundingClientRect().height'));
      assert.equal(await evaluate(`document.querySelector("#nsd-location").dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }))`), true, "Enter stays with the native selector");
      assert.equal(await evaluate("fixture.submitted.length"), 0);
      assert.deepEqual(
        await evaluate('Array.from(document.querySelector("#nsd-base-ref").options, o => o.value)'),
        ["refs/heads/main", "refs/heads/origin/main", "refs/remotes/origin/main", longBranchRef],
      );
      win.setContentSize(360, 860);
      await wait("innerWidth === 360");
      await evaluate(`fixture.choose("#nsd-base-ref", ${JSON.stringify(longBranchRef)})`);
      await wait(`document.querySelector("#nsd-base-ref").value === ${JSON.stringify(longBranchRef)}`);
      const branchDisplay = await evaluate(`(() => {
        const select = document.querySelector("#nsd-base-ref");
        const bounds = select.getBoundingClientRect();
        const sentence = select.closest(".new-session-introduction").getBoundingClientRect();
        const phrase = select.closest(".new-session-phrase");
        return {
          fits: bounds.left >= sentence.left && bounds.right <= sentence.right + 1,
          wholePhrase: phrase.textContent.startsWith("from") && phrase.textContent.endsWith(".")
            && phrase.getBoundingClientRect().height <= bounds.height + 2,
          overflow: getComputedStyle(select).textOverflow,
          label: select.title,
        };
      })()`);
      assert.deepEqual(branchDisplay, { fits: true, wholePhrase: true, overflow: "ellipsis", label: `${longBranchName} (remote)` });
      assert.equal(await evaluate(`(() => {
        const card = document.querySelector(".new-session-composer-card");
        const body = document.querySelector(".new-session-body").getBoundingClientRect();
        const start = document.querySelector(".new-session-confirm").getBoundingClientRect();
        return card.scrollWidth <= card.clientWidth+1 && start.left>=body.left && start.right<=body.right+1;
      })()`), true, "long worktree branch and start action fit the narrow composer");
      await capture("managed-worktree-narrow");
      win.setContentSize(1200, 860);
      await wait("innerWidth === 1200");
      await capture("managed-worktree-wide");
      await evaluate('fixture.choose("#nsd-base-ref", "refs/heads/origin/main")');
      await evaluate('fixture.setPrompt("Investigate bug in isolated worktree")');

      progress("evaluate: launch failure and retry");
      // 2) Failed launch keeps the draft and returns focus unless the user moved it.
      const prompt = 'document.querySelector("#nsd-prompt")';
      const cancelButton = 'document.querySelector(".new-session-cancel")';
      const clickStart = `${startButton}.focus(); ${startButton}.click()`;
      const enterFromPrompt = `${prompt}.focus(); ${prompt}.dispatchEvent(new KeyboardEvent("keydown", {
        key: "Enter", bubbles: true, cancelable: true,
      }))`;
      await evaluate('fixture.fail = true; fixture.deferStart = true');
      for (const [launch, expectedFocus] of [
        [clickStart, startButton],
        [enterFromPrompt, prompt],
        [enterFromPrompt, cancelButton],
      ]) {
        await evaluate('fixture.finishStart = null; ' + launch);
        await wait('typeof fixture.finishStart === "function" && ' + startButton + '.disabled');
        await wait('document.activeElement === document.body');
        if (expectedFocus === cancelButton) await evaluate(cancelButton + '.focus()');
        await evaluate('fixture.finishStart()');
        await wait('document.querySelector("[role=alert]")?.textContent.includes("worktree creation failed") && !' + startButton + '.disabled');
        assert.equal(await evaluate(expectedFocus + ' === document.activeElement'), true, `failed launch focus: ${expectedFocus}`);
      }
      await evaluate('fixture.deferStart = false');
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), "Investigate bug in isolated worktree");
      assert.equal(await evaluate('document.querySelector("#nsd-location").value'), "new");

      // Retry succeeds with worktreeMode="new" and unambiguous fullRef baseRef.
      await evaluate('fixture.fail = false; document.querySelector(".new-session-confirm").click()');
      await wait("fixture.submitted.length === 1");
      assert.equal(await evaluate("fixture.submitted[0].worktreeMode"), "new");
      assert.equal(await evaluate("fixture.submitted[0].baseRef"), "refs/heads/origin/main");
      assert.equal(await evaluate("fixture.submitted[0].expectedWorkspacePath"), "/tmp/wt-workspace");
      assert.equal(await evaluate("fixture.submitted[0].initialPrompt"), "Investigate bug in isolated worktree");

      progress("evaluate: reset and repository eligibility");
      // 3) Reopening composer resets to Current workspace (non-sticky!).
      await evaluate("fixture.reopen()");
      await wait('document.querySelector("[data-worktree-controls]")');
      assert.equal(await evaluate('document.querySelector(".new-session-introduction select[aria-label=Location]")?.value'), "current");
      assert.equal(await evaluate('!!document.querySelector("#nsd-base-ref")'), false);

      // 4) Unborn repo shows hint and hides toggle.
      await evaluate('fixture.setBranchResponse({ eligible: false, reason: "unborn", defaultRef: null, refs: [] }); fixture.reopen()');
      await wait('document.querySelector("[data-worktree-ineligible=unborn]")');
      assert.equal(await evaluate('!!document.querySelector("[data-worktree-controls]")'), false);
      await assertCurrentWorkspaceText();
      assert.equal(await evaluate(startButton + '.textContent.trim()'), "Start session");

      // 5) Non-Git and bare repos hide worktree controls completely.
      for (const reason of ["non_git", "bare"]) {
        await evaluate(`fixture.setBranchResponse({ eligible: false, reason: ${JSON.stringify(reason)}, defaultRef: null, refs: [] }); fixture.reopen()`);
        await wait('document.querySelector(".new-session-composer")');
        await new Promise((resolve) => setTimeout(resolve, 100));
        assert.equal(await evaluate('!!document.querySelector("[data-worktree-controls]")'), false, `${reason} hides controls`);
        assert.equal(await evaluate('!!document.querySelector("[data-worktree-ineligible]")'), false, `${reason} hides hint`);
        await assertCurrentWorkspaceText();
      }

      progress("evaluate: branch lookup and draft preservation");
      // 6) A failed branch lookup explains the missing worktree choice and preserves the draft.
      await evaluate('fixture.deferBranchResponse = true; fixture.reopen()');
      await wait('typeof fixture.finishBranchResponse === "function"');
      await evaluate('fixture.setPrompt("Investigate from the current workspace"); fixture.finishBranchResponse(503)');
      const branchNotice = 'document.querySelector("output.new-session-worktree-hint")';
      await wait(branchNotice);
      assert.equal(await evaluate(branchStatus + '.textContent'), "");
      assert.match(await evaluate(branchNotice + '.textContent'), /couldn.t check which branches are available/i);
      assert.match(await evaluate(branchNotice + '.textContent'), /start in the current workspace/i);
      assert.equal(await evaluate('!!document.querySelector("[data-worktree-controls]")'), false);
      await assertCurrentWorkspaceText();
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), "Investigate from the current workspace");
      const retryBranches = 'document.querySelector(".new-session-worktree-retry")';
      assert.equal(await evaluate(retryBranches + '?.textContent.trim()'), "Retry branch lookup");
      const branchReads = await evaluate('fixture.branchReads');
      await evaluate('fixture.finishBranchResponse = null; ' + retryBranches + '.focus(); ' + retryBranches + '.click()');
      await wait('typeof fixture.finishBranchResponse === "function"');
      assert.equal(await evaluate(retryBranches + ' === document.activeElement'), true);
      await assertCurrentWorkspaceText();
      assert.equal(await evaluate(retryBranches + '.getAttribute("aria-disabled")'), "true");
      await evaluate(retryBranches + '.click()');
      assert.equal(await evaluate('fixture.branchReads'), branchReads + 1, "repeat clicks do not start another lookup");
      await evaluate('document.querySelector(".new-session-confirm").click()');
      await wait('fixture.submitted.length === 2');
      assert.equal(await evaluate('fixture.submitted[1].initialPrompt'), "Investigate from the current workspace");
      assert.equal(await evaluate('Object.hasOwn(fixture.submitted[1], "worktreeMode")'), false);

      await evaluate(`fixture.setBranchResponse(${JSON.stringify(eligibleBranches)}); fixture.finishBranchResponse(200)`);
      await wait(location);
      assert.equal(await evaluate(location + '.value'), "current", "retry keeps the current workspace selected");
      assert.equal(await evaluate(location + ' === document.activeElement'), true);
      assert.equal(await evaluate('!!' + retryBranches), false);
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), "Investigate from the current workspace");

      progress("evaluate: focus and base branch selection");
      // 7) A lookup finishing during Start moves focus to an enabled control.
      await evaluate('fixture.finishBranchResponse = null; fixture.reopen()');
      await wait('typeof fixture.finishBranchResponse === "function"');
      await evaluate('fixture.finishBranchResponse(503)');
      await wait(retryBranches);
      await evaluate('fixture.finishBranchResponse = null; ' + retryBranches + '.focus(); ' + retryBranches + '.click()');
      await wait('typeof fixture.finishBranchResponse === "function"');
      await evaluate('fixture.finishStart = null; fixture.deferStart = true; document.querySelector(".new-session-confirm").click()');
      await wait('typeof fixture.finishStart === "function"');
      await evaluate('fixture.finishBranchResponse(200)');
      await wait(location + '?.disabled');
      assert.equal(await evaluate('document.activeElement.matches(".new-session-cancel")'), true);
      await evaluate('fixture.finishStart()');
      await wait('fixture.submitted.length === 3');

      // 8) With only one available base ref, keep its exact value visible without a false menu affordance.
      await evaluate(`fixture.deferBranchResponse = false; fixture.deferStart = false;
        fixture.setBranchResponse({ eligible: true, reason: null, defaultRef: "main", defaultFullRef: "refs/heads/main",
          refs: [{ name: "main", fullRef: "refs/heads/main", kind: "local" }] }); fixture.reopen()`);
      await wait(location);
      await evaluate('fixture.choose("#nsd-location", "new")');
      await wait('document.querySelector("#nsd-base-ref")?.value === "refs/heads/main"');
      assert.deepEqual(await evaluate(`(() => {
        const branch = document.querySelector("#nsd-base-ref");
        return { value: branch.value, title: branch.title, label: branch.getAttribute("aria-label"),
          disabled: branch.disabled, chevron: !!branch.parentElement.querySelector("svg"),
          padding: getComputedStyle(branch).paddingInlineEnd };
      })()`), {value: "refs/heads/main", title: "main", label: "Base branch", disabled: true, chevron: false, padding: "10px"});
      assert.equal(await evaluate('document.querySelector("#nsd-base-ref").getBoundingClientRect().height'),
        await evaluate(location + '.getBoundingClientRect().height'));
      assert.equal(await evaluate(startButton + '.textContent.trim()'), "Start in new worktree");
      await evaluate(startButton + '.click()');
      await wait('fixture.submitted.length === 4');
      assert.equal(await evaluate('fixture.submitted[3].worktreeMode'), "new");
      assert.equal(await evaluate('fixture.submitted[3].baseRef'), "refs/heads/main");

      assert.deepEqual(await evaluate("fixture.errors"), []);
    } catch (error) {
      console.error(error);
      progress("exiting app: 1");
      app.exit(1);
      return;
    }
    progress("composer assertions passed");
    progress("exiting app: 0");
    app.exit(0);
  }).catch((error) => {
    console.error(error);
    progress("exiting app: 1");
    app.exit(1);
  });
} else {
  const { default: test } = await import("node:test");
  test("managed worktree composer visibility, non-sticky reset, draft preservation, and delete warning", async () => {
    const { mkdtempSync, readFileSync, writeFileSync, rmSync } = await import("node:fs");
    const { tmpdir } = await import("node:os");
    const { join } = await import("node:path");
    const { createRequire } = await import("node:module");
    const { build } = await import("esbuild");
    const require = createRequire(import.meta.url);
    const directory = mkdtempSync(join(tmpdir(), "orkworks-wt-ui-"));
    try {
      const bundle = await build({
        stdin: {
          resolveDir: fileURLToPath(new URL("../", import.meta.url)),
          loader: "tsx",
          contents: `
            import React, { useState } from 'react';
            import { createRoot } from 'react-dom/client';
            import Composer from './src/components/NewSessionDialog';
            import SessionListPanel from './src/components/SessionListPanel';
            import './src/styles/tokens.css';
            import './src/App.css';

            window.fixture = {
              submitted: [],
              confirmations: [],
              errors: [],
              fail: false,
              deferBranchResponse: true,
              branchReads: 0,
              branchResponse: {
                eligible: true,
                reason: null,
                defaultRef: 'origin/main',
                defaultFullRef: 'refs/remotes/origin/main',
                refs: [
                  { name: 'main', fullRef: 'refs/heads/main', kind: 'local' },
                  { name: 'origin/main', fullRef: 'refs/heads/origin/main', kind: 'local' },
                  { name: 'origin/main', fullRef: 'refs/remotes/origin/main', kind: 'remote' },
                  { name: ${JSON.stringify(longBranchName)}, fullRef: ${JSON.stringify(longBranchRef)}, kind: 'remote' },
                ],
              },
            };
            const fixture = window.fixture;
            window.addEventListener('error', (event) => fixture.errors.push(event.message));
            window.confirm = (message) => { fixture.confirmations.push(message); return false; };
            fixture.setBranchResponse = (next) => { fixture.branchResponse = next; };
            fixture.choose = (selector, value) => {
              const select = document.querySelector(selector);
              select.value = value;
              select.dispatchEvent(new Event('change', { bubbles: true }));
            };
            fixture.setPrompt = (value) => {
              const prompt = document.querySelector('#nsd-prompt');
              Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(prompt, value);
              prompt.dispatchEvent(new Event('input', { bubbles: true }));
            };
            window.orkworks = {
              getBackendUrl: async () => 'http://fixture',
              getProviderModels: async () => ({ models: [] }),
              getHarnessIntegrationStatus: async () => ({ ok: true, status: { toolDetected: true } }),
            };
            window.fetch = async (url) => {
              if (String(url).endsWith('/workspace/git/branches')) {
                fixture.branchReads += 1;
                const status = fixture.deferBranchResponse
                  ? await new Promise((resolve) => { fixture.finishBranchResponse = resolve; })
                  : 200;
                return new Response(JSON.stringify(fixture.branchResponse), { status });
              }
              return new Response(JSON.stringify({ version: 1, supportedHarnesses: ['codex'] }), { status: 200 });
            };

            const sessions = [{
              id: 'wt-session',
              label: 'Isolated session',
              status: 'ended',
              lifecycle: 'dead',
              sessionState: 'closed',
              sessionActionToken: 'tok-wt',
              memoryState: 'remembered',
              resumeStrategy: 'none',
              cwd: '/tmp/orkworks/worktrees/ws/wt-session',
              created_at: '2026-11-28T10:00:00Z',
              managedWorktree: {
                root: '/tmp/orkworks/worktrees/ws/wt-session',
                branch: 'orkworks/isolated-session-123456',
                baseRef: 'main',
                cleanupStatus: 'active',
              },
            }];

            function App() {
              const [generation, setGeneration] = useState(0);
              fixture.reopen = () => setGeneration((n) => n + 1);
              return (
                <div>
                  <Composer
                    key={generation}
                    workspacePath="/tmp/wt-workspace"
                    workspaceDisplayPath="/tmp/selected-wt-workspace"
                    harnesses={[{ id: 'generic-shell', name: 'Shell', retired: false, launch: { kind: 'platform-shell', login: false }, defaultModel: null, resume: null, models: null, peon: null, capacity: null, sessionSignals: null, integration: null, voice: null }]}
                    providerRuntime={null}
                    onCancel={() => {}}
                    onConfirm={async (opts) => {
                      if (fixture.deferStart) await new Promise((resolve) => { fixture.finishStart = resolve; });
                      if (fixture.fail) throw new Error('worktree creation failed');
                      fixture.submitted.push(opts);
                    }}
                  />
                  <SessionListPanel
                    workspace={{ path: '/tmp/wt-workspace', workspaceIdentity: '/tmp/wt-workspace', repo_root: '/tmp/wt-workspace', branch: 'main', dirty: false, activeHarnessIds: [], activeHarnessRevision: 1, sessionReadProtocol: 1 }}
                    sessions={sessions}
                    activeSessionId={null}
                    unreadIds={new Set()}
                    acknowledgedIds={new Set()}
                    harnesses={[]}
                    onSelectSession={() => {}}
                    onSessionAction={async () => {}}
                    onActivateSession={() => {}}
                    onOpenWorkspace={() => {}}
                  />
                </div>
              );
            }
            createRoot(document.getElementById('root')).render(<App />);
          `,
        },
        bundle: true,
        write: false,
        outdir: directory,
        format: "iife",
        platform: "browser",
        define: { "process.env.NODE_ENV": '"development"' },
      });
      const appHtml = readFileSync(new URL("../index.html", import.meta.url), "utf8");
      const cspMeta = appHtml.match(/<meta\s+http-equiv="Content-Security-Policy"[^>]*>/i)?.[0];
      assert.ok(cspMeta, "Application CSP must be present in the browser fixture");
      writeFileSync(join(directory, "fixture.css"), bundle.outputFiles.find((file) => file.path.endsWith(".css")).text);
      writeFileSync(join(directory, "fixture.js"), bundle.outputFiles.find((file) => file.path.endsWith(".js")).text);
      writeFileSync(
        join(directory, "index.html"),
        `<!DOCTYPE html><html><head>${cspMeta}<link rel="stylesheet" href="fixture.css"></head><body><div id="root"></div><script src="fixture.js"></script></body></html>`,
      );
      const env = { ...process.env, ORKWORKS_WT_UI_DIR: directory };
      delete env.ELECTRON_RUN_AS_NODE;
      const electron = require("electron");
      const headless = process.platform === "linux" && !env.DISPLAY;
      const args = [fileURLToPath(import.meta.url)];
      if (process.platform === "linux") args.unshift("--no-sandbox");
      if (headless) args.unshift("-a", electron);
      await runComposerSubprocess(headless ? "xvfb-run" : electron, args, env, directory);
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });
}
