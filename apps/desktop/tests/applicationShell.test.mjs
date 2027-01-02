import { javascriptLiteral } from './helpers/javascriptLiteral.mjs';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';

if (process.versions.electron) {
  const started = performance.now();
  const progress = stage => console.error('[shell-fixture]', JSON.stringify({
    scenario: process.env.ORKWORKS_SHELL_SCENARIO,
    elapsedMs: Math.round(performance.now() - started), stage,
  }));
  progress('importing Electron');
  const { app, BrowserWindow } = await import('electron');
  app.on('window-all-closed', () => {});
  app.on('will-quit', () => progress('app will-quit'));
  app.on('quit', (_event, code) => progress(`app quit: ${code}`));
  process.on('exit', code => progress(`process exit: ${code}`));
  if (process.env.ORKWORKS_SHELL_PROFILE) app.setPath('userData', process.env.ORKWORKS_SHELL_PROFILE);
  if (process.env.ORKWORKS_SHELL_WEBGL !== "1") app.disableHardwareAcceleration();
  progress('waiting for app ready');
  app.whenReady().then(async () => {
    progress('creating window');
    const win = new BrowserWindow({
      show: false,
      width: 1280,
      height: 700,
      // An unprefixed partition avoids on-disk BTM initialization for this fixture.
      webPreferences: { partition: 'orkworks-fixed-shell' },
    });
    win.webContents.on('console-message', event => {
      console.error('Renderer console:', event.message);
    });
    win.webContents.on('render-process-gone', (_event, details) => {
      console.error('Renderer process gone:', details.reason, details.exitCode);
    });
    const evaluate = async (source, reportProgress = true) => {
      if (reportProgress) progress(`evaluate: ${source.slice(0, 200)}`);
      // Sanitize results so DOM nodes never cross the executeJavaScript
      // serialization bridge: Electron 45 (Chromium 156) serializes expando
      // properties of returned nodes, and React-rendered nodes carry
      // function/cycle expandos that reject with "An object could not be
      // cloned". Serialized primitives and plain objects pass through.
      const sanitized = `(() => { const value = eval((${javascriptLiteral(source)})); if (value && typeof value === "object" && value.nodeType) return "__NODE__"; if (typeof value === "function") return "__FUNCTION__"; return value; })()`;
      try { return await win.webContents.executeJavaScript(sanitized); }
      catch (error) { throw new Error(`Renderer evaluation failed: ${source}`, { cause: error }); }
    };
    const waitFor = async (source) => {
      progress(`waitFor: ${source.slice(0, 200)}`);
      const deadline = Date.now() + 5000;
      while (Date.now() < deadline) {
        if (await evaluate(source, false)) return;
        await new Promise(resolve => setTimeout(resolve, 10));
      }
      throw new Error(`Timed out: ${source}\n${await evaluate("document.body.innerText")}\n${JSON.stringify(await evaluate("window.fixture?.errors ?? []"))}`);
    };
    const assertHeaderRow = async selector => {
      const fits = await evaluate(`(()=>{
        const header=document.querySelector(${javascriptLiteral(selector)});
        const bounds=header.getBoundingClientRect();
        return header.scrollWidth<=header.clientWidth+1 && [...header.querySelectorAll("h2,button,.shell-utility-scope")]
          .filter(el=>el.checkVisibility()).every(el=>{
            const r=el.getBoundingClientRect();
            return r.width>0 && r.left>=bounds.left && r.right<=bounds.right &&
              Math.abs(r.top+r.bottom-bounds.top-bounds.bottom)<=4 && r.height<=44;
          });
      })()`);
      assert.ok(fits, selector+' keeps its heading and visible controls on one row');
    };
    const startAlertUpdates = async () => {
      await waitFor('fixture.workspaceSocket?.onmessage');
      await evaluate('fixture.workspaceFrame({type:"snapshot", sequence:0, sessions:fixture.sessionList})');
      const initialPolls = await evaluate('fixture.sessionPolls');
      return async () => assert.equal(await evaluate('fixture.sessionPolls'), initialPolls,
        'alert transitions use workspace updates without fallback polls');
    };
    const fresh = async () => {
      progress('loading fixture');
      await win.loadFile(process.env.ORKWORKS_SHELL_FIXTURE);
      await waitFor('window.fixture?.ready');
    };
    const captureReplay = async label => {
      if (!process.env.ORKWORKS_REPLAY_ARTIFACT_DIR) return;
      const { writeFileSync } = await import('node:fs');
      const { join } = await import('node:path');
      const directory = process.env.ORKWORKS_REPLAY_ARTIFACT_DIR;
      // Geometry can settle before Chromium composites the revealed/resized grid.
      await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
      writeFileSync(join(directory, label + '.png'), (await win.webContents.capturePage()).toPNG());
      writeFileSync(join(directory, label + '.json'), JSON.stringify(await evaluate(`({
        text: document.body.innerText,
        errors: window.fixture?.errors ?? [],
        rows: [...document.querySelectorAll('.terminal-container .xterm-rows > div')].map(row=>row.textContent),
        elements: [...document.querySelectorAll('.terminal-shell, .terminal-container, .xterm, .xterm-screen')].map(el=>({
          className: el.className, rect: el.getBoundingClientRect().toJSON(), style: el.getAttribute('style'),
        })),
      })`), null, 2));
    };
    let exitCode = 0;
    try {
      assert.equal(win.webContents.session.isPersistent(), false, 'fixed-shell fixtures must use an in-memory renderer session');
      await fresh();
      const scenario = process.env.ORKWORKS_SHELL_SCENARIO;
      const click = async command => evaluate('(()=>{const b=document.querySelector("[data-shell-command=' + command + ']");b.focus();b.click()})()');
      if (scenario === 'app-settings-keyboard' || scenario === 'app-coding-tools-keyboard') {
        const tab = (shift = false) => {
          const modifiers = shift ? ['shift'] : [];
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab',modifiers});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab',modifiers});
        };
        const inSettings = 'document.activeElement.matches(".settings-modal-header button")';
        const settingsOpener = 'document.activeElement.hasAttribute("data-shell-settings")';
        if (scenario === 'app-coding-tools-keyboard') {
          await waitFor('document.activeElement.matches(".new-session-cancel")');
          await evaluate('document.activeElement.click()');
          await waitFor('!document.querySelector("#no-coding-tools-title") && document.activeElement !== document.body');
          await fresh();
          await waitFor('document.activeElement.matches(".new-session-cancel")');
          tab();
          await waitFor('document.activeElement.matches(".new-session-confirm")');
          tab();
          await waitFor('document.activeElement.matches(".new-session-cancel")');
          tab(true);
          await waitFor('document.activeElement.matches(".new-session-confirm")');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Space'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Space'});
          await waitFor(inSettings);
          await waitFor('!document.querySelector("#no-coding-tools-title")');
          return;
        }

        await click('details');
        await waitFor('document.querySelector(".shell-inspector-host--overlay")');
        await waitFor('document.querySelector("[data-shell-settings]")');
        await evaluate('document.querySelector("[data-shell-settings]").focus();document.activeElement.click()');
        await waitFor(inSettings);
        await evaluate('fixture.menu({ action: "jump-to-session" })');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        assert.equal(await evaluate('!!document.querySelector(".session-jump-dialog")'), false,
          'Jump to Session cannot open over Settings');
        assert.equal(await evaluate(inSettings), true);
        const settingsHeading = await evaluate('(() => { const r = document.querySelector("#settings-title").getBoundingClientRect(); return {x:Math.round(r.left+r.width/2),y:Math.round(r.top+r.height/2)}; })()');
        win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...settingsHeading});
        win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...settingsHeading});
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        assert.equal(await evaluate('!!document.querySelector(".shell-inspector-host--overlay")'),true,'a pointer click inside Settings leaves the inspector open');
        const section = name => evaluate('Array.from(document.querySelectorAll(".settings-nav-button")).find(button=>button.textContent==='+JSON.stringify(name)+').click()');
        const preference = 'document.querySelector(".settings-content [role=switch]")';
        await section("Privacy");
        await waitFor(preference + '?.getAttribute("aria-checked")==="false" && !' + preference + '.disabled');
        assert.equal(await evaluate('fixture.interestWrites'), 0);
        if (!process.env.ORKWORKS_REPLAY_ARTIFACT_DIR) {
          const trial = 'document.querySelector("[data-session-trial]")';
          const start = trial + '.querySelector("button")';
          const indicator = 'document.querySelector(".titlebar [role=status]")';
          const confirmStart = async () => {
            await evaluate(trial + '.querySelector("input").click()');
            await waitFor('!' + start + '.disabled');
            await evaluate(start + '.click()');
          };
          assert.equal(await evaluate(start + '.disabled'), true);
          await evaluate('fixture.delayTrial=true');
          await confirmStart();
          await waitFor('fixture.resolveTrial && ' + indicator + '?.innerText.includes("Starting")');
          await evaluate(start + '.click()');
          await waitFor('fixture.finishStop && ' + indicator + '?.innerText.includes("Stopping")');
          await evaluate('fixture.finishStop()');
          await waitFor('fixture.trialStops[0]===fixture.trialStarts[0].run && !' + indicator);
          assert.equal(await evaluate(trial + '.querySelector("[role=alert]")'), null);
          await evaluate('fixture.delayTrial=false;fixture.failTrial=true;fixture.resolveTrial()');
          await confirmStart();
          await waitFor(trial + '.querySelector("[role=alert]")');
          await evaluate('fixture.failTrial=false');
          await confirmStart();
          await waitFor(indicator + '?.innerText.includes("running")');
          assert.equal(await evaluate('fixture.trialStarts[2].workspace'), '/tmp/test');
          assert.equal(await evaluate('new Set(fixture.trialStarts.map(item=>item.run)).size'), 3);
          await evaluate('fixture.updateTrial(fixture.trialStarts[0].run,null);fixture.updateTrial(fixture.trialStarts[2].run,{completed:4,passed:1,failed:1,notRun:1,missing:1,reviewed:2,findings:1})');
          await waitFor(trial + '.innerText.includes("4 completed")');
          assert.match(await evaluate(trial + '.innerText'), /1 passed.*1 failed.*1 not run.*1 missing.*2 independently reviewed.*1 with findings/s);
          await evaluate('document.querySelector(".settings-modal-header button").click()');
          await waitFor('!document.querySelector(".settings-modal-header") && '+indicator+'?.checkVisibility()');
          await evaluate('fixture.rejectStop=true;document.querySelector(".titlebar button").click()');
          await waitFor('document.querySelector(".titlebar [role=alert]")?.innerText.includes("confirm")');
          await evaluate('fixture.rejectStop=false;document.querySelector(".titlebar button").click()');
          await waitFor('fixture.trialStops.filter(run=>run===fixture.trialStarts[2].run).length===2 && !' + indicator);
          await evaluate('document.querySelector("[data-shell-settings]").click()');
          await waitFor(inSettings);
          await section("Privacy");
          await confirmStart();
          await waitFor(trial + '.innerText.includes("0 completed")');
          await evaluate('fixture.updateTrial(fixture.trialStarts.at(-1).run,null)');
          await waitFor('!' + indicator);
          await confirmStart();
          await waitFor(indicator + '?.innerText.includes("running")');
          assert.equal(await evaluate('fixture.interestWrites'), 0);
        }
        const trialAction = label => evaluate('Array.from(document.querySelectorAll("[data-sample-trial] button")).find(button=>button.textContent==='+JSON.stringify(label)+').click()');
        const trialText = 'document.querySelector("[data-sample-trial]")?.innerText';
        await waitFor(trialText + '.includes("Start sample trial")');
        await trialAction("Start sample trial");
        await waitFor(trialText + '.includes("0 completed")');
        await trialAction("Add sample completion");
        await waitFor(trialText + '.includes("1 completed")');
        await captureReplay("settings-local-trial");
        await trialAction("Stop and clear");
        await waitFor(trialText + '.includes("Start sample trial")');
        assert.doesNotMatch(await evaluate(trialText), /1 completed/);
        await trialAction("Start sample trial");
        await waitFor(trialText + '.includes("0 completed")');
        await section("Coding tools");
        await section("Privacy");
        await waitFor(trialText + '.includes("Start sample trial") && !' + preference + '.disabled');
        assert.equal(await evaluate("fixture.interestWrites"), 0);
        await trialAction("Start sample trial");
        await waitFor(trialText + '.includes("0 completed")');
        await evaluate('fixture.lifecycle({state:"opening"})');
        await waitFor('!document.body.innerText.includes("Stop and clear")');
        await evaluate('fixture.lifecycle({state:"ready",workspace:{path:"/tmp/test",workspaceIdentity:"/tmp/test",lastActiveSessionId:null,activeHarnessIds:["codex","copilot","generic-shell"]},historyDiagnostic:null})');
        await waitFor(trialText + '.includes("Start sample trial") && !' + preference + '.disabled');
        if (!process.env.ORKWORKS_REPLAY_ARTIFACT_DIR) {
          assert.equal(await evaluate('fixture.trialStops.includes(fixture.trialStarts.at(-1).run)'), true);
          assert.equal(await evaluate('!!document.querySelector(".titlebar [role=status]")'), false);
        }
        await captureReplay('settings-workspace-interest');
        assert.equal(await evaluate('!!document.querySelector("iframe")'), false);
        assert.match(await evaluate('document.querySelector(".settings-content").textContent'), /No usage data is collected or sent/);
        await evaluate(preference + '.click()');
        await waitFor('fixture.interestWrites===1 && '+preference+'.getAttribute("aria-checked")==="true"');
        await section("Coding tools");
        await section("Privacy");
        await waitFor(preference + '?.getAttribute("aria-checked")==="true"');
        await evaluate('fixture.rejectInterest=true;'+preference+'.click()');
        await waitFor('document.querySelector(".settings-content [role=alert]")');
        assert.equal(await evaluate('fixture.interested'), true);
        await evaluate('fixture.rejectInterest=false;'+preference+'.click()');
        await waitFor('fixture.interestWrites===2 && '+preference+'.getAttribute("aria-checked")==="false"');
        const openPrivacy = async () => {
          const loaded = new Promise(resolve => {
            const onLoad = (_event, main, processId, routingId) => {
              if (main) return;
              const frame = win.webContents.mainFrame.frames.find(f => f.processId === processId && f.routingId === routingId);
              if (!frame?.url.split('#')[0].endsWith('/orklorePreview.html')) return;
              win.webContents.off('did-frame-finish-load', onLoad);
              resolve(frame);
            };
            win.webContents.on('did-frame-finish-load', onLoad);
          });
          await evaluate('Array.from(document.querySelectorAll(".settings-nav-button")).find(button=>button.textContent==="Sharing demo").click()');
          return loaded;
        };
        const preview = await openPrivacy();
        assert.equal(await preview.executeJavaScript('typeof window.orkworks'), 'undefined');
        assert.equal(await preview.executeJavaScript('window.origin'), 'null');
        assert.equal(await preview.executeJavaScript('document.querySelector("#state").textContent'), 'Sharing off');
        assert.equal(await preview.executeJavaScript('getComputedStyle(document.body).backgroundColor'),
          await evaluate('getComputedStyle(document.querySelector(".settings-modal")).backgroundColor'));
        assert.equal(await preview.executeJavaScript('getComputedStyle(document.body).fontSize'),
          await evaluate('getComputedStyle(document.querySelector(".settings-modal")).fontSize'));
        assert.equal(await preview.executeJavaScript('document.documentElement.dataset.theme'),
          await evaluate('document.documentElement.dataset.theme'));
        await captureReplay('settings-privacy-invite');
        await preview.executeJavaScript('document.getElementById("example").click(); document.getElementById("report").scrollIntoView()');
        assert.match(await preview.executeJavaScript('document.querySelector("#sensitivity").textContent'), /could reverse/);
        await captureReplay('settings-measured-report');
        await preview.executeJavaScript('document.getElementById("example").click(); window.scrollTo(0,0)');
        await evaluate('fixture.appearance("light", "primer")');
        await waitFor('document.querySelector("iframe").src.endsWith("#light/primer")');
        await preview.executeJavaScript(`if (document.documentElement.dataset.theme !== 'light') {
          new Promise(resolve => addEventListener('hashchange', resolve, { once: true }));
        }`);
        assert.equal(await preview.executeJavaScript('getComputedStyle(document.body).backgroundColor'),
          await evaluate('getComputedStyle(document.querySelector(".settings-modal")).backgroundColor'));
        await captureReplay('settings-privacy-light');
        await preview.executeJavaScript('document.getElementById("choose").click()');
        await captureReplay('settings-privacy-confirm');
        await preview.executeJavaScript('document.getElementById("join").click()');
        assert.equal(await preview.executeJavaScript('document.querySelector("#selection").value'), 'atlas-cli');
        await captureReplay('settings-privacy');
        await evaluate('fixture.appearance("dark", "phosphor", false)');
        await evaluate('Array.from(document.querySelectorAll(".settings-nav-button")).find(button=>button.textContent==="Coding tools").click()');
        await waitFor('!document.querySelector("iframe")');
        const reopened = await openPrivacy();
        assert.equal(await reopened.executeJavaScript('document.querySelector("#selection").length'), 0);
        await evaluate('Array.from(document.querySelectorAll(".settings-nav-button")).find(button=>button.textContent==="Coding tools").click()');
        assert.equal(await evaluate('document.querySelector(".settings-nav-button--active")?.getAttribute("aria-current")'), 'page');
        assert.match(await evaluate('document.querySelector(".settings-nav")?.textContent'), /Debug & diagnostics/);
        const toolGuidance = await evaluate(`(() => {
          const section = document.querySelector('.settings-modal .settings-section');
          const list = section.querySelector('.settings-config-list');
          const enableNote = section.querySelector('.settings-section-copy');
          const saveNote = [...section.querySelectorAll('p')].find(p => /cleanup/i.test(p.textContent));
          const save = [...section.querySelectorAll('.settings-config-footer button')].find(button => button.textContent.trim() === 'Save');
          const isAbove = (a, b) => a.getBoundingClientRect().bottom <= b.getBoundingClientRect().top;
          return {
            listBeforeSaveNote: isAbove(list, saveNote),
            saveNoteBeforeSave: isAbove(saveNote, save),
            enableNoteBeforeList: isAbove(enableNote, list),
            enableCopy: enableNote.textContent,
            saveCopy: saveNote.textContent,
          };
        })()`);
        assert.equal(toolGuidance.listBeforeSaveNote, true, 'Coding tools are visible before the Save guidance');
        assert.equal(toolGuidance.saveNoteBeforeSave, true, 'Save guidance sits above the Save action');
        assert.equal(toolGuidance.enableNoteBeforeList, true, 'Immediate enable guidance precedes the toggles');
        assert.match(toolGuidance.enableCopy, /Enabling.*immediately.*confirmation/);
        assert.match(toolGuidance.saveCopy, /Turning off.*draft.*Save.*cleanup.*retries/);
        const healthySwitch = '.settings-modal [role="switch"][aria-label="Codex"].ui-toggle--healthy.ui-toggle--on';
        await waitFor('document.querySelector(' + javascriptLiteral(healthySwitch) + ')');
        assert.equal(await evaluate('fixture.quotaRefreshes'), undefined, 'opening Coding tools leaves Refresh explicit');
        await evaluate('document.querySelector(".settings-tool-usage button").focus()');
        win.webContents.sendInputEvent({type:'keyDown',keyCode:'Space'});
        win.webContents.sendInputEvent({type:'keyUp',keyCode:'Space'});
        await waitFor('document.querySelector(".settings-tool-usage-tools")');
        // Prime the hidden window's compositor before recording the refreshed panel.
        if (process.env.ORKWORKS_REPLAY_ARTIFACT_DIR) await win.webContents.capturePage();
        await captureReplay('settings-usage');
        assert.equal(await evaluate('fixture.quotaMethod'), 'POST');
        const usageRows = await evaluate(`[...document.querySelectorAll('.settings-tool-usage-tool')].map(row => ({
          tool: row.querySelector('strong').innerText,
          text: row.innerText,
          remaining: row.querySelector('[role="progressbar"]')?.getAttribute('aria-valuenow'),
          reset: row.querySelector('.settings-tool-usage-reset time')?.dateTime,
          checked: row.querySelector('.settings-tool-usage-checked time')?.dateTime,
        }))`);
        assert.deepEqual(usageRows.map(row => row.tool), ['Codex', 'GitHub Copilot']);
        const [codex, copilot] = usageRows;
        assert.match(codex.text, /5-hour window/);
        assert.match(codex.text, /75% remaining/);
        assert.equal(codex.remaining, '75');
        assert.equal(codex.reset, '2027-01-15T08:00:00.000Z');
        assert.match(codex.text, /Last checked/);
        assert.equal(codex.checked, '2026-12-14T12:00:00Z');
        assert.match(copilot.text, /Usage unavailable/);
        assert.equal(copilot.remaining, undefined);
        win.webContents.debugger.attach('1.3');
        try {
          await win.webContents.debugger.sendCommand('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] });
          assert.equal(await evaluate('matchMedia("(prefers-reduced-motion: reduce)").matches'), true);
          const reducedMotion = await evaluate(`(() => {
            const selectors = ['.settings-tool-usage-tools', '.settings-tool-usage-bar-fill', '.settings-modal .ui-toggle-thumb'];
            return selectors.map(selector => {
              const el = document.querySelector(selector);
              const style = el ? getComputedStyle(el) : null;
              return { selector, present: Boolean(el), transitionProperty: style?.transitionProperty, transitionDuration: style?.transitionDuration, animationName: style?.animationName };
            });
          })()`);
          for (const entry of reducedMotion) {
            assert.equal(entry.present, true, `expected ${entry.selector} to be mounted`);
            assert.equal(entry.transitionProperty, 'none', `${entry.selector} should disable transitions under prefers-reduced-motion`);
            assert.equal(entry.transitionDuration, '0s', `${entry.selector} should have 0s transitionDuration under prefers-reduced-motion`);
            assert.equal(entry.animationName, 'none', `${entry.selector} should disable animations under prefers-reduced-motion`);
          }
          const surfaceMotion = await evaluate(`(() => {
            const surfaces = [
              { name: '.shell-layout', existingSelector: '.shell-layout' },
              { name: 'dialog.modal-backdrop', tag: 'dialog', className: 'modal-backdrop session-jump-backdrop', open: true },
              { name: '.new-session-backdrop', tag: 'div', className: 'new-session-backdrop' },
              { name: 'dialog.resume-warning', tag: 'dialog', className: 'resume-warning', open: true },
              { name: '.backend-recovery-backdrop', tag: 'div', className: 'backend-recovery-backdrop' },
              { name: '.session-context-menu', tag: 'div', className: 'session-context-menu' },
              { name: '.toast-rack', tag: 'div', className: 'toast-rack' },
            ];
            return surfaces.map(surface => {
              const host = surface.existingSelector ? document.querySelector(surface.existingSelector) : document.createElement(surface.tag);
              if (!host) return { name: surface.name, present: false };
              if (!surface.existingSelector) {
                host.className = surface.className;
                if (surface.open) host.setAttribute('open', '');
              }
              const thumb = document.createElement('span');
              thumb.className = 'ui-toggle-thumb';
              const spinner = document.createElement('span');
              spinner.className = 'provider-verify-spinner';
              host.append(thumb, spinner);
              if (!surface.existingSelector) document.body.append(host);
              try {
                const thumbStyle = getComputedStyle(thumb);
                const spinnerStyle = getComputedStyle(spinner);
                return {
                  name: surface.name,
                  present: true,
                  transitionProperty: thumbStyle.transitionProperty,
                  transitionDuration: thumbStyle.transitionDuration,
                  animationName: spinnerStyle.animationName,
                };
              } finally {
                if (surface.existingSelector) {
                  thumb.remove();
                  spinner.remove();
                } else {
                  host.remove();
                }
              }
            });
          })()`);
          for (const entry of surfaceMotion) {
            assert.equal(entry.present, true, `expected ${entry.name} to be mounted`);
            assert.equal(entry.transitionProperty, 'none', `${entry.name} should disable transitions under prefers-reduced-motion`);
            assert.equal(entry.transitionDuration, '0s', `${entry.name} should have 0s transitionDuration under prefers-reduced-motion`);
            assert.equal(entry.animationName, 'none', `${entry.name} should disable animations under prefers-reduced-motion`);
          }
        } finally {
          await win.webContents.debugger.sendCommand('Emulation.setEmulatedMedia', { features: [] }).catch(() => {});
          win.webContents.debugger.detach();
        }
        // #3898 Gherkin verification. The backend fixture supplies an explicit
        // stale marker only after synthetic same-account verification.
        const t1 = '2026-12-14T12:00:00Z';
        const t2 = '2026-12-14T13:00:00Z';
        const reading = (bucket, percent, observedAt, stale = false) => ({
          observedAt, stale, windows: [{bucket, remainingPercent: percent, minutes: 300, resetsAt: 1800000000}],
        });
        const codexT1 = reading('codex', 75, t1);
        const copilotT1 = reading('Premium interactions', 60, t1);
        const copilotT2 = reading('Premium interactions', 50, t2);
        const refreshUsage = async (result, fail = false) => {
          const count = await evaluate('fixture.quotaRefreshes');
          await evaluate(`fixture.quotaResponse=${javascriptLiteral(result)}; fixture.quotaFail=${fail}; document.querySelector(".settings-tool-usage button").click()`);
          await waitFor(`fixture.quotaRefreshes === ${count + 1} && document.querySelector(".settings-tool-usage button:not([disabled])")`);
        };
        const row = async (tool) => evaluate(`(() => {
          const row = [...document.querySelectorAll('.settings-tool-usage-tool')].find(row => row.querySelector('strong').innerText === ${javascriptLiteral(tool)});
          if (!row) return null;
          const stale = row.querySelector(':scope > .settings-tool-usage-status--error');
          const windows = row.querySelector(':scope > .settings-tool-usage-windows');
          const staleBounds = stale?.getBoundingClientRect();
          const windowBounds = windows?.getBoundingClientRect();
          return {
            text: row.innerText,
            checked: row.querySelector('.settings-tool-usage-checked time')?.dateTime,
            staleAboveWindows: staleBounds && windowBounds
              ? staleBounds.height > 0 && windowBounds.height > 0 && staleBounds.bottom <= windowBounds.top
              : null,
          };
        })()`);
        await refreshUsage({codex: codexT1, copilot: copilotT1});
        await refreshUsage({codex: {...codexT1, stale: true}, copilot: copilotT2});
        let codexRow = await row('Codex');
        let copilotRow = await row('GitHub Copilot');
        assert.match(codexRow.text, /75% remaining/);
        assert.match(codexRow.text, /Stale/);
        assert.equal(codexRow.staleAboveWindows, true, 'stale status belongs above quota windows');
        assert.equal(codexRow.checked, t1);
        assert.match(copilotRow.text, /50% remaining/);
        assert.doesNotMatch(copilotRow.text, /Stale/);
        assert.equal(copilotRow.checked, t2);
        assert.doesNotMatch(await evaluate('document.querySelector(".settings-tool-usage").textContent'), /Couldn’t refresh usage/);

        await refreshUsage({codex: {...codexT1, stale: true}, copilot: {...copilotT2, stale: true}});
        codexRow = await row('Codex');
        copilotRow = await row('GitHub Copilot');
        assert.match(codexRow.text, /Stale/);
        assert.match(copilotRow.text, /Stale/);
        assert.equal(codexRow.staleAboveWindows, true);
        assert.equal(copilotRow.staleAboveWindows, true);
        assert.equal(codexRow.checked, t1);
        assert.equal(copilotRow.checked, t2);
        assert.match(await evaluate('document.querySelector(".settings-tool-usage").textContent'), /Couldn’t refresh usage/);
        await captureReplay('settings-usage-stale');

        const codexT2 = reading('codex', 40, t2);
        await refreshUsage({codex: codexT2, copilot: null});
        codexRow = await row('Codex');
        assert.match(codexRow.text, /40% remaining/);
        assert.doesNotMatch(codexRow.text, /Stale/);
        assert.equal(codexRow.checked, t2);
        assert.match((await row('GitHub Copilot')).text, /Usage unavailable/);

        // Whole-request error, without scope evidence: clear all readings.
        await refreshUsage({}, true);
        assert.equal(await evaluate('document.querySelector(".settings-tool-usage-tools")'), null);
        assert.match(await evaluate('document.querySelector(".settings-tool-usage").textContent'), /Couldn’t refresh usage/);
        await refreshUsage({codex: {...codexT2, stale: true}, copilot: null});
        assert.match((await row('Codex')).text, /Usage unavailable/);
        await refreshUsage({codex: codexT1, copilot: copilotT1});
        // No verified account means null, never merge a past reading in the renderer.
        await refreshUsage({codex: null, copilot: null});
        assert.match((await row('Codex')).text, /Usage unavailable/);
        assert.match((await row('GitHub Copilot')).text, /Usage unavailable/);
        assert.doesNotMatch(await evaluate('document.querySelector(".settings-tool-usage").textContent'), /75% remaining|60% remaining|Stale/);
        await evaluate('delete fixture.quotaResponse; delete fixture.quotaFail');

        const healthyPaint = await evaluate(`(() => {
          const root = document.documentElement;
          const toggle = document.querySelector(${javascriptLiteral(healthySwitch)});
          const thumb = toggle.querySelector('.ui-toggle-thumb');
          const previous = ['data-theme', 'data-palette'].map(name => root.getAttribute(name));
          const probe = document.createElement('span');
          probe.style.backgroundColor = 'var(--state-ok)';
          root.append(probe);
          toggle.style.transition = 'none';
          thumb.style.transition = 'none';
          const luminance = color => color.match(/[0-9]+/g).map(Number).reduce((sum, value, index) => {
            const channel = value / 255;
            return sum + [0.2126, 0.7152, 0.0722][index] * (channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4);
          }, 0);
          try {
            const samples = [];
            for (const palette of fixture.appearancePalettes) {
              for (const mode of ['dark', 'light']) {
                Object.assign(root.dataset, {theme: mode, palette});
                const trackStyle = getComputedStyle(toggle);
                const thumbStyle = getComputedStyle(thumb);
                const track = luminance(trackStyle.backgroundColor);
                const fill = luminance(thumbStyle.backgroundColor);
                samples.push({palette, mode, ratio: (Math.max(track, fill) + .05) / (Math.min(track, fill) + .05),
                  track: trackStyle.backgroundColor, expectedTrack: getComputedStyle(probe).backgroundColor,
                  geometry: [trackStyle.width, trackStyle.height, thumbStyle.width, thumbStyle.height, thumbStyle.transform]});
              }
            }
            return {samples, checked: toggle.getAttribute('aria-checked'), description: document.getElementById(toggle.getAttribute('aria-describedby'))?.textContent};
          } finally {
            probe.remove();
            toggle.style.removeProperty('transition');
            thumb.style.removeProperty('transition');
            for (const [index, name] of ['data-theme', 'data-palette'].entries()) {
              if (previous[index] === null) root.removeAttribute(name);
              else root.setAttribute(name, previous[index]);
            }
          }
        })()`);
        assert.equal(healthyPaint.checked, 'true');
        assert.match(healthyPaint.description, /Installed and healthy/);
        assert.equal(healthyPaint.samples.length, 16);
        for (const sample of healthyPaint.samples) {
          assert.equal(sample.track, sample.expectedTrack, `${sample.palette} ${sample.mode} healthy track`);
          assert.deepEqual(sample.geometry, ['34px', '20px', '16px', '16px', 'matrix(1, 0, 0, 1, 14, 0)']);
          assert.ok(sample.ratio >= 3, `${sample.palette} ${sample.mode} healthy switch contrast ${sample.ratio.toFixed(2)} < 3`);
        }
        const statusPaint = await evaluate("(" + function () {
          const root = document.documentElement;
          const previous = {theme: root.dataset.theme, palette: root.dataset.palette};
          const host = document.createElement('div');
          host.style.position = 'fixed';
          host.style.left = '-1000px';
          document.body.append(host);
          const unmount = fixture.mountStatusSwitches(host);
          const probe = document.createElement('span');
          document.body.append(probe);
          const luminance = color => color.match(/[0-9]+/g).map(Number).reduce((sum, value, index) => {
            const channel = value / 255;
            return sum + [0.2126, 0.7152, 0.0722][index] * (channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4);
          }, 0);
          const tracks = {'needs-you': '--attention-needs-you', error: '--state-error', 'in-progress': '--surface-2'};
          try {
            const samples = [];
            for (const toggle of host.querySelectorAll('[role="switch"]')) {
              const [state, checkedText] = toggle.getAttribute('aria-label').split(' ');
              const thumb = toggle.querySelector('.ui-toggle-thumb');
              toggle.style.transition = 'none';
              thumb.style.transition = 'none';
              probe.style.backgroundColor = 'var(' + tracks[state] + ')';
              for (const palette of fixture.appearancePalettes) {
                for (const mode of ['dark', 'light']) {
                  Object.assign(root.dataset, {theme: mode, palette});
                  const trackStyle = getComputedStyle(toggle);
                  const thumbStyle = getComputedStyle(thumb);
                  const track = luminance(trackStyle.backgroundColor);
                  const fill = luminance(thumbStyle.backgroundColor);
                  samples.push({state, checked: toggle.getAttribute('aria-checked'), checkedText, disabled: toggle.disabled, palette, mode,
                    ratio: (Math.max(track, fill) + .05) / (Math.min(track, fill) + .05),
                    track: trackStyle.backgroundColor, expectedTrack: getComputedStyle(probe).backgroundColor,
                    geometry: [trackStyle.width, trackStyle.height, thumbStyle.width, thumbStyle.height, thumbStyle.transform]});
                }
              }
            }
            return samples;
          } finally {
            unmount();
            host.remove();
            probe.remove();
            Object.assign(root.dataset, previous);
          }
        }.toString() + ")()");
        assert.equal(statusPaint.length, 96);
        for (const sample of statusPaint) {
          const context = sample.palette + ' ' + sample.mode + ' ' + sample.state + ' checked=' + sample.checked;
          assert.equal(sample.checked, sample.checkedText, context);
          assert.equal(sample.disabled, sample.state === 'in-progress', context);
          assert.equal(sample.track, sample.expectedTrack, context + ' semantic track');
          assert.deepEqual(sample.geometry, ['34px', '20px', '16px', '16px', sample.checked === 'true' ? 'matrix(1, 0, 0, 1, 14, 0)' : 'none'], context);
          assert.ok(sample.ratio >= 3, context + ' thumb contrast ' + sample.ratio.toFixed(2) + ' < 3');
        }
        await evaluate('document.querySelector("button[aria-label=\'Expand details for Codex\']").click()');
        const toolActionPaint = await evaluate(`(() => {
          const actions = document.querySelector('.settings-config-item-subsection:not([hidden])');
          const styleFor = label => {
            const button = [...actions.querySelectorAll('button')].find(control => control.textContent.trim() === label);
            const style = getComputedStyle(button);
            return {fill: style.backgroundColor, label: style.color, border: style.borderTopColor, width: style.borderTopWidth};
          };
          const probe = document.createElement('span');
          probe.hidden = true;
          probe.style.color = 'color-mix(in srgb, var(--accent) 62%, var(--text-primary))';
          document.body.appendChild(probe);
          const expectedSecondaryLabel = getComputedStyle(probe).color;
          probe.remove();
          return {view: styleFor('View config'), duplicate: styleFor('Duplicate'), expectedSecondaryLabel};
        })()`);
        const transparent = 'rgba(0, 0, 0, 0)';
        assert.equal(toolActionPaint.view.fill, 'rgb(33, 37, 46)', 'View config uses the secondary fill');
        assert.equal(toolActionPaint.view.label, toolActionPaint.expectedSecondaryLabel, 'View config uses the Phosphor Dark accent-derived secondary color');
        assert.equal(toolActionPaint.view.border, toolActionPaint.view.label, 'View config border matches its label');
        assert.equal(toolActionPaint.view.width, '1px');
        assert.equal(toolActionPaint.duplicate.fill, transparent, 'Duplicate uses a transparent text button');
        assert.equal(toolActionPaint.duplicate.border, transparent, 'Duplicate has no visible outline');
        await captureReplay('settings-button-styles');
        await evaluate('document.querySelector("button[aria-label=\'Collapse details for Codex\']").click()');
        await evaluate('fixture.toolSaves=[];window.orkworks.saveActiveHarnessesWithIntegrations=async (...args)=>{fixture.toolSaves.push(args);return {activeHarnesses:{outcome:"persisted"},integrations:{}}};window.orkworks.enableHarnessIntegrationImmediate=window.orkworks.saveActiveHarnessesWithIntegrations');
        await evaluate('document.querySelector(' + javascriptLiteral(healthySwitch) + ').click()');
        await waitFor('document.querySelector(".settings-modal output.settings-save-feedback")?.textContent.includes("Unsaved coding tool selection")');
        assert.equal(await evaluate('document.querySelector(".settings-modal [role=switch][aria-label=Codex]").getAttribute("aria-checked")'), 'false');
        assert.match(await evaluate('document.querySelector(".settings-config-list .settings-config-status")?.textContent'), /Pending Save/);
        assert.deepEqual(await evaluate('fixture.toolSaves'), []);
        await captureReplay('settings-coding-tools-pending');
        await evaluate('Array.from(document.querySelectorAll(".settings-nav-button")).find(button=>button.textContent==="Model providers").click()');
        const peonDropdowns = '.provider-card select.provider-model-select';
        await waitFor('document.querySelectorAll(' + javascriptLiteral(peonDropdowns) + ').length === 3');
        const debuggerClient = win.webContents.debugger;
        debuggerClient.attach('1.3');
        try {
          const { root } = await debuggerClient.sendCommand('DOM.getDocument');
          const { nodeIds } = await debuggerClient.sendCommand('DOM.querySelectorAll', {
            nodeId: root.nodeId, selector: peonDropdowns,
          });
          const names = [];
          for (const nodeId of nodeIds) {
            const { nodes } = await debuggerClient.sendCommand('Accessibility.getPartialAXTree', {
              nodeId, fetchRelatives: false,
            });
            names.push(nodes.find(node => !node.ignored && node.role.value === 'combobox')?.name?.value);
          }
          assert.deepEqual(names, ['Peon provider', 'Peon model', 'Reasoning effort']);
          await debuggerClient.sendCommand('DOM.enable');
          await debuggerClient.sendCommand('CSS.enable');
          await debuggerClient.sendCommand('CSS.forcePseudoState', { nodeId: nodeIds[0], forcedPseudoClasses: ['focus'] });
          const providerFocus = await evaluate(`(() => {
            const root = document.documentElement;
            const previous = [root.getAttribute('data-theme'), root.getAttribute('data-palette')];
            try {
              Object.assign(root.dataset, { theme: 'dark', palette: 'high-contrast' });
              const style = getComputedStyle(document.querySelector('#peon-provider'));
              return [style.borderTopColor, style.borderTopWidth, style.borderTopStyle];
            } finally {
              for (const [index, name] of ['data-theme', 'data-palette'].entries()) {
                if (previous[index] === null) root.removeAttribute(name);
                else root.setAttribute(name, previous[index]);
              }
            }
          })()`);
          assert.deepEqual(providerFocus, ['rgb(255, 211, 61)', '1px', 'solid'],
            'focused provider selector uses the High Contrast dark focus color without changing its border geometry');
          await debuggerClient.sendCommand('CSS.forcePseudoState', { nodeId: nodeIds[0], forcedPseudoClasses: [] });
          const textFieldName = async selector => {
            await waitFor('document.querySelector(' + javascriptLiteral(selector) + ')');
            const { nodeId } = await debuggerClient.sendCommand('DOM.querySelector', { nodeId: root.nodeId, selector });
            const { nodes } = await debuggerClient.sendCommand('Accessibility.getPartialAXTree', { nodeId, fetchRelatives: false });
            return nodes.find(node => !node.ignored && node.role.value === 'textbox')?.name?.value;
          };
          await evaluate('document.querySelector(".provider-card input[type=checkbox]").click()');
          const manualName = await textFieldName('.provider-card input.provider-model-select[type=text]');
          await evaluate('document.querySelector(".provider-card input[type=checkbox]").click()');
          await evaluate(`(() => {
            const provider = document.querySelector('#peon-provider');
            provider.value = 'ollama';
            provider.dispatchEvent(new Event('change', { bubbles: true }));
          })()`);
          const ollamaName = await textFieldName('.provider-card input.ui-input');
          assert.deepEqual([manualName, ollamaName], ['Peon model name', 'Peon Ollama base URL'],
            'conditional Peon inputs expose explicit purpose rather than placeholder text');
        } finally {
          debuggerClient.detach();
        }
        await evaluate('Array.from(document.querySelectorAll(".settings-nav-button")).find(button=>button.textContent==="Appearance").click()');
        const terminalToggle = '.settings-modal [role="switch"][aria-label="Match terminal to Light mode"]';
        await waitFor('document.querySelector(' + javascriptLiteral(terminalToggle) + ')');
        const readSwitchColors = () => evaluate("(" + function (selector) {
          const root = document.documentElement;
          const toggle = document.querySelector(selector);
          const thumb = toggle.querySelector(".ui-toggle-thumb");
          const previous = { theme: root.dataset.theme, palette: root.dataset.palette };
          toggle.style.transition = "none";
          thumb.style.transition = "none";
          try {
            const result = [];
            for (const palette of fixture.appearancePalettes) {
              for (const mode of ["dark", "light"]) {
                Object.assign(root.dataset, { theme: mode, palette });
                result.push({
                  mode,
                  palette,
                  track: getComputedStyle(toggle).backgroundColor,
                  thumb: getComputedStyle(thumb).backgroundColor,
                });
              }
            }
            return result;
          } finally {
            Object.assign(root.dataset, previous);
            toggle.style.removeProperty("transition");
            thumb.style.removeProperty("transition");
          }
        }.toString() + ")(" + javascriptLiteral(terminalToggle) + ")");
        await waitFor('document.querySelector(' + javascriptLiteral(terminalToggle) + ').getAttribute("aria-checked")==="false"');
        const offColors = await readSwitchColors();
        await evaluate('document.querySelector(' + javascriptLiteral(terminalToggle) + ').click()');
        await waitFor('document.querySelector(' + javascriptLiteral(terminalToggle) + ').getAttribute("aria-checked")==="true"');
        const onColors = await readSwitchColors();
        const luminance = color => color.match(/[0-9]+/g).map(Number).reduce((sum, value, index) => {
          const channel = value / 255;
          return sum + [0.2126, 0.7152, 0.0722][index] * (channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4);
        }, 0);
        const contrast = (first, second) => {
          const a = luminance(first);
          const b = luminance(second);
          return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
        };
        assert.equal(onColors.length, 16);
        assert.equal(offColors.length, 16);
        for (const [index, on] of onColors.entries()) {
          const off = offColors[index];
          const context = on.palette + " " + on.mode;
          assert.ok(contrast(on.track, off.track) >= 3, context + " checked vs unchecked switch track contrast");
          assert.ok(contrast(on.track, on.thumb) >= 3, context + " enabled switch thumb contrast");
          assert.ok(contrast(off.track, off.thumb) >= 3, context + " unchecked switch thumb contrast");
        }
        await evaluate('Array.from(document.querySelectorAll(".settings-nav-button")).find(button=>button.textContent==="Session retention").click()');
        await waitFor('document.querySelector("#retention-delete-archived-days")');
        assert.match(await evaluate('document.querySelector(".settings-modal .settings-section-copy")?.textContent'), /save when you leave the field/);
        await evaluate('document.querySelector("#retention-delete-archived-days").focus()');
        debuggerClient.attach('1.3');
        try {
          await debuggerClient.sendCommand('DOM.enable');
          await debuggerClient.sendCommand('CSS.enable');
          const { root } = await debuggerClient.sendCommand('DOM.getDocument');
          const { nodeId } = await debuggerClient.sendCommand('DOM.querySelector', {
            nodeId: root.nodeId, selector: '#retention-delete-archived-days.ui-input',
          });
          assert.ok(nodeId, 'retention field uses the shared Input');
          const { nodeIds } = await debuggerClient.sendCommand('DOM.querySelectorAll', {
            nodeId: root.nodeId, selector: '.retention-row input.ui-input[type="number"]',
          });
          const retentionFields = [];
          for (const fieldId of nodeIds) {
            const { nodes } = await debuggerClient.sendCommand('Accessibility.getPartialAXTree', {
              nodeId: fieldId, fetchRelatives: false,
            });
            const field = nodes.find(node => !node.ignored && node.role.value === 'spinbutton');
            retentionFields.push([field?.name?.value, field?.description?.value]);
          }
          assert.deepEqual(retentionFields, [
            ['Auto-archive inactive sessions after (days)', '0 = off (default: 7)'],
            ['Delete archived sessions after (days)', '0 = off (default: 30)'],
            ['Preview reports older than (days)', '0 = off. Existing report and session retention is unchanged.'],
          ], 'retention number inputs expose their visible labels and hints');
          await debuggerClient.sendCommand('CSS.forcePseudoState', { nodeId, forcedPseudoClasses: ['focus'] });
          const inputFocus = await evaluate(`(() => {
            const root = document.documentElement;
            const input = document.querySelector('#retention-delete-archived-days.ui-input');
            const previous = [root.getAttribute('data-theme'), root.getAttribute('data-palette')];
            try {
              Object.assign(root.dataset, { theme: 'dark', palette: 'high-contrast' });
              const style = getComputedStyle(input);
              return [style.borderTopColor, style.borderTopWidth, style.borderTopStyle];
            } finally {
              for (const [index, name] of ['data-theme', 'data-palette'].entries()) {
                if (previous[index] === null) root.removeAttribute(name);
                else root.setAttribute(name, previous[index]);
              }
            }
          })()`);
          assert.deepEqual(inputFocus, ['rgb(255, 211, 61)', '1px', 'solid'],
            'focused shared input uses the High Contrast dark focus color without changing its border geometry');
          await debuggerClient.sendCommand('CSS.forcePseudoState', { nodeId, forcedPseudoClasses: [] });
        } finally {
          debuggerClient.detach();
        }
        tab();
        await waitFor('document.activeElement.matches("#brain-retention-preview-days")');
        assert.equal(await evaluate('document.activeElement.value'), '30');
        tab();
        await waitFor('document.activeElement.textContent === "Preview"');
        assert.deepEqual(await evaluate('fixture.retentionPreviewCalls'), []);
        assert.equal(await evaluate('fixture.retentionSaves'), 0);
        await evaluate('document.activeElement.click()');
        await waitFor('document.querySelector(".settings-modal [role=status]")?.textContent.includes("0 eligible")');
        assert.deepEqual(await evaluate('fixture.retentionPreviewCalls'), [['/tmp/test', 30]]);
        assert.equal(await evaluate('fixture.retentionSaves'), 0);
        await evaluate('document.querySelector("#brain-retention-preview-days").closest(".retention-row").querySelector("button").focus()');
        tab();
        await waitFor(inSettings);
        tab(true);
        await waitFor('document.activeElement.textContent === "Preview"');

        await evaluate(`(() => {
          window.orkworks.platform = 'darwin';
          window.orkworks.setHotkeyCaptureActive = active => { fixture.hotkeyCaptureActive = active; };
          window.orkworks.saveHotkeys = async hotkeys => {
            fixture.savedHotkeys = hotkeys;
            return {ok:true, settings:{...await window.orkworks.getSettings(), hotkeys}};
          };
          [...document.querySelectorAll('.settings-nav-button')].find(button => button.textContent === 'Hotkeys').click();
        })()`);
        const displayedHotkey = '(() => { const value = document.querySelector(".hotkey-row kbd"); return (value.querySelector("[aria-hidden=true]") ?? value).textContent.trim(); })()';
        assert.equal(await evaluate(displayedHotkey), '⇧⌘S');
        assert.equal(await evaluate('document.querySelector(".hotkey-row kbd .sr-only")?.textContent'), 'Shift plus Command plus S');
        assert.equal(await evaluate('document.querySelectorAll(".hotkey-row kbd")[5].textContent.trim()'), 'Unset');
        await evaluate('document.querySelector(".hotkey-row button").click()');
        await waitFor('fixture.hotkeyCaptureActive === true');
        assert.equal(await evaluate(displayedHotkey), 'Press shortcut...');
        await evaluate('window.dispatchEvent(new KeyboardEvent("keydown", {key:"j", metaKey:true, altKey:true, cancelable:true}))');
        await waitFor('fixture.hotkeyCaptureActive === false');
        assert.equal(await evaluate(displayedHotkey), '⌥⌘J');
        assert.equal(await evaluate('fixture.savedHotkeys'), undefined);
        await evaluate('[...document.querySelectorAll(".settings-content button")].find(button => button.textContent.trim() === "Save").click()');
        await waitFor('document.querySelector(".settings-content [role=status]")?.textContent === "Saved"');
        assert.equal(await evaluate('fixture.savedHotkeys.newSession'), 'CmdOrCtrl+Alt+J');
        await captureReplay('settings-hotkey-labels');

        await evaluate('document.querySelector(".settings-modal-header button").click()');
        await waitFor('!document.querySelector(".settings-modal")');
        await waitFor(settingsOpener);

        await evaluate('fixture.settingsOpener=document.activeElement;document.activeElement.click()');
        await waitFor(inSettings);
        await evaluate('Array.from(document.querySelectorAll(".settings-nav-button")).find(button=>button.textContent==="Coding tools").click()');
        await waitFor('document.querySelector(' + javascriptLiteral(healthySwitch) + ')');
        assert.deepEqual(await evaluate('fixture.toolSaves'), [], 'closing Settings discarded the draft-only tool disable');
        await evaluate('fixture.quotaUnavailable = false; fixture.deferQuotaRefresh = true; document.querySelector(".settings-tool-usage button").click()');
        await waitFor('typeof fixture.releaseQuota === "function"');

        await win.setContentSize(640,700);
        await waitFor('!fixture.settingsOpener.isConnected && document.querySelector(".shell-navigation-menu > summary")');
        win.webContents.sendInputEvent({type:'keyDown',keyCode:'Escape'});
        win.webContents.sendInputEvent({type:'keyUp',keyCode:'Escape'});
        await waitFor('!document.querySelector(".settings-modal")');
        await waitFor('document.activeElement.matches(".shell-navigation-menu > summary")');
        await waitFor('fixture.quotaSignal.aborted');
        await evaluate('fixture.lifecycle({state:"opening"}); fixture.lifecycle({state:"ready",workspace:{path:"/tmp/next-workspace",workspaceIdentity:"/tmp/next-workspace",lastActiveSessionId:null,activeHarnessIds:["codex","generic-shell"]},historyDiagnostic:null});fixture.releaseQuota()');
        await waitFor('document.querySelector(".shell-navigation-menu > summary")');
        await evaluate('document.querySelector(".shell-navigation-menu > summary").click();document.querySelector("[data-shell-settings]").click()');
        await waitFor('document.querySelector(".settings-tool-usage")?.textContent.includes("Select Refresh to check remaining allowance.")');
        assert.doesNotMatch(await evaluate('document.querySelector(".settings-tool-usage").textContent'), /75% remaining/);
        return;
      } else if (scenario === 'app-review-nav-shortcuts') {
        const selected = id => `document.querySelector('[data-session-id="${id}"]')?.dataset.selected === 'true'`;
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await waitFor(selected('created'));

        // 1. Review shortcut opens Review when an artifact is available.
        await evaluate('fixture.menu({ action: "focus", panelId: "review" })');
        await waitFor('document.querySelector("[data-shell-region=review]")?.textContent.includes("Current plan")');

        // 2. Changes shortcut opens Changes and repeats to close.
        await evaluate('fixture.menu({ action: "focus", panelId: "changes" })');
        await waitFor('document.querySelector("main [data-shell-region=utility]") && document.querySelector("[data-shell-command=changes]")?.getAttribute("aria-expanded") === "true"');
        await evaluate('fixture.menu({ action: "focus", panelId: "changes" })');
        await waitFor('!document.querySelector("main [data-shell-region=utility]")');

        // 3. Actions shortcut opens Actions and repeats to close.
        await evaluate('fixture.menu({ action: "focus", panelId: "actions" })');
        await waitFor('document.querySelector(".actions-overview")');
        await evaluate('fixture.menu({ action: "focus", panelId: "actions" })');
        await waitFor('!document.querySelector(".actions-overview")');

        // 4. Next action shortcut triggers two-step inspection without selecting another session.
        await evaluate('fixture.menu({ action: "focus", panelId: "next-action" })');
        await waitFor('document.activeElement?.dataset?.actionKey === "session:needs-sess"');
        assert.equal(await evaluate(selected('created')), true, 'two-step Next action must not select a terminal');

        // 5. Jump to next attention session cycles canonical order (needs_you -> blocked -> failed -> wrap) and closes inspector.
        await evaluate('fixture.menu({ action: "jump-to-next-attention-session" })');
        await waitFor(selected('needs-sess'));
        await waitFor('!document.querySelector(".actions-overview")');

        await evaluate('fixture.menu({ action: "jump-to-next-attention-session" })');
        await waitFor(selected('blocked-sess'));

        await evaluate('fixture.menu({ action: "jump-to-next-attention-session" })');
        await waitFor(selected('failed-sess'));

        await evaluate('fixture.menu({ action: "jump-to-next-attention-session" })');
        await waitFor(selected('needs-sess'));

        // 5b. Pressing Jump to next attention session while Jump to Session picker is open closes the picker and jumps.
        await evaluate('fixture.menu({ action: "jump-to-session" })');
        await waitFor('document.querySelector(".session-jump-dialog")');
        await evaluate('fixture.menu({ action: "jump-to-next-attention-session" })');
        await waitFor('!document.querySelector(".session-jump-dialog")');
        await waitFor(selected('blocked-sess'));

        // 5c. Blocking modals (e.g. Settings) suppress all 5 navigation/triage shortcuts.
        await evaluate('document.querySelector("[data-shell-settings]").click()');
        await waitFor('document.querySelector(".settings-nav")');
        await evaluate('fixture.menu({ action: "jump-to-next-attention-session" }); fixture.menu({ action: "focus", panelId: "actions" }); fixture.menu({ action: "focus", panelId: "changes" }); fixture.menu({ action: "focus", panelId: "review" }); fixture.menu({ action: "focus", panelId: "next-action" });');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        assert.equal(await evaluate(selected('blocked-sess')), true, 'blocking modal suppresses jump-to-next-attention-session');
        assert.equal(await evaluate('!!document.querySelector(".actions-overview")'), false, 'blocking modal suppresses Actions/Next action');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'), false, 'blocking modal suppresses Review');
        await evaluate('document.querySelector("[aria-label=\\"Close settings\\"]").click()');
        await waitFor('!document.querySelector(".settings-nav")');

        // 6. When no live session needs attention, emit brief status notice without switching sessions;
        //    Changes is a no-op without repoRoot/branch or when worktree is removed; Review is a no-op without an openable plan.
        await evaluate('fixture.sessionList=fixture.sessionList.map(s=>({...s,attention:"working",hasOpenablePlan:false,repoRoot:null,branch:null}));fixture.lifecycle({state:"ready",workspace:{path:"/tmp/test",workspaceIdentity:"/tmp/test",lastActiveSessionId:"created",activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor(selected('created'));
        await evaluate('fixture.menu({ action: "jump-to-next-attention-session" })');
        await waitFor('document.querySelector(".toast")?.textContent.includes("No live sessions need attention.")');
        assert.equal(await evaluate(selected('created')), true);

        await evaluate('fixture.menu({ action: "focus", panelId: "changes" }); fixture.menu({ action: "focus", panelId: "review" })');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        assert.equal(await evaluate('!!document.querySelector("main [data-shell-region=utility]")'), false, 'Changes shortcut must stay unavailable without a Git repo/branch');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'), false, 'Review shortcut must stay a no-op without an openable plan');

        await evaluate('fixture.sessionList=fixture.sessionList.map(s=>({...s,repoRoot:"/tmp/test",branch:"feature",managedWorktree:{path:"/tmp/wt",branch:"feature",cleanupStatus:"removed"}}));fixture.lifecycle({state:"ready",workspace:{path:"/tmp/test",workspaceIdentity:"/tmp/test",lastActiveSessionId:"created",activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor(selected('created'));
        await evaluate('fixture.menu({ action: "focus", panelId: "changes" })');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        assert.equal(await evaluate('!!document.querySelector("main [data-shell-region=utility]")'), false, 'Changes shortcut must stay unavailable when managed worktree is removed');
        return;
      } else if (scenario === 'app-review-inert-improvement') {
        let firstAdviceCase=true;
        for (const version of [2,3]) for (const intent of ['implementation','investigation']) {
          if(!firstAdviceCase)await fresh();
          firstAdviceCase=false;
          await evaluate('(()=>{fixture.recommendation.assessment.improvementReference.version='+version+';'+(version===3?'Object.assign(fixture.recommendation,{protocolVersion:3,verificationStatus:"unverified"})':'delete fixture.recommendation.verificationStatus')+'})()');
          await waitFor('fixture.runtime()?.terminal.element?.isConnected');
          await evaluate('fixture.recommendation.assessment.improvementReference.intent='+javascriptLiteral(intent));
          await evaluate('fixture.menu({action:"focus",panelId:"recommendations"})');
          await waitFor('document.querySelector(".recommendation-card")');
          assert.equal(await evaluate('document.querySelector(".recommendation-card").textContent.includes(fixture.hostile)'),true);
          const card=await evaluate('document.querySelector(".recommendation-card").textContent');
          const warning='Checks remain unverified. Run the proposed validation before relying on it.';
          if(version===3){assert.ok(card.includes(warning));assert.ok(card.indexOf(warning)<card.indexOf(await evaluate('fixture.hostile')));}
          assert.equal(await evaluate('!!document.querySelector("img[data-inert-probe]") || !!window.modelScriptRan'),false);
          assert.deepEqual(await evaluate('fixture.accepted'),[]);
          assert.deepEqual(await evaluate('fixture.input'),[]);
          await waitFor('document.querySelector(".recommendation-fix")');
          assert.deepEqual(await evaluate('fixture.accepted'),[]);
          await evaluate('document.querySelector(".recommendation-fix").click()');
          await waitFor('document.activeElement.id==="fix-with-ai-prompt"');
          assert.equal(await evaluate('document.querySelector("#fix-with-ai-target-session").value'), 'created');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab',modifiers:['shift']});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab',modifiers:['shift']});
          await waitFor('document.activeElement.id==="fix-with-ai-target-session"');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab',modifiers:['shift']});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab',modifiers:['shift']});
          await waitFor('document.activeElement.matches(".new-session-confirm")');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab'});
          await waitFor('document.activeElement.id==="fix-with-ai-target-session"');
          assert.equal(await evaluate('document.querySelector("#fix-with-ai-prompt").readOnly'),true);
          const preview=await evaluate('document.querySelector("#fix-with-ai-prompt").value');
          assert.match(preview,/GET \/taskmaster\/recommendations\/recommendation-inert/);
          assert.doesNotMatch(preview,/MODEL_|data-inert-probe|pnpm test/);
          if(version===3){assert.match(preview,/Checks remain unverified/);assert.match(preview,/X-OrkWorks-Advice-Protocol: 3/);}
          if(intent==='investigation')assert.match(preview,/Do not edit files/);
          assert.deepEqual(await evaluate('fixture.accepted'),[]);
          await evaluate('document.querySelector("[role=dialog] .new-session-confirm").click()');
          await waitFor('fixture.accepted.length===1');
          assert.deepEqual(await evaluate('fixture.accepted'),[['recommendation-inert',{sessionId:'created'}]]);
          assert.deepEqual(await evaluate('fixture.input'),[]);
          assert.deepEqual(await evaluate('fixture.errors'),[]);
        }
        await fresh();
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await evaluate('fixture.menu({action:"focus",panelId:"recommendations"})');
        await waitFor('document.querySelector(".recommendation-expand")');
        await evaluate('document.querySelector(".recommendation-expand").click()');
        await waitFor('document.querySelector(".recommendation-fix")');
        await evaluate('document.querySelector(".recommendation-fix").click()');
        await waitFor('document.activeElement.id==="fix-with-ai-prompt"');
        await evaluate('fixture.fixPrompt = document.activeElement; fixture.menu({action:"getting-started"})');
        await waitFor('document.querySelector("dialog:modal")?.innerText.includes("Getting Started")');
        win.webContents.sendInputEvent({type:'keyDown',keyCode:'Escape'});
        win.webContents.sendInputEvent({type:'keyUp',keyCode:'Escape'});
        await waitFor('!fixture.fixPrompt.isConnected || !document.querySelector("dialog:modal")');
        assert.equal(await evaluate('document.activeElement === fixture.fixPrompt'), true, 'Escape closes only Help and restores the original Fix with AI prompt');
        await evaluate('fixture.menu({ action: "jump-to-session" })');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        assert.equal(await evaluate('!!document.querySelector(".session-jump-dialog")'), false,
          'Jump to Session cannot open over the fix confirmation');
        assert.equal(await evaluate('document.activeElement.id'), 'fix-with-ai-prompt');
        await evaluate('document.querySelector("[data-session-id=other] .session-row-select").click()');
        await waitFor('document.querySelector("[data-session-id=other]")?.dataset.selected === "true"');
        assert.equal(
          await evaluate('document.querySelector("#fix-with-ai-target-session").value'),
          'created',
          'background selection change must not redirect the chosen target session',
        );
        await evaluate('(() => { const el = document.querySelector("#fix-with-ai-target-session"); Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value").set.call(el, "other"); el.dispatchEvent(new Event("change", { bubbles: true })); })()');
        await waitFor('document.querySelector("#fix-with-ai-target-session").value === "other"');
        await evaluate('document.querySelector("[role=dialog] .new-session-confirm").click()');
        await waitFor('fixture.accepted.length === 1');
        assert.deepEqual(
          await evaluate('fixture.accepted'),
          [['recommendation-inert', { sessionId: 'other' }]],
          'explicit target-session selection sends the fix to that exact live session',
        );
        assert.deepEqual(await evaluate('fixture.input'), []);

        // Workspace Recommendations stay reachable on a generic-shell selection,
        // Fix with AI requires explicit choice of a live coding-tool session,
        // assessment/approval-gated recommendations omit Draft in New session…,
        // and eligible ordinary unbound recommendations prefill the ordinary composer without calling accept or starting a session.
        await fresh();
        await evaluate('fixture.sessionList=[{...fixture.sessionList[0],harnessId:"generic-shell",harness:"generic-shell"},{...fixture.sessionList[1],harnessId:"codex",harness:"Codex"}];fixture.lifecycle({state:"ready",workspace:{path:"/tmp/test",workspaceIdentity:"/tmp/test",lastActiveSessionId:"created",activeHarnessIds:["codex","generic-shell"]},historyDiagnostic:null})');
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await waitFor('!!document.querySelector("[data-shell-command=recommendations]")');
        await evaluate('document.querySelector("[data-shell-command=recommendations]").click()');
        await waitFor('document.querySelector(".recommendation-fix")');
        assert.equal(
          await evaluate('!!document.querySelector(".recommendation-draft-session")'),
          false,
          'legacy assessment/approval-gated recommendation must not expose Draft in New session…',
        );
        await evaluate('document.querySelector(".recommendation-fix").click()');
        await waitFor('document.activeElement.id==="fix-with-ai-target-session"');
        assert.equal(await evaluate('document.querySelector("#fix-with-ai-target-session").value'), '');
        assert.equal(await evaluate('document.querySelector("[role=dialog] .new-session-confirm").disabled'), true);
        assert.deepEqual(
          await evaluate('Array.from(document.querySelectorAll("#fix-with-ai-target-session option")).map(o=>o.value)'),
          ['', 'other'],
          'only live coding-tool sessions are offered as Fix with AI targets',
        );
        await evaluate('document.querySelector("[role=dialog] .new-session-cancel").click()');
        await waitFor('!document.querySelector("[role=dialog]")');

        // Now load an eligible ordinary unbound Brain recommendation and verify Draft in New session….
        await evaluate('fixture.recommendation={...fixture.recommendation,id:"recommendation-ordinary",title:"Ordinary unbound fix",dedupeKey:"brain:v2:verification:ordinary",requiresApproval:false,targetSessionId:null,assessment:null,completionPacket:null};fixture.lifecycle({state:"ready",workspace:{path:"/tmp/test",workspaceIdentity:"/tmp/test",lastActiveSessionId:"created",activeHarnessIds:["codex","generic-shell"]},historyDiagnostic:null})');
        await waitFor('!!document.querySelector("[data-shell-command=recommendations]")');
        await evaluate('document.querySelector("[data-shell-command=recommendations]").click()');
        await waitFor('document.querySelector(".recommendation-draft-session")');
        await evaluate('document.querySelector(".recommendation-draft-session").click()');
        await waitFor('document.querySelector("#nsd-prompt")');
        const draftPrompt = await evaluate('document.querySelector("#nsd-prompt").value');
        assert.match(draftPrompt, /GET \/taskmaster\/recommendations\/recommendation-ordinary/);
        assert.match(draftPrompt, /\{"indirect":true,"summary":"\.\.\."\}/);
        assert.equal(await evaluate('!!document.querySelector("[data-recommendation-draft-summary]")'), true);
        assert.equal(
          await evaluate('Array.from(document.querySelectorAll("#nsd-harness option")).some(o=>o.value==="generic-shell")'),
          false,
          'Draft in New session… must not offer generic-shell as a target coding tool',
        );
        assert.deepEqual(await evaluate('fixture.accepted'), [], 'Draft in New session… must never call accept');
        assert.equal(await evaluate('fixture.posts'), 0, 'Draft in New session… must never auto-start a session');
        return;
      } else if (scenario === 'app-review-terminal-fill') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        assert.equal(
          await evaluate('getComputedStyle(document.querySelector(".terminal-container"), "::before").backgroundImage'),
          'none',
          'no watermark is painted beneath the live terminal grid',
        );
        await evaluate('document.getElementById("root").style.height="100vh"');
        const density = await evaluate(`new Promise(resolve=>{
          const term=fixture.runtime().terminal;
          const configured=term.options.lineHeight;
          const rowHeight=()=>term.element.querySelector('.xterm-screen').getBoundingClientRect().height/term.rows;
          const configuredHeight=rowHeight();
          term.options.lineHeight=1;
          requestAnimationFrame(()=>requestAnimationFrame(()=>{
            const baseHeight=rowHeight();
            term.options.lineHeight=configured;
            requestAnimationFrame(()=>requestAnimationFrame(()=>resolve({configuredHeight,baseHeight})));
          }));
        })`);
        assert.ok(density.baseHeight>0,'row density is measured from a visible terminal grid');
        assert.ok(density.configuredHeight>=density.baseHeight,'row spacing retains the natural glyph height');
        assert.ok(density.configuredHeight<=density.baseHeight*1.25,'coding-tool rows stay within 25% of the natural terminal grid: '+JSON.stringify(density));
        await evaluate('new Promise(resolve=>fixture.runtime().terminal.write(Array.from({length:80},(_,i)=>"  Checking workspace item "+(i+1)).concat(["", "$ pnpm check", "  Typecheck passed", "  Tests passed", "", "Ready for the next task.", ""]).join(String.fromCharCode(13,10)),resolve))');
        await evaluate('fixture.runtime().terminal.focus()');
        for (const [width,height] of [[1280,700],[910,633],[640,511]]) {
          win.setContentSize(width,height);
          await waitFor('innerWidth==='+width+' && innerHeight==='+height);
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          const bounds = await evaluate(`(()=>{
            const main=document.querySelector('.shell-main').getBoundingClientRect();
            const shell=document.querySelector('.terminal-shell').getBoundingClientRect();
            const separator=document.querySelector('.shell-grid > .shell-region-separator');
            const seam=separator?.getBoundingClientRect();
            const resizable=seam ? document.elementFromPoint(seam.left+seam.width/2,shell.top+1)===separator : true;
            const host=document.querySelector('.terminal-container');
            const container=host.getBoundingClientRect();
            const style=getComputedStyle(host);
            const padding=['Left','Right','Top','Bottom'].map(side=>parseFloat(style['padding'+side]));
            const content={left:container.left+padding[0],right:container.right-padding[1],top:container.top+padding[2],bottom:container.bottom-padding[3]};
            const viewport=document.querySelector('.xterm-viewport').getBoundingClientRect();
            const screen=document.querySelector('.xterm-screen').getBoundingClientRect();
            return {windowHeight:innerHeight,main:main.toJSON(),shell:shell.toJSON(),container:container.toJSON(),padding,content,viewport:viewport.toJSON(),screen:screen.toJSON(),seam:seam?.toJSON(),resizable};
          })()`);
          // Check the painted remainder before geometry, so this catches the black strip directly.
          const screenshot=await win.webContents.capturePage();
          const scale=screenshot.getSize().width/await evaluate('innerWidth');
          const x=(bounds.viewport.left+bounds.viewport.right)/2;
          for (const y of [bounds.viewport.bottom-1,bounds.container.bottom-1]) {
            const pixel=[...screenshot.crop({x:Math.floor(x*scale),y:Math.floor(y*scale),width:1,height:1}).toBitmap().subarray(0,3)];
            assert.ok(pixel.every((channel,index)=>Math.abs(channel-[25,19,17][index])<=1),'terminal remainder and inner spacing share the graphite background (BGRA): '+pixel);
          }
          assert.ok(Math.abs(bounds.main.bottom-bounds.windowHeight)<1,'main pane reaches the resized window bottom without clipping');
          assert.ok(bounds.padding.every(value=>value>0&&value<=12&&value===bounds.padding[0]),'terminal content has even modest breathing room');
          for (const edge of ['left','right','top','bottom']) {
            assert.ok(Math.abs(bounds.container[edge]-bounds.shell[edge])<1,'terminal fills shell '+edge);
            assert.ok(Math.abs(bounds.viewport[edge]-bounds.content[edge])<1,'viewport fills the padded content box '+edge);
          }
          for (const edge of ['right','bottom']) {
            assert.ok(Math.abs(bounds.shell[edge]-bounds.main[edge])<1,'terminal reaches main pane '+edge);
          }
          assert.ok(Math.abs(bounds.shell.left-(bounds.seam?.left??bounds.main.left))<1,'terminal reaches the Sessions divider without a gutter');
          assert.equal(bounds.resizable,true,'terminal seam preserves the resize hit target');
          if (bounds.seam) {
            const y=bounds.container.top+1;
            for(let x=bounds.seam.left;x<bounds.seam.right;x++) {
              const pixel=[...screenshot.crop({x:Math.floor((x+0.5)*scale),y:Math.floor(y*scale),width:1,height:1}).toBitmap().subarray(0,3)];
              assert.ok(pixel.every((channel,index)=>Math.abs(channel-[25,19,17][index])<=1),'terminal background covers resize strip: '+pixel);
            }
          }
          assert.ok(bounds.screen.right<=bounds.content.right+1,'fitted columns stay inside terminal content');
          assert.ok(bounds.screen.bottom<=bounds.content.bottom+1,'fitted rows stay inside terminal content');
          // Keep the static synthetic output at its newest rows in the preview.
          await evaluate('fixture.runtime().terminal.scrollToBottom()');
          await captureReplay('terminal-polish-'+width);
        }
        const scrollbar = 'document.querySelector(".xterm-scrollable-element > .scrollbar.vertical")';
        await waitFor(scrollbar + '?.classList.contains("fade")');
        assert.equal(await evaluate('getComputedStyle(' + scrollbar + ').pointerEvents'), 'none');
        await evaluate('document.documentElement.dataset.platform="win32"');
        await waitFor('getComputedStyle(' + scrollbar + ').opacity === "1"');
        const thumb = await evaluate(`(() => {
          const slider = (${scrollbar}).querySelector('.slider');
          const rect = slider.getBoundingClientRect();
          const x = Math.round(rect.x + rect.width / 2);
          const y = Math.round(rect.y + rect.height / 2);
          return { x, y, hit: document.elementFromPoint(x, y) === slider };
        })()`);
        assert.equal(thumb.hit, true, 'the idle Windows scrollbar thumb can be grabbed');
        const {x,y} = thumb;
        win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,x,y});
        await waitFor(scrollbar + '?.querySelector(".slider.active")');
        win.webContents.sendInputEvent({type:'mouseMove',x,y:y-60,modifiers:['leftbuttondown']});
        await waitFor('fixture.runtime().terminal.buffer.active.viewportY < fixture.runtime().terminal.buffer.active.baseY');
        win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,x,y:y-60});
        await evaluate('fixture.runtime().terminal.scrollToBottom()');
        await captureReplay('terminal-fill');
        await evaluate('fixture.runtime().terminal.reset()');
        await waitFor('fixture.runtime().terminal.buffer.active.baseY === 0 && getComputedStyle(' + scrollbar + ').pointerEvents === "none"');
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-replay') {
        // Real App -> TerminalPanel -> HistoricalTerminal -> xterm. Only the
        // backend/bridge/PTY boundary is synthetic, as in the other app flows.
        const snapshot = `(() => {
          const container = document.querySelector('.terminal-container');
          const terminal = container?.querySelector('.xterm');
          const screen = terminal?.querySelector('.xterm-screen');
          if (!screen) return null;
          const box = container.getBoundingClientRect();
          const style = getComputedStyle(container);
          return {
            rows: [...terminal.querySelectorAll('.xterm-rows > div')].map(row=>row.textContent),
            natural: [parseFloat(terminal.style.width), parseFloat(terminal.style.height)],
            screen: screen.getBoundingClientRect().toJSON(),
            content: {left:box.left+parseFloat(style.paddingLeft),top:box.top+parseFloat(style.paddingTop),
              right:box.right-parseFloat(style.paddingRight),bottom:box.bottom-parseFloat(style.paddingBottom)},
            scale: new DOMMatrixReadOnly(getComputedStyle(terminal).transform).a,
          };
        })()`;
        const assertReplay = async natural => {
          const view = await evaluate(snapshot);
          assert.equal(await evaluate('document.querySelector(".historical-terminal-size").textContent'), 'Recorded at 120 × 40');
          assert.equal(view.rows.length, 40, 'recorded rows survive container resizing');
          assert.equal(view.rows[0], '0123456789'.repeat(12), 'all 120 columns stay on the first row');
          assert.equal(view.rows[1].trim(), 'Z', 'column 121 wraps onto the second row');
          assert.equal(view.rows[2].trim(), 'second-row');
          assert.equal(view.rows[39].trim(), 'last-row', 'absolute row addressing keeps the recorded grid');
          assert.ok(view.natural.every(size=>size>0), 'a positive natural size was measured');
          if (natural) assert.deepEqual(view.natural, natural, 'resize scales rather than reflows the grid');
          assert.ok(view.scale>0 && view.scale<=1, 'replay only shrinks');
          assert.ok(view.screen.width>0 && view.screen.height>0, 'replay remains visible');
          for (const edge of ['left','top']) assert.ok(view.screen[edge]>=view.content[edge]-1, edge+' fits content');
          for (const edge of ['right','bottom']) assert.ok(view.screen[edge]<=view.content[edge]+1, edge+' fits content');
          return view;
        };
        const historicalColors = `(() => {
          const background = getComputedStyle(document.documentElement).getPropertyValue('--term-bg').trim();
          const rgb = color => color.startsWith('#')
            ? [1, 3, 5].map(i => parseInt(color.slice(i, i + 2), 16))
            : color.match(/\\d+/g).slice(0, 3).map(Number);
          const luminance = color => rgb(color).map(n => n/255).map(n => n <= .04045 ? n/12.92 : ((n+.055)/1.055)**2.4)
            .reduce((sum, n, i) => sum + n*[.2126,.7152,.0722][i],0);
          return ['contrast-code', 'contrast-add', 'contrast-remove', 'contrast-ansi'].map(text => {
            const span = [...document.querySelectorAll('.terminal-container .xterm-rows span')].find(node => node.textContent.includes(text));
            const style = getComputedStyle(span);
            const a = luminance(style.color);
            const b = luminance(style.backgroundColor === 'rgba(0, 0, 0, 0)' ? background : style.backgroundColor);
            return { text, color: style.color, contrast: (Math.max(a,b)+.05)/(Math.min(a,b)+.05) };
          });
        })()`;
        const assertLightContrast = async () => {
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          for (const color of await evaluate(historicalColors)) {
            assert.ok(color.contrast >= 4.5, `${color.text} contrast: ${color.contrast}`);
          }
        };
        for (const initiallyHidden of [false, true]) {
          if (initiallyHidden) await fresh();
          await evaluate('document.documentElement.dataset.platform="win32"');
          await evaluate(`fixture.appearance(${initiallyHidden ? '"light"' : '"dark"'})`);
          await waitFor('document.querySelector("[data-session-id=other] .session-row-select")');
          await evaluate('document.querySelector("[data-session-id=other] .session-row-select").click()');
          await waitFor('!!fixture.releaseReplay');
          if (initiallyHidden) await evaluate('document.querySelector(".terminal-shell").style.display="none"');
          await evaluate('fixture.releaseReplay()');
          await waitFor('document.querySelector(".historical-terminal-size")');
          if (initiallyHidden) {
            // Let the real observer/render callbacks see the zero-size mount.
            await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
            assert.equal(await evaluate('document.querySelector(".xterm-screen").getBoundingClientRect().width'), 0);
            await captureReplay('initially-hidden');
            await evaluate('document.querySelector(".terminal-shell").style.removeProperty("display")');
          }
          await waitFor(`(${snapshot})?.natural.every(size=>Number.isFinite(size)) && (${snapshot})?.rows.some(row=>row.trim()==="last-row")`);
          // The recorded-size label changes the content box after the first
          // render. Wait for ResizeObserver to fit that final layout too.
          await waitFor(`(${snapshot}).screen.right<=(${snapshot}).content.right+1 && (${snapshot}).screen.bottom<=(${snapshot}).content.bottom+1`);
          const original = await assertReplay();
          if (!initiallyHidden) {
            assert.equal((await evaluate(historicalColors))[0].color, 'rgb(205, 214, 244)');
            await evaluate('fixture.appearance("light")');
          }
          await assertLightContrast();
          await evaluate('fixture.appearance("light", "primer")');
          await assertLightContrast();
          await evaluate('fixture.appearance("light", "phosphor", false)');
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          assert.equal((await evaluate(historicalColors))[0].color, 'rgb(205, 214, 244)');
          const scrollbar = 'document.querySelector(".terminal-container .scrollbar.vertical")';
          await waitFor(scrollbar + '?.classList.contains("fade")');
          await waitFor('getComputedStyle(' + scrollbar + ').opacity === "1"');
          assert.equal(await evaluate('getComputedStyle(' + scrollbar + ').pointerEvents'), 'auto',
            'historical replay keeps its idle Windows scrollbar available');
          const label = initiallyHidden ? 'revealed' : 'visible';
          await captureReplay(label + '-wide');
          await evaluate('Object.assign(document.querySelector(".terminal-shell").style,{width:"360px",height:"240px",flex:"none"});void 0');
          await waitFor(`(${snapshot}).screen.right<=(${snapshot}).content.right+1 && (${snapshot}).screen.bottom<=(${snapshot}).content.bottom+1`);
          const narrow = await assertReplay(original.natural);
          assert.ok(narrow.scale<original.scale, 'smaller container changes the rendered scale');
          await captureReplay(label + '-narrow');
          await evaluate('document.querySelector(".terminal-shell").removeAttribute("style")');
          await waitFor(`(${snapshot}).scale===${original.scale}`);
          await assertReplay(original.natural);
          assert.deepEqual(await evaluate('fixture.errors'), []);
        }
        return;
      } else if (scenario === 'app-review-branch-recovery') {
        await click('details');
        await waitFor('document.querySelector(".branch-documents > summary")');
        await evaluate('document.querySelector(".branch-documents > summary").click()');
        await waitFor('document.querySelector("[data-document-reset]")');
        const press = keyCode => {
          win.webContents.sendInputEvent({type:'keyDown',keyCode});
          win.webContents.sendInputEvent({type:'keyUp',keyCode});
        };
        const resetFocused = 'document.activeElement.hasAttribute("data-document-reset")';
        await evaluate('document.querySelector("[data-document-reset]").focus()');
        press('Space');
        await waitFor('document.activeElement.hasAttribute("data-document-reset-cancel")');
        assert.match(await evaluate('document.querySelector("[role=alertdialog]").textContent'), /both|Both/);
        assert.match(await evaluate('document.querySelector("[role=alertdialog]").textContent'), /feature/);
        press('Space');
        await waitFor('!document.querySelector("[role=alertdialog]")');
        assert.equal(await evaluate(resetFocused), true, 'Cancel returns focus to the reset button');
        assert.equal(await evaluate('fixture.documentResets.length'), 0);
        press('Space');
        await waitFor('document.activeElement.hasAttribute("data-document-reset-cancel")');
        press('Tab');
        await waitFor('document.activeElement.hasAttribute("data-document-reset-confirm")');
        press('Escape');
        await waitFor('!document.querySelector("[role=alertdialog]")');
        assert.equal(await evaluate(resetFocused), true, 'Escape dismisses only the confirmation and returns focus');
        assert.equal(await evaluate('fixture.documentResets.length'), 0);
        await evaluate('document.querySelector("[data-document-reset]").click()');
        await evaluate('fixture.sessionList=fixture.sessionList.map((s,i)=>i===0?{...s,planDocuments:{...s.planDocuments,recoveryId:"b".repeat(64)}}:s);document.querySelector("[data-document-retry]").click()');
        await waitFor('!document.querySelector("[role=alertdialog]")');
        await evaluate('fixture.sessionList=fixture.sessionList.map((s,i)=>i===0?{...s,planDocuments:{...s.planDocuments,recoveryId:"a".repeat(64)}}:s);document.querySelector("[data-document-retry]").click()');
        await waitFor('document.querySelector("[data-document-reset]")');
        await evaluate('document.querySelector("[data-document-reset]").click()');
        await evaluate('document.querySelector("[data-document-reset-confirm]").click();document.querySelector("[data-document-reset-confirm]")?.click()');
        await waitFor('fixture.documentResets.length===1 && !!fixture.rejectDocumentReset');
        assert.equal(await evaluate('document.querySelector("[data-document-reset-confirm]").disabled'), true);
        await evaluate('fixture.rejectDocumentReset(new Error("storage uncertain"))');
        await waitFor('document.querySelector(".branch-documents [role=alert]")');
        assert.match(await evaluate('document.querySelector(".branch-documents [role=alert]").textContent'), /refresh|Refresh/);
        await evaluate('document.querySelector("[data-document-reset]").click()');
        await evaluate('document.querySelector("[data-document-reset-confirm]").click()');
        await waitFor('fixture.documentResets.length===2 && !!fixture.finishDocumentReset');
        await evaluate('fixture.sessionList[0].planDocuments={branch:"feature",sharedSessions:2,steps:[{kind:"design",available:true,pinned:false,title:"Recovered design"}]};fixture.finishDocumentReset()');
        await waitFor('document.querySelector(".branch-documents")?.textContent.includes("Recovered design")');
        assert.equal(await evaluate('!!document.querySelector("[data-document-reset]")'), false);
        assert.deepEqual(await evaluate('fixture.documentResets'), [['created','a'.repeat(64)],['created','a'.repeat(64)]]);
        assert.equal(await evaluate('fixture.prompts'), 0);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-review-branch-documents') {
        await waitFor('document.querySelector("[data-shell-selected-session]") || fixture.sessionList.length===2');
        await click('details');
        await waitFor('document.querySelector("[data-document-kind=design]")');
        assert.equal(await evaluate('document.querySelector(".branch-documents").open'), false);
        assert.equal(await evaluate('document.querySelector("[data-document-kind=design]").checkVisibility()'), false);
        if (process.env.ORKWORKS_CAPTURE_BRANCH_DOCUMENTS) {
          const {writeFileSync}=await import('node:fs');
          writeFileSync(process.env.ORKWORKS_CAPTURE_BRANCH_DOCUMENTS.replace('.png','-collapsed.png'),(await win.webContents.capturePage()).toPNG());
        }
        await evaluate('document.querySelector(".branch-documents > summary").click()');
        await waitFor('document.querySelector("[data-document-kind=design]").checkVisibility()');
        assert.equal(await evaluate('document.querySelector(".branch-documents .session-menu-icon").getBoundingClientRect().left === document.querySelector("[data-session-activity] .session-menu-icon").getBoundingClientRect().left'), true);
        await evaluate('document.querySelector(".branch-documents > summary").click()');
        await waitFor('!document.querySelector("[data-document-kind=design]").checkVisibility()');
        await evaluate('document.querySelector(".branch-documents > summary").click()');
        await waitFor('document.querySelector("[data-document-kind=design]").checkVisibility()');
        assert.deepEqual(await evaluate('[...document.querySelectorAll(".branch-document-label")].map(el=>el.textContent)'), ['Design / specification','Implementation plan']);
        const appearance = await evaluate('[document.documentElement.getAttribute("data-theme"), document.documentElement.getAttribute("data-palette")]');
        const focusSelectors = ['.branch-documents > summary', '.branch-document-open', '[data-session-activity]', '.session-info > summary'];
        // The hidden window may omit focus-visible, so apply only the paint state.
        win.webContents.debugger.attach('1.3');
        try {
          await win.webContents.debugger.sendCommand('DOM.enable');
          await win.webContents.debugger.sendCommand('CSS.enable');
          const {root}=await win.webContents.debugger.sendCommand('DOM.getDocument');
          for (const selector of focusSelectors) {
            const {nodeId}=await win.webContents.debugger.sendCommand('DOM.querySelector',{nodeId:root.nodeId,selector});
            assert.ok(nodeId, selector);
            await win.webContents.debugger.sendCommand('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:['focus-visible']});
          }
          const paletteDetails = await evaluate(`(() => {
            const root = document.documentElement;
            const probe = document.createElement('span');
            probe.hidden = true;
            document.body.append(probe);
            const token = name => {
              probe.style.color = 'var(--' + name + ')';
              return getComputedStyle(probe).color;
            };
            const style = selector => getComputedStyle(document.querySelector(selector));
            try {
              const samples = [];
              for (const palette of fixture.appearancePalettes) {
                for (const mode of ['dark', 'light']) {
                  Object.assign(root.dataset, {theme: mode, palette});
                  const outlines = ${javascriptLiteral(focusSelectors)}.map(selector => {
                    const s = style(selector);
                    return [s.outlineColor, s.outlineStyle, s.outlineWidth, s.outlineOffset];
                  });
                  const icon = style('.branch-documents .session-menu-icon');
                  samples.push({
                    palette, mode, outlines,
                    focus: token('accent-focus'),
                    colors: [
                      style('.branch-document-open').color,
                      style('.branch-document-label').color,
                      style('.branch-document-steps').borderTopColor,
                      icon.backgroundColor, icon.borderTopColor,
                      style('.session-info > summary').color,
                    ],
                    expectedColors: [
                      token('text-primary'), token('text-secondary'), token('border-default'),
                      token('surface-2'), token('border-subtle'), token('text-muted'),
                    ],
                  });
                }
              }
              return samples;
            } finally {
              probe.remove();
            }
          })()`);
          assert.equal(paletteDetails.length, 16);
          for (const sample of paletteDetails) {
            const context = sample.palette + ' ' + sample.mode;
            if (sample.palette === 'high-contrast' && sample.mode === 'dark') {
              assert.equal(sample.focus, 'rgb(255, 211, 61)', context + ' focus token');
            }
            for (const [index, selector] of focusSelectors.entries()) {
              assert.deepEqual(sample.outlines[index], [sample.focus, 'solid', '2px', '-2px'], context + ' ' + selector);
            }
            assert.deepEqual(sample.colors, sample.expectedColors, context + ' Details text, surfaces and borders');
          }
        } finally {
          win.webContents.debugger.detach();
          await evaluate(`(() => {
            const root=document.documentElement;
            for (const [attribute,value] of Object.entries({'data-theme':${javascriptLiteral(appearance[0])},'data-palette':${javascriptLiteral(appearance[1])}})) {
              if (value===null) root.removeAttribute(attribute);
              else root.setAttribute(attribute,value);
            }
          })()`);
        }

        await evaluate('fixture.previewMarkup="# Design document\\n\\n[local](../other.md) ![remote image](https://example.com/remote.png) <script>window.previewScriptRan=true</script>"');
        await evaluate('document.querySelector("[data-document-preview=design]").click()');
        await waitFor('document.querySelector("[data-shell-region=inspector] [data-document-preview-content]")?.textContent.includes("Design document")');
        assert.equal(await evaluate('document.querySelector("[data-document-preview-content] img")'), null);
        assert.equal(await evaluate('document.querySelectorAll("[data-document-preview-content] .document-preview-inert-link").length'), 2);
        assert.equal(await evaluate('window.previewScriptRan || false'), false);
        await evaluate('fixture.previewMarkup="# Design document\\n\\n[Jump](#target-heading) [Punctuated](#a--b) [Relative](../other.md) `inline code`\\n\\n"+Array(100).fill("Filler paragraph").join("\\n\\n")+"\\n\\n## Target heading\\n\\n## A & B\\n\\n## Sessions List";document.querySelector("[data-document-refresh]").click()');
        await waitFor('document.querySelector("[data-document-preview-content] [data-preview-anchor=target-heading]")');
        const previewAppearance = await evaluate('[document.documentElement.getAttribute("data-theme"), document.documentElement.getAttribute("data-palette")]');
        const previewSelectors = ['[data-document-preview-content]', '[data-document-preview-content] a'];
        win.webContents.debugger.attach('1.3');
        try {
          await win.webContents.debugger.sendCommand('DOM.enable');
          await win.webContents.debugger.sendCommand('CSS.enable');
          const {root}=await win.webContents.debugger.sendCommand('DOM.getDocument');
          for (const selector of previewSelectors) {
            const {nodeId}=await win.webContents.debugger.sendCommand('DOM.querySelector',{nodeId:root.nodeId,selector});
            assert.ok(nodeId, selector);
            await win.webContents.debugger.sendCommand('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:['focus-visible']});
          }
          const previewPalettes = await evaluate(`(() => {
            const root = document.documentElement;
            const probe = document.createElement('span');
            probe.hidden = true;
            document.body.append(probe);
            const token = name => {
              probe.style.color = 'var(--' + name + ')';
              return getComputedStyle(probe).color;
            };
            const region = document.querySelector('[data-document-preview-content]');
            const style = selector => getComputedStyle(region.querySelector(selector));
            try {
              const samples = [];
              for (const palette of fixture.appearancePalettes) {
                for (const mode of ['dark', 'light']) {
                  Object.assign(root.dataset, {theme: mode, palette});
                  const content = getComputedStyle(region);
                  const link = style('a');
                  const inertLink = style('.document-preview-inert-link');
                  const code = style('code');
                  samples.push({
                    palette, mode,
                    colors: [content.color, style('h1').color, link.color, inertLink.color, code.color, code.backgroundColor],
                    expectedColors: [token('text-primary'), token('text-primary'), token('accent'), token('text-muted'), token('text-primary'), token('surface-2')],
                    outlines: [content, link].map(s => [s.outlineColor, s.outlineStyle, s.outlineWidth, s.outlineOffset]),
                    focus: token('accent-focus'),
                    cues: [region.getAttribute('aria-label'), region.tabIndex, region.querySelector('a').textContent,
                      region.querySelector('.document-preview-inert-link').tagName, inertLink.textDecorationStyle],
                  });
                }
              }
              return samples;
            } finally {
              probe.remove();
            }
          })()`);
          assert.equal(previewPalettes.length, 16);
          for (const sample of previewPalettes) {
            const context = sample.palette + ' ' + sample.mode;
            assert.deepEqual(sample.colors, sample.expectedColors, context + ' preview text, links and code');
            assert.deepEqual(sample.outlines, [[sample.focus, 'solid', '2px', '-2px'], [sample.focus, 'solid', '2px', '2px']], context + ' preview focus');
            assert.deepEqual(sample.cues, ['Document preview', 0, 'Jump', 'SPAN', 'dotted'], context + ' accessible region and inert-link cue');
          }
        } finally {
          win.webContents.debugger.detach();
          await evaluate(`(() => {
            const root = document.documentElement;
            const previous = ${javascriptLiteral(previewAppearance)};
            for (const [index, name] of ['data-theme', 'data-palette'].entries()) {
              if (previous[index] === null) root.removeAttribute(name);
              else root.setAttribute(name, previous[index]);
            }
          })()`);
        }
        assert.equal(await evaluate('document.querySelectorAll("#sessions-list").length'), 1);
        await evaluate('document.querySelector("[data-document-preview-content] a").click()');
        assert.equal(await evaluate('document.querySelector("[data-document-preview-content]").scrollTop > 0'), true);
        await evaluate('document.querySelector("[data-document-preview-content]").scrollTop=0;document.querySelectorAll("[data-document-preview-content] a")[1].click()');
        assert.equal(await evaluate('document.querySelector("[data-document-preview-content]").scrollTop > 0'), true, 'punctuated heading fragment scrolls locally');
        assert.equal(await evaluate('window.location.hash'), '');
        await evaluate('fixture.previewMarkup=null');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=terminal]")'), true);
        assert.equal(await evaluate('fixture.prompts'), 0);
        win.webContents.setZoomFactor(2);
        await waitFor('document.querySelector("[data-shell-region=utility] [data-document-preview-content]")?.textContent.includes("Design document")');
        assert.equal(await evaluate('!!fixture.runtime() && !fixture.runtime().disposed'), true);
        await evaluate('document.querySelector("[data-shell-region=utility] [data-shell-return]").click()');
        await waitFor('!!document.querySelector("[data-shell-region=terminal]")');
        await waitFor('document.activeElement?.getAttribute("data-shell-command")==="details"');
        win.webContents.setZoomFactor(1);
        await waitFor('document.querySelector(".shell-layout")?.dataset.mode!=="compact"');
        await click('details');
        await waitFor('document.querySelector("[data-document-kind=design]")');
        await evaluate('if(!document.querySelector(".branch-documents").open)document.querySelector(".branch-documents > summary").click()');
        await evaluate('document.querySelector("[data-document-preview=design]").click()');
        await waitFor('document.querySelector("[data-shell-region=inspector] [data-document-preview-content]")?.textContent.includes("Design document")');
        await evaluate('document.querySelector("[data-panel-more]")?.click()');
        await waitFor('document.querySelector("[data-shell-mode=details]")?.checkVisibility()');
        await evaluate('document.querySelector("[data-shell-mode=details]").click()');
        await waitFor('document.querySelector("[data-document-kind=design]")');
        await evaluate('fixture.documentKinds=[];fixture.documentSelectionIds=[];fixture.reads=[]');
        await evaluate('document.querySelector("[data-document-kind=design]").click()');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Design document")');
        assert.deepEqual(await evaluate('fixture.documentKinds'), ['design']);
        assert.equal(await evaluate('fixture.prompts'),0);
        await click('details');
        await evaluate('document.querySelector("[data-document-kind=implementation]").click()');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Implementation document")');
        assert.deepEqual(await evaluate('fixture.documentKinds'), ['design','implementation']);
        await evaluate('document.querySelector("[data-review-refresh]").click()');
        await waitFor('fixture.documentKinds.length===3');
        assert.equal(await evaluate('fixture.documentKinds[2]'),'implementation');
        await evaluate('document.querySelector("[data-review-request]").click()');
        await waitFor('fixture.prompts===1');
        assert.equal(await evaluate('fixture.promptKind'),'implementation');
        await evaluate('fixture.finishPrompt()');
        if (!await evaluate('!!document.querySelector("[data-document-kind=design]")')) await click('details');
        await waitFor('document.querySelector("[data-document-kind=design]")');
        await evaluate('fixture.deferRead=true;document.querySelector("[data-document-kind=design]").click()');
        await waitFor('fixture.documentKinds.length===4 && !!fixture.resolveRead');
        await evaluate('fixture.oldBranchRead=fixture.resolveRead;fixture.deferRead=false;fixture.sessionList[0]={...fixture.sessionList[0],branch:"next-work",planDocuments:{...fixture.sessionList[0].planDocuments,branch:"next-work"}}');
        await waitFor('fixture.documentKinds.length===5 && document.querySelector(".review-plan-content")?.textContent.includes("Implementation document")');
        await evaluate('fixture.oldBranchRead("# Stale prior branch design")');
        assert.equal(await evaluate('document.body.textContent.includes("Stale prior branch design")'),false);
        await evaluate('fixture.currentImplementation="# Newer implementation";fixture.sessionList[0]={...fixture.sessionList[0],planDocuments:{...fixture.sessionList[0].planDocuments,steps:fixture.sessionList[0].planDocuments.steps.map(step=>step.kind==="implementation"?{...step,title:"Newer implementation",selectionId:"b".repeat(64)}:step)}}');
        await waitFor('fixture.documentKinds.length===6 && document.querySelector(".review-plan-content")?.textContent.includes("Newer implementation")');
        assert.equal(await evaluate('fixture.documentSelectionIds.at(-1)'), 'b'.repeat(64));
        await evaluate('document.querySelector("[data-review-request]").click()');
        await waitFor('fixture.prompts===2');
        assert.equal(await evaluate('fixture.promptSelectionId'), 'b'.repeat(64));
        await evaluate('fixture.finishPrompt()');
        if (process.env.ORKWORKS_CAPTURE_BRANCH_DOCUMENTS) {
          const {writeFileSync}=await import('node:fs');
          if (!await evaluate('!!document.querySelector("[data-document-kind=design]")')) await click('details');
          await waitFor('document.querySelector("[data-document-kind=design]")');
          await evaluate('if(!document.querySelector(".branch-documents").open)document.querySelector(".branch-documents > summary").click()');
          await waitFor('document.querySelector("[data-document-kind=design]").checkVisibility()');
          writeFileSync(process.env.ORKWORKS_CAPTURE_BRANCH_DOCUMENTS,(await win.webContents.capturePage()).toPNG());
          win.setSize(640,700);
          await waitFor('window.innerWidth===640 && document.querySelector(".shell-layout")?.dataset.mode==="compact"');
          if (!await evaluate('!!document.querySelector("[data-document-kind=design]")')) await click('details');
          await waitFor('document.querySelector("[data-document-kind=design]")');
          await evaluate('if(!document.querySelector(".branch-documents").open)document.querySelector(".branch-documents > summary").click()');
          await waitFor('document.querySelector("[data-document-kind=design]").checkVisibility()');
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          writeFileSync(process.env.ORKWORKS_CAPTURE_BRANCH_DOCUMENTS.replace('.png','-narrow.png'),(await win.webContents.capturePage()).toPNG());
          await evaluate('document.querySelector("[data-shell-return]").click()');
          await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Newer implementation")');
        }
        await evaluate('fixture.unreadable=true;fixture.sessionList[0]={...fixture.sessionList[0],planDocuments:{...fixture.sessionList[0].planDocuments,steps:fixture.sessionList[0].planDocuments.steps.map(step=>step.kind==="implementation"?{...step,pinned:true,available:false}:step)}}');
        await waitFor('document.body.innerText.includes("This plan is no longer available.")');
        assert.equal(await evaluate('!!document.querySelector(".review-plan-content")'),false);
        await evaluate('fixture.readsBeforeRetry=fixture.documentKinds.length;document.querySelector("[data-review-refresh]").click()');
        await waitFor('fixture.documentKinds.length===fixture.readsBeforeRetry+1 && document.body.innerText.includes("This plan is no longer available.")');
        assert.equal(await evaluate('fixture.documentKinds.at(-1)'), 'implementation');
        await evaluate('fixture.unreadable=false;fixture.sessionList[0]={...fixture.sessionList[0],planDocuments:{...fixture.sessionList[0].planDocuments,steps:fixture.sessionList[0].planDocuments.steps.map(step=>({...step,available:true}))}}');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Newer implementation")');
        await evaluate('fixture.unreadable=true;fixture.sessionList[0]={...fixture.sessionList[0],hasOpenablePlan:false,planDocuments:{...fixture.sessionList[0].planDocuments,steps:fixture.sessionList[0].planDocuments.steps.map(step=>({...step,available:false,pinned:false,selectionId:null}))}}');
        await waitFor('document.body.innerText.includes("This plan is no longer available.")');
        assert.equal(await evaluate('document.body.innerText.includes("Loading plan…")'),false);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'jump-to-session') {
        const opener = '[data-shell-command="jump-to-session"]';
        const key = async name => evaluate(`document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:${JSON.stringify(name)},bubbles:true}))`);
        await waitFor(`document.querySelector(${JSON.stringify(opener)})`);
        await evaluate('window.orkworks.platform = "darwin"');
        await evaluate(`document.querySelector(${JSON.stringify(opener)}).focus();document.querySelector(${JSON.stringify(opener)}).click()`);
        await waitFor('document.activeElement?.getAttribute("aria-label")==="Search sessions"');
        assert.match(await evaluate('document.querySelector(".session-jump-scope")?.textContent ?? ""'), /All loaded sessions/);
        const shortcutLabel = 'document.querySelector(".session-jump-shortcut kbd [aria-hidden=true]")?.textContent';
        const shortcutSpoken = 'document.querySelector(".session-jump-shortcut kbd .sr-only")?.textContent';
        const openerTitle = 'document.querySelector(' + JSON.stringify(opener) + ').title';
        assert.equal(await evaluate(shortcutLabel), '⌥⌘P');
        assert.equal(await evaluate(shortcutSpoken), 'Option plus Command plus P');
        assert.equal(await evaluate(openerTitle), 'Jump to Session (⌥⌘P)');
        assert.equal(await evaluate('document.querySelector(' + JSON.stringify(opener) + ').getAttribute("aria-description")'), 'Option plus Command plus P');
        assert.equal(await evaluate('document.querySelector("#session-jump-coding .session-jump-recent")?.textContent'), 'Recent');
        assert.equal(await evaluate('!!document.querySelector("#session-jump-other .session-jump-recent")'), false);
        assert.equal(await evaluate('document.querySelector("#session-jump-coding .harness-icon title")?.textContent'), 'Codex',
          'the tool tooltip uses its display name');
        const assertResultCount = async expected => {
          const result = await evaluate(`(() => {
            const input = document.querySelector('.session-jump-dialog input');
            const count = document.querySelector('output.session-jump-count');
            if (!count) return null;
            const field = input.getBoundingClientRect(), box = count.getBoundingClientRect();
            return {
              text: count.textContent,
              linked: count.htmlFor.contains(input.id),
              fits: input.closest('dialog').scrollWidth <= input.closest('dialog').clientWidth,
              beside: box.left >= field.right && box.top >= field.top && box.bottom <= field.bottom &&
                box.right <= input.closest('.session-jump-dialog').getBoundingClientRect().right,
            };
          })()`);
          assert.deepEqual(result, { text: expected, linked: true, fits: true, beside: true });
        };
        await assertResultCount('2 results');
        const assertJumpRow = async () => {
          const row = await evaluate(`(() => {
            const list = document.getElementById('session-jump-results');
            const option = document.getElementById('session-jump-coding');
            const bounds = selector => option.querySelector(selector)?.getBoundingClientRect();
            const icon = bounds('.harness-icon'), title = bounds('.session-jump-title');
            const status = bounds('.status-indicator'), tool = bounds('[data-jump-tool]');
            const time = bounds('time'), recent = bounds('.session-jump-recent');
            return {
              fits: list.scrollWidth <= list.clientWidth,
              leading: !!icon && icon.right < title.left && icon.top < title.bottom && icon.bottom > status?.top,
              activity: !!status && status.left === title.left && status.top >= title.bottom,
              age: option.querySelector('time')?.textContent,
              aligned: !!time && time.left > tool.right && time.right === recent.right && time.top >= title.bottom,
            };
          })()`);
          assert.ok(row.fits && row.leading && row.activity && row.age && row.aligned,
            'Jump results align the tool, activity and time without horizontal scrolling: ' + JSON.stringify(row));
        };
        await assertJumpRow();
        const assertJumpHints = async (empty = false) => {
          const hints = await evaluate(`(() => {
            const bar = document.getElementById('session-jump-hints');
            if (!bar) return null;
            const box = bar.getBoundingClientRect();
            const items = [...bar.children];
            return {
              labels: items.map(item => item.textContent.replace(item.querySelector(".sr-only")?.textContent ?? "", "")),
              singleLine: items.every(item => item.getBoundingClientRect().top === items[0].getBoundingClientRect().top),
              fits: box.height > 0 && box.bottom <= innerHeight && bar.scrollWidth <= bar.clientWidth,
              belowResults: box.top >= document.getElementById('session-jump-results').getBoundingClientRect().bottom,
            };
          })()`);
          assert.deepEqual(hints, {
            labels: empty ? ['Esc Close'] : ['\u2191\u2193 Navigate', 'Enter Open', 'Esc Close'],
            singleLine: true, fits: true, belowResults: true,
          });
        };
        await assertJumpHints();
        const assertResultFades = async (expected = []) => {
          // Chromium updates scroll-state queries after the scroll position changes.
          await waitFor(`(() => {
            const list = document.getElementById('session-jump-results');
            return (getComputedStyle(list, '::before').content !== 'none') === ${expected.includes('top')} &&
              (getComputedStyle(list, '::after').content !== 'none') === ${expected.includes('bottom')};
          })()`);
          const state = await evaluate(`(() => {
            const list = document.getElementById('session-jump-results');
            const { left, top, bottom } = list.getBoundingClientRect();
            const scrollable = [];
            const fades = [];
            if (list.scrollTop > 0) scrollable.push('top');
            if (list.scrollTop + list.clientHeight < list.scrollHeight - 1) scrollable.push('bottom');
            for (const [edge, pseudo, y] of [['top', '::before', top + 4], ['bottom', '::after', bottom - 4]]) {
              const fade = getComputedStyle(list, pseudo);
              if (fade.content === 'none') continue;
              fades.push({
                edge,
                pinned: fade.position === 'sticky' && fade[edge] === '0px',
                visible: parseFloat(fade.height) > 0 && fade.backgroundImage.includes('linear-gradient'),
                passesInput: fade.pointerEvents === 'none' && !!document.elementFromPoint(left + 40, y)?.closest('[role=option]'),
              });
            }
            return { scrollable, fades };
          })()`);
          assert.deepEqual(state.scrollable, expected);
          assert.deepEqual(state.fades, expected.map(edge => ({ edge, pinned: true, visible: true, passesInput: true })));
        };
        await assertResultFades();
        await captureReplay('jump-picker-default');
        await win.setContentSize(1000,570);
        win.webContents.setZoomFactor(2);
        // Viewport dimensions can change before ResizeObserver commits the shell layout.
        await waitFor(`innerWidth===500 && innerHeight===285 && document.querySelector(".shell-layout")?.dataset.mode==="compact" && !document.querySelector(${JSON.stringify(opener)})`);
        assert.ok(await evaluate(`(()=>{const list=document.querySelector("#session-jump-results");
          const row=list.querySelector("[role=option]");const input=document.querySelector(".session-jump-dialog input").getBoundingClientRect();
          return !!row && list.clientHeight>=row.offsetHeight && input.bottom<innerHeight;
        })()`), 'search input and at least one complete result fit at 200% zoom');
        assert.ok(await evaluate('(() => { const hint = document.querySelector("#session-jump-scope > span"); return hint.getBoundingClientRect().height <= parseFloat(getComputedStyle(hint).lineHeight) + 1; })()'),
          'the search scope hint fits on one line at 200% zoom');
        const searchScope = await evaluate(`document.activeElement.getAttribute('aria-describedby')
          .split(' ').map(id => document.getElementById(id).textContent).join(' ')`);
        assert.match(searchScope, /Up and Down arrows.*Navigate.*Enter.*Open.*Esc.*Close/);
        assert.match(searchScope, /All loaded sessions/);
        assert.match(searchScope, /All workspace states/);
        const headerBounds = () => evaluate(`(() => {
          const dialog = document.querySelector(".session-jump-dialog");
          const title = dialog.querySelector("#session-jump-title").getBoundingClientRect();
          const shortcut = dialog.querySelector(".session-jump-shortcut").getBoundingClientRect();
          const close = dialog.querySelector(".session-jump-heading button").getBoundingClientRect();
          return { title: title.toJSON(), shortcut: shortcut.toJSON(), close: close.toJSON(), dialogRight: dialog.getBoundingClientRect().right };
        })()`);
        const compactHeader = await headerBounds();
        assert.ok(compactHeader.shortcut.left >= compactHeader.title.right
          && compactHeader.shortcut.top < compactHeader.title.bottom
          && compactHeader.shortcut.right <= compactHeader.close.left,
        'the shortcut sits beside the title without colliding with Close at 200% zoom');
        await captureReplay('jump-picker-compact');
        await win.setContentSize(520,570);
        await waitFor('innerWidth===260 && innerHeight===285');
        const narrowHeader = await headerBounds();
        assert.ok(narrowHeader.shortcut.top >= narrowHeader.title.bottom
          && narrowHeader.shortcut.left === narrowHeader.title.left
          && Math.max(narrowHeader.title.right, narrowHeader.shortcut.right) <= narrowHeader.close.left
          && narrowHeader.close.right <= narrowHeader.dialogRight,
        'the shortcut wraps below the title and Close stays visible at a narrower width');
        const measurePlaceholder = () => evaluate(`(() => {
          const input = document.querySelector(".session-jump-dialog input[role=combobox]");
          const { paddingLeft, paddingRight } = getComputedStyle(input);
          const canvas = document.createElement("canvas").getContext("2d");
          canvas.font = getComputedStyle(input, "::placeholder").font;
          return {
            text: input.placeholder,
            width: canvas.measureText(input.placeholder).width,
            available: input.clientWidth - parseFloat(paddingLeft) - parseFloat(paddingRight),
          };
        })()`);
        const narrowPlaceholder = await measurePlaceholder();
        assert.ok(narrowPlaceholder.width <= narrowPlaceholder.available,
          'the complete search placeholder fits inside the narrow field at 200% zoom');
        assert.equal(narrowPlaceholder.text, 'Title, branch, tool, or status');
        await assertResultCount('2 results');
        await assertJumpHints();
        await captureReplay('jump-picker-narrow');
        await evaluate('fixture.setExtraActionCount(80)');
        await waitFor('document.querySelectorAll("#session-jump-results [role=option]").length===82');
        await assertResultFades(['bottom']);
        const beforeWrap = await measurePlaceholder();
        await key('ArrowUp');
        await waitFor('document.querySelector("#session-jump-results [role=option]:last-child")?.getAttribute("aria-selected")==="true"');
        await assertResultCount('82 of 82');
        const positionPlaceholder = await measurePlaceholder();
        assert.ok(positionPlaceholder.width <= positionPlaceholder.available,
          'the search placeholder still fits beside the position at 200% zoom');
        assert.equal(positionPlaceholder.available, beforeWrap.available, 'wrapping keeps the search field width stable');
        await assertJumpHints();
        await assertResultFades(['top']);
        await captureReplay('jump-picker-narrow-position');
        await evaluate('fixture.setExtraActionCount(0)');
        await waitFor('document.querySelectorAll("#session-jump-results [role=option]").length===2');
        await assertResultCount('2 results');
        await evaluate(`fixture.setSessionOverrides({ coding: {
          branch: "feature/refresh-workspace-history-after-identity-change",
          worktreeBinding: { root: "/tmp/orkworks-refresh-workspace-history-after-identity-change", commonDir: "/tmp/repo/.git" },
        } })`);
        await waitFor('document.querySelector("#session-jump-coding .session-jump-location")');
        const firstResultFits = 'document.getElementById("session-jump-coding").offsetHeight <= document.getElementById("session-jump-results").clientHeight';
        assert.ok(await evaluate(firstResultFits), 'the default location preview leaves room for a complete result');
        const locationLines = await evaluate(`[...document.querySelectorAll("#session-jump-coding .session-jump-location > span")]
          .map(line => {
            const name = line.querySelector('.session-jump-name');
            return { text: line.textContent, clipped: name.scrollWidth > name.clientWidth };
          })`);
        assert.deepEqual(locationLines, [
          { text: 'Branch: feature/refresh-workspace-history-after-identity-change', clipped: true },
          { text: 'Worktree: orkworks-refresh-workspace-history-after-identity-change', clipped: true },
        ]);
        await assertJumpRow();
        await captureReplay('jump-picker-narrow-location-preview');
        const query = async value => evaluate(`(() => { const input = document.activeElement;
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, ${JSON.stringify(value)});
          input.dispatchEvent(new Event("input", {bubbles:true})); })()`);
        const marked = selector => evaluate(`[...document.querySelectorAll(${JSON.stringify(selector + ' mark')})].map(el => el.textContent)`);
        await query("identity");
        await waitFor('document.querySelector("#session-jump-coding .session-jump-location mark")');
        assert.ok(await evaluate(`[...document.querySelectorAll('.session-jump-location mark')].every(mark => {
          const name = mark.closest('.session-jump-name');
          const line = name.getBoundingClientRect();
          const hit = mark.getBoundingClientRect();
          return hit.left >= line.left && hit.right <= line.right && getComputedStyle(name).textOverflow === 'clip';
        })`), 'clipped names reveal the first matching word');
        await assertResultCount('1 result');
        await captureReplay('jump-picker-narrow-matches');
        await query("feature/refresh-workspace-history");
        await waitFor('document.querySelector(".session-jump-name mark")?.textContent === "feature/refresh-workspace-history"');
        assert.ok(await evaluate(`(() => {
          const name = document.querySelector('.session-jump-name');
          return !name.hasAttribute('data-cut-start') && !name.hasAttribute('data-cut-end');
        })()`), 'a highlight wider than the preview is never faded');
        await query("work");
        await waitFor('document.querySelector(".session-jump-location mark")?.textContent === "work"');
        assert.deepEqual(await marked('#session-jump-coding'), ['work', 'work', 'work'], 'match orkworks and both workspace occurrences without marking the Worktree prefix');
        await query("");
        await waitFor('!document.querySelector("#session-jump-results mark")');
        const fullNamesButton = 'document.querySelector("button[aria-controls=session-jump-results]")';
        const fullNamesPressed = fullNamesButton + '?.getAttribute("aria-pressed")';
        assert.equal(await evaluate(fullNamesPressed), 'false');
        const pressPickerKey = (keyCode, modifiers = []) => {
          win.webContents.sendInputEvent({ type: 'keyDown', keyCode, modifiers });
          win.webContents.sendInputEvent({ type: 'keyUp', keyCode, modifiers });
        };
        pressPickerKey('Tab', ['shift']);
        await waitFor('document.activeElement === ' + fullNamesButton);
        pressPickerKey('Space');
        await waitFor(fullNamesPressed + ' === "true"');
        assert.equal(await evaluate(firstResultFits), false, 'the expanded result is taller than the narrow results viewport');
        pressPickerKey('Tab');
        await waitFor('document.activeElement?.getAttribute("aria-label")==="Search sessions"');
        await key('ArrowDown');
        await waitFor('document.querySelector("#session-jump-other")?.getAttribute("aria-selected")==="true" && document.getElementById("session-jump-results").scrollTop > 0');
        await key('ArrowUp');
        await waitFor('document.querySelector("#session-jump-coding")?.getAttribute("aria-selected")==="true"');
        await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
        assert.ok(await evaluate(`(() => {
          const viewport = document.getElementById("session-jump-results").getBoundingClientRect();
          const title = document.querySelector("#session-jump-coding .session-jump-title").getBoundingClientRect();
          return title.top >= viewport.top - 1 && title.bottom <= viewport.bottom + 1;
        })()`), 'Arrow Up scrolls the tall highlighted result’s title fully into view');
        assert.equal(await evaluate('document.activeElement?.getAttribute("aria-label")'), 'Search sessions');
        await captureReplay('jump-picker-narrow-tall-title');
        pressPickerKey('Tab', ['shift']);
        await waitFor('document.activeElement === ' + fullNamesButton);
        pressPickerKey('Space');
        await waitFor(fullNamesPressed + ' === "false"');
        assert.ok(await evaluate(firstResultFits), 'the location can be collapsed from the keyboard');
        await evaluate('fixture.setSessionOverrides({})');
        await waitFor('!' + fullNamesButton);
        assert.equal(await evaluate('document.activeElement?.getAttribute("aria-label")'), 'Search sessions',
          'focus returns to search when the focused toggle goes away');
        win.webContents.setZoomFactor(1);
        await win.setContentSize(1280,700);
        // Wait for the committed wide layout and attempt focus on its real, connected
        // button in the same renderer turn. Record the result, never retry a focus escape.
        await waitFor(`(() => {
          const shell = document.querySelector(".shell-layout");
          const button = document.querySelector(${JSON.stringify(opener)});
          if (innerWidth!==1280 || innerHeight!==700 || shell?.dataset.mode!=="wide"
            || !(button instanceof HTMLButtonElement) || !button.isConnected) return false;
          button.focus();
          fixture.jumpResizeFocus = document.activeElement?.getAttribute("aria-label");
          return true;
        })()`);
        assert.equal(await evaluate('fixture.jumpResizeFocus'), 'Search sessions',
          'background focus requests cannot escape the picker');
        assert.equal(await evaluate('document.activeElement?.getAttribute("aria-label")'), 'Search sessions');
        assert.equal(await evaluate('fixture.selections || 0'), 0);
        await evaluate('fixture.setSessionOverrides({other:{branch:"feature/shared-name",worktreeBinding:{root:"/tmp/release-worktree",commonDir:"/tmp/repo/.git"}}})');
        await query("no-such-session");
        await waitFor('document.querySelector(".session-jump-empty")?.textContent.includes("No matching sessions")');
        await assertResultCount('0 results');
        await assertJumpHints(true);
        await assertResultFades();
        assert.match(await evaluate('document.querySelector(".session-jump-empty").textContent'), /in this workspace/);
        assert.equal(await evaluate('document.activeElement.hasAttribute("aria-activedescendant")'), false);
        await key('Enter');
        assert.equal(await evaluate('fixture.selections'), 0);
        await evaluate('fixture.setSessionSourceStatus("partial")');
        await waitFor('document.querySelector(".session-jump-empty")?.textContent.includes("No matching loaded sessions")');
        assert.match(await evaluate('document.querySelector(".session-jump-scope").textContent'), /session list is incomplete/);
        await evaluate('fixture.setSessionSourceStatus("unavailable")');
        await waitFor('document.querySelector(".session-jump-empty")?.textContent.includes("Session list is unavailable")');
        assert.equal(await evaluate('!!document.querySelector(".session-jump-count")'), false);
        await query("release-worktree OTH shared-name codex idle");
        await waitFor('document.querySelectorAll("#session-jump-results [role=option]").length===1');
        assert.match(await evaluate('document.querySelector(".session-jump-scope").textContent'), /Session list is unavailable; showing loaded sessions/);
        assert.deepEqual(await marked('#session-jump-other'), ['oth', 'Idle', 'Codex', 'shared-name', 'release-worktree']);
        await assertResultCount('1 result');
        await captureReplay('jump-picker-matches');
        await evaluate('fixture.setSessionSourceStatus("loading")');
        await waitFor('document.querySelector(".session-jump-scope").textContent.includes("Session list is loading; showing loaded sessions")');
        await evaluate('fixture.setSessionSourceStatus("ready")');
        assert.match(await evaluate('document.querySelector("#session-jump-other").textContent'), /Branch: feature\/shared-name/);
        assert.match(await evaluate('document.querySelector("#session-jump-other").textContent'), /Worktree: release-worktree/);
        await query("");
        await waitFor('document.querySelectorAll("#session-jump-results [role=option]").length===2');
        await assertResultCount('2 results');
        await key('ArrowDown');
        await waitFor('document.querySelector("#session-jump-other")?.getAttribute("aria-selected")==="true"');
        await assertResultCount('2 of 2');
        await captureReplay('jump-picker-position');
        await key('ArrowDown');
        await waitFor('document.querySelector("#session-jump-coding")?.getAttribute("aria-selected")==="true"');
        await assertResultCount('1 of 2');
        await evaluate('document.querySelector("#session-jump-other").dispatchEvent(new MouseEvent("mouseover",{bubbles:true}))');
        await waitFor('document.querySelector("#session-jump-other")?.getAttribute("aria-selected")==="true"');
        await assertResultCount('2 results');
        await key('ArrowUp');
        await waitFor('document.querySelector("#session-jump-coding")?.getAttribute("aria-selected")==="true"');
        await assertResultCount('1 of 2');
        await query('coding');
        await waitFor('document.querySelectorAll("#session-jump-results [role=option]").length===1');
        await assertResultCount('1 result');
        assert.equal(await evaluate('fixture.selections || 0'), 0, 'highlighting does not select');
        await key('Escape');
        await waitFor('!document.querySelector(".session-jump-dialog")');
        assert.equal(await evaluate('document.activeElement?.getAttribute("data-shell-command")'), 'jump-to-session');
        await evaluate('window.orkworks.platform = "win32"; fixture.setJumpShortcut("CmdOrCtrl+Shift+J")');
        await waitFor(openerTitle + '.includes("Ctrl+Shift+J")');
        await evaluate(`document.querySelector(${JSON.stringify(opener)}).click()`);
        await waitFor('document.activeElement?.getAttribute("aria-label")==="Search sessions"');
        assert.equal(await evaluate(shortcutLabel), 'Ctrl+Shift+J');
        assert.equal(await evaluate(shortcutSpoken), 'Control plus Shift plus J');
        await evaluate('fixture.setJumpShortcut(undefined)');
        await waitFor('document.querySelector(".session-jump-shortcut")?.textContent === "Shortcut unavailable"');
        assert.equal(await evaluate(openerTitle), 'Jump to Session');
        win.webContents.sendInputEvent({ type: 'mouseDown', x: 5, y: 5, button: 'left', clickCount: 1 });
        win.webContents.sendInputEvent({ type: 'mouseUp', x: 5, y: 5, button: 'left', clickCount: 1 });
        await waitFor('!document.querySelector(".session-jump-dialog")');
        assert.equal(await evaluate('document.activeElement?.getAttribute("data-shell-command")'), 'jump-to-session');
        await evaluate('document.querySelector("[data-session-id=other]").click()');
        await waitFor('fixture.activeSessionId==="other"');
        await evaluate(`document.querySelector(${JSON.stringify(opener)}).click()`);
        await waitFor('document.querySelector(".session-jump-dialog")');
        assert.equal(await evaluate('document.querySelector("#session-jump-results [role=option]")?.id'), 'session-jump-other', 'ordinary list selection becomes recent');
        await key('Escape');
        await waitFor('!document.querySelector(".session-jump-dialog")');
        await evaluate('document.querySelector("[data-session-id=coding]").click()');
        await waitFor('fixture.activeSessionId==="coding"');
        await evaluate('fixture.setSessionOverrides({other:{lifecycle:"dead",sessionState:"archived",harness:"codex",managedWorktree:{root:"/tmp/dirty-wt",branch:"feat",baseBranch:"main",workspaceId:"ws",cleanupStatus:"retained_dirty"}}})');
        await evaluate(`document.querySelector(${JSON.stringify(opener)}).click()`);
        await waitFor('document.querySelector(".session-jump-dialog")');
        assert.match(await evaluate('document.querySelector("#session-jump-other")?.textContent ?? ""'), /Archived/);
        assert.match(await evaluate('document.querySelector("#session-jump-other")?.textContent ?? ""'), /Dirty worktree/);
        await query("archived codex dirty");
        await waitFor('document.querySelectorAll("#session-jump-results [role=option]").length===1 && document.querySelector("#session-jump-other")?.getAttribute("aria-selected")==="true"');
        assert.deepEqual(await marked('#session-jump-other'), ['Archived', 'Codex', 'Dirty', 'dirty']);
        await key('Enter');
        await waitFor('fixture.activeSessionId==="other" && !document.querySelector(".session-jump-dialog")');
        assert.equal(await evaluate('fixture.selections'), 3);
        assert.deepEqual(await evaluate('fixture.resumed'), [], 'jumping to an archived session does not resume it');
        await evaluate(`document.querySelector(${JSON.stringify(opener)}).click()`);
        await waitFor('document.querySelector(".session-jump-dialog")');
        assert.equal(await evaluate('document.querySelector("#session-jump-other")?.getAttribute("aria-selected")'), 'true', 'recent selection is first');
        await evaluate('fixture.setExtraActionCount(80)');
        await waitFor('document.querySelectorAll("#session-jump-results [role=option]").length===82');
        await assertResultCount('82 results');
        await assertResultFades(['bottom']);
        for (const modifiers of [[], ['shift']]) {
          const tab = () => {
            win.webContents.sendInputEvent({ type: 'keyDown', keyCode: 'Tab', modifiers });
            win.webContents.sendInputEvent({ type: 'keyUp', keyCode: 'Tab', modifiers });
          };
          tab();
          await waitFor('document.activeElement?.getAttribute("aria-label")==="Close Jump to Session"');
          tab();
          await waitFor('document.activeElement?.getAttribute("aria-label")==="Search sessions"');
        }
        await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",isComposing:true,bubbles:true}))');
        assert.equal(await evaluate('fixture.selections'), 3, 'IME confirmation does not select');
        assert.equal(await evaluate('!!document.querySelector(".session-jump-dialog")'), true);
        await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowUp",isComposing:true,bubbles:true}))');
        assert.equal(await evaluate('document.querySelector("#session-jump-other")?.getAttribute("aria-selected")'), 'true', 'IME arrow does not move highlight');
        await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",isComposing:true,bubbles:true}))');
        assert.equal(await evaluate('!!document.querySelector(".session-jump-dialog")'), true, 'IME Escape does not close the picker');
        await key('ArrowUp');
        await waitFor('document.querySelector("#session-jump-results [role=option]:last-child")?.getAttribute("aria-selected")==="true"');
        await waitFor('document.querySelector("#session-jump-results").scrollTop>0');
        await assertResultCount('82 of 82');
        await assertResultFades(['top']);
        await evaluate('document.getElementById("session-jump-results").scrollTop /= 2');
        await assertResultFades(['top', 'bottom']);
        await key('ArrowDown');
        await waitFor('document.querySelector("#session-jump-results [role=option]:first-child")?.getAttribute("aria-selected")==="true"');
        await assertResultFades(['bottom']);
        await assertJumpHints();
        await evaluate('fixture.command("terminal")');
        await waitFor('!document.querySelector(".session-jump-dialog")');
        assert.equal(await evaluate('fixture.selections'), 3, 'another navigation command closes without selecting');
        await evaluate(`document.querySelector(${JSON.stringify(opener)}).click()`);
        await waitFor('document.querySelector("#session-jump-coding")');
        await evaluate('document.querySelector("#session-jump-coding .session-jump-title").click()');
        await waitFor('fixture.activeSessionId==="coding" && !document.querySelector(".session-jump-dialog")');
        assert.equal(await evaluate('fixture.selections'), 4, 'clicking a result opens its exact session');
        await waitFor('document.activeElement?.matches("[data-shell-terminal-focus], .xterm-helper-textarea")');
        await evaluate('fixture.setJumpShortcut(null);fixture.setExtraActionCount(0);fixture.setSessionOverrides({other:{lifecycle:"dead",sessionState:"closed"}})');
        await evaluate('(()=>{const select=document.querySelector(".session-state-filter select");select.value="archived";select.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await evaluate(`document.querySelector(${JSON.stringify(opener)}).click()`);
        await waitFor('document.querySelector(".session-jump-dialog")');
        assert.match(await evaluate('document.querySelector(".session-jump-scope")?.textContent ?? ""'), /All loaded sessions/);
        assert.match(await evaluate('document.querySelector(".session-jump-shortcut")?.textContent ?? ""'), /Shortcut not set/);
        assert.equal(await evaluate('document.querySelectorAll("#session-jump-results [role=option]").length'), 2, 'sidebar filter does not hide sessions from Jump to Session');
        assert.match(await evaluate('document.querySelector("#session-jump-other")?.textContent ?? ""'), /Closed/);
        await evaluate('fixture.setSessionOverrides({other:{lifecycle:"alive",sessionState:"archived",terminalOutcome:"error",attention:"needs_you",attentionReason:"approval"}})');
        await waitFor('document.querySelector("#session-jump-other")?.textContent.includes("Archived")');
        assert.match(await evaluate('document.querySelector("#session-jump-other").textContent'), /Archived.*Error/);
        assert.doesNotMatch(await evaluate('document.querySelector("#session-jump-other").textContent'), /Needs approval/);
        assert.equal(await evaluate('document.querySelectorAll("#session-jump-results [role=option]").length'), 2);
        await evaluate('fixture.advanceWorkspace()');
        await waitFor('!document.querySelector(".session-jump-dialog")');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'session-menu') {
        await evaluate('fixture.setSessionState({hasOpenablePlan:true,repoRoot:"/tmp/test",branch:"feature",changedFiles:3})');
        await click('details');
        await waitFor('document.querySelector("nav.session-menu")');
        assert.equal(await evaluate('!!document.querySelector(".session-detail details[open]")'), false, 'session information starts collapsed');
        assert.deepEqual(await evaluate('[...document.querySelectorAll(".session-menu-label")].map(el=>el.textContent)'), ['Plan','Changes','Activity']);
        await evaluate('document.getElementById("sessions-list").focus()');
        for (let index=0; index<20; index++) {
          const next = index % 2 === 0 ? 'other' : 'coding';
          const keyCode = index % 2 === 0 ? 'ArrowDown' : 'ArrowUp';
          await evaluate('document.getElementById("sessions-list").dispatchEvent(new KeyboardEvent("keydown",{key:'+JSON.stringify(keyCode)+',bubbles:true,cancelable:true}))');
          await waitFor('fixture.activeSessionId==='+JSON.stringify(next)+' && document.querySelector("nav.session-menu")');
        }
        assert.equal(await evaluate('fixture.summaryLogRequests.length'), 0, '20 arrow selections with Activity closed must not fetch hidden checkpoints');
        if (process.env.ORKWORKS_CAPTURE_SESSION_MENU) {
          const {writeFileSync}=await import('node:fs');
          writeFileSync(process.env.ORKWORKS_CAPTURE_SESSION_MENU,(await win.webContents.capturePage()).toPNG());
        }
        await evaluate(`fixture.contextOverrides={
          coding: {attention:"needs_you",attentionReason:"approval",attentionSource:"agent",attentionConfidence:0.94,
            summary:"Review the recorded test failures before continuing.",summarySource:"peon",summaryConfidence:0.81,
            summaryObservedAt:"2026-10-10T09:00:00Z",lastActivityAt:"2026-10-10T10:00:00Z",
            lastOutputAt:"2026-10-10T10:01:00Z",repoRoot:"/tmp/project",branch:"feature/very-long-branch-name-for-the-selected-session",
            worktreeBinding:{root:"/tmp/reported-task-worktree",commonDir:"/tmp/project/.git"},gitContextSource:"agent",
            dirty:true,changedFiles:3,lineChanges:{additions:11,deletions:4},isWorktree:true},
          other: {summary:"Legacy summary",summarySource:undefined,summaryConfidence:undefined,summaryObservedAt:undefined,
            metadataSource:"peon",metadataConfidence:0.99,repoRoot:undefined,branch:undefined,
            worktreeBinding:{root:"/tmp/unavailable-reported-worktree",commonDir:"/tmp/project/.git"},gitContextSource:"agent",
            dirty:undefined,changedFiles:undefined,lineChanges:undefined,enrichment:{state:"unavailable",checkedAt:null}}
        };fixture.setSessionOverrides(fixture.contextOverrides)`);
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".detail-badge")?.textContent.includes("Needs you")');
        if (process.env.ORKWORKS_CAPTURE_SESSION_MENU) {
          const {writeFileSync}=await import('node:fs');
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          writeFileSync(process.env.ORKWORKS_CAPTURE_SESSION_MENU+".info.png",(await win.webContents.capturePage()).toPNG());
        }
        const context = await evaluate(`(() => {
          const task=document.querySelector(".detail-task-summary");
          const location=document.querySelector(".detail-git-context");
          const facts=document.querySelector(".detail-facts-grid");
          return {
            task:task?.textContent, location:location?.textContent,
            summaryBeforeFacts:!!task && Boolean(task.compareDocumentPosition(facts)&Node.DOCUMENT_POSITION_FOLLOWING),
            locationBeforeFacts:!!location && Boolean(location.compareDocumentPosition(facts)&Node.DOCUMENT_POSITION_FOLLOWING),
            attention:document.querySelector(".detail-badge")?.textContent,
            attentionSource:document.querySelector(".detail-provenance")?.textContent,
            activity:document.querySelector(".detail-situation-time")?.textContent,
            menuActivity:document.querySelector("[data-session-activity] .session-menu-description")?.textContent,
            fits:document.querySelector(".session-detail").scrollWidth<=document.querySelector(".session-detail").clientWidth+1,
          };
        })()`);
        assert.match(context.task, /Review the recorded test failures/);
        assert.match(context.task, /Peon.*81% confidence/);
        assert.doesNotMatch(context.task, /94% confidence/);
        assert.match(context.attention, /Needs you.*Approval/);
        assert.match(context.attentionSource, /Agent.*94% confidence/);
        assert.match(context.location, /Reported task worktree/);
        assert.match(context.location, /\/tmp\/reported-task-worktree/);
        assert.match(context.location, /Worktree changes: 3 files.*\+11.*−4/);
        assert.match(context.activity, /Last activity/);
        assert.equal(await evaluate('document.querySelector(".detail-terminal-output time")?.dateTime'),
          "2026-10-10T10:01:00Z", "Session info keeps the latest raw output separate from activity");
        assert.match(context.menuActivity, /Last activity/);
        assert.equal(context.summaryBeforeFacts && context.locationBeforeFacts && context.fits, true);
        await evaluate('fixture.setSessionOverrides({...fixture.contextOverrides,coding:{...fixture.contextOverrides.coding,enrichment:{state:"stale",checkedAt:1}}})');
        assert.match(await evaluate('document.querySelector(".detail-git-context").textContent'), /Recorded worktree changes: 3 files/);
        assert.match(await evaluate('document.querySelector(".detail-git-context").textContent'), /Last recorded dirty/);
        assert.match(await evaluate('document.querySelector(".detail-git-context .git-changed").title'), /may be out of date/i);
        await evaluate('fixture.setSessionOverrides({...fixture.contextOverrides,coding:{...fixture.contextOverrides.coding,dirty:undefined,changedFiles:undefined,lineChanges:undefined}})');
        assert.match(await evaluate('document.querySelector(".detail-git-context").textContent'), /Status unavailable/);
        assert.doesNotMatch(await evaluate('document.querySelector(".detail-git-context").textContent'), /clean|Worktree changes: 0/);
        assert.equal(await evaluate('fixture.summaryLogRequests.length'), 0, 'expanding session context must not fetch Activity');
        await evaluate('fixture.select("other")');
        await waitFor('fixture.activeSessionId==="other" && !document.querySelector(".session-info").open');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".detail-task-summary")?.textContent.includes("Legacy summary")');
        assert.match(await evaluate('document.querySelector(".detail-task-summary").textContent'), /Source unavailable/);
        assert.doesNotMatch(await evaluate('document.querySelector(".detail-task-summary").textContent'), /99% confidence|Review the recorded test failures/);
        assert.match(await evaluate('document.querySelector(".detail-git-context").textContent'), /\/tmp\/unavailable-reported-worktree.*Git context unavailable/);
        assert.doesNotMatch(await evaluate('document.querySelector(".detail-git-context").textContent'), /clean|Worktree changes: 0/);
        await evaluate('fixture.setSessionOverrides({other:{summary:undefined,repoRoot:undefined,branch:undefined,worktreeBinding:undefined,dirty:undefined,changedFiles:undefined,gitContextSource:"harness",cwd:"/tmp/launch-only"}})');
        await waitFor('document.querySelector(".detail-task-summary")?.textContent.includes("No task summary recorded")');
        assert.match(await evaluate('document.querySelector(".detail-git-context").textContent'), /Launch directory.*Git location unavailable.*\/tmp\/launch-only/);
        assert.doesNotMatch(await evaluate('document.querySelector(".detail-git-context").textContent'), /Harness-reported directory/);
        await evaluate('fixture.setSessionOverrides({other:{repoRoot:"/tmp/resolved-process-root",gitContextSource:"process",cwd:"/tmp/launch-only"}})');
        assert.match(await evaluate('document.querySelector(".detail-git-context").textContent'), /Git root from process directory.*\/tmp\/resolved-process-root/);
        await evaluate('fixture.setSessionOverrides({});fixture.select("coding")');
        await waitFor('fixture.activeSessionId==="coding" && !document.querySelector(".session-info").open');
        assert.equal(await evaluate('fixture.summaryLogRequests.length'),0);
        await evaluate('document.querySelector("[data-session-activity]").click()');
        await waitFor('document.querySelector("[data-session-menu-back]")===document.activeElement');
        await waitFor('document.querySelectorAll(".detail-task-history-item").length===3');
        assert.deepEqual(await evaluate('fixture.summaryLogRequests.map(request=>request.sessionId)'), ['coding'], 'opening Activity starts only the current subject request');
        assert.deepEqual(await evaluate('[...document.querySelectorAll(".detail-task-history-summary")].map(row=>row.textContent)'), [
          'Checkpoint coding',
          'Completed previous task',
          'Late imported checkpoint',
        ]);
        await evaluate('document.querySelector(".detail-task-history-recommendation").click()');
        assert.deepEqual(await evaluate('fixture.openedRecommendations'), ['recommendation-retired-task']);
        await evaluate('fixture.summaryLogMode="error";fixture.setSessionOverrides({coding:{lastActivityAt:"2026-10-10T10:00:01Z"}})');
        await waitFor('document.querySelector(".detail-task-history")?.textContent.includes("Could not refresh activity checkpoints.")');
        assert.equal(await evaluate('document.querySelector(".detail-task-history").textContent.includes("Checkpoint coding")'), true);
        await evaluate('document.querySelector("[data-session-menu-back]").click()');
        await waitFor('document.querySelector("[data-session-activity]")===document.activeElement');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".session-info").open');
        const closedRequestCount = await evaluate('fixture.summaryLogRequests.length');
        await evaluate('fixture.summaryLogMode="deferred";fixture.setSessionOverrides({coding:{lastActivityAt:"2026-10-10T10:00:02Z"}})');
        assert.equal(await evaluate('fixture.summaryLogRequests.length'), closedRequestCount, 'hidden Activity does not refresh on lastActivityAt');
        await evaluate('document.querySelector("[data-session-activity]").click()');
        await waitFor('fixture.finishCodingSummaryLog');
        await evaluate('fixture.closedRequest=fixture.summaryLogRequests.at(-1);fixture.finishClosedSummaryLog=fixture.finishCodingSummaryLog;fixture.finishCodingSummaryLog=null;document.querySelector("[data-session-menu-back]").click()');
        await waitFor('fixture.closedRequest.signal.aborted && document.querySelector("nav.session-menu")');
        await evaluate('document.querySelector("[data-session-activity]").click();fixture.finishClosedSummaryLog()');
        await waitFor('fixture.finishCodingSummaryLog && document.querySelector(".detail-task-history")?.textContent.includes("Loading activity checkpoints")');
        assert.equal(await evaluate('document.querySelector(".detail-task-history-list").children.length'), 0, 'a late response cannot populate reopened Activity');
        await evaluate('fixture.switchedRequest=fixture.summaryLogRequests.at(-1);fixture.summaryLogMode="timeout";fixture.select("other")');
        await waitFor('fixture.switchedRequest.signal.aborted');
        await waitFor('document.querySelector("[data-session-activity]")');
        assert.equal(await evaluate('document.querySelector(".session-info").open'), false, 'switching subjects resets disclosures and activity');
        await evaluate('document.querySelector("[data-session-activity]").click();fixture.finishCodingSummaryLog()');
        await waitFor('fixture.waitingForSummaryLogTimeout && document.querySelector(".detail-task-history")?.textContent.includes("Loading activity checkpoints")');
        assert.equal(await evaluate('document.querySelector(".detail-task-history-list").children.length'), 0, 'a late response cannot populate another session');
        await evaluate('fixture.expireSummaryLog()');
        await waitFor('document.querySelector(".detail-task-history")?.textContent.includes("Could not load activity checkpoints.")');
        assert.equal(await evaluate('document.querySelector(".detail-task-history-list").children.length'), 0, 'switching sessions clears previous checkpoints');
        assert.equal(await evaluate('document.querySelector(".detail-task-history").textContent.includes("No activity checkpoints available.")'), false);
        await evaluate('fixture.summaryLogMode="empty";fixture.setSessionOverrides({other:{lastActivityAt:"2026-10-10T09:00:01Z"}})');
        await waitFor('document.querySelector(".detail-task-history")?.textContent.includes("No activity checkpoints available.")');
        assert.equal(await evaluate('document.querySelector(".detail-task-history").textContent.includes("Could not load")'), false);
        await evaluate('fixture.summaryLogMode="checkpoints";fixture.setSessionOverrides({other:{lastActivityAt:"2026-10-10T09:00:02Z"}})');
        await waitFor('document.querySelector(".detail-task-history")?.textContent.includes("Checkpoint other")');
        assert.equal(await evaluate('document.querySelector(".detail-task-history").textContent.includes("Checkpoint coding")'), false);
        await evaluate('document.querySelector("[data-session-menu-back]").click()');
        await evaluate('document.querySelector("[data-session-plan]").click()');
        await waitFor('document.querySelector("[data-shell-region=review]")');
        assert.equal(await evaluate('fixture.prompts'), 0, 'opening a plan never requests execution or independent review');
        await evaluate('fixture.setSessionState({});fixture.command("terminal");fixture.command("details",true)');
        await waitFor('document.querySelector("[data-session-plan]")?.disabled');
        assert.equal(await evaluate('document.querySelector("[data-review-changes]").disabled'), true, 'unavailable destinations explain their disabled state');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'copy-continuation-prompt') {
        const button = '[data-copy-continuation-prompt]';
        await evaluate('fixture.setSessionState({attention:"working"})');
        await waitFor(`!document.querySelector("${button}")`);
        await evaluate(`
          fixture.clipboardWrites = [];
          Object.defineProperty(navigator, "clipboard", { value: {
            writeText: async text => {
              if (fixture.clipboardUnavailable) throw new Error("Clipboard unavailable");
              if (fixture.deferClipboard) await new Promise(resolve => { fixture.finishClipboard = resolve; });
              fixture.clipboardWrites.push(text);
            }
          } });
          fixture.setSessionState({attention:"idle"});
        `);
        await waitFor(`document.querySelector("${button}")`);
        assert.equal(await evaluate(`document.querySelector("${button}").getAttribute("aria-label")`), "Copy continuation prompt");
        assert.equal(await evaluate(`document.querySelector("${button}").innerText.trim()`), "Copy continuation", "clipboard-only action has a visible text label");
        await evaluate(`fixture.clipboardUnavailable = true;document.querySelector("[data-shell-terminal-focus]").focus();document.querySelector("${button}").click()`);
        await waitFor(`document.querySelector("${button}")?.nextElementSibling?.textContent.includes("Could not copy")`);
        assert.equal(await evaluate('document.activeElement.matches("[data-shell-terminal-focus]")'), true,
          'a failed copy leaves focus alone');
        await evaluate(`fixture.clipboardUnavailable = false;document.querySelector("[data-shell-terminal-focus]").focus();document.querySelector("${button}").click()`);
        await waitFor(`document.querySelector("${button}")?.nextElementSibling?.textContent.includes("Prompt copied")`);
        assert.equal(await evaluate('document.activeElement.matches(".xterm-helper-textarea")'), true,
          'successful copy focuses the selected terminal');
        assert.deepEqual(await evaluate('fixture.clipboardWrites'), ['Keep going with the current task.']);

        for (const [change, writeCount] of [['fixture.select("other")', 2], ['fixture.advanceWorkspace()', 3]]) {
          await evaluate(`
            fixture.deferClipboard = true;
            fixture.finishClipboard = null;
            fixture.copyInvoker = document.querySelector("${button}");
            fixture.copyInvoker.click();
          `);
          await waitFor('fixture.finishClipboard');
          await evaluate(change);
          await waitFor('!fixture.copyInvoker.isConnected');
          await evaluate('document.querySelector("[data-shell-terminal-focus]").focus();fixture.finishClipboard()');
          await waitFor(`fixture.clipboardWrites.length === ${writeCount}`);
          assert.equal(await evaluate('document.activeElement.matches("[data-shell-terminal-focus]")'), true,
            'a copy from a previous selection or workspace must leave current focus alone');
        }

        assert.deepEqual(await evaluate('fixture.input'), []);
        await evaluate('fixture.setSessionState({attention:"needs_you"})');
        await waitFor(`!document.querySelector("${button}")`);
        await evaluate('fixture.setSessionState({attention:"idle",lifecycle:"dead",status:"ended"})');
        assert.equal(await evaluate(`!!document.querySelector("${button}")`), false);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'startup-bug-report') {
        await evaluate(`
          fixture.clipboardWrites = [];
          Object.defineProperty(navigator, "clipboard", { value: {
            writeText: async text => {
              if (fixture.clipboardUnavailable) throw new Error("Clipboard unavailable");
              fixture.clipboardWrites.push(text);
            }
          } });
          fixture.bugReportPayload = {
            desktop: { version: "0.3.0", packaged: true, platform: "darwin", arch: "arm64", osRelease: "24.6.0" },
            codingToolId: "codex",
            codingToolName: "Injected /Users/alice/private-vault Bearer sk-live-secret-999",
            codingToolVersion: "0.114.2",
            startupFailure: {
              code: "process_spawn_failed",
              operation: "launch",
              occurredAt: "2026-11-28T12:00:00.000Z",
              message: "Bearer sk-live-secret-999 /Users/alice/private-vault",
            },
            rawOutput: "/Users/alice/private-vault Explain secret token sk-live-secret-999",
          };
          window.orkworks.prepareStartupBugReport = async () => fixture.bugReportPayload;
          fixture.setSessionState({
            lifecycle: "dead",
            status: "error",
            cwd: "/Users/alice/private-vault",
            label: "Explain secret token sk-live-secret-999",
            initialPrompt: "Explain secret token sk-live-secret-999",
            harnessId: "codex",
            startupFailure: {
              code: "process_spawn_failed",
              operation: "launch",
              occurredAt: "2026-11-28T12:00:00.000Z",
              message: "Bearer sk-live-secret-999 /Users/alice/private-vault",
            },
          });
        `);
        await waitFor('document.querySelector("[data-prepare-bug-report]")');
        await evaluate('document.querySelector("[data-prepare-bug-report]").click()');
        await waitFor('document.querySelector("[data-bug-report-text]")');
        const initialDraft = await evaluate('document.querySelector("[data-bug-report-text]").value');
        assert.match(initialDraft, /- Desktop build: 0\.3\.0 \(packaged\)/);
        assert.match(initialDraft, /- Platform: macOS \(arm64, Darwin 24\.6\.0\)/);
        assert.match(initialDraft, /- Coding tool: Codex/);
        assert.match(initialDraft, /- Coding tool version: 0\.114\.2/);
        assert.match(initialDraft, /- Category: process_spawn_failed/);
        assert.match(initialDraft, /## Reproduction steps/);
        assert.match(initialDraft, /## Expected behavior/);
        for (const forbidden of ['/Users/alice', 'private-vault', 'sk-live-secret-999', 'Bearer', 'Explain secret token', 'Injected']) {
          assert.equal(initialDraft.includes(forbidden), false, 'bug report draft leaked ' + forbidden);
        }
        await evaluate(`(() => {
          const el = document.querySelector("[data-bug-report-text]");
          const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set;
          setter.call(el, el.value + "\\n1. Click New Session and start Codex.");
          el.dispatchEvent(new Event("input", { bubbles: true }));
        })()`);
        await waitFor('document.querySelector("[data-reset-bug-report]")');
        const editedDraft = await evaluate('document.querySelector("[data-bug-report-text]").value');
        await evaluate('document.querySelector("[data-copy-bug-report]").click()');
        await waitFor('fixture.clipboardWrites.length === 1');
        assert.equal(await evaluate('fixture.clipboardWrites[0]'), editedDraft);
        await evaluate('document.querySelector("[data-reset-bug-report]").click()');
        await waitFor('!document.querySelector("[data-reset-bug-report]")');
        assert.equal(await evaluate('document.querySelector("[data-bug-report-text]").value'), initialDraft);
        await evaluate('document.querySelector("[data-close-bug-report]").click()');
        await waitFor('!document.querySelector("[data-bug-report-panel]")');

        // Packaged build with missing version metadata: mark unavailable fields explicitly and copy locally.
        await evaluate(`
          fixture.bugReportPayload = {
            desktop: { version: null, packaged: true, platform: "darwin", arch: "arm64", osRelease: "24.6.0" },
            codingToolId: "codex",
            codingToolName: "Codex",
            codingToolVersion: null,
            startupFailure: {
              code: "codex_help_timeout",
              operation: "resume",
              occurredAt: "2026-11-28T12:15:00.000Z",
            },
          };
          document.querySelector("[data-prepare-bug-report]").click();
        `);
        await waitFor('document.querySelector("[data-bug-report-text]")');
        const packagedMissingDraft = await evaluate('document.querySelector("[data-bug-report-text]").value');
        assert.match(packagedMissingDraft, /- Desktop build: Unavailable \(packaged build — missing version metadata\)/);
        assert.match(packagedMissingDraft, /- Coding tool version: Unavailable/);
        assert.match(packagedMissingDraft, /- Category: codex_help_timeout/);
        assert.match(packagedMissingDraft, /- Operation: resume/);
        await evaluate('document.querySelector("[data-copy-bug-report]").click()');
        await waitFor('fixture.clipboardWrites.length === 2');
        assert.equal(await evaluate('fixture.clipboardWrites[1]'), packagedMissingDraft);
        await evaluate('fixture.clipboardUnavailable = true; document.querySelector("[data-copy-bug-report]").click()');
        await waitFor('document.querySelector("[data-bug-report-copy-error]")?.textContent.includes("Could not copy automatically")');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'session-attention-override') {
        await click('details');
        await waitFor('document.querySelector(".session-info summary")');
        await evaluate('document.querySelector(".session-info").open = true');
        await waitFor('document.querySelector("[data-status-override-select]")');
        assert.equal(await evaluate('document.querySelector("[data-status-override-select]").value'), 'automatic');
        assert.equal(await evaluate('!!document.querySelector("[data-status-override-restore]")'), false);

        // Set manual override to Blocked.
        await evaluate(`
          const select = document.querySelector("[data-status-override-select]");
          Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value").set.call(select, "blocked");
          select.dispatchEvent(new Event("change", { bubbles: true }));
        `);
        await waitFor('fixture.attentionOverrideRequests.length === 1');
        assert.deepEqual(await evaluate('fixture.attentionOverrideRequests[0]'), {
          sessionId: 'coding',
          workspaceIdentity: '/tmp/test',
          action: 'set',
          attention: 'blocked',
        });
        await waitFor('document.querySelector("[data-status-override-restore]")');
        assert.equal(await evaluate('document.querySelector("[data-status-override-select]").value'), 'blocked');

        // Usage-limit Capped takes precedence over the badge without dropping the saved manual selection or attributing Capped to User.
        await evaluate('fixture.setSessionOverrides({ coding: { attention: "capped", observedStatus: "blocked", attentionSource: "user", atUsageLimit: true } })');
        await waitFor('document.querySelector(".detail-badge")?.textContent.includes("Capped")');
        assert.equal(await evaluate('document.querySelector("[data-status-override-select]").value'), 'blocked');
        assert.equal(await evaluate('!!document.querySelector("[data-status-override-restore]")'), true);
        assert.match(await evaluate('document.querySelector("[data-session-status-override] .session-title-help").textContent'), /Usage-limit Capped takes precedence/);
        assert.equal(await evaluate('Array.from(document.querySelectorAll(".source-badge")).some(el => el.textContent.includes("User"))'), false);

        // Restore automatic observation.
        await evaluate('document.querySelector("[data-status-override-restore]").click()');
        await waitFor('fixture.attentionOverrideRequests.length === 2');
        assert.deepEqual(await evaluate('fixture.attentionOverrideRequests[1]'), {
          sessionId: 'coding',
          workspaceIdentity: '/tmp/test',
          action: 'automatic',
        });
        await waitFor('!document.querySelector("[data-status-override-restore]")');
        assert.equal(await evaluate('document.querySelector("[data-status-override-select]").value'), 'automatic');

        // Error surfaces inline and reverts select.
        await evaluate(`
          fixture.failAttentionOverride = true;
          const select = document.querySelector("[data-status-override-select]");
          Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value").set.call(select, "failed");
          select.dispatchEvent(new Event("change", { bubbles: true }));
        `);
        await waitFor('document.querySelector("[data-session-status-override] [role=alert]")?.textContent.includes("Could not update status")');
        assert.equal(await evaluate('document.querySelector("[data-status-override-select]").value'), 'automatic');

        await evaluate('fixture.statusRefreshes = 0; fixture.setSessionOverrides({ other: { lifecycle: "alive", lifecyclePhase: "active", attention: "needs_you", attentionSource: "peon", attentionUpdatedAt: "2026-12-20T09:00:00Z" }, coding: { attention: "needs_you", attentionSource: "agent", attentionReason: "approval" } })');
        await waitFor('document.querySelector("[data-session-id=other] [data-dismiss-peon]")');
        assert.equal(await evaluate('document.querySelectorAll("[data-dismiss-peon]").length'), 1);
        await evaluate('document.querySelector("[data-session-id=other] [data-dismiss-peon]").click()');
        await waitFor('fixture.attentionOverrideRequests.length === 4');
        await waitFor('fixture.statusRefreshes === 1 && document.querySelector(".session-action-error")');
        await evaluate('fixture.failAttentionOverride = false; fixture.setSessionOverrides({ other: { lifecycle: "alive", lifecyclePhase: "active", attention: "needs_you", attentionSource: "peon", attentionUpdatedAt: "2026-12-20T09:01:00Z" } })');
        await waitFor('!document.querySelector("[data-session-id=other] [data-dismiss-peon]")?.disabled');
        await evaluate('document.querySelector("[data-session-id=other] [data-dismiss-peon]").click()');
        await waitFor('fixture.attentionOverrideRequests.length === 5');
        assert.deepEqual(await evaluate('fixture.attentionOverrideRequests[4]'), {
          action: 'dismiss_peon', sessionId: 'other', workspaceIdentity: '/tmp/test', attentionUpdatedAt: '2026-12-20T09:01:00Z',
        });
        await waitFor('fixture.statusRefreshes === 2 && !document.querySelector("[data-dismiss-peon]")');
        assert.equal(await evaluate('document.querySelector("[data-session-id=coding]").dataset.selected'), 'true');

        // Dead/remembered sessions omit the manual status override control.
        await evaluate('fixture.setSessionOverrides({ coding: { lifecycle: "dead", lifecyclePhase: "ended", status: "ended", memoryState: "remembered" } })');
        await waitFor('!document.querySelector("[data-session-status-override]")');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'session-attention-reason') {
        await evaluate(`
          fixture.setSessionOverrides({
            coding: { attention: "needs_you", attentionReason: "approval" },
            other: { attention: "needs_you", attentionReason: "question" },
          });
        `);
        await waitFor('document.querySelector("[data-session-id=coding] .session-row-attention")?.textContent === "Needs approval"');
        await waitFor('document.querySelector("[data-session-id=other] .session-row-attention")?.textContent === "Question"');
        assert.equal(await evaluate('document.querySelector("[data-session-id=coding] .status-indicator").getAttribute("aria-label")'), 'Needs you — approval');
        assert.equal(await evaluate('document.querySelector("[data-session-id=other] .status-indicator").getAttribute("aria-label")'), 'Needs you — question');
        assert.equal(await evaluate('document.querySelector("[data-session-id=coding] .session-row-attention").getAttribute("title")'), 'Needs you — awaiting approval');
        assert.equal(await evaluate('document.querySelector("[data-session-id=other] .session-row-attention").getAttribute("title")'), 'Needs you — awaiting answer');

        // Open Actions, distinguish both waits, and navigate directly to other's live terminal without writing to PTY.
        await click('actions');
        await waitFor('document.querySelector("[data-action-key=\\"session:other\\"]")');
        assert.match(await evaluate('document.querySelector("[data-action-key=\\"session:coding\\"] .actions-row-source").textContent'), /Session · Needs approval/);
        assert.match(await evaluate('document.querySelector("[data-action-key=\\"session:other\\"] .actions-row-source").textContent'), /Session · Question/);
        await evaluate('document.querySelector("[data-action-key=\\"session:other\\"]").click()');
        await waitFor('document.querySelector("[data-open-live-terminal]")');
        assert.equal(await evaluate('document.querySelector(".actions-detail-source").textContent'), 'Session · Needs you · Question');
        await evaluate('document.querySelector("[data-open-live-terminal]").click()');
        await waitFor('fixture.activeSessionId === "other"');
        await waitFor('document.querySelector("[data-shell-region=terminal]")');
        assert.deepEqual(await evaluate('fixture.input'), [], 'navigating to a waiting session must never send PTY input');

        // Inspect Details for other -> Question badge and contextual cue; then resolve and replace waits on the same session.
        await click('details');
        await waitFor('document.querySelector(".session-info summary")');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".detail-badge")?.textContent.includes("Needs you · Question")');
        assert.match(await evaluate('document.querySelector(".session-detail").textContent'), /Answer in the terminal to continue\./);

        await evaluate('fixture.setSessionOverrides({ coding: { attention: "working" }, other: { attention: "working" } })');
        await waitFor('!document.querySelector("[data-session-id=other] .session-row-attention")');
        await evaluate('fixture.setSessionOverrides({ coding: { attention: "working" }, other: { attention: "needs_you", attentionReason: "approval" } })');
        await waitFor('document.querySelector("[data-session-id=other] .session-row-attention")?.textContent === "Needs approval"');
        await waitFor('document.querySelector(".detail-badge")?.textContent.includes("Needs you · Approval")');
        assert.match(await evaluate('document.querySelector(".session-detail").textContent'), /Approve or reject in the terminal to continue\./);

        // Generic wait on the same session clears prior reason cleanly.
        await evaluate('fixture.setSessionOverrides({ coding: { attention: "working" }, other: { attention: "needs_you" } })');
        await waitFor('document.querySelector("[data-session-id=other] .session-row-attention")?.textContent === "Needs you"');
        await waitFor('document.querySelector(".detail-badge")?.textContent.trim() === "Needs you"');
        assert.deepEqual(await evaluate('fixture.input'), []);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'session-title') {
        await click('details');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".session-title-current button")');
        await evaluate('document.querySelector(".session-title-current button").click()');
        await waitFor('document.querySelector(".session-title-editor input")');
        await evaluate('document.querySelector(".session-title-editor input").select()');
        await win.webContents.insertText('Repair login redirect');
        await evaluate('document.querySelector(".session-title-editor form").requestSubmit()');
        await waitFor('document.querySelector(".session-title-current").textContent.includes("Repair login redirect")');
        assert.deepEqual(await evaluate('fixture.titleRequests'), [{sessionId:'coding',workspaceIdentity:'/tmp/test',action:'set',title:'Repair login redirect'}]);
        await evaluate('document.querySelector(".session-title-current button").click()');
        await evaluate('Array.from(document.querySelectorAll(".session-title-editor button")).find(b=>b.textContent==="Cancel").click()');
        assert.equal(await evaluate('fixture.titleRequests.length'),1,'cancel never changes the title');
        await evaluate('document.querySelector(".session-title-current button").click()');
        await evaluate('Array.from(document.querySelectorAll(".session-title-editor button")).find(b=>b.textContent==="Use automatic title").click()');
        await waitFor('document.querySelector(".session-title-current").textContent.includes("Automatic login topic")');
        assert.equal(await evaluate('fixture.titleRequests.at(-1).action'),'automatic');
        await evaluate('document.querySelector(".session-title-current button").click()');
        await evaluate('document.querySelector(".session-title-editor input").select()');
        await win.webContents.insertText('x'.repeat(101));
        assert.equal(await evaluate('document.querySelector(".session-title-editor button[type=submit]").disabled'), true);
        await evaluate('fixture.failTitle=true;document.querySelector(".session-title-editor input").select()');
        await win.webContents.insertText('Retry this title');
        await evaluate('document.querySelector(".session-title-editor form").requestSubmit()');
        await waitFor('document.querySelector(".session-title-editor [role=alert]")?.textContent.includes("Could not confirm title")');
        assert.equal(await evaluate('document.querySelector(".session-title-editor input").value'), 'Retry this title');
        await evaluate('fixture.failTitle=false;Array.from(document.querySelectorAll(".session-title-editor button")).find(b=>b.textContent==="Cancel").click()');
        await evaluate('fixture.deferTitle=true;document.querySelector(".session-title-current button").click()');
        await evaluate('document.querySelector(".session-title-editor input").select()');
        await win.webContents.insertText('Old session title');
        await evaluate('document.querySelector(".session-title-editor form").requestSubmit()');
        await waitFor('!!fixture.finishTitle');
        await evaluate('fixture.select("other")');
        await waitFor('!document.querySelector(".session-info").open');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".session-title-current").textContent.includes("other")');
        await evaluate('fixture.finishTitle()');
        assert.equal(await evaluate('document.querySelector(".session-title-current").textContent.includes("Old session title")'),false);
        await evaluate('fixture.deferTitle=false;fixture.select("coding")');
        await waitFor('document.querySelector(".xterm-helper-textarea")');
        assert.equal(await evaluate('Array.from(document.querySelectorAll("button")).some(button=>button.textContent.trim()==="Start new task")'), false,
          'the live terminal no longer offers a redundant title-only task action');
        assert.deepEqual(await evaluate('fixture.input'), [], 'renaming a session never sends terminal input');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'session-capacity-inherited') {
        // Issue #1083: a peer's projected Capped state must not read as this
        // session's own evidence. The detail badge says the state is
        // inherited, and the marker disappears when the displayed state is
        // this session's own again.
        await evaluate('fixture.setSessionState({attention:"capped",usageLimitInherited:true,usageLimitResetHint:"resets 3pm"})');
        await click('details');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".detail-badge")?.textContent.includes("inherited from another session")');
        assert.match(await evaluate('document.querySelector(".detail-badge").textContent'), /Capped · resets 3pm · inherited from another session/);
        const continuation = 'nav.session-menu [data-continue-fresh-session]';
        const promoted = 'nav.session-menu > [data-continue-fresh-session]:first-child';
        assert.equal(await evaluate(`document.querySelectorAll('${continuation}').length`), 1);
        assert.match(await evaluate(`document.querySelector('${promoted}')?.textContent`), /choose another coding tool/i);
        await evaluate(`document.querySelector('${promoted}').click()`);
        assert.equal(await evaluate('fixture.continuationSource'), 'coding');
        assert.deepEqual(await evaluate('fixture.resumed'), []);
        await evaluate('fixture.setSessionState({attention:"capped",usageLimitResetHint:"resets 3pm"})');
        await waitFor('!document.querySelector(".detail-badge")?.textContent.includes("inherited")');
        assert.match(await evaluate('document.querySelector(".detail-badge").textContent'), /Capped · resets 3pm/);
        assert.equal(await evaluate(`document.querySelector('${promoted}')?.disabled`), false);
        await evaluate('fixture.setSessionState({attention:"capped",worktreeBinding:{root:"/tmp/bound"}})');
        await waitFor(`document.querySelector('${continuation}:last-child')?.disabled`);
        await evaluate('fixture.setSessionState({attention:"idle"})');
        await waitFor(`document.querySelector('${continuation}:last-child')?.disabled === false`);
        assert.doesNotMatch(await evaluate(`document.querySelector('${continuation}').textContent`), /choose another coding tool/i);
        await evaluate(`fixture.continuationSource=null;fixture.setSessionOverrides({
          coding:{status:'error',lifecycle:'dead',harnessId:'claude-code',continuationLineage:{
            lineageId:'other',predecessorSessionId:'other',continuationIndex:1,handoverDigest:'a'.repeat(64)}},
          other:{atUsageLimit:true,attention:'capped'}
        })`);
        await waitFor('!!document.querySelector("[data-review-source]")');
        assert.equal(await evaluate('fixture.continuationSource'), null);
        assert.match(await evaluate('document.querySelector(".startup-failure-notice").textContent'), /may have received/);
        await evaluate('document.querySelector("[data-review-source]").click()');
        assert.equal(await evaluate('fixture.continuationSource'), 'other');
        assert.deepEqual(await evaluate('fixture.resumed'), []);
        await evaluate('fixture.setSessionSourceStatus("loading")');
        await waitFor('!document.querySelector("[data-review-source]")');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'session-capacity-checking') {
        // Issue #1081: a resumed session whose usage-limit determination is
        // still open must say so while the displayed attention is
        // unverified, and the indicator must clear when the field clears.
        await evaluate('fixture.setSessionState({attention:"idle",capacityCheckPending:true})');
        await waitFor('document.querySelector(".session-row-checking")?.textContent === "Checking capacity"');
        await click('details');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".detail-badge")?.textContent.includes("Checking capacity")');
        assert.match(await evaluate('document.querySelector(".detail-badge").textContent'), /Idle · Checking capacity/);
        await evaluate('fixture.setSessionState({attention:"idle"})');
        await waitFor('!document.querySelector(".detail-badge")?.textContent.includes("Checking capacity")');
        assert.equal(await evaluate('!!document.querySelector(".session-row-checking")'), false);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'session-capped-aging') {
        // Issue #1082: the sticky Capped latch must not read as a
        // present-tense fact once time has passed; the badge frames the
        // display with its detection age. A session without a projected
        // latch timestamp keeps the plain wording, and an inherited
        // display (no own latch) keeps the #1373 wording.
        await evaluate(`fixture.setSessionState({attention:"capped",usageLimitLatchedAt:new Date(Date.now()-7200000).toISOString(),usageLimitResetHint:"resets 3pm"})`);
        await click('details');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".detail-badge")?.textContent.includes("detected")');
        assert.match(await evaluate('document.querySelector(".detail-badge").textContent'), /Capped · detected .* ago · resets 3pm/);
        await evaluate('fixture.setSessionState({attention:"capped",usageLimitResetHint:"resets 3pm"})');
        await waitFor('!document.querySelector(".detail-badge")?.textContent.includes("detected")');
        assert.match(await evaluate('document.querySelector(".detail-badge").textContent'), /Capped · resets 3pm/);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'peon-capture-inspector') {
        const clickCapture = label => evaluate(`[...document.querySelectorAll(".peon-capture-inspector button")].find(button=>button.textContent===${JSON.stringify(label)}).click()`);
        await click('details');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('fixture.captureEvents.includes("select:coding")');
        assert.equal(await evaluate('!!document.querySelector(".peon-capture-inspector")'), false, 'closed qualification hides capture');
        await evaluate('document.querySelector("[data-session-activity]").click()');
        await waitFor('!document.querySelector(".session-info") && fixture.captureEvents.includes("deselect")');
        const priorSelections = await evaluate('fixture.captureEvents.filter(event=>event==="select:coding").length');
        await evaluate('fixture.captureQualified=true;document.querySelector("[data-session-menu-back]").click()');
        await waitFor('document.querySelector(".session-info") && !document.querySelector(".session-info").open');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        assert.equal(await evaluate('fixture.captureEvents.filter(event=>event==="select:coding").length'), priorSelections,
          'returning from Activity must not select a collapsed capture inspector');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".peon-capture-inspector button")?.textContent==="Capture next Peon observation"');
        assert.ok(!await evaluate('fixture.captureEvents.includes("arm")'), 'opening is never arming');
        await clickCapture("Capture next Peon observation");
        await waitFor('fixture.captureEvents.includes("arm")');
        await evaluate('fixture.captureState="ready"');
        await waitFor('[...document.querySelectorAll(".peon-capture-inspector button")].some(button=>button.textContent==="Preview capture")');
        assert.ok(!await evaluate('fixture.captureEvents.includes("preview")'), 'status never requests raw preview');
        await clickCapture("Preview capture");
        await waitFor('document.querySelector(".peon-capture-preview")?.textContent.includes("<script>synthetic inert</script>")');
        assert.equal(await evaluate('document.querySelector(".peon-capture-preview").childElementCount'), 0, 'literal markup is inert text');
        assert.equal(await evaluate('!!document.querySelector(".peon-capture-preview script")'), false);
        assert.ok(!await evaluate('fixture.captureEvents.includes("save")'), 'preview never requests export');
        await clickCapture("Export exact capture");
        await waitFor('!document.querySelector(".peon-capture-preview") && fixture.captureEvents.at(-1)==="save"');
        await evaluate('fixture.finishCaptureSave("cancelled")');
        await waitFor('document.querySelector(".peon-capture-inspector [role=status]")?.textContent==="Export cancelled. The capture is still available."');
        await clickCapture("Preview capture");
        await waitFor('document.querySelector(".peon-capture-preview")');
        await clickCapture("Export exact capture");
        await waitFor('fixture.captureEvents.filter(event=>event==="save").length===2');
        await evaluate('fixture.finishCaptureSave("destinationUnavailable")');
        await waitFor('document.querySelector(".peon-capture-inspector [role=status]")?.textContent==="The private export could not be prepared. The capture is still available."');
        await clickCapture("Preview capture");
        await waitFor('document.querySelector(".peon-capture-preview")');
        await clickCapture("Export exact capture");
        await waitFor('fixture.captureEvents.filter(event=>event==="save").length===3');
        await evaluate('fixture.finishCaptureSave("unknown")');
        await waitFor('document.querySelector(".peon-capture-inspector [role=status]")?.textContent==="Save could not be confirmed. Check the chosen folder for the export or a temporary copy."');
        assert.equal(await evaluate('[...document.querySelectorAll(".peon-capture-inspector button")].some(button=>button.textContent==="Export exact capture")'), false);
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('!document.querySelector(".peon-capture-preview") && fixture.captureEvents.at(-1)==="deselect"');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".peon-capture-inspector button")?.textContent==="Capture next Peon observation"');
        await clickCapture("Capture next Peon observation");
        await waitFor('fixture.captureEvents.filter(event=>event==="arm").length===2');
        await evaluate('fixture.captureState="ready"');
        await waitFor('[...document.querySelectorAll(".peon-capture-inspector button")].some(button=>button.textContent==="Preview capture")');
        await clickCapture("Preview capture");
        await waitFor('document.querySelector(".peon-capture-preview")');
        await evaluate('fixture.invalidateCapture()');
        await waitFor('!document.querySelector(".peon-capture-preview") && document.querySelector(".peon-capture-inspector [role=status]")?.textContent==="Capture unavailable."');
        await clickCapture("Capture next Peon observation");
        await waitFor('fixture.captureEvents.filter(event=>event==="arm").length===3');
        await evaluate('fixture.captureState="ready"');
        await waitFor('[...document.querySelectorAll(".peon-capture-inspector button")].some(button=>button.textContent==="Preview capture")');
        await clickCapture("Preview capture");
        await waitFor('document.querySelector(".peon-capture-preview")');
        await evaluate('fixture.select("other")');
        await waitFor('fixture.activeSessionId==="other" && !document.querySelector(".peon-capture-preview") && fixture.captureEvents.at(-1)==="deselect"');
        assert.equal(await evaluate('fixture.captureEvents.filter(event=>event==="arm").length'), 3);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'session-capped-evidence') {
        // Issue #465: a capped session with its own latch provenance shows
        // the matched row, pattern, scan source, and timestamp in Session
        // info, updates on reconfirmation, and clears when unlatched or
        // inherited without own evidence.
        await evaluate(`fixture.setSessionState({attention:"capped",usageLimitEvidence:{pattern:"usage limit reached",matchedRow:"Usage limit reached · resets 3pm",source:"line_snapshot",observedAt:new Date(Date.now()-1800000).toISOString()}})`);
        await click('details');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('document.querySelector(".usage-limit-evidence-row")?.textContent.includes("Usage limit reached")');
        assert.equal(await evaluate('document.querySelector(".usage-limit-evidence-row").textContent'), 'Usage limit reached · resets 3pm');
        assert.match(await evaluate('document.querySelector(".usage-limit-evidence-meta").textContent'), /Pattern “usage limit reached” · line snapshot · .* ago/);
        await evaluate(`fixture.setSessionState({attention:"capped",usageLimitEvidence:{pattern:"rate limit exceeded",matchedRow:"Rate limit exceeded · resets 4pm",source:"raw_scan_buffer"}})`);
        await waitFor('document.querySelector(".usage-limit-evidence-row")?.textContent.includes("Rate limit exceeded")');
        assert.equal(await evaluate('document.querySelector(".usage-limit-evidence-row").textContent'), 'Rate limit exceeded · resets 4pm');
        assert.match(await evaluate('document.querySelector(".usage-limit-evidence-meta").textContent'), /Pattern “rate limit exceeded” · raw scan buffer/);
        await evaluate('fixture.setSessionState({attention:"idle"})');
        await waitFor('!document.querySelector(".usage-limit-evidence")');
        await evaluate('fixture.setSessionState({attention:"capped",usageLimitInherited:true,usageLimitResetHint:"resets 4pm"})');
        assert.equal(await evaluate('!!document.querySelector(".usage-limit-evidence")'), false);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-getting-started') {
        const guide = 'document.querySelector(".workspace-picker-card h1")';
        const folder = 'document.querySelector(".workspace-picker-card .workspace-history-other-folder")';
        await waitFor(guide + ' || document.querySelector(".workspace-history-empty")');
        assert.equal(await evaluate(guide + '?.textContent'), 'Getting Started');
        assert.equal(await evaluate(folder + '.textContent.trim()'), 'Open workspace…');
        const setup = '.querySelector(".getting-started a")';
        const setupUrl = 'https://rambolarsen.github.io/orkworks/docs/user/coding-tools.html#before-your-first-session';
        assert.equal(await evaluate('document' + setup + '?.href'), setupUrl);
        assert.equal(await evaluate('document' + setup + '.target'), '_blank');
        assert.match(await evaluate('document' + setup + '.parentElement.innerText'), /install.*sign in/i);
        await captureReplay('getting-started');
        await win.setContentSize(450, 290);
        await waitFor('innerWidth === 450');
        assert.equal(await evaluate(folder + '.getBoundingClientRect().bottom <= document.querySelector(".workspace-picker-card").getBoundingClientRect().bottom'), true, 'folder action is visible without scrolling');
        await evaluate(folder + '.focus()');
        assert.equal(await evaluate('document.activeElement.getBoundingClientRect().bottom <= innerHeight'), true);
        assert.equal(await evaluate('document.querySelector(".workspace-picker-card").scrollWidth <= document.querySelector(".workspace-picker-card").clientWidth'), true);
        await captureReplay('getting-started-narrow');
        const openHelp = 'fixture.menu({action:"getting-started"})';
        const dialog = 'document.querySelector("dialog:modal")';
        await evaluate(openHelp);
        await waitFor(dialog);
        await evaluate(openHelp);
        assert.equal(await evaluate('document.querySelectorAll("dialog:modal").length'), 1);
        assert.equal(await evaluate(dialog + '.querySelector("ol").innerText'), await evaluate('document.querySelector(".workspace-picker-card ol").innerText'));
        assert.equal(await evaluate('document.getElementById(' + dialog + '.getAttribute("aria-labelledby")).closest("dialog") === ' + dialog), true);
        assert.equal(await evaluate(dialog + setup + '?.href'), setupUrl);
        assert.equal(await evaluate('document.activeElement === ' + dialog + '.querySelector("button")'), true);
        await captureReplay('getting-started-help');
        await evaluate(dialog + '.querySelector("button").click()');
        await waitFor('!document.querySelector("dialog:modal") && document.activeElement === ' + folder);

        await evaluate(folder + '.click()');
        await waitFor('!!fixture.cancelWorkspacePicker && ' + folder + '.disabled');
        await evaluate('fixture.cancelWorkspacePicker(null)');
        await waitFor('!' + folder + '.disabled');
        await fresh();
        await waitFor(guide);
        await evaluate('fixture.lifecycle({state:"opening"})');
        await waitFor('document.querySelector(".workspace-picker-connecting")');
        await evaluate('fixture.lifecycle({state:"picker",failure:{code:"sidecar_failed",message:"Open failed"}})');
        await waitFor(guide + ' && document.querySelector(".workspace-picker-alert--error")');
        await evaluate('fixture.lifecycle({state:"ready",workspace:{path:"/tmp/test",workspaceIdentity:"/tmp/test",lastActiveSessionId:null,activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor('!document.querySelector(".workspace-picker-screen")');
        await fresh();
        await waitFor('document.querySelector(".workspace-history-empty")');
        assert.equal(await evaluate(guide), null, 'empty history after a successful open does not repeat onboarding');
        await evaluate(openHelp);
        await waitFor(dialog);
        await evaluate(dialog + '.querySelector("button").click()');
        await fresh();
        await waitFor('document.querySelector(".workspace-history-empty")');
        assert.equal(await evaluate(guide), null, 'Help does not reset completion');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-skills-picker') {
        await waitFor('document.querySelector(".workspace-picker-screen")');
        await waitFor('typeof fixture.finishWorkspaceHistory==="function"');
        assert.equal(await evaluate('!!document.querySelector(".workspace-picker-screen .workspace-history-other-folder:enabled")'),
          true, 'startup browsing is available before history loads');
        assert.equal(await evaluate('!!document.querySelector(".workspace-picker-card h1")'), false);
        await evaluate('fixture.finishWorkspaceHistory({pinned:[],recent:["/tmp/test","/tmp/other"],diagnostic:null})');
        await waitFor('document.querySelector(".workspace-picker-screen .workspace-history-row-open")');
        assert.equal(await evaluate('!!document.querySelector(".workspace-picker-card h1")'), false);
        assert.equal(await evaluate('Array.from(document.querySelectorAll(".workspace-picker-screen button")).some(button => button.textContent.trim() === "Skills")'), false);
        assert.equal(await evaluate('!!document.querySelector(".workspace-picker-screen .workspace-history-other-folder")'), true);
        await win.setContentSize(900, 580);
        win.webContents.setZoomFactor(2);
        await waitFor('innerWidth === 450 && document.querySelector(".workspace-picker-screen .workspace-history-other-folder")');
        assert.equal(await evaluate('document.activeElement.closest(".workspace-picker-card") !== null'), true, 'startup focus is visible in the picker');
        const tab = async (shift = false) => {
          const modifiers = shift ? ['shift'] : [];
          win.webContents.sendInputEvent({ type: 'keyDown', keyCode: 'Tab', modifiers });
          win.webContents.sendInputEvent({ type: 'keyUp', keyCode: 'Tab', modifiers });
          await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
        };
        const firstPickerButton = 'document.querySelector(".workspace-picker-card button:not(:disabled)")';
        await tab();
        await waitFor('document.activeElement === ' + firstPickerButton);
        await evaluate('document.querySelector(".workspace-history-other-folder").focus()');
        await tab();
        assert.equal(await evaluate('document.activeElement.closest(".shell-layout")'), null, 'forward Tab skips the covered shell');
        await evaluate(firstPickerButton + '.focus()');
        await tab(true);
        assert.equal(await evaluate('document.activeElement.closest(".shell-layout")'), null, 'reverse Tab skips the covered shell');
        const shellInert = 'document.querySelector(".shell-layout").inert';
        assert.equal(await evaluate(shellInert), true);
        await evaluate('fixture.lifecycle({state:"ready",workspace:{path:"/tmp/test",workspaceIdentity:"/tmp/test",lastActiveSessionId:null,activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor('!document.querySelector(".workspace-picker-screen") && !document.querySelector(".shell-layout").inert');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-workspace-picker-connecting') {
        await waitFor('document.querySelector(".workspace-picker-screen") && document.querySelectorAll(".workspace-picker-card .workspace-history-row-open").length === 2');
        assert.equal(await evaluate('!!document.querySelector(".workspace-picker-card--connecting")'), false);
        assert.equal(await evaluate('!!document.querySelector(".workspace-picker-connecting")'), false);
        assert.equal(await evaluate('document.querySelector(".shell-layout").inert'), true);
        const initialCardHeight = await evaluate('document.querySelector(".workspace-picker-card").getBoundingClientRect().height');
        assert.ok(initialCardHeight > 0, 'picker card has rendered height before opening');

        // Click a remembered workspace in .workspace-picker-card and emit "opening".
        await evaluate('document.querySelectorAll(".workspace-picker-card .workspace-history-row-open")[0].click()');
        assert.deepEqual(await evaluate('fixture.openedRememberedPaths'), ['/tmp/alpha-project']);
        await evaluate('fixture.lifecycle({state:"opening"})');
        await waitFor('document.querySelector(".workspace-picker-card.workspace-picker-card--connecting") && document.querySelector(".workspace-picker-connecting")');
        await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');

        const connecting = await evaluate(`(() => {
          const card = document.querySelector('.workspace-picker-card');
          const status = document.querySelector('.workspace-picker-connecting');
          const bar = document.querySelector('.workspace-picker-connecting-bar');
          const spinner = document.querySelector('.workspace-picker-connecting-spinner');
          const headline = document.querySelector('.workspace-picker-connecting-headline');
          const subtitle = document.querySelector('.workspace-picker-connecting-subtitle');
          const cardRect = card.getBoundingClientRect();
          const barRect = bar?.getBoundingClientRect();
          const spinnerRect = spinner?.getBoundingClientRect();
          return {
            hasConnectingCardClass: card.classList.contains('workspace-picker-card--connecting'),
            cardHeight: cardRect.height,
            role: status.getAttribute('role'),
            ariaLive: status.getAttribute('aria-live'),
            headlineText: headline?.textContent?.trim() ?? null,
            subtitleText: subtitle?.textContent?.trim() ?? null,
            headlineColor: headline ? getComputedStyle(headline).color : null,
            subtitleColor: subtitle ? getComputedStyle(subtitle).color : null,
            barAriaHidden: bar?.getAttribute('aria-hidden') ?? null,
            barWidth: barRect?.width ?? 0,
            barHeight: barRect?.height ?? 0,
            spinnerAriaHidden: spinner?.getAttribute('aria-hidden') ?? null,
            spinnerWidth: spinnerRect?.width ?? 0,
            spinnerHeight: spinnerRect?.height ?? 0,
            hasHistoryList: !!document.querySelector('.workspace-history-list'),
          };
        })()`);
        assert.equal(connecting.hasConnectingCardClass, true);
        assert.equal(connecting.role, 'status');
        assert.equal(connecting.ariaLive, 'polite');
        assert.equal(connecting.headlineText, 'Opening alpha-project…');
        assert.equal(connecting.subtitleText, 'Starting local sidecar and restoring workspace…');
        assert.notEqual(connecting.subtitleColor, connecting.headlineColor, 'connecting subtitle stays muted relative to headline');
        assert.equal(connecting.barAriaHidden, 'true');
        assert.ok(connecting.barWidth > 0 && connecting.barHeight >= 3, 'connecting progress bar renders with visible geometry');
        assert.equal(connecting.spinnerAriaHidden, 'true');
        assert.ok(connecting.spinnerWidth >= 20 && connecting.spinnerHeight >= 20, 'connecting spinner renders with visible geometry');
        assert.equal(connecting.hasHistoryList, false, 'workspace list is replaced while connecting');
        assert.ok(connecting.cardHeight >= 220, `connecting card height (${connecting.cardHeight}) must not collapse below min-height`);

        // Emit plain "picker" (no failure) and verify connecting view clears without an error alert.
        await evaluate('fixture.lifecycle({state:"picker"})');
        await evaluate('fixture.resolveRememberedWorkspace?.(false)');
        await waitFor('!document.querySelector(".workspace-picker-connecting") && document.querySelector(".workspace-history-list")');
        assert.equal(await evaluate('!!document.querySelector(".workspace-picker-card--connecting")'), false);
        assert.equal(await evaluate('!!document.querySelector(".workspace-picker-alert--error")'), false);

        // Re-open the first remembered workspace, emit "opening", then emit "picker" with a failure diagnostic.
        await evaluate('document.querySelectorAll(".workspace-picker-card .workspace-history-row-open")[0].click()');
        await evaluate('fixture.lifecycle({state:"opening"})');
        await waitFor('document.querySelector(".workspace-picker-connecting-headline")?.textContent?.trim() === "Opening alpha-project…"');
        await evaluate('fixture.lifecycle({state:"picker",failure:{code:"sidecar_failed",message:"Sidecar exited before readiness"}})');
        await evaluate('fixture.resolveRememberedWorkspace?.(false)');
        await waitFor('!document.querySelector(".workspace-picker-connecting") && document.querySelector(".workspace-picker-alert--error") && document.querySelector(".workspace-history-list")');
        await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');

        const failed = await evaluate(`(() => {
          const card = document.querySelector('.workspace-picker-card');
          const alerts = document.querySelector('.workspace-picker-alerts');
          const errorAlert = document.querySelector('.workspace-picker-alert--error');
          const retryButton = errorAlert?.querySelector('.workspace-picker-alert-action');
          const historyList = document.querySelector('.workspace-history-list');
          const alertsRect = alerts.getBoundingClientRect();
          const historyRect = historyList.getBoundingClientRect();
          return {
            hasConnectingCardClass: card.classList.contains('workspace-picker-card--connecting'),
            hasConnectingView: !!document.querySelector('.workspace-picker-connecting'),
            alertRole: errorAlert?.getAttribute('role') ?? null,
            alertTitle: errorAlert?.getAttribute('title') ?? null,
            alertText: errorAlert?.textContent?.trim() ?? null,
            retryText: retryButton?.textContent?.trim() ?? null,
            retryDisabled: retryButton ? retryButton.disabled : null,
            alertsBottom: alertsRect.bottom,
            historyTop: historyRect.top,
          };
        })()`);
        assert.equal(failed.hasConnectingCardClass, false);
        assert.equal(failed.hasConnectingView, false);
        assert.equal(failed.alertRole, 'alert');
        assert.equal(failed.alertTitle, 'Sidecar exited before readiness');
        assert.match(failed.alertText, /Workspace switch needs attention/);
        assert.equal(failed.retryText, 'Retry');
        assert.equal(failed.retryDisabled, false);
        assert.ok(failed.alertsBottom <= failed.historyTop + 1, `diagnostic alert (${failed.alertsBottom}) must sit cleanly above the workspace list (${failed.historyTop})`);

        // Click the second remembered workspace, emit "opening", then emit "ready" to dismiss picker cleanly.
        await evaluate('document.querySelectorAll(".workspace-picker-card .workspace-history-row-open")[1].click()');
        assert.deepEqual(await evaluate('fixture.openedRememberedPaths'), ['/tmp/alpha-project', '/tmp/alpha-project', '/tmp/beta-project']);
        await evaluate('fixture.lifecycle({state:"opening"})');
        await waitFor('document.querySelector(".workspace-picker-connecting-headline")?.textContent?.trim() === "Opening beta-project…"');
        assert.equal(await evaluate('!!document.querySelector(".workspace-picker-alert--error")'), false, 'new opening transition clears prior failure alert');

        await evaluate('fixture.lifecycle({state:"ready",port:12345,workspace:{path:"/tmp/beta-project",workspaceIdentity:"/tmp/beta-project",lastActiveSessionId:null,activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await evaluate('fixture.resolveRememberedWorkspace?.(true)');
        await waitFor('!document.querySelector(".workspace-picker-screen") && !document.querySelector(".shell-layout").inert');
        assert.equal(await evaluate('!!document.querySelector(".workspace-picker-connecting")'), false);
        assert.equal(await evaluate('!!document.querySelector(".workspace-picker-card--connecting")'), false);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-peon-health') {
        await waitFor('document.querySelector("[data-session-id=created]") && fixture.sessionPolls >= 2');
        assert.equal(await evaluate('!!document.querySelector(".workspace-alert")'), false);
        await evaluate('fixture.sessionList = fixture.sessionList.map(s => ({...s, peonDiagnostics:{...s.peonDiagnostics, lastAttemptAt:new Date().toISOString()}}))');
        await waitFor('document.querySelector(".workspace-alert button")?.textContent === "Check Peon health"');
        assert.equal(await evaluate('document.querySelector(".workspace-alert").textContent.includes("PRIVATE_DETAIL")'), false);
        await evaluate('document.querySelector(".workspace-alert button").click()');
        await waitFor('document.querySelector(".peon-health")?.textContent.includes("1 failed")');
        assert.equal(await evaluate('!!document.querySelector(".workspace-alert")'), false);
        assert.equal(await evaluate('document.querySelector(".peon-health").open'), true);
        await evaluate('fixture.sessionList = fixture.sessionList.map(s => ({...s, peonDiagnostics:{schedulerState:"completed", lastSuccessfulInferenceAt:new Date().toISOString()}}))');
        await waitFor('document.querySelector(".peon-health summary time")');
        assert.equal(await evaluate('document.querySelector(".peon-health").open'), false);
        await evaluate('document.querySelector(".peon-health summary").click()');
        assert.equal(await evaluate('document.querySelector(".peon-health p time").getBoundingClientRect().height > 0'), true);
        await evaluate(`document.querySelector('[aria-label="Close settings"]').click()`);
        await waitFor('!document.querySelector(".settings-nav")');
        assert.equal(await evaluate('!!document.querySelector(".workspace-alert")'), false);
        return;
      } else if (scenario === 'app-workspace-hook-notice') {
        await waitFor('document.querySelector(".workspace-alert")?.textContent.includes("The OrkWorks hook for Codex is outdated. OrkWorks may miss session attention updates.")');
        assert.equal(await evaluate('document.querySelector(".workspace-alert button").textContent'), 'Review hook');
        assert.equal(await evaluate('document.querySelectorAll(".workspace-alerts .workspace-alert").length'), 4);
        await win.setContentSize(360, 700);
        await waitFor('innerWidth === 360');
        assert.equal(await evaluate(`[...document.querySelectorAll(".workspace-alert")].every(row => {
          const message = row.querySelector('[role="status"]');
          const button = row.querySelector('button');
          return message.scrollWidth <= message.clientWidth &&
            button.getBoundingClientRect().right <= row.getBoundingClientRect().right &&
            button.getBoundingClientRect().top >= message.getBoundingClientRect().bottom;
        })`), true, 'stacked warnings and actions fit a narrow window');
        await evaluate('document.querySelector(".workspace-alert button").click()');
        await waitFor('document.querySelector(".settings-content h3")?.textContent === "Active coding tools"');
        await evaluate('fixture.hookState = "trust"; document.querySelector("[aria-label=\\"Close settings\\"]").click()');
        await waitFor('document.querySelector(".workspace-alert")?.textContent.includes("Run /hooks in Codex")');
        await waitFor('typeof fixture.hookRetry === "function"');
        await evaluate('fixture.hookState = "unavailable"; fixture.runHookRetry()');
        await waitFor('fixture.hookFailures === 1');
        await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
        assert.match(await evaluate('document.querySelector(".workspace-alert")?.textContent ?? ""'), /Run \/hooks in Codex/);
        assert.equal(await evaluate('typeof fixture.hookRetry'), 'function', 'the failed check schedules another retry');
        await evaluate('fixture.hookState = "active"; fixture.runHookRetry()');
        await waitFor('!document.querySelector(".workspace-alert")');
        assert.equal(await evaluate('typeof fixture.hookRetry'), 'undefined', 'a healthy response stops polling');
        await evaluate('fixture.deferHookStatus = true; window.dispatchEvent(new Event("focus"))');
        await waitFor('!!fixture.releaseHookStatus');
        await evaluate('fixture.lifecycle({state:"ready",workspace:{path:"/tmp/other",workspaceIdentity:"/tmp/other",lastActiveSessionId:null,activeHarnessIds:["codex"]},historyDiagnostic:null})');
        await waitFor('fixture.hookReads >= 5 && document.querySelector(".shell-workspace .titlebar-text")?.textContent === "other"');
        await evaluate('fixture.releaseHookStatus(); new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
        assert.equal(await evaluate('!!document.querySelector(".workspace-alert")'), false);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-session-attention-alerts') {
        const selected = id => `document.querySelector('[data-session-id=${id}]')?.dataset.selected === 'true'`;
        const toast = 'document.querySelector(".toast button:not(.toast-dismiss)")';
        await waitFor(selected('created'));
        assert.equal(await evaluate(`!!${toast}`), false, 'existing waits stay quiet on load');

        const assertNoFallback = await startAlertUpdates();
        await evaluate('fixture.setAttention("other", "working")');
        await waitFor('document.querySelector("[data-session-id=other]")?.dataset.attention === "working"');
        await evaluate('document.querySelector("[data-shell-settings]").click()');
        await waitFor('!!document.querySelector(".settings-nav")');
        await evaluate('fixture.setAttention("other", "needs_you")');
        await waitFor('document.querySelector("[data-session-id=other]")?.textContent.includes("Needs you")');
        await evaluate('fixture.patchAlertSession("other", {label: "Renamed session"})');
        await waitFor('document.querySelector("[data-session-id=other]")?.textContent.includes("Renamed session")');
        assert.equal(await evaluate(`!!${toast}`), false, 'settings defers the toast');
        await evaluate(`document.querySelector('[aria-label="Close settings"]').click()`);
        await waitFor(`${toast}?.textContent === "Open session"`);
        assert.match(await evaluate(`${toast}.closest(".toast").textContent`), /Renamed session needs you/);
        await evaluate(`${toast}.click()`);
        await waitFor(selected('other'));

        await evaluate('fixture.setAttention("other", "working")');
        await waitFor('document.querySelector("[data-session-id=other]")?.dataset.attention === "working"');
        await evaluate('fixture.setAttention("other", "needs_you")');
        await waitFor('document.querySelector("[data-session-id=other]")?.textContent.includes("Needs you")');
        assert.equal(await evaluate(`!!${toast}`), false, 'the visible session stays quiet');

        await evaluate('document.querySelector("[data-shell-settings]").click()');
        await waitFor('!!document.querySelector(".settings-nav")');
        await evaluate('[...document.querySelectorAll(".settings-nav button")].find(b=>b.textContent==="Notifications").click()');
        const desktopToggle = 'document.querySelector(".settings-content [role=switch]")';
        await waitFor(`${desktopToggle}?.getAttribute("aria-checked") === "false"`);
        await evaluate(`${desktopToggle}.click()`);
        await waitFor(`${desktopToggle}?.getAttribute("aria-checked") === "true"`);
        await evaluate('fixture.focused=false; fixture.setAttention("created", "needs_you")');
        await waitFor('document.querySelector("[data-session-id=created]")?.textContent.includes("Needs you")');
        assert.equal(await evaluate('fixture.desktopAlerts.length'), 0, 'a modal defers navigation alerts');
        await evaluate('document.querySelector("[aria-label=\\"Close settings\\"]").click()');
        await waitFor('fixture.desktopAlerts.length === 1');
        assert.equal(await evaluate(`!!${toast}`), false, 'desktop alerts have their own channel');
        await evaluate('fixture.desktopAlerts[0].complete(true)');
        await waitFor(selected('created'));

        await evaluate('fixture.setAttention("other", "working")');
        await waitFor('document.querySelector("[data-session-id=other]")?.dataset.attention === "working"');
        await evaluate('fixture.menu({action:"getting-started"})');
        await waitFor('document.querySelector("dialog:modal")');
        await evaluate('fixture.setAttention("other", "needs_you")');
        await waitFor('document.querySelector("[data-session-id=other]")?.textContent.includes("Needs you")');
        assert.equal(await evaluate('fixture.desktopAlerts.length'), 1, 'Getting Started defers navigation alerts');
        await evaluate('document.querySelector("dialog:modal button").click()');
        await waitFor('fixture.desktopAlerts.length === 2');
        await evaluate('fixture.setAttention("other", "working")');
        await waitFor('fixture.closedAlerts.includes(fixture.desktopAlerts[1].id)');
        await evaluate('fixture.desktopAlerts[1].complete(true)');
        assert.equal(await evaluate(selected('created')), true, 'resolved waits cannot navigate');

        await evaluate('fixture.setAttention("other", "needs_you")');
        await waitFor('fixture.desktopAlerts.length === 3');
        await evaluate('fixture.patchAlertSession("other",{lifecycle:"dead"})');
        await waitFor('fixture.closedAlerts.includes(fixture.desktopAlerts[2].id)');
        await evaluate('fixture.desktopAlerts[2].complete(true)');
        assert.equal(await evaluate(selected('created')), true, 'ended sessions cannot navigate');

        await evaluate('fixture.patchAlertSession("other",{lifecycle:"alive",attention:"needs_you"})');
        await waitFor('fixture.desktopAlerts.length === 4');
        await assertNoFallback();
        await evaluate('fixture.lifecycle({state:"ready",workspace:{path:"/tmp/other",workspaceIdentity:"/tmp/other",lastActiveSessionId:"created",activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor('fixture.closedAlerts.includes(fixture.desktopAlerts[3].id) && document.querySelector(".shell-workspace .titlebar-text")?.textContent === "other"');
        await evaluate('fixture.desktopAlerts[3].complete(true)');
        await waitFor(selected('created'));
        assert.equal(await evaluate('fixture.desktopAlerts.length'), 4, 'new workspace establishes a quiet baseline');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-session-auto-archive-alerts') {
        const selected = id => `document.querySelector('[data-session-id=${id}]')?.dataset.selected === 'true'`;
        await waitFor(selected('created'));
        assert.equal(await evaluate('fixture.desktopAlerts.length'), 0);

        const assertNoFallback = await startAlertUpdates();
        await evaluate('fixture.patchAlertSession("other",{sessionState:"active",attention:"idle",autoArchiveWarning:{warnedAt:"2026-12-01T00:00:00Z",scheduledAt:"2026-12-02T00:00:00Z"}})');
        await waitFor('fixture.desktopAlerts.length === 1');
        assert.equal(await evaluate('fixture.desktopAlerts[0].kind'), 'auto_archive_warning');
        await evaluate('fixture.patchAlertSession("other",{favorited:true,autoArchiveWarning:null})');
        await waitFor('fixture.closedAlerts.includes(fixture.desktopAlerts[0].id)');

        await evaluate('fixture.patchAlertSession("other",{favorited:false,autoArchiveWarning:{warnedAt:"2026-12-03T00:00:00Z",scheduledAt:"2026-12-04T00:00:00Z"}})');
        await waitFor('fixture.desktopAlerts.length === 2');
        assert.equal(await evaluate('fixture.desktopAlerts[1].kind'), 'auto_archive_warning');
        await evaluate('fixture.desktopAlerts[0].complete(true)');
        assert.equal(await evaluate(selected('created')), true, 'a canceled auto-archive warning cannot navigate');
        await evaluate('fixture.desktopAlerts[1].complete(true)');
        await waitFor(selected('other'));
        await assertNoFallback();
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-session-alert-resume-warning') {
        const row = 'document.querySelector("[data-session-id=other]")';
        const toast = 'document.querySelector(".toast button:not(.toast-dismiss)")';
        await waitFor('document.querySelector("[data-session-id=created]")?.dataset.selected === "true"');
        const assertNoFallback = await startAlertUpdates();
        await evaluate(`fixture.patchAlertSessions({
          created: {lifecycle:"dead",status:"ended",memoryState:"resumable",resumeStrategy:"latest_cwd",
            resumeOptions:[{strategy:"latest_cwd",available:true,label:"Latest in folder",preferred:true}]},
          other: {attention:"working"}
        })`);
        await waitFor('document.querySelector("[data-shell-resume]")?.textContent.includes("Latest in folder")');
        await evaluate('document.querySelector("[data-shell-resume]").click()');
        await waitFor('document.querySelector("[data-resume-warning]")?.open');
        await evaluate('fixture.setAttention("other", "needs_you")');
        await waitFor(`${row}?.textContent.includes("Needs you")`);
        assert.equal(await evaluate(`!!${toast}`), false, 'the native warning defers the alert');
        await evaluate('document.querySelector("[data-resume-warning] button").click()');
        await waitFor(`${toast}?.textContent === "Open session"`);
        await evaluate(`${toast}.click()`);
        await waitFor(`${row}?.dataset.selected === "true"`);
        await assertNoFallback();
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-startup-composer') {
        await waitFor('!!fixture.releaseSessions');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=new-session]")'), false,
          'automatic creation waits for session restoration to settle');
        await evaluate('fixture.releaseSessions()');
        await waitFor('!!document.querySelector("[data-session-id=created]")');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=new-session]")'), true,
          'loading session records without a restored selection keeps the composer visible');
        const appearance = await evaluate('[document.documentElement.getAttribute("data-theme"), document.documentElement.getAttribute("data-palette")]');
        await evaluate('void Object.assign(document.documentElement.dataset,{theme:"dark",palette:"high-contrast"})');
        // The hidden window may omit focus-visible, so apply only the paint state.
        win.webContents.debugger.attach('1.3');
        try {
          await win.webContents.debugger.sendCommand('DOM.enable');
          await win.webContents.debugger.sendCommand('CSS.enable');
          const {root}=await win.webContents.debugger.sendCommand('DOM.getDocument');
          for (const selector of ['.new-session-composer select', '.new-session-composer .new-session-cancel']) {
            const {nodeId}=await win.webContents.debugger.sendCommand('DOM.querySelector',{nodeId:root.nodeId,selector});
            await win.webContents.debugger.sendCommand('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:['focus-visible']});
            const outline=await evaluate(`(() => {
              const style=getComputedStyle(document.querySelector(${javascriptLiteral(selector)}));
              return [style.outlineColor,style.outlineStyle,style.outlineWidth,style.outlineOffset];
            })()`);
            assert.deepEqual(outline,['rgb(255, 211, 61)','solid','2px','3px'],selector+' uses the palette focus color and outline offset');
          }
        } finally {
          win.webContents.debugger.detach();
          await evaluate(`(() => {
            const root=document.documentElement;
            for (const [attribute,value] of Object.entries({'data-theme':${javascriptLiteral(appearance[0])},'data-palette':${javascriptLiteral(appearance[1])}})) {
              if (value===null) root.removeAttribute(attribute);
              else root.setAttribute(attribute,value);
            }
          })()`);
        }
        assert.equal(await evaluate('fixture.posts'), 0, 'startup never starts a session');
        await evaluate('Array.from(document.querySelectorAll("[data-shell-region=new-session] button")).find(button=>button.textContent==="Cancel").click()');
        await waitFor('!document.querySelector("[data-shell-region=new-session]")');
        assert.equal(await evaluate('document.querySelector(".shell-context h1").textContent'), 'Terminal');
        await evaluate('document.querySelector("[data-session-id=created] .session-row-select").click()');
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=new-session]")'), false);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-review-terminal-links') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await evaluate('fixture.deferSelection=true;fixture.selectedDocument={kind:"design",selectionId:"d".repeat(64),branch:"sibling"}');
        await waitFor('document.querySelector("[data-shell-command=changes]")?.disabled===false');
        const activatePath = async (historical = false) => {
          const path = historical ? 'specs/history.md' : 'specs/clicked.md';
          await waitFor(`[...document.querySelectorAll('.terminal-container .xterm-rows > div')].some(row=>row.textContent===${javascriptLiteral(path)})`);
          const {point, resetPoint} = await evaluate(`(()=>{
            const screen=document.querySelector('.terminal-container .xterm-screen');
            const rect=screen.getBoundingClientRect();
            const term=fixture.runtime()?.terminal;
            const cellWidth=rect.width/${historical ? 80 : 'term.cols'};
            const cellHeight=rect.height/${historical ? 24 : 'term.rows'};
            const x=Math.round(rect.x+cellWidth*3);
            return {point:{x,y:Math.round(rect.y+cellHeight*0.5)},resetPoint:{x,y:Math.round(rect.y+cellHeight*1.5)}};
          })()`);
          // An early hover can cache an empty provider result. Changing rows
          // starts a fresh native hover after the text has actually rendered.
          const resetAfter = await evaluate('performance.now()');
          win.webContents.sendInputEvent({type:'mouseMove',...resetPoint});
          await waitFor(`fixture.linkTrace.some(event=>event.type==='move' && event.at>=${resetAfter} && event.x===${resetPoint.x} && event.y===${resetPoint.y})`);
          win.webContents.sendInputEvent({type:'mouseMove',...point});
          try { await waitFor('document.querySelector(".xterm-cursor-pointer")'); }
          finally { console.error('link-trace',historical,JSON.stringify(await evaluate('({events:fixture.linkTrace,current:fixture.linkState()})'))); }
          win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...point});
          win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...point});
        };
        await evaluate('fixture.output("specs/clicked.md\\r\\n")');
        await waitFor('fixture.runtime().terminal.buffer.active.getLine(0)?.translateToString(true)==="specs/clicked.md"');
        await activatePath();
        await waitFor('fixture.planSelections.length===1');
        await waitFor('!!fixture.finishSelection');
        await evaluate('fixture.sessionList=fixture.sessionList.map(session=>session.id==="created"?{...session,hasOpenablePlan:true,planDocuments:{branch:"feature",sharedSessions:1,steps:[{kind:"design",available:true,pinned:true,selectionId:"d".repeat(64)},{kind:"implementation",available:true,pinned:false,selectionId:"a".repeat(64)}]}}:session)');
        await new Promise(resolve=>setTimeout(resolve,600));
        await evaluate('fixture.finishSelection();fixture.deferSelection=false');
        assert.deepEqual(await evaluate('fixture.planSelections'), [['created','specs/clicked.md']]);
        await waitFor('fixture.reads.length===1');
        await waitFor('document.querySelector("[data-shell-region=inspector] [data-document-preview-content]")?.textContent.includes("Clicked document")');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=terminal]")'), true);
        assert.equal(await evaluate('fixture.prompts'), 0);
        await evaluate('fixture.reads=[];fixture.documentKinds=[];fixture.documentSelectionIds=[];document.querySelector("[data-document-open-review]").click()');
        await waitFor('document.querySelector("[data-shell-region=review]")?.textContent.includes("Clicked document")');
        assert.deepEqual(await evaluate('fixture.planSelections'), [['created','specs/clicked.md']]);
        assert.equal(await evaluate('fixture.prompts'), 0, 'reading never requests an independent review');
        assert.equal(await evaluate('fixture.documentKinds.at(-1)'), 'design');
        await evaluate('document.querySelector("[data-review-request]").click()');
        await waitFor('fixture.prompts===1');
        assert.equal(await evaluate('fixture.promptKind'), 'design');
        assert.equal(await evaluate('fixture.promptSelectionId'), 'd'.repeat(64));
        await evaluate('fixture.finishPrompt();fixture.selectedDocument=undefined');
        await evaluate('fixture.sessionList=fixture.sessionList.map(session=>session.id==="created"?{...session,planDocuments:{...session.planDocuments,steps:session.planDocuments.steps.map(step=>step.kind==="design"?{...step,selectionId:"b".repeat(64)}:step)}}:session)');
        await waitFor('fixture.reads.length===2 && document.querySelector(".review-plan-content")?.textContent.includes("Clicked document")');
        assert.equal(await evaluate('fixture.documentSelectionIds.at(-1)'), 'd'.repeat(64), 'session-branch polling retains the explicitly opened sibling');
        await evaluate('document.querySelector("[data-review-return]").click()');
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await evaluate('fixture.selectionFailure=true');
        await activatePath();
        await waitFor('document.body.textContent.includes("Document is unavailable")');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),false);
        await evaluate('fixture.selectionFailure=false;fixture.deferSelection=true');
        await activatePath();
        await waitFor('!!fixture.finishSelection');
        await evaluate('fixture.holdReplayWrite=true');
        await evaluate('document.querySelector("[data-session-id=other] .session-row-select").click()');
        await waitFor('document.querySelector(".shell-context h1").textContent==="other"');
        await evaluate('fixture.finishSelection()');
        await waitFor('document.querySelector(".historical-terminal-size")');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),false,'late selection cannot open another session');
        assert.deepEqual(await evaluate('fixture.reads'), ['created','created']);
        await evaluate('fixture.deferSelection=false');
        await waitFor('!!fixture.releaseReplayWrite && !!fixture.linkState().transform');
        const earlyPoint = await evaluate('(()=>{const r=document.querySelector(".terminal-container .xterm-screen").getBoundingClientRect();return {x:Math.round(r.x+r.width/80*3),y:Math.round(r.y+r.height/24*0.5)}})()');
        const earlyAfter = await evaluate('performance.now()');
        win.webContents.sendInputEvent({type:'mouseMove',...earlyPoint});
        await waitFor(`fixture.linkTrace.some(event=>event.type==='provider' && event.at>=${earlyAfter} && event.y===1 && event.state.cols===80 && event.state.rows===24 && event.state.line==='' && !event.links)`);
        await evaluate('fixture.releaseReplayWrite()');
        await evaluate('fixture.selectedDocument={kind:"design",selectionId:"d".repeat(64),branch:"sibling"}');
        await activatePath(true);
        await waitFor('document.querySelector("[data-document-preview-content]")?.textContent.includes("Other session plan")');
        assert.deepEqual(await evaluate('fixture.planSelections.at(-1)'), ['other','specs/history.md']);
        await evaluate('fixture.readsBeforeRepeat=fixture.reads.length;document.querySelector("[data-shell-terminal-focus]").focus()');
        await waitFor('document.activeElement?.hasAttribute("data-shell-terminal-focus") || document.activeElement?.classList.contains("xterm-helper-textarea")');
        await activatePath(true);
        await waitFor('document.activeElement?.matches("[data-shell-region=inspector] [data-shell-page-heading]")');
        assert.equal(await evaluate('fixture.reads.length'), await evaluate('fixture.readsBeforeRepeat'), 'reopening the same document keeps its bytes');
        win.webContents.setZoomFactor(2);
        await waitFor('document.querySelector("[data-shell-region=utility] [data-document-preview-content]")?.textContent.includes("Other session plan")');
        await evaluate('document.querySelector("[data-shell-region=utility] [data-shell-return]").click()');
        await waitFor('!!document.querySelector("[data-shell-region=terminal]")');
        await waitFor('document.activeElement?.getAttribute("data-shell-command")==="details"');
        win.webContents.setZoomFactor(1);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'open-session-app') {
        await waitFor('document.querySelector("[data-session-app-trigger]").textContent.includes("Open in")');
        await evaluate('new Promise(resolve=>setTimeout(resolve,400))');
        assert.deepEqual(await evaluate('fixture.nativeInspections'), [], 'selection never requests a session inspection');
        assert.deepEqual(await evaluate('fixture.nativeOpened'), []);
        await evaluate('document.querySelector("[data-session-app-trigger]").click()');
        await waitFor('document.querySelector(".session-app-menu").textContent.includes("not been captured")');
        assert.equal(await evaluate('document.querySelector("[data-session-app-open]").disabled'), true);
        assert.equal(await evaluate('document.querySelector("[data-session-app-vscode]").disabled'), false, 'folder opening does not require native identity');
        assert.equal(await evaluate('!!document.querySelector("[data-session-app-vscode] svg")'), true);
        assert.equal(await evaluate('!!document.querySelector("[data-session-app-open] svg")'), true);
        await evaluate('document.querySelector("[data-session-app-vscode]").click()');
        await waitFor('fixture.nativeOpened.length===1');
        assert.deepEqual(await evaluate('fixture.nativeOpened'), [['/real/test','coding','vscode']]);
        await waitFor('!document.querySelector(".session-app-popover")');

        await evaluate('fixture.nativeOpened=[];fixture.setSessionState({cwd:"",enrichment:{state:"pending"}});document.querySelector("[data-session-app-trigger]").click()');
        await waitFor('document.querySelector("[data-session-app-vscode]")?.disabled');
        await evaluate('fixture.setSessionState({cwd:"",worktreeBinding:{root:"/tmp/worktree"}})');
        await waitFor('document.querySelector("[data-session-app-vscode]:enabled")');
        await evaluate('fixture.setSessionState({harnessId:"claude-code",lifecycle:"alive",resume:{harnessSessionId:"12345678-1234-1234-1234-123456789abc"}})');
        await waitFor('document.querySelector(".session-app-menu").textContent.includes("Close this session")');
        assert.equal(await evaluate('document.querySelector("[data-session-app-open]").disabled'), true);
        await evaluate('fixture.setSessionState({harnessId:"claude-code",lifecycle:"dead",resume:{harnessSessionId:"12345678-1234-1234-1234-123456789abc"}})');
        await waitFor('document.querySelector("[data-session-app-open]:enabled")?.textContent.includes("Claude")');
        await evaluate('fixture.setSessionState({resume:{harnessSessionId:"12345678-1234-1234-1234-123456789abc"}})');
        await waitFor('document.querySelector("[data-session-app-trigger]").textContent.includes("Open in")');
        await waitFor('document.querySelector("[data-session-app-open]:enabled")?.textContent.includes("ChatGPT")');
        await evaluate('document.querySelector("[data-session-app-open]").click()');
        await waitFor('fixture.nativeOpened.length===1');
        assert.deepEqual(await evaluate('fixture.nativeOpened'), [['/real/test','coding','native']]);
        await evaluate('fixture.select("other")');
        await waitFor('document.querySelector(".shell-context h1").textContent==="other"');
        await evaluate('new Promise(resolve=>setTimeout(resolve,400))');
        assert.deepEqual(await evaluate('fixture.nativeInspections'), []);
        await evaluate('fixture.nativeFailure=true;document.querySelector("[data-session-app-trigger]").click()');
        await waitFor('document.querySelector("[data-session-app-open]")&&!document.querySelector("[data-session-app-open]").disabled');
        await evaluate('document.querySelector("[data-session-app-open]").click()');
        await waitFor('document.querySelector(".session-app-menu [role=alert]")');
        assert.match(await evaluate('document.querySelector(".session-app-menu").textContent'), /App refused/);
        await evaluate('document.querySelector("[data-session-app-trigger]").dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
        await waitFor('!document.querySelector(".session-app-popover")');
        assert.equal(await evaluate('document.activeElement.hasAttribute("data-session-app-trigger")'),true);
        await evaluate('fixture.setSessionState({harnessId:"claude-code",lifecycle:"alive",resume:{harnessSessionId:"12345678-1234-1234-1234-123456789abc"}});document.querySelector("[data-session-app-trigger]").click()');
        await waitFor('document.querySelector(".session-app-menu").textContent.includes("Close this session")');
        assert.equal(await evaluate('document.querySelector("[data-session-app-open]").disabled'),true);
        await evaluate('fixture.advanceWorkspace()');
        await waitFor('!document.querySelector(".session-app-popover")');
        await win.setContentSize(360,700);
        await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
        await evaluate('fixture.setSessionState({resume:{harnessSessionId:"12345678-1234-1234-1234-123456789abc"}});document.querySelector("[data-session-app-trigger]").click()');
        await waitFor('document.querySelector("[data-session-app-open]")&&!document.querySelector("[data-session-app-open]").disabled');
        assert.ok(await evaluate('(()=>{const r=document.querySelector(".session-app-popover").getBoundingClientRect();return r.x>=0&&r.right<=innerWidth})()'), 'menu stays within compact viewport');
        if (process.env.ORKWORKS_CAPTURE_SESSION_APP) {
          const {writeFileSync}=await import('node:fs');
          writeFileSync(process.env.ORKWORKS_CAPTURE_SESSION_APP,(await win.webContents.capturePage()).toPNG());
        }
        await evaluate('window.orkworks.sessionApps.vscode=false;window.orkworks.sessionApps.codex=false;fixture.advanceWorkspace()');
        await waitFor('!document.querySelector(".session-app-popover")');
        await evaluate('document.querySelector("[data-session-app-trigger]").click()');
        await waitFor('document.querySelector(".session-app-menu").textContent.includes("no registered")');
        assert.equal(await evaluate('document.querySelector("[data-session-app-open]").disabled'), true);
        assert.equal(await evaluate('document.querySelector("[data-session-app-vscode]")'), null);
        await evaluate('delete window.orkworks.sessionApps;fixture.advanceWorkspace()');
        await waitFor('!document.querySelector(".session-app-popover")');
        await evaluate('fixture.setSessionState({resume:{harnessSessionId:"12345678-1234-1234-1234-123456789abc"}});document.querySelector("[data-session-app-trigger]").click()');
        await waitFor('document.querySelector(".session-app-menu").textContent.includes("Restart OrkWorks to enable")');
        assert.equal(await evaluate('document.querySelector("[data-session-app-open]").disabled'), true);
        assert.equal(await evaluate('document.querySelector("[data-session-app-vscode]")'), null);
        await evaluate('fixture.setCreating(true)');
        await waitFor('!document.querySelector("[data-session-app-trigger]")');
        await evaluate('fixture.setCreating(false);fixture.select(null)');
        await waitFor('document.querySelector(".shell-context h1").textContent==="Terminal"');
        assert.equal(await evaluate('!!document.querySelector("[data-session-app-trigger]")'),false);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'compact-menus') {
        // Catch menus whose last action is present in the DOM but clipped off-screen.
        const reachable = async (menuSelector, lastSelector, triggerSelector) => {
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          const bounds = await evaluate(`(()=>{const r=document.querySelector(${javascriptLiteral(menuSelector)}).getBoundingClientRect();return {left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:innerWidth,height:innerHeight}})()`);
          assert.ok(bounds.left>=0&&bounds.right<=bounds.width&&bounds.top>=0&&bounds.bottom<=bounds.height,
            menuSelector+' stays inside the short viewport: '+JSON.stringify(bounds));
          assert.ok(await evaluate(`(()=>{const b=document.querySelector(${javascriptLiteral(triggerSelector)});const r=b.getBoundingClientRect();return document.elementFromPoint(r.left+r.width/2,r.top+r.height/2)?.closest('button, summary')===b})()`), 'open menu leaves its invoker visible');
          await evaluate(`(()=>{const b=document.querySelector(${javascriptLiteral(lastSelector)});b.focus();b.scrollIntoView({block:'nearest'})})()`);
          assert.ok(await evaluate(`(()=>{const b=document.querySelector(${javascriptLiteral(lastSelector)});const r=b.getBoundingClientRect();return b===document.activeElement&&r.top>=0&&r.bottom<=innerHeight&&document.elementFromPoint(r.left+r.width/2,r.top+r.height/2)?.closest('button')===b})()`), 'last action is visible and hit-testable');
        };
        await win.setContentSize(483,265);
        await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
        await evaluate('document.getElementById("root").style.paddingTop="38px";fixture.setSessionState({cwd:"/tmp/available-vscode",branch:"feature",label:"Inspect a long session title while keeping all navigation controls"})');
        const openMore = async () => {
          await waitFor('document.querySelector("[data-toolbar-more]")');
          await evaluate('document.querySelector("[data-toolbar-more]").focus()');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Enter'});
          win.webContents.sendInputEvent({type:'char',keyCode:String.fromCharCode(13)});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Enter'});
          await waitFor('document.querySelector("[data-toolbar-more]").getAttribute("aria-expanded")==="true"');
          await reachable('.shell-session-controls','[data-shell-command=changes]','[data-toolbar-more]');
        };
        await openMore();
        await evaluate('const b=document.querySelector("[data-session-app-trigger]");b.focus();b.click()');
        await waitFor('document.querySelector("[data-session-app-vscode]")');
        await reachable('.session-app-popover','[data-session-app-vscode]','[data-session-app-trigger]');
        await win.setContentSize(360,240);
        await waitFor('innerWidth===360');
        await reachable('.session-app-popover','[data-session-app-vscode]','[data-session-app-trigger]');
        await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
        await waitFor('!document.querySelector(".session-app-popover")');
        assert.ok(await evaluate('document.activeElement.hasAttribute("data-session-app-trigger")'),'Open in returns focus to its invoker');

        await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
        await waitFor('document.activeElement.matches("[data-toolbar-more][aria-expanded=false]")');
        await evaluate('document.querySelector(".shell-navigation-menu summary").click()');
        await waitFor('document.querySelector(".shell-navigation-menu").open');
        await reachable('.shell-navigation-popover','.shell-navigation-popover [data-shell-settings]','.shell-navigation-menu summary');
        await evaluate('fixture.advanceWorkspace()');
        await waitFor('fixture.workspaceGeneration===1&&!document.querySelector(".shell-navigation-menu").open');
        await evaluate('document.querySelector(".shell-navigation-menu summary").click()');
        await reachable('.shell-navigation-popover','.shell-navigation-popover [data-shell-settings]','.shell-navigation-menu summary');
        await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
        assert.equal(await evaluate('document.activeElement.tagName'),'SUMMARY','Workspace returns focus to its invoker');

        await evaluate('fixture.setSessionState({lifecycle:"dead",status:"ended",memoryState:"resumable",resumeStrategy:"exact",resumeOptions:[{strategy:"exact",available:true,label:"Exact",preferred:true},{strategy:"latest_cwd",available:true,label:"Latest in folder"},{strategy:"latest_repo",available:true,label:"Latest in repo"}]})');
        await waitFor('document.querySelector("[data-resume-toggle]")');
        const point = await evaluate(`(()=>{const r=document.querySelector('[data-toolbar-more]').getBoundingClientRect();
          return {x:Math.round(r.left+r.width/2),y:Math.round(r.top+r.height/2)}})()`);
        win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...point});
        win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...point});
        await waitFor('document.querySelector("[data-resume-toggle]").checkVisibility()');
        await evaluate('const b=document.querySelector("[data-resume-toggle]");b.focus();b.click()');
        await waitFor('document.querySelector("[data-resume-options]")');
        await reachable('[data-resume-options]','[data-resume-strategy=latest_repo]','[data-resume-toggle]');
        await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
        assert.ok(await evaluate('document.activeElement.hasAttribute("data-resume-toggle")'),'Resume returns focus to its invoker');
        await win.setContentSize(1500,700);
        await waitFor('!document.querySelector("[data-toolbar-more]") && document.querySelector("[data-resume-toggle]").checkVisibility()');
        assert.ok(await evaluate('document.activeElement.hasAttribute("data-resume-toggle")'),'widening keeps command focus');
        assert.deepEqual(await evaluate('fixture.resumed'),[],'navigation never resumes a session');
        assert.deepEqual(await evaluate('fixture.nativeOpened'),[],'checking reachability never launches another app');
        assert.deepEqual(await evaluate('fixture.errors'),[],'menu positioning produces no renderer errors');
        return;
      } else if (scenario === 'sidebar-icon-rail') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        const sockets = await evaluate('fixture.socketCount');
        assert.equal(await evaluate('document.querySelectorAll("[data-shell-command=sessions]").length'), 1, 'expanded sidebar has one toggle');
        assert.equal(await evaluate('!!document.querySelector(".shell-sidebar-top [data-shell-collapse]")'), true, 'collapse control lives at the top');
        const expandedWidth = await evaluate('document.querySelector("[data-shell-region=sessions]").getBoundingClientRect().width');
        await click('sessions');
        await waitFor('document.querySelector("[data-shell-region=rail]")');
        assert.equal(await evaluate('document.querySelectorAll("[data-shell-command=sessions]").length'), 1, 'collapsed sidebar has one toggle');
        const rail = await evaluate(`(()=>{const r=document.querySelector('[data-shell-region=rail]');return {width:r.getBoundingClientRect().width,buttons:[...r.querySelectorAll('button')].map(b=>({name:b.getAttribute('aria-label'),title:b.title,text:b.innerText,icon:!!b.querySelector('svg')}))};})()`);
        assert.ok(rail.width < expandedWidth && rail.width >= 44, 'collapse frees space and retains usable icon targets');
        assert.ok(rail.buttons.length >= 4);
        assert.ok(rail.buttons.every(b=>b.name && b.title && !b.text.trim() && b.icon), 'rail buttons are named, discoverable icons');
        await evaluate('document.querySelector("[data-shell-region=rail] [data-shell-command=recommendations]").click()');
        await waitFor('document.querySelector("[data-shell-region=utility]")');
        await evaluate('document.querySelector("[data-shell-return]").click()');
        await evaluate('document.querySelector("[data-shell-region=rail] [data-shell-settings]").click()');
        assert.equal(await evaluate('fixture.settingsOpened'),1);
        await evaluate('document.querySelector("[data-shell-region=rail] [data-shell-command=sessions]").click()');
        await waitFor('document.querySelector("[data-shell-region=sessions]")');
        assert.equal(await evaluate('document.querySelector("[data-shell-region=sessions]").getBoundingClientRect().width'),expandedWidth,'expanding restores the saved width');
        assert.equal(await evaluate('fixture.selections'),0);
        assert.equal(await evaluate('fixture.socketCount'),sockets,'collapse preserves the live terminal');
        await click('sessions');
        await win.setContentSize(640,700);
        await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=rail]")'),false);
        await click('sessions');
        await waitFor('document.getElementById("sessions-list")===document.activeElement');
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-changes') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        const sockets=await evaluate('fixture.socketCount');
        await click('details');
        await waitFor('document.querySelector("[data-review-changes]")');
        await evaluate('fixture.deferChanges=true;fixture.deferBases=true;fixture.captureCount=0;fixture.changePatch="@@ -8,2 +12,3 @@\\n keep\\n-old\\n+working edit\\n+extra";document.querySelector("[data-review-changes]").click()');
        await waitFor('!!fixture.finishChanges && !!fixture.finishBases');
        await evaluate('fixture.deferBases=false;fixture.finishBases()');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        assert.equal(await evaluate('fixture.captureCount'),1,'default base must not restart uncommitted capture');
        await evaluate('fixture.deferChanges=false;fixture.finishChanges()');
        await waitFor('document.querySelector(".git-changes-patch")?.textContent.includes("working edit")');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=utility] .git-changes")'),true,'Changes occupies the main window');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),false);
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=sessions]")'),true);
        assert.equal(await evaluate('document.querySelector(".git-changes-details").open'),false,'technical details start collapsed');
        const diffMarkers = selector => evaluate(`Array.from(document.querySelectorAll("${selector}"), row => [
          Array.from(row.querySelectorAll(".git-diff-number"), number => number.textContent),
          row.querySelector(".git-diff-sign[aria-hidden=true]")?.textContent ?? null,
          row.querySelector(".sr-only")?.textContent ?? null,
        ])`);
        assert.deepEqual(await diffMarkers('.git-diff--unified .git-diff-line'),[
          [['8','12'],' ',''], [['9',''],'−','Removed: '], [['','13'],'+','Added: '], [['','14'],'+','Added: '],
        ]);
        await evaluate('document.querySelector("[data-diff-mode=split]").click()');
        await waitFor('document.querySelector(".git-diff--split")');
        assert.deepEqual(await diffMarkers('.git-diff--split .git-diff-cell'),[
          [['8'],' ',''], [['12'],' ',''], [['9'],'−','Removed: '], [['13'],'+','Added: '],
          [[''],null,null], [['14'],'+','Added: '],
        ]);
        await evaluate('fixture.changePatch=null;document.querySelector("[data-diff-mode=unified]").click()');
        await evaluate('document.querySelector(".git-changes-filter input").focus()');
        await win.webContents.insertText('missing');
        await waitFor('document.querySelector(".git-changes-file-list").textContent.includes("No files match")');
        assert.match(await evaluate('document.querySelector(".git-changes-patch").textContent'),/working edit/,'filtering preserves the selected patch');
        await evaluate('document.querySelector(".git-changes-filter input").select()');
        await win.webContents.insertText('change.ts');
        await waitFor('document.querySelectorAll(".git-changes-files button").length===1');
        assert.match(await evaluate('document.querySelector(".git-changes").textContent'),/HEAD.*working tree/);
        await evaluate('(()=>{const s=document.querySelector("[data-git-comparison]");s.value="branch";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector(".git-changes-patch")?.textContent.includes("committed edit")');
        assert.match(await evaluate('document.querySelector(".git-changes").textContent'),/committed only/);
        assert.doesNotMatch(await evaluate('document.querySelector(".git-changes").textContent'),/working edit/);
        // Single-commit inspection: two commits touching the same file + merge commit + stale-patch isolation.
        await waitFor('document.querySelectorAll("[data-git-commit] option").length===4');
        await evaluate('(()=>{const s=document.querySelector("[data-git-commit]");s.value="11111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector("[data-git-commit-summary]")?.textContent.includes("11111111 · First change") && document.querySelector(".git-changes-patch")?.textContent.includes("commit-1 edit")');
        assert.match(await evaluate('document.querySelector("[data-git-commit-summary]").textContent'),/00000000 → 11111111 · single commit · committed only/);
        // Switch to commit 2 while deferred: commit 1's patch and heading clear synchronously and never appear under commit 2.
        await evaluate('fixture.deferChanges=true;const s=document.querySelector("[data-git-commit]");s.value="22222222bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";s.dispatchEvent(new Event("change",{bubbles:true}))');
        await waitFor('!!fixture.finishChanges && !document.querySelector(".git-changes-patch") && !document.querySelector("[data-git-commit-summary]")');
        await evaluate('fixture.deferChanges=false;fixture.finishChanges()');
        await waitFor('document.querySelector("[data-git-commit-summary]")?.textContent.includes("22222222 · Second change") && document.querySelector(".git-changes-patch")?.textContent.includes("commit-2 edit")');
        assert.doesNotMatch(await evaluate('document.querySelector(".git-changes-patch").textContent'),/commit-1 edit/);
        // Merge commit displays first-parent merge baseline.
        await evaluate('(()=>{const s=document.querySelector("[data-git-commit]");s.value="33333333cccccccccccccccccccccccccccccccc";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector("[data-git-commit-summary]")?.textContent.includes("merge commit (2 parents, first-parent diff)") && document.querySelector(".git-changes-patch")?.textContent.includes("merge-commit edit")');
        // Returning to All branch changes restores the full branch diff.
        await evaluate('(()=>{const s=document.querySelector("[data-git-commit]");s.value="";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('!document.querySelector("[data-git-commit-summary]") && document.querySelector(".git-changes-patch")?.textContent.includes("committed edit")');
        // Switching branches while on All branch changes invalidates the old branch capture and reloads the new branch's commits.
        await evaluate('fixture.branchCommitRequests=[];fixture.currentBranch="feature-two";fixture.sessionList[0]={...fixture.sessionList[0],branch:"feature-two"}');
        await waitFor('document.querySelector(".git-changes-branch")?.textContent.includes("feature-two") && document.querySelectorAll("[data-git-commit] option").length===2 && document.querySelector("[data-git-commit]").textContent.includes("44444444 · Feature two commit")');
        assert.equal(await evaluate('document.querySelector("[data-git-commit]").disabled'),false,'new branch commits stay selectable after branch switch');
        // Switching back while a single commit is selected resets cleanly with a single All-branch-changes request (no stale commitOid capture).
        await evaluate('(()=>{const s=document.querySelector("[data-git-commit]");s.value="44444444dddddddddddddddddddddddddddddddd";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector("[data-git-commit-summary]")?.textContent.includes("44444444 · Feature two commit")');
        await evaluate('fixture.branchCommitRequests=[];fixture.currentBranch="feature";fixture.sessionList[0]={...fixture.sessionList[0],branch:"feature"}');
        await waitFor('document.querySelector(".git-changes-branch")?.textContent.includes("feature") && !document.querySelector("[data-git-commit-summary]") && document.querySelectorAll("[data-git-commit] option").length===4');
        assert.deepEqual(await evaluate('fixture.branchCommitRequests'),[null],'branch switch from a selected commit issues one clean All-branch-changes capture');
        // A delayed refresh from the old comparison must never overwrite the new one.
        await evaluate('fixture.deferChanges=true;document.querySelector("[data-git-refresh]").click()');
        await waitFor('!!fixture.finishChanges');
        await evaluate('(()=>{const s=document.querySelector("[data-git-comparison]");fixture.deferChanges=false;s.value="uncommitted";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector(".git-changes-patch")?.textContent.includes("working edit")');
        await evaluate('fixture.finishChanges()');
        assert.doesNotMatch(await evaluate('document.querySelector(".git-changes").textContent'),/committed edit/);
        for(const width of [1280,1000,640]){
          await win.setContentSize(width,700);
          await waitFor(`document.querySelector(".shell-layout").dataset.mode==="${width>=1180?'wide':width>=860?'medium':'compact'}"`);
          await waitFor('document.querySelector(".git-changes")');
          assert.equal(await evaluate('!!document.querySelector(".shell-toolbar [data-shell-command=terminal]")'),true,'Changes exposes Terminal in the shared header');
          assert.equal(await evaluate('(()=>{const p=document.querySelector(".git-changes");return p.scrollWidth<=p.clientWidth+1})()'),true,'Changes fits the content width');
          assert.equal(await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");return p.getBoundingClientRect().height>80})()'),true,'diff retains reading space');
          await evaluate('fixture.output("changes panel output\\r\\n")');
          assert.equal(await evaluate('fixture.socketCount'),sockets);
        }
        win.webContents.setZoomFactor(2);
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        assert.equal(await evaluate('document.querySelector(".git-changes").scrollWidth<=document.querySelector(".git-changes").clientWidth+1'),true,'controls fit at 200% zoom');
        win.webContents.setZoomFactor(1);
        // A binding change inside the same repository invalidates the open capture,
        // including a deferred old response and a failed replacement refresh.
        await evaluate('fixture.deferChanges=true;document.querySelector("[data-git-refresh]").click()');
        await waitFor('!!fixture.finishChanges');
        await evaluate('fixture.oldWorktreeResponse=fixture.finishChanges;fixture.deferChanges=false;fixture.changeFailure=true;fixture.worktree="/tmp/feature";fixture.sessionList[0]={...fixture.sessionList[0],worktreeBinding:{root:"/tmp/feature",commonDir:"/tmp/test/.git"},gitContextSource:"agent"}');
        await waitFor('document.querySelector(".git-changes [role=alert]")?.textContent.includes("fixture refresh failed")');
        assert.equal(await evaluate('!!document.querySelector(".git-changes-patch")'),false);
        await evaluate('fixture.oldWorktreeResponse()');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        assert.equal(await evaluate('!!document.querySelector(".git-changes-patch")'),false,'late capture from the previous worktree stays discarded');
        await evaluate('fixture.changeFailure=false;document.querySelector("[data-git-refresh]").click()');
        await waitFor('document.querySelector(".git-changes-patch")');
        assert.match(await evaluate('document.querySelector(".git-changes-subject").textContent'),/feature/);
        assert.match(await evaluate('document.querySelector(".git-changes").textContent'),/Reported task worktree/);
        await evaluate('fixture.changePatch="@@ -0,0 +1,2100 @@\\n"+Array.from({length:2100},(_,i)=>"+const row"+i+" = "+i+";").join("\\n");document.querySelector("[data-git-refresh]").click()');
        await waitFor('document.querySelector("[data-diff-more]")');
        assert.equal(await evaluate('document.querySelectorAll(".git-diff-line").length'),999,'the hunk and code rows share the initial 1000-row batch');
        const pressDiffKey = (keyCode, modifiers = []) => {
          win.webContents.sendInputEvent({type:'keyDown',keyCode,modifiers});
          win.webContents.sendInputEvent({type:'keyUp',keyCode,modifiers});
        };
        await evaluate('document.querySelector("[data-diff-more]").focus()');
        pressDiffKey('Space');
        await waitFor('document.querySelector(".git-changes-patch").textContent.includes("row1998")');
        assert.equal(await evaluate('document.activeElement.hasAttribute("data-diff-more")'),true,'an intermediate batch keeps the loading button focused');
        await evaluate('document.activeElement.scrollIntoView({block:"nearest"})');
        const patchScroll = 'document.querySelector(".git-changes-file-content").scrollTop';
        const beforeLastBatch = await evaluate(patchScroll);
        assert.ok(beforeLastBatch > 0);
        pressDiffKey('Space');
        await waitFor('document.querySelector(".git-changes-patch").textContent.includes("row2099")');
        assert.equal(await evaluate('!!document.querySelector("[data-diff-more]")'),false,'the last batch is reachable');
        const diffFocused = 'document.activeElement.matches(".git-changes-patch[role=region]")';
        assert.equal(await evaluate(diffFocused),true,'the last batch returns focus to the diff');
        assert.equal(await evaluate(patchScroll),beforeLastBatch,'focus return preserves the reading position');
        pressDiffKey('PageDown');
        await waitFor(patchScroll+'>'+beforeLastBatch);
        pressDiffKey('Tab',['shift']);
        await waitFor('document.activeElement.matches("[data-diff-mode=split]")');
        pressDiffKey('Tab');
        await waitFor(diffFocused);
        // Refresh a surviving file while reading beyond the initial display batch.
        await evaluate('fixture.changePatch = fixture.changePatch.replaceAll(";", "; "+"x".repeat(400));document.querySelector("[data-git-refresh]").click()');
        await waitFor('document.querySelector(".git-changes-patch")?.textContent.includes("xxxx")');
        if (await evaluate('!!document.querySelector("[data-diff-more]")')) await evaluate('document.querySelector("[data-diff-more]").click()');
        await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");p.scrollTop=26000;p.scrollLeft=200})()');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        const readingPosition=await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");return [p.scrollTop,p.scrollLeft]})()');
        assert.ok(readingPosition[0]>25000 && readingPosition[1]>0,'fixture must scroll vertically beyond row 1000 and horizontally');
        await evaluate('document.querySelector("[data-git-refresh]").click()');
        await waitFor('!document.querySelector("[data-git-refresh]").disabled && document.querySelector(".git-changes-patch")?.textContent.includes("xxxx")');
        assert.deepEqual(await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");return [p.scrollTop,p.scrollLeft]})()'),readingPosition,'same-file Refresh preserves both reading axes and expanded rows');
        await evaluate('fixture.changeFailure=true;document.querySelector("[data-git-refresh]").click()');
        await waitFor('document.querySelector(".git-changes [role=alert]")?.textContent.includes("fixture refresh failed")');
        assert.deepEqual(await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");return [p.scrollTop,p.scrollLeft]})()'),readingPosition,'failed Refresh retains the old reading position');
        await evaluate('fixture.changeFailure=false');
        await evaluate('fixture.deferPatch=true;fixture.finishPatch=null;document.querySelector("[data-git-refresh]").click()');
        await waitFor('!!fixture.finishPatch && !document.querySelector(".git-changes-patch")');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        await evaluate('fixture.deferPatch=false;fixture.finishPatch()');
        await waitFor('document.querySelector(".git-changes-patch")?.textContent.includes("row1099")');
        assert.deepEqual(await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");return [p.scrollTop,p.scrollLeft]})()'),readingPosition,'delayed replacement patch restores the reading position');
        await evaluate('document.querySelector(".git-changes-filter input").focus();document.querySelector(".git-changes-filter input").select()');
        await win.webContents.insertText('.ts');
        await waitFor('document.querySelectorAll(".git-changes-files button").length===2');
        await evaluate('Array.from(document.querySelectorAll(".git-changes-files button")).find(b=>b.textContent.includes("other.ts")).click()');
        await waitFor('document.querySelector("[data-diff-more]") && document.querySelector(".git-changes-file-header h3").textContent==="other.ts"');
        assert.equal(await evaluate('document.querySelectorAll(".git-diff-line").length'),999,'switching files resets the initial display batch');
        assert.deepEqual(await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");return [p.scrollTop,p.scrollLeft]})()'),[0,0],'switching files resets the reading position');
        assert.doesNotMatch(await evaluate('document.querySelector(".git-changes-patch").textContent'),/row1099/);
        await evaluate('fixture.partialChanges=true;document.querySelector("[data-git-refresh]").click()');
        await waitFor('document.querySelector(".git-changes-count")?.textContent.includes("Totals unavailable")');
        assert.match(await evaluate('document.querySelector(".git-changes-status").textContent'),/Partial comparison/);
        await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");p.scrollTop=1000;p.scrollLeft=100})()');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        await evaluate('fixture.omitOtherFile=true;document.querySelector("[data-git-refresh]").click()');
        await waitFor('document.querySelector(".git-changes-file-header h3")?.textContent==="change.ts" && document.querySelector(".git-changes-patch")');
        assert.equal(await evaluate('document.activeElement===document.querySelector(".git-changes-file-list h3")'),true,'missing selected file focuses the file-list heading');
        assert.deepEqual(await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");return [p.scrollTop,p.scrollLeft]})()'),[0,0],'fallback file starts at the beginning');
        await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");p.scrollTop=1000;p.scrollLeft=100})()');
        await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
        await evaluate('fixture.emptyChanges=true;document.querySelector("[data-git-refresh]").click()');
        await waitFor('!document.querySelector(".git-changes-file-content") && !document.querySelector("[data-git-refresh]").disabled');
        await evaluate('fixture.emptyChanges=false;document.querySelector("[data-git-refresh]").click()');
        await waitFor('document.querySelector(".git-changes-patch")');
        assert.deepEqual(await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");return [p.scrollTop,p.scrollLeft]})()'),[0,0],'an empty comparison clears the old reading position');
        for (const selectComparison of [
          '(()=>{const s=document.querySelector("[data-git-comparison]");s.value="branch";s.dispatchEvent(new Event("change",{bubbles:true}))})()',
          '(()=>{const s=document.querySelector(".git-changes-toolbar label:nth-child(2) select");s.value="refs/heads/release";s.dispatchEvent(new Event("change",{bubbles:true}))})()',
        ]) {
          await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");p.scrollTop=1000;p.scrollLeft=100})()');
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          await evaluate(selectComparison);
          await waitFor('document.querySelector(".git-changes-patch") && !document.querySelector("[data-git-refresh]").disabled');
          assert.deepEqual(await evaluate('(()=>{const p=document.querySelector(".git-changes-file-content");return [p.scrollTop,p.scrollLeft]})()'),[0,0],'comparison and base switches reset the reading position');
        }
        if (process.env.ORKWORKS_CAPTURE_CHANGES) {
          await win.setContentSize(1440,900);
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          const {writeFileSync} = await import('node:fs');
          writeFileSync(process.env.ORKWORKS_CAPTURE_CHANGES,(await win.webContents.capturePage()).toPNG());
        }
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=terminal]").click()');
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await waitFor('document.activeElement?.classList.contains("xterm-helper-textarea") || document.activeElement?.hasAttribute("data-shell-terminal-focus")');
        await click('changes');
        await waitFor('document.querySelector(".git-changes")');
        await evaluate('document.querySelector(".git-changes h2").focus()');
        win.webContents.sendInputEvent({type:'keyDown',keyCode:'Escape'});
        win.webContents.sendInputEvent({type:'keyUp',keyCode:'Escape'});
        await waitFor('!document.querySelector(".git-changes") && fixture.runtime()?.terminal.element?.isConnected');
        await win.setContentSize(1280,700);
        await waitFor('document.querySelector(".shell-layout").dataset.mode==="wide"');
        await click('changes');
        await waitFor('document.querySelector(".git-changes")');
        await waitFor('document.querySelector("[data-session-id=other] .session-row-select")');
        await evaluate('document.querySelector("[data-session-id=other] .session-row-select").click()');
        await waitFor('!document.querySelector(".git-changes") && document.querySelector("[data-shell-region=terminal]")');
        assert.equal(await evaluate('fixture.input.length'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-round-trip') {
        const pressKey = async (keyCode, modifiers = []) => {
          const extra = modifiers.length ? { modifiers } : {};
          win.webContents.sendInputEvent({ type: 'keyDown', keyCode, ...extra });
          if (keyCode === 'Enter') {
            win.webContents.sendInputEvent({ type: 'char', keyCode: String.fromCharCode(13), ...extra });
          }
          win.webContents.sendInputEvent({ type: 'keyUp', keyCode, ...extra });
        };
        const tick = (ms = 25) => new Promise(resolve => setTimeout(resolve, ms));
        const tabTo = async (selector, shift = false, maxTabs = 40) => {
          if (selector.startsWith('.shell-toolbar ') && await evaluate('!!document.querySelector("[data-toolbar-more][aria-expanded=false]")')) {
            await tabTo('[data-toolbar-more]', shift, maxTabs);
            await pressKey('Enter');
            await waitFor('document.querySelector("[data-toolbar-more][aria-expanded=true]")');
            shift = false;
          }
          for (let i = 0; i < maxTabs; i += 1) {
            if (await evaluate(`document.activeElement === document.querySelector(${JSON.stringify(selector)})`)) return;
            await evaluate('window.__prevFocus = document.activeElement');
            await pressKey('Tab', shift ? ['shift'] : []);
            await waitFor('document.activeElement !== window.__prevFocus');
          }
          const active = await evaluate('document.activeElement?.outerHTML?.slice(0, 120) || "none"');
          assert.fail(`Tab navigation did not reach ${selector}; active=${active}`);
        };
        const paragraphVisibleInReview = (needle) => evaluate(`(() => {
          const scroller = document.querySelector('.review-plan-content');
          if (!scroller) return false;
          const p = Array.from(scroller.querySelectorAll('p')).find(el => el.textContent.includes(${JSON.stringify(needle)}));
          if (!p) return false;
          const sr = scroller.getBoundingClientRect();
          const pr = p.getBoundingClientRect();
          return pr.bottom > sr.top + 1 && pr.top < sr.bottom - 1;
        })()`);
        const textVisibleInDiff = (needle) => evaluate(`(() => {
          const scroller = document.querySelector('.git-changes-file-content');
          if (!scroller) return false;
          const row = Array.from(scroller.querySelectorAll('[data-diff-row]')).find(el => el.textContent.includes(${JSON.stringify(needle)}));
          if (!row) return false;
          const sr = scroller.getBoundingClientRect();
          const rr = row.getBoundingClientRect();
          return rr.bottom > sr.top + 1 && rr.top < sr.bottom - 1;
        })()`);

        await waitFor('fixture.runtime()?.terminal.element?.isConnected && document.querySelector(".shell-toolbar [data-shell-command=review]:not(:disabled)")');
        // 1. Open pinned multi-paragraph implementation plan in Review and verify keyboard focus + Tab reachability.
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=review]").focus()');
        await pressKey('Enter');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Requirement 18:")');
        assert.equal(await evaluate('document.activeElement === document.querySelector("[data-shell-review-heading]")'), true, 'opening Review focuses the Review heading');
        await tabTo('.review-plan-content', false, 15);
        await evaluate(`(() => {
          const scroller = document.querySelector('.review-plan-content');
          const p = Array.from(scroller.querySelectorAll('p')).find(el => el.textContent.includes('Requirement 18:'));
          scroller.scrollTop = p.offsetTop - scroller.offsetTop;
        })()`);
        await tick();
        assert.equal(await paragraphVisibleInReview('Requirement 18:'), true, 'Requirement 18 is visible before leaving Review');

        // 2. Shift+Tab to Changes toolbar button and press Enter; first visit starts in Uncommitted.
        await tabTo('.shell-toolbar [data-shell-command=changes]', true, 25);
        await pressKey('Enter');
        await waitFor('document.querySelector(".git-changes-patch")?.textContent.includes("working-v1")');
        assert.equal(await evaluate('document.activeElement === document.querySelector("[data-shell-page-heading]")'), true, 'opening Changes focuses the Changes heading');
        assert.equal(await evaluate('document.querySelector("[data-git-comparison]").value'), 'uncommitted', 'first Changes open defaults to Uncommitted');

        // Switch to Branch changes, choose refs/heads/release, select second file, switch to Split, filter, reveal >1000 rows, scroll to later hunk.
        await evaluate('(()=>{const s=document.querySelector("[data-git-comparison]");s.value="branch";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector(".git-changes-toolbar label:nth-child(2) select")');
        await evaluate('(()=>{const s=document.querySelector(".git-changes-toolbar label:nth-child(2) select");s.value="refs/heads/release";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelectorAll(".git-changes-files button").length === 2');
        await evaluate('document.querySelector(".git-changes-filter input").focus()');
        await win.webContents.insertText('src/');
        await waitFor('document.querySelectorAll(".git-changes-files button").length === 2');
        await evaluate('Array.from(document.querySelectorAll(".git-changes-files button")).find(b => b.textContent.includes("second.ts")).click()');
        await waitFor('document.querySelector(".git-changes-file-header h3")?.textContent === "second.ts" && document.querySelector("[data-diff-more]")');
        await evaluate('document.querySelector("[data-diff-mode=split]").click()');
        await waitFor('document.querySelector(".git-diff--split") && document.querySelector("[data-diff-more]")');
        await evaluate('document.querySelector("[data-diff-more]").click()');
        await waitFor('document.querySelector(".git-changes-patch")?.textContent.includes("targetHunk1050")');
        await evaluate('document.querySelector("[data-shell-page-heading]").focus()');
        await tabTo('.git-changes-patch', false, 30);
        await evaluate(`(() => {
          const scroller = document.querySelector('.git-changes-file-content');
          const row = Array.from(scroller.querySelectorAll('[data-diff-row]')).find(el => el.textContent.includes('targetHunk1050'));
          scroller.scrollTop = row.offsetTop - scroller.offsetTop;
        })()`);
        await tick();
        assert.equal(await textVisibleInDiff('targetHunk1050'), true, 'later hunk beyond 1,000 rows is visible before returning to Review');

        // Direct switch back to Review via keyboard: fresh read, heading focused, Requirement 18 visible.
        const readsBeforeReturn = await evaluate('fixture.reads.length');
        await tabTo('.shell-toolbar [data-shell-command=review]', true, 40);
        await pressKey('Enter');
        await waitFor(`fixture.reads.length > ${readsBeforeReturn} && document.querySelector(".review-plan-content")?.textContent.includes("Requirement 18:")`);
        await tick();
        assert.equal(await evaluate('document.activeElement === document.querySelector("[data-shell-review-heading]")'), true, 'returning to Review focuses the Review heading');
        assert.equal(await paragraphVisibleInReview('Requirement 18:'), true, 'returning to Review restores Requirement 18');

        // Direct switch back to Changes via keyboard: fresh capture, Branch + release + Split + filter + second.ts + >1000 rows + targetHunk1050 restored.
        const capturesBeforeReturn = await evaluate('fixture.captureCount');
        await tabTo('.shell-toolbar [data-shell-command=changes]', true, 25);
        await pressKey('Enter');
        await waitFor(`fixture.captureCount > ${capturesBeforeReturn} && document.querySelector(".git-changes-patch")?.textContent.includes("targetHunk1050")`);
        await tick();
        assert.equal(await evaluate('document.activeElement === document.querySelector("[data-shell-page-heading]")'), true, 'returning to Changes focuses the Changes heading');
        assert.equal(await evaluate('document.querySelector("[data-git-comparison]").value'), 'branch');
        assert.equal(await evaluate('document.querySelector(".git-changes-toolbar label:nth-child(2) select").value'), 'refs/heads/release');
        assert.equal(await evaluate('document.querySelector(".git-changes-filter input").value'), 'src/');
        assert.equal(await evaluate('!!document.querySelector(".git-diff--split")'), true);
        assert.equal(await evaluate('document.querySelector(".git-changes-file-header h3").textContent'), 'second.ts');
        assert.equal(await textVisibleInDiff('targetHunk1050'), true, 'returning to Changes restores the hunk beyond row 1,000');

        // 3. Narrow window (640px) + resize between visits: content-relative anchors still reveal Requirement 18 and targetHunk1050.
        await win.setContentSize(640, 700);
        await waitFor('document.querySelector(".shell-layout").dataset.mode === "compact"');
        await evaluate('document.querySelector("[data-shell-page-heading]").focus()');
        await tabTo('.shell-toolbar [data-shell-command=review]', true, 25);
        await pressKey('Enter');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Requirement 18:")');
        await tick();
        assert.equal(await paragraphVisibleInReview('Requirement 18:'), true, 'Requirement 18 stays visible after narrow-window wrapping');

        await win.setContentSize(960, 700);
        await waitFor('document.querySelector(".shell-layout").dataset.mode === "medium"');
        await evaluate('document.querySelector("[data-shell-review-heading]").focus()');
        await tabTo('.shell-toolbar [data-shell-command=changes]', true, 25);
        await pressKey('Enter');
        await waitFor('document.querySelector(".git-changes-patch")?.textContent.includes("targetHunk1050")');
        await tick();
        assert.equal(await textVisibleInDiff('targetHunk1050'), true, 'targetHunk1050 stays visible after resizing between visits');

        // 4a. Replace the plan while in Changes -> returning to Review shows fresh plan from top + visible reset reason.
        const replacementSelectionId = "b".repeat(64);
        const replacementSessionLabel = "Replacement plan fixture";
        await evaluate(`(() => {
          const session = fixture.sessionList[0];
          fixture.currentImplementation = ${javascriptLiteral("# Replaced Plan\n\nFresh replacement requirement at top.")};
          fixture.sessionList[0] = {
            ...session,
            label: ${javascriptLiteral(replacementSessionLabel)},
            planDocuments: {
              ...session.planDocuments,
              steps: session.planDocuments.steps.map(step => step.kind === "implementation"
                ? { ...step, selectionId: ${javascriptLiteral(replacementSelectionId)} }
                : step)
            }
          };
        })()`);
        // The title confirms that the renderer has applied the replacement session snapshot.
        await waitFor(`document.querySelector(".shell-context h1")?.textContent === ${javascriptLiteral(replacementSessionLabel)}`);
        const readsBeforeReplacement = await evaluate('fixture.documentSelectionIds.length');
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=review]").click()');
        await waitFor(`document.querySelector(".review-plan-content")?.textContent.includes("Fresh replacement requirement")
          && /Document changed/i.test(document.querySelector(".review-change-notice[role=status]")?.textContent || "")`);
        assert.equal(await evaluate(`fixture.documentSelectionIds[${readsBeforeReplacement}]`), replacementSelectionId,
          'replacement Review requests the current selection');
        assert.equal(await evaluate('document.querySelector(".review-plan-content").scrollTop'), 0, 'replaced document starts at top');

        // 4b. Modify uncommitted patch without moving HEAD -> returning to Changes keeps file selected at first hunk + visible reset reason.
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=changes]").click()');
        await waitFor('document.querySelector(".git-changes")');
        await evaluate('(()=>{const s=document.querySelector("[data-git-comparison]");s.value="uncommitted";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector(".git-changes-patch")?.textContent.includes("working-v1")');
        await evaluate('document.querySelector(".git-changes-file-content").scrollTop = 400');
        await tick();
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=review]").click()');
        await waitFor('document.querySelector(".review-plan-content")');
        await evaluate('fixture.uncommittedPatch = "@@ -1,2 +1,4 @@\\n-old\\n+working-v2-edited-without-head-move\\n" + Array.from({length:80},(_,i)=>"+edited"+i).join("\\n")');
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=changes]").click()');
        await waitFor('document.querySelector(".git-changes-patch")?.textContent.includes("working-v2-edited-without-head-move")');
        assert.equal(await evaluate('document.querySelector(".git-changes-file-header h3").textContent'), 'working.ts', 'modified patch keeps file selected');
        assert.equal(await evaluate('document.querySelector(".git-changes-file-content").scrollTop'), 0, 'modified patch resets to first hunk');
        assert.match(await evaluate('document.querySelector("[data-round-trip-notice]")?.textContent || ""'), /Patch changed/i);

        // 4c. Missing file -> returns to file list + visible reset reason.
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=review]").click()');
        await waitFor('document.querySelector(".review-plan-content")');
        await evaluate('fixture.omitWorkingFile = true');
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=changes]").click()');
        await waitFor('document.querySelector(".git-changes-file")?.textContent.includes("Select a changed file to inspect its diff.")');
        assert.match(await evaluate('document.querySelector("[data-round-trip-notice]")?.textContent || ""'), /no longer in this comparison/i);
        await evaluate('fixture.omitWorkingFile = false');

        // 4d. Missing base -> requires new base selection + visible reset reason.
        await evaluate('(()=>{const s=document.querySelector("[data-git-comparison]");s.value="branch";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector(".git-changes-toolbar label:nth-child(2) select")');
        await evaluate('(()=>{const s=document.querySelector(".git-changes-toolbar label:nth-child(2) select");s.value="refs/heads/release";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector(".git-changes-patch")');
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=review]").click()');
        await waitFor('document.querySelector(".review-plan-content")');
        await evaluate('fixture.baseRefs = ["refs/heads/main"]');
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=changes]").click()');
        await waitFor('document.querySelector("[data-round-trip-notice]")?.textContent.includes("base branch")');
        assert.equal(await evaluate('document.querySelector(".git-changes-toolbar label:nth-child(2) select").value'), '', 'missing base requires explicit new base selection');
        await evaluate('fixture.baseRefs = ["refs/heads/main", "refs/heads/release"]');

        // 4e. Branch switch -> discards both positions and explains reset on next switch within pair.
        await evaluate('(()=>{const s=document.querySelector(".git-changes-toolbar label:nth-child(2) select");s.value="refs/heads/main";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector(".git-changes-patch")');
        const pollsBeforeBranchSwitch = await evaluate('fixture.sessionPolls || 0');
        await evaluate('fixture.branch = "feature-2"; fixture.sessionList[0] = { ...fixture.sessionList[0], branch: "feature-2", planDocuments: { ...fixture.sessionList[0].planDocuments, branch: "feature-2" } }');
        await waitFor(`(fixture.sessionPolls || 0) > ${pollsBeforeBranchSwitch}`);
        await tick();
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=review]").click()');
        await waitFor('document.querySelector(".review-change-notice")?.textContent.includes("Branch changed")');
        assert.equal(await evaluate('document.querySelector(".review-plan-content").scrollTop'), 0);
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=changes]").click()');
        await waitFor('document.querySelector(".git-changes-patch")');
        assert.equal(await evaluate('document.querySelector("[data-git-comparison]").value'), 'uncommitted', 'branch switch discarded saved Branch changes state');

        // 4f. Out-of-order read race: switching back to Changes before a deferred Review read finishes gives precedence to Changes.
        await evaluate('(()=>{const s=document.querySelector("[data-git-comparison]");s.value="branch";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector(".git-changes-patch") && document.querySelector("[data-git-comparison]").value === "branch"');
        await evaluate('fixture.deferRead = true; fixture.resolveRead = null; document.querySelector(".shell-toolbar [data-shell-command=review]").click()');
        await waitFor('!!fixture.resolveRead');
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=changes]").click()');
        await waitFor('document.querySelector(".git-changes-patch") && document.querySelector("[data-git-comparison]").value === "branch"');
        await evaluate('fixture.deferRead = false; fixture.resolveRead("# Stale late review read")');
        await tick();
        assert.equal(await evaluate('!!document.querySelector(".git-changes") && !document.querySelector("[data-shell-region=review]")'), true, 'newer Changes navigation takes precedence over stale Review read');

        // 4g. Document kind preservation: opening design step, switching to Changes, and returning reopens design.
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=details]").click()');
        await waitFor('document.querySelector(".branch-documents > summary")');
        await evaluate('document.querySelector(".branch-documents > summary").click()');
        await waitFor('document.querySelector("[data-document-kind=design]")?.checkVisibility()');
        await evaluate('document.querySelector("[data-document-kind=design]").click()');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Design document")');
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=changes]").click()');
        await waitFor('document.querySelector(".git-changes")');
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=review]").click()');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Design document")');
        assert.equal(await evaluate('fixture.documentKinds.at(-1)'), 'design', 'round trip reopens the same document kind');

        // 4h. End round trip via Terminal and via re-selecting the same session -> fresh Changes starts in Uncommitted.
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=changes]").click()');
        await waitFor('document.querySelector(".git-changes")');
        await evaluate('(()=>{const s=document.querySelector("[data-git-comparison]");s.value="branch";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector(".git-changes-patch") && document.querySelector("[data-git-comparison]").value === "branch"');
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=terminal]").click()');
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=changes]").click()');
        await waitFor('document.querySelector(".git-changes-patch")');
        assert.equal(await evaluate('document.querySelector("[data-git-comparison]").value'), 'uncommitted', 'returning via Terminal ends round trip so fresh Changes starts in Uncommitted');
        assert.equal(await evaluate('!!document.querySelector("[data-round-trip-notice]")'), false, 'fresh open after Terminal has no stale reset notice');

        await evaluate('(()=>{const s=document.querySelector("[data-git-comparison]");s.value="branch";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector(".git-changes-patch") && document.querySelector("[data-git-comparison]").value === "branch"');
        await win.setContentSize(1280, 700);
        await waitFor('document.querySelector("[data-session-id=created] .session-row-select")');
        await evaluate('document.querySelector("[data-session-id=created] .session-row-select").click()');
        await waitFor('!document.querySelector(".git-changes") && fixture.runtime()?.terminal.element?.isConnected');
        await evaluate('document.querySelector(".shell-toolbar [data-shell-command=changes]").click()');
        await waitFor('document.querySelector(".git-changes-patch")');
        assert.equal(await evaluate('document.querySelector("[data-git-comparison]").value'), 'uncommitted', 'selecting the same session ends the round trip');

        assert.deepEqual(await evaluate('fixture.input'), [], 'keyboard round-trip navigation must send zero input to the running terminal');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-review-archived-stale') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        const sockets = await evaluate('fixture.socketCount');
        await evaluate('(()=>{const select=document.querySelector(".session-state-filter select");select.value="archived";select.dispatchEvent(new Event("change",{bubbles:true}))})()');
        await waitFor('document.querySelector("[data-session-id=other]")');
        await evaluate('document.querySelector("[data-session-id=other] .session-row-select").click()');
        await waitFor('document.querySelector(".historical-terminal-size")');
        assert.equal(await evaluate('fixture.socketCount'), sockets, 'archived history must not attach a live terminal');
        await click('details');
        await waitFor('document.querySelector("[data-shell-region=inspector]")');
        assert.equal(await evaluate('Array.from(document.querySelectorAll("button")).some(button=>button.textContent.includes("Request independent review"))'), false);
        await click('review');
        await waitFor('document.querySelector(".review-plan-content")');
        assert.equal(await evaluate('!!document.querySelector("[data-review-request]")'), false);
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario.startsWith('recommendation-action-')) {
        await evaluate('fixture.command("recommendations",true)');
        await waitFor('document.querySelector(".recommendation-card h3")?.textContent==="Add deterministic verification script"');
        await waitFor('document.querySelector(".recommendation-dismiss")');
        await evaluate('document.querySelector(".recommendation-dismiss").click()');
        await waitFor('typeof fixture.finishRecommendationAction==="function"');
        await waitFor('document.querySelector(".recommendation-card [role=status]")');
        assert.match(await evaluate('document.querySelector(".recommendation-card [role=status]").textContent'),/Dismissing/);
        if (scenario.endsWith('-failed')) {
          await evaluate('fixture.failRecommendationAction()');
          await waitFor('document.querySelector(".recommendation-card [role=alert]")?.textContent==="Fixture dismiss failed"');
          assert.equal(await evaluate('fixture.recommendationActionCalls'),1,'failure does not replay the action');
          assert.deepEqual(await evaluate('fixture.errors'),[]);
          return;
        }
        await evaluate('fixture.finishRecommendationAction()');
        await waitFor('!document.querySelector(".recommendation-card")');
        assert.equal(await evaluate('fixture.recommendationActionCalls'), 1);
        await evaluate('[...document.querySelectorAll("[role=tab]")].find(b=>b.textContent.startsWith("History")).click()');
        await waitFor('document.querySelector(".recommendation-card h3")?.textContent==="Add deterministic verification script"');
        assert.match(await evaluate('document.querySelector(".recommendation-status").textContent'),/dismissed/i);
        assert.equal(await evaluate('fixture.recommendationActionCalls'),1,'opening committed history never replays the action');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'recommendation-outcome-history') {
        await evaluate('fixture.command("recommendations",true)');
        const tab = prefix => `[...document.querySelectorAll("[role=tab]")].find(b=>b.textContent.startsWith(${javascriptLiteral(prefix)}))`;
        await waitFor(tab('History'));
        await evaluate(tab('History')+'.click()');
        await waitFor('document.querySelectorAll(".recommendation-card").length===9');
        const card = id => `document.querySelector('[data-recommendation-id="${id}"]')`;
        for (const id of ['completed-legacy','completed-packet','completed-failed-check','completed-inapplicable','completed-wrong-source','completed-redacted','completed-cleanup']) {
          const summary=await evaluate(card(id)+'.querySelector(".recommendation-outcome-summary")?.innerText');
          assert.match(summary,/Completion recorded/);
          assert.match(summary,/Effectiveness unknown/);
          assert.equal(await evaluate(card(id)+'.querySelector(".recommendation-actions")'),null);
        }
        for (const id of ['dismissed-outcome','superseded-outcome']) {
          assert.equal(await evaluate(card(id)+'.querySelector(".recommendation-outcome-summary")'),null);
        }
        const expand = async id => {
          await evaluate(card(id)+'.querySelector(".recommendation-expand").click()');
          await waitFor(card(id)+'.querySelector(".recommendation-outcome-details")');
          return await evaluate(card(id)+'.querySelector(".recommendation-outcome-details").innerText');
        };
        const legacy = await expand('completed-legacy');
        assert.match(legacy,/Completion record update.*2026-12-03T09:00:00Z/s);
        assert.match(legacy,/Completion verification.*Unknown/s);
        assert.match(legacy,/Advice verification.*Unverified/s);
        assert.match(legacy,/Activity checkpoints.*if retained/s);
        assert.match(legacy,/Effectiveness.*Unknown/s);
        assert.equal(await evaluate('fixture.selections'),0);
        await evaluate(card('completed-legacy')+'.querySelector(".recommendation-outcome-details button").click()');
        await waitFor('fixture.activeSessionId==="other"');
        assert.equal(await evaluate('fixture.selections'),1);
        const packet = await expand('completed-packet');
        assert.match(packet,/Recorded snapshot check.*Passed for the captured snapshot/s);
        assert.match(packet,/Independent review.*No findings for the captured snapshot/s);
        assert.match(packet,/Handling session missing-session unavailable/);
        assert.match(packet,/Completion verification.*Unknown/s);
        assert.equal(await evaluate(card('completed-packet')+'.querySelector(".recommendation-outcome-details button")'),null);
        assert.match(packet,/Recorded check command.*pnpm test/s);
        assert.equal(await evaluate(card('completed-packet')+'.querySelector(".completion-packet")'),null,'completed evidence has one outcome presentation');
        const failed = await expand('completed-failed-check');
        assert.match(failed,/Recorded snapshot check.*Failed for the captured snapshot/s);
        assert.doesNotMatch(failed,/Passed for the captured snapshot/);
        const inapplicable = await expand('completed-inapplicable');
        assert.match(inapplicable,/Recorded snapshot check.*Applicability unknown/s);
        assert.match(inapplicable,/Completion record update.*Unknown/s);
        assert.doesNotMatch(inapplicable,/Passed for the captured snapshot/);
        assert.doesNotMatch(await evaluate(card('completed-inapplicable')+'.innerText'),/Recorded verification: passed|Completion packet:|pnpm test/);
        const wrongSource = await expand('completed-wrong-source');
        assert.match(wrongSource,/Recorded snapshot check.*Applicability unknown/s);
        assert.match(wrongSource,/Packet snapshot.*Unknown/s);
        assert.doesNotMatch(await evaluate(card('completed-wrong-source')+'.innerText'),/Passed for the captured snapshot|Recorded verification: passed|pnpm test/);
        const redacted = await expand('completed-redacted');
        assert.match(redacted,/Evidence access changed/);
        assert.doesNotMatch(redacted,/Passed for the captured snapshot|No findings for the captured snapshot/);
        assert.doesNotMatch(await evaluate(card('completed-redacted')+'.innerText'),/Recorded verification: passed|Completion packet:|Ready For User Review|pnpm test/);
        const cleanup = await expand('completed-cleanup');
        assert.match(cleanup,/Cleanup outcome.*Recorded complete/s);
        assert.match(cleanup,/flagged proposals, not applied dismissals/);
        assert.match(cleanup,/Per-entry outcomes unknown/);
        assert.equal(await evaluate(card('completed-cleanup')+'.querySelector(".recommendation-outcome-details button")'),null);
        await evaluate('fixture.advanceWorkspace()');
        await waitFor('fixture.workspaceGeneration===1 && '+tab('Analysis')+'.getAttribute("aria-selected")==="true"');
        assert.equal(await evaluate('document.querySelectorAll(".recommendation-outcome-summary").length'),0);
        assert.equal(await evaluate('fixture.recommendationMutations'),0);
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'recommendation-evidence-detail') {
        await evaluate('fixture.command("recommendations",true)');
        const tab = prefix => `[...document.querySelectorAll("[role=tab]")].find(b=>b.textContent.startsWith(${javascriptLiteral(prefix)}))`;
        await waitFor('document.querySelectorAll(".recommendation-card").length>0');
        const card = id => `document.querySelector('[data-recommendation-id="card-${id}"]')`;
        await evaluate(card(0)+'.querySelector(".recommendation-expand").click()');
        await waitFor(card(0)+'.querySelector(".recommendation-evidence")');
        const summary = await evaluate(card(0)+'.innerText');
        assert.match(summary,/2 recorded observations · 1 repository snapshot · 1 Brain guidance reference/);
        assert.match(summary,/Rationale/i);
        assert.match(summary,/model-written hypothesis/);
        assert.match(summary,/Verify: Run fixture checks/);
        await evaluate(card(0)+'.querySelector(".recommendation-evidence summary").click()');
        await waitFor(card(0)+'.querySelector(".recommendation-evidence").open');
        assert.match(await evaluate(card(0)+'.innerText'),/Reported observation · agent/);
        assert.match(await evaluate(card(0)+'.innerText'),/Source session missing-session unavailable/);
        assert.equal(await evaluate(card(0)+'.querySelectorAll(".recommendation-evidence-row button").length'),1);
        assert.equal(await evaluate('fixture.selections'),0);
        await evaluate(card(0)+'.querySelector(".recommendation-evidence-row button").click()');
        await waitFor('fixture.activeSessionId==="other"');
        assert.equal(await evaluate('fixture.selections'),1);
        await evaluate(card(8)+'.querySelector(".recommendation-expand").click()');
        assert.match(await evaluate(card(8)+'.innerText'),/Evidence access changed/);
        assert.equal(await evaluate(card(8)+'.querySelector(".recommendation-actions")'),null,'a redaction marker cannot expose approval controls even on an inconsistent proposed record');
        // Switch to Observations tab for lineage checks on exact observation families
        await evaluate(tab('Observations')+'.click()');
        await waitFor(card(4));
        await evaluate(card(4)+'.querySelector(".recommendation-expand").click()');
        await waitFor(card(4)+'.querySelector(".recommendation-lineage")?.innerText.includes("Earlier fixture")');
        const lineage = await evaluate(card(4)+'.querySelector(".recommendation-lineage").innerText');
        assert.match(lineage,/Resurfaced after a recorded dismissal/);
        assert.match(lineage,/2026-11-12T10:00:00Z/);
        assert.match(lineage,/retained observations.*session not listed in that watermark/i);
        await evaluate('fixture.refreshLineageEvidence()');
        await waitFor(card(4)+'.querySelector(".recommendation-lineage")?.innerText.includes("Earlier recommendation evidence access changed")');
        assert.doesNotMatch(await evaluate(card(4)+'.innerText'),/Earlier fixture|retained observations.*session not listed in that watermark/i);
        await evaluate(card(9)+'.querySelector(".recommendation-expand").click()');
        await waitFor(card(9)+'.querySelector(".recommendation-lineage")?.innerText.includes("Completed fixture")');
        const completedLineage = await evaluate(card(9)+'.querySelector(".recommendation-lineage").innerText');
        assert.match(completedLineage,/Retained evidence dated after recorded completion/);
        assert.match(completedLineage,/2 retained observations/);
        assert.match(completedLineage,/2026-11-12T10:00:00Z/);
        assert.match(completedLineage,/2026-11-13T10:00:00Z/);
        assert.match(completedLineage,/not evidence of effectiveness/i);
        await evaluate('fixture.refreshCompletedLineage()');
        await waitFor(card(9)+'.querySelector(".recommendation-lineage")?.innerText.includes("Later evidence not established from this retained record")');
        assert.doesNotMatch(await evaluate(card(9)+'.querySelector(".recommendation-lineage").innerText'),/2 retained observations/);
        await evaluate('fixture.refreshCompletedLineage(true)');
        await waitFor(card(9)+'.querySelector(".recommendation-lineage")?.innerText.includes("Earlier recommendation evidence access changed")');
        assert.doesNotMatch(await evaluate(card(9)+'.innerText'),/Completed fixture|Retained evidence dated after recorded completion/);
        assert.equal(await evaluate('fixture.recommendationMutations'),0);
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'recommendation-card-inbox') {
        await evaluate('fixture.command("recommendations",true)');
        const tab = prefix => `[...document.querySelectorAll("[role=tab]")].find(b=>b.textContent.startsWith(${javascriptLiteral(prefix)}))`;
        await waitFor(tab('Analysis')+'?.textContent==="Analysis (20)"');
        assert.equal(await evaluate(tab('Observations')+'.textContent'),'Observations (1)');
        assert.equal(await evaluate(tab('History')+'.textContent'),'History (53)');
        assert.equal(await evaluate('document.querySelectorAll(".recommendation-card").length'),20,'Analysis tab includes proposed + in-progress Analysis cards');
        const acceptedCard = `document.querySelector('[data-recommendation-id="accepted-fixture"]')`;
        assert.ok(await evaluate('!!'+acceptedCard),'in-progress accepted card is shown directly inside Analysis tab');
        assert.equal(await evaluate(acceptedCard+'.querySelector(".recommendation-handling-session button").disabled'),false);
        assert.equal(await evaluate(acceptedCard+'.querySelector(".recommendation-fix")'),null,'accepted card has no Fix with AI button');
        await evaluate(tab('Observations')+'.click()');
        await waitFor('document.querySelectorAll(".recommendation-card").length===1');
        assert.equal(await evaluate('document.querySelector(".recommendation-card h3").textContent'),'Recommendation 4');
        await evaluate(tab('History')+'.click()');
        await waitFor('document.querySelectorAll(".recommendation-card").length===50');
        assert.match(await evaluate('document.querySelector(".recommendation-history-window").textContent'),/50 of 53/);
        assert.equal(await evaluate('document.querySelectorAll(".recommendation-fix").length'),0,'History cards never expose Fix with AI');
        await evaluate(tab('Analysis')+'.click()');
        await waitFor('document.querySelectorAll(".recommendation-card").length===20');
        const card = index => `document.querySelectorAll(".recommendation-card")[${index}]`;
        await evaluate(card(0)+'.querySelector(".recommendation-expand").focus()');
        await waitFor('document.activeElement==='+card(0)+'.querySelector(".recommendation-expand")');
        win.webContents.sendInputEvent({type:'keyDown',keyCode:'Enter'});
        win.webContents.sendInputEvent({type:'char',keyCode:String.fromCharCode(13)});
        win.webContents.sendInputEvent({type:'keyUp',keyCode:'Enter'});
        await waitFor(card(0)+'.querySelector(".recommendation-expand").getAttribute("aria-expanded")==="true"');
        assert.match(await evaluate(card(0)+'.innerText'),/Reason 0/);
        await evaluate('fixture.refreshCardInbox()');
        await waitFor(card(0)+'.querySelector("h3").textContent==="Recommendation 0 refreshed"');
        assert.equal(await evaluate(card(0)+'.querySelector(".recommendation-expand").getAttribute("aria-expanded")'),'true');
        assert.equal(await evaluate('document.activeElement==='+card(0)+'.querySelector(".recommendation-expand")'),true,'refresh retains keyboard focus');
        await win.setContentSize(360,700);
        await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
        assert.equal(await evaluate(card(0)+'.scrollWidth>'+card(0)+'.clientWidth+1'),false,'compact card fits its region');
        await evaluate('document.querySelector("[data-shell-return]").click()');
        await waitFor('!document.querySelector(".recommendation-card")');
        await evaluate('fixture.command("actions",true)');
        await waitFor(`document.querySelector('[data-action-key="recommendation:card-3"]')`);
        await evaluate(`document.querySelector('[data-action-key="recommendation:card-3"]').click()`);
        await waitFor('document.querySelector("[data-actions-detail] button")');
        await evaluate('document.querySelector("[data-actions-detail] button").click()');
        await waitFor('document.querySelector(\'[data-recommendation-id="card-3"] .recommendation-expand\')?.getAttribute("aria-expanded")==="true"');
        assert.deepEqual(await evaluate('fixture.openedRecommendations'),['card-3']);
        await evaluate('fixture.advanceWorkspace()');
        await waitFor('fixture.workspaceGeneration===1 && document.querySelectorAll(".recommendation-expand[aria-expanded=true]").length===0');
        assert.equal(await evaluate('document.querySelectorAll(".recommendation-card--focused").length'),0,'new workspace generation never inherits a linked highlight');
        assert.equal(await evaluate('fixture.recommendationMutations'),0,'inspection does not run analysis or approve work');
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'recommendation-breakdown-actions') {
        const resizeTo = async (width, mode) => {
          await win.setContentSize(width, 700);
          await waitFor(`window.innerWidth===${width} && document.querySelector(".shell-layout")?.dataset.mode===${javascriptLiteral(mode)}`);
        };
        const tab = prefix => `[...document.querySelectorAll("[role=tab]")].find(b=>b.textContent.startsWith(${javascriptLiteral(prefix)}))`;
        await evaluate('fixture.command("recommendations",true)');
        await waitFor('document.querySelector(".brain-readiness-score strong")?.textContent === "74 / 100" && ' + tab('Analysis') + '?.textContent === "Analysis (2)"');
        assert.equal(await evaluate(tab('Observations') + '?.textContent'), 'Observations (1)');
        assert.deepEqual(await evaluate('fixture.brainCalls'), [], 'opening Recommendations does not run full Brain analysis');
        assert.deepEqual(await evaluate('fixture.focusCalls'), [], 'opening Recommendations does not run focused Brain analysis');

        // Open Breakdown and verify next-step actions + Active links
        await evaluate('[...document.querySelectorAll(".brain-readiness-toggle")].find(b=>b.textContent==="Breakdown").click()');
        await waitFor('document.querySelectorAll(".brain-breakdown-item").length === 14');
        const breakdownSummary = await evaluate(`(() => {
          const itemFor = label => [...document.querySelectorAll(".brain-breakdown-item")]
            .find(li => li.querySelector(".brain-breakdown-concept")?.textContent === label);
          const progressive = itemFor("Progressive disclosure");
          const discovery = itemFor("Context discovery");
          const verification = itemFor("Verification");
          const changeSafety = itemFor("Change safety");
          return {
            progressiveHasAction: !!progressive?.querySelector(".brain-breakdown-action"),
            discoveryActionLabel: discovery?.querySelector(".brain-breakdown-action")?.getAttribute("aria-label") ?? null,
            discoveryHasLinks: !!discovery?.querySelector(".brain-breakdown-links"),
            verificationGroupRole: verification?.querySelector(".brain-breakdown-links")?.getAttribute("role") ?? null,
            verificationGroupLabel: verification?.querySelector(".brain-breakdown-links")?.getAttribute("aria-label") ?? null,
            verificationLinks: [...(verification?.querySelectorAll(".brain-breakdown-rec-link") ?? [])].map(b => ({
              title: b.querySelector(".brain-breakdown-rec-title")?.textContent ?? null,
              status: b.querySelector(".brain-breakdown-rec-status")?.textContent ?? null,
              ariaLabel: b.getAttribute("aria-label"),
            })),
            changeSafetyLinkCount: changeSafety?.querySelectorAll(".brain-breakdown-rec-link").length ?? 0,
          };
        })()`);
        assert.equal(breakdownSummary.progressiveHasAction, false, 'concepts without a nextStep do not render Create recommendation');
        assert.equal(breakdownSummary.discoveryActionLabel, 'Create recommendation for Context discovery');
        assert.equal(breakdownSummary.discoveryHasLinks, false, 'concepts without active linked cards omit the Active group');
        assert.equal(breakdownSummary.verificationGroupRole, 'group');
        assert.equal(breakdownSummary.verificationGroupLabel, 'Active recommendations for Verification');
        assert.deepEqual(breakdownSummary.verificationLinks, [
          {
            title: 'Add deterministic verification script',
            status: null,
            ariaLabel: 'Open recommendation: Add deterministic verification script',
          },
          {
            title: 'Wire CI verification check into pre-push workflow',
            status: 'In progress',
            ariaLabel: 'Open recommendation: Wire CI verification check into pre-push workflow (in progress)',
          },
        ]);
        assert.equal(breakdownSummary.changeSafetyLinkCount, 1);

        // Verify wide + compact layout fit for Breakdown rows, Active badges, and Create recommendation actions
        for (const [width, mode] of [[1280, 'wide'], [360, 'compact']]) {
          await resizeTo(width, mode);
          const overflow = await evaluate(`(() => {
            const card = document.querySelector(".brain-readiness-card");
            const items = [...document.querySelectorAll(".brain-breakdown-item")];
            return {
              cardOverflow: card.scrollWidth - card.clientWidth,
              maxItemOverflow: Math.max(...items.map(el => el.scrollWidth - el.clientWidth)),
            };
          })()`);
          assert.ok(overflow.cardOverflow <= 1, 'readiness card does not overflow at width ' + width + ' (delta ' + overflow.cardOverflow + ')');
          assert.ok(overflow.maxItemOverflow <= 1, 'breakdown items do not overflow at width ' + width + ' (delta ' + overflow.maxItemOverflow + ')');
        }
        await resizeTo(1280, 'wide');

        // Clicking an Active badge switches from Observations -> Analysis and expands the card read-only
        await evaluate(tab('Observations') + '.click()');
        await waitFor('document.querySelectorAll(".recommendation-card[data-recommendation-id=\\"obs-1\\"]").length === 1');
        await evaluate('document.querySelector(\'button[aria-label="Open recommendation: Wire CI verification check into pre-push workflow (in progress)"]\').click()');
        await waitFor('document.querySelector(\'[role="tab"][aria-selected="true"]\')?.textContent?.startsWith("Analysis") && document.querySelector(\'[data-recommendation-id="brain-executing"] .recommendation-expand\')?.getAttribute("aria-expanded") === "true"');
        assert.equal(await evaluate('document.querySelector(\'[data-recommendation-id="brain-executing"]\')?.classList.contains("recommendation-card--focused")'), true);
        assert.deepEqual(await evaluate('fixture.brainCalls'), [], 'Active badge jump never starts full Brain analysis');
        assert.deepEqual(await evaluate('fixture.focusCalls'), [], 'Active badge jump never starts focused Brain analysis');
        assert.deepEqual(await evaluate('fixture.openedRecommendations'), ['brain-executing']);

        // Clicking Create recommendation runs focused analysis and jumps to the newly created card on completion
        await evaluate(tab('Observations') + '.click()');
        await waitFor('document.querySelectorAll(".recommendation-card[data-recommendation-id=\\"obs-1\\"]").length === 1');
        await evaluate('document.querySelector(\'button[aria-label="Create recommendation for Context discovery"]\').click()');
        await waitFor('document.querySelector(".brain-readiness-activity")?.textContent?.includes("Creating recommendation for Context discovery") && document.querySelector(\'button[aria-label="Create recommendation for Context discovery"]\')?.textContent === "Analyzing…"');
        assert.equal(await evaluate('[...document.querySelectorAll(".brain-breakdown-action")].every(b => b.disabled)'), true, 'all Create recommendation buttons disable while a focused run is active');
        assert.deepEqual(await evaluate('fixture.focusCalls'), [{ workspacePath: '/real/test', request: { snapshotId: 'snap-new', conceptId: 'context-discovery' } }]);
        assert.deepEqual(await evaluate('fixture.brainCalls'), [], 'focused action does not call full runBrainAnalysis');

        await evaluate('fixture.completeFocusedRun()');
        await waitFor('document.querySelector(\'[role="tab"][aria-selected="true"]\')?.textContent === "Analysis (3)" && document.querySelector(\'[data-recommendation-id="brain-focused-1"] .recommendation-expand\')?.getAttribute("aria-expanded") === "true" && !!document.querySelector(\'.brain-breakdown-links[aria-label="Active recommendations for Context discovery"] .brain-breakdown-rec-link\')');
        assert.equal(await evaluate('document.querySelector(\'[data-recommendation-id="brain-focused-1"]\')?.classList.contains("recommendation-card--focused")'), true);
        assert.equal(await evaluate('document.querySelector(\'.brain-breakdown-links[aria-label="Active recommendations for Context discovery"] .brain-breakdown-rec-title\')?.textContent'), 'Add repo map to AGENTS.md');
        assert.equal(await evaluate('[...document.querySelectorAll(".brain-breakdown-action")].every(b => !b.disabled)'), true, 'Create recommendation buttons re-enable after completion');
        assert.equal(await evaluate('fixture.recommendationMutations'), 0);
        assert.equal(await evaluate('fixture.prompts'), 0);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'recommendations-inbox') {
        await evaluate('fixture.command("recommendations",true)');
        await waitFor('document.querySelector(".brain-readiness-score strong")?.textContent === "74 / 100"');
        assert.match(await evaluate('document.querySelector(".brain-readiness-card").innerText'), /12\/14 areas/);
        assert.match(await evaluate('document.querySelector(".brain-readiness-card").innerText'), /\+6 since last run/);
        assert.doesNotMatch(await evaluate('document.querySelector(".brain-readiness-card").innerText'), /\bPartial\b/);
        assert.deepEqual(await evaluate('fixture.brainCalls'), [], 'opening Recommendations does not start Brain analysis');
        // Breakdown toggle opens all 14 concepts in rubric order
        await evaluate('[...document.querySelectorAll(".brain-readiness-toggle")].find(b=>b.textContent==="Breakdown").click()');
        await waitFor('document.querySelectorAll(".brain-breakdown-item").length === 14');
        assert.match(await evaluate('document.querySelector(".brain-breakdown").innerText'), /Unassessed/);
        // History toggle switches snapshots
        await evaluate('[...document.querySelectorAll(".brain-readiness-toggle")].find(b=>b.textContent==="History").click()');
        await waitFor('document.querySelectorAll(".brain-history-option").length === 2');
        await evaluate('document.querySelectorAll(".brain-history-option")[1].click()');
        await waitFor('document.querySelector(".brain-readiness-score strong")?.textContent === "68 / 100"');
        await evaluate('document.querySelector(".brain-readiness-link").click()');
        await waitFor('document.querySelector(".brain-readiness-score strong")?.textContent === "74 / 100"');
        // Settings gear opens Recommendations settings
        await evaluate('document.querySelector(".recommendation-settings-button").click()');
        assert.deepEqual(await evaluate('fixture.settingsSections'), ['recommendations']);
        // Analyze repo starts run -> Analyzing... + Cancel -> Cancel stops it
        await evaluate('document.querySelector(".recommendation-primary").click()');
        await waitFor('document.querySelector(".recommendation-primary")?.textContent === "Analyzing…" && !!document.querySelector(".recommendation-cancel")');
        assert.equal(await evaluate('document.querySelector(".recommendation-primary").disabled'), true);
        assert.equal(await evaluate('document.querySelector(".brain-readiness-score strong")?.textContent'), '74 / 100', 'last saved score stays visible while analyzing');
        await evaluate('document.querySelector(".recommendation-cancel").click()');
        await waitFor('document.querySelector(".recommendation-primary")?.textContent === "Analyze repo"');
        assert.deepEqual(await evaluate('fixture.brainCalls'), ['run', 'cancel']);
        // Check responsive layout fit at 1280, 640, 400
        for (const width of [1280, 640, 400]) {
          await win.setContentSize(width, 700);
          await waitFor('window.innerWidth===' + width);
          const card = await evaluate('(()=>{const c=document.querySelector(".brain-readiness-card");return {width:c.clientWidth,scroll:c.scrollWidth}})()');
          assert.ok(card.scroll <= card.width + 1, 'readiness card does not overflow at width ' + width);
        }
        await win.setContentSize(1280, 700);
        await waitFor('window.innerWidth===1280');
        // Check palette focus rings across all 16 theme/palette combinations
        const appearance = await evaluate('[document.documentElement.getAttribute("data-theme"), document.documentElement.getAttribute("data-palette")]');
        const focusSelectors = [
          ['.recommendation-primary', '2px'],
          ['.brain-readiness-toggle', '2px'],
          ['.recommendations-tab--active', '2px'],
        ];
        win.webContents.debugger.attach('1.3');
        try {
          await win.webContents.debugger.sendCommand('DOM.enable');
          await win.webContents.debugger.sendCommand('CSS.enable');
          const {root}=await win.webContents.debugger.sendCommand('DOM.getDocument');
          for (const [selector] of focusSelectors) {
            const {nodeId}=await win.webContents.debugger.sendCommand('DOM.querySelector',{nodeId:root.nodeId,selector});
            assert.ok(nodeId, selector);
            await win.webContents.debugger.sendCommand('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:['focus-visible']});
          }
          const paletteInbox = await evaluate(`(() => {
            const root = document.documentElement;
            const probe = document.createElement('span');
            probe.hidden = true;
            document.body.append(probe);
            const token = name => { probe.style.color = 'var(--' + name + ')'; return getComputedStyle(probe).color; };
            const style = selector => getComputedStyle(document.querySelector(selector));
            try {
              const samples = [];
              for (const palette of fixture.appearancePalettes) {
                for (const mode of ['dark', 'light']) {
                  Object.assign(root.dataset, {theme: mode, palette});
                  const outlines = ${javascriptLiteral(focusSelectors)}.map(([selector]) => {
                    const s = style(selector);
                    return [s.outlineColor, s.outlineStyle, s.outlineWidth, s.outlineOffset];
                  });
                  samples.push({ palette, mode, outlines, focus: token('accent-focus') });
                }
              }
              return samples;
            } finally { probe.remove(); }
          })()`);
          assert.equal(paletteInbox.length, 16);
          for (const sample of paletteInbox) {
            const context = sample.palette + ' ' + sample.mode;
            for (const [index, [selector, offset]] of focusSelectors.entries()) {
              assert.deepEqual(sample.outlines[index], [sample.focus, 'solid', '2px', offset], context + ' ' + selector);
            }
          }
        } finally {
          win.webContents.debugger.detach();
          await evaluate(`(() => {
            const root=document.documentElement;
            for (const [attribute,value] of Object.entries({'data-theme':${javascriptLiteral(appearance[0])},'data-palette':${javascriptLiteral(appearance[1])}})) {
              if (value===null) root.removeAttribute(attribute);
              else root.setAttribute(attribute,value);
            }
          })()`);
        }
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'recommendation-status-error') {
        await evaluate('fixture.command("recommendations",true)');
        await waitFor('fixture.statusReads > 0 && !!document.querySelector(".recommendations-panel .recommendation-error")');
        assert.equal(await evaluate('fixture.errors.length'),0);
        return;
      } else if (scenario === 'recommendations-main' || scenario === 'skills-main') {
        const destination = scenario === 'skills-main' ? 'skills' : 'recommendations';
        const title = destination === 'skills' ? 'Skills' : 'Recommendations';
        if (destination === 'skills') assert.equal(await evaluate('document.querySelector("[data-shell-command=recommendations]").nextElementSibling?.dataset.shellCommand'), 'skills');
        for (const width of [1280,1000,640]) {
          await win.setContentSize(width,700);
          await waitFor(`document.querySelector(".shell-layout").dataset.mode==="${width>=1180?'wide':width>=860?'medium':'compact'}"`);
          await evaluate('fixture.command('+javascriptLiteral(destination)+',true)');
          await waitFor('document.querySelector("[data-shell-page-heading]")');
          assert.equal(await evaluate('!!document.querySelector("main [data-shell-region=utility]")'),true,'the utility occupies the main view at every width');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=terminal], [data-shell-region=inspector], [data-shell-pin]")'),false);
          assert.equal(await evaluate('document.querySelector("[data-shell-terminal-focus]").textContent'),title);
          assert.equal(await evaluate('fixture.selections'),0,'opening a utility does not select a session');
          if(width>=860)assert.equal(await evaluate('!!document.querySelector("[data-shell-region=sessions]")'),true);
          if (destination === 'skills') {
            assert.equal(await evaluate('!!document.querySelector("main [data-shell-region=utility] > .shell-region-header")'),false,'Skills omits the duplicate title/return row');
            assert.equal(await evaluate('document.activeElement === document.querySelector(".skills-settings h2")'),true);
            await click('terminal');
          } else {
            assert.equal(await evaluate('!!document.querySelector("main [data-shell-region=utility] > .shell-region-header")'),false,'Recommendations has no second header');
            assert.ok(await evaluate('document.activeElement.matches(".shell-toolbar [data-shell-page-heading]")'));
            await evaluate('document.querySelector("[data-shell-return]").click()');
          }
          await waitFor('document.querySelector("[data-shell-region=terminal]")');
          await evaluate('fixture.command('+javascriptLiteral(destination)+',true)');
          await waitFor('document.querySelector("[data-shell-page-heading]")');
          await evaluate('document.querySelector("[data-shell-page-heading]").dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          await waitFor('document.querySelector("[data-shell-region=terminal]")');
        }
        await win.setContentSize(1280,700);
        await waitFor('document.querySelector(".shell-layout").dataset.mode==="wide"');
        await evaluate('fixture.openReview()');
        await waitFor('document.querySelector("[data-shell-region=review]")');
        await evaluate('fixture.command('+javascriptLiteral(destination)+',true)');
        await waitFor('document.querySelector("main [data-shell-region=utility]")');
        if (destination === 'skills') {
          await evaluate('fixture.command("skills")');
        } else {
          assert.equal(await evaluate('document.querySelector("[data-shell-return]").getAttribute("aria-label")'),'Back to Review');
          await evaluate('document.querySelector("[data-shell-return]").click()');
        }
        await waitFor('document.querySelector("[data-shell-region=review]")');
        await evaluate('fixture.command("terminal")');
        await waitFor('document.querySelector("[data-shell-region=terminal]")');
        await evaluate('fixture.command('+javascriptLiteral(destination)+',true)');
        await waitFor('document.querySelector("[data-shell-page-heading]")');
        await evaluate('Array.from(document.querySelectorAll("[data-session-id]")).find(el=>el.textContent.includes("other")).click()');
        await waitFor('document.querySelector("[data-shell-region=terminal]")');
        assert.equal(await evaluate('fixture.activeSessionId'),'other');
        await evaluate('fixture.command('+javascriptLiteral(destination)+',true)');
        await waitFor('document.querySelector("[data-shell-page-heading]")');
        await evaluate('fixture.advanceWorkspace()');
        await waitFor('document.querySelector("[data-shell-region=terminal]")');
        if (destination === 'skills') {
          await evaluate('fixture.command("skills")');
          await waitFor('document.querySelector("[data-add-skill]")?.disabled === false');
          await evaluate('document.querySelector("[data-add-skill]").click()');
          await waitFor('document.querySelector("[data-pick-skill]")');
          await evaluate('document.querySelector("[data-pick-skill]").click()');
          await waitFor('!document.querySelector("[data-review-skill]").disabled');
          await evaluate('document.querySelector("[data-review-skill]").click()');
          await waitFor('fixture.skillRequest');
          assert.equal(await evaluate('fixture.skillRequest.expectedWorkspace'), '/real/test');
          await evaluate('fixture.command("skills")');
          await waitFor('!document.querySelector("main .skills-settings")');
          await evaluate('fixture.select(null);fixture.setEmpty(true)');
          await evaluate('fixture.command("skills")');
          await waitFor('document.querySelector("main .skills-settings")');
          assert.equal(await evaluate('fixture.activeSessionId'), null);
          await evaluate('fixture.command("skills")');
          await waitFor('!document.querySelector("main .skills-settings")');
        }
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-cancel-workspace') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await click('review');
        await waitFor('document.querySelector(".review-plan-content")');
        await click('sessions');
        await waitFor('document.querySelector(".shell-navigation-menu summary")');
        const openPicker = async () => {
          await evaluate('document.querySelector(".shell-navigation-menu summary").click()');
          await waitFor('document.querySelector(".titlebar-switch-button")');
          await evaluate('document.querySelector(".titlebar-switch-button").click()');
          await waitFor('document.querySelector(".workspace-history-other-folder")');
        };
        await openPicker();
        await evaluate('document.querySelector(".workspace-history-other-folder").click()');
        await waitFor('!!fixture.cancelWorkspacePicker && document.querySelector("[data-shell-command=review]").disabled');
        assert.equal(await evaluate('document.querySelector(".review-plan-content")?.textContent'),'Current plan','pending picker preserves the validated snapshot');
        assert.equal(await evaluate('document.querySelector("[data-review-refresh]").disabled'),true);
        assert.equal(await evaluate('document.querySelector("[data-review-request]").disabled'),true);
        await evaluate('fixture.cancelWorkspacePicker(null)');
        await waitFor('!document.querySelector("[data-shell-command=review]").disabled');
        assert.equal(await evaluate('document.querySelector(".review-plan-content")?.textContent'),'Current plan','cancelled picker preserves Review');
        await openPicker();
        await evaluate('document.querySelector(".workspace-history-row-open:not(:disabled)").click()');
        await waitFor('!!fixture.rejectRememberedWorkspace && document.querySelector("[data-shell-command=review]").disabled');
        await evaluate('fixture.rejectRememberedWorkspace(new Error("Workspace is unavailable"))');
        await waitFor('!document.querySelector("[data-shell-command=review]").disabled');
        assert.equal(await evaluate('document.querySelector(".review-plan-content")?.textContent'),'Current plan','prevalidation failure preserves Review');
        assert.deepEqual(await evaluate('fixture.reads'),['created'],'aborted attempts do not reload the plan');
        assert.deepEqual(await evaluate('fixture.navigation'),['review'],'aborted attempts do not alter navigation recency');
        await evaluate('fixture.unreadable=true;document.querySelector("[data-review-refresh]").click()');
        await waitFor('document.querySelector(".empty-state-action")?.textContent==="Retry"');
        await openPicker();
        await evaluate('fixture.cancelWorkspacePicker=null;document.querySelector(".workspace-history-other-folder").click()');
        await waitFor('!!fixture.cancelWorkspacePicker && document.querySelector("[data-shell-command=review]").disabled');
        assert.equal(await evaluate('!!document.querySelector(".empty-state-action:not(:disabled)")'),false,'Retry cannot read the old workspace during a switch attempt');
        await evaluate('fixture.cancelWorkspacePicker(null)');
        await waitFor('!document.querySelector("[data-shell-command=review]").disabled');
        await evaluate('fixture.unreadable=false;fixture.deferRead=true;document.querySelector(".empty-state-action").click()');
        await waitFor('!!fixture.resolveRead');
        await evaluate('fixture.lifecycle({state:"opening"})');
        await evaluate('fixture.lifecycle({state:"ready",workspace:{path:"/tmp/new",workspaceIdentity:"/tmp/new",lastActiveSessionId:"created",activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor('document.querySelector("[data-shell-region=terminal]") && !document.querySelector("[data-shell-command=review]").disabled');
        await evaluate('fixture.resolveRead("# Old workspace plan")');
        await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
        assert.equal(await evaluate('!!document.querySelector(".review-plan-content")'),false,'actual workspace change rejects the old read even with a reused session ID');
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-create-persistence') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await click('review');
        await waitFor('document.querySelector(".review-plan-content")');
        assert.deepEqual(await evaluate('fixture.navigation'),['review']);
        await evaluate('fixture.createdId="new-created";fixture.menu({action:"new-session"})');
        await waitFor('document.querySelector(".new-session-confirm")');
        await evaluate('fixture.failCreation=true;document.querySelector(".new-session-confirm").click()');
        await waitFor('fixture.posts===1&&!document.querySelector(".new-session-confirm").disabled');
        assert.deepEqual(await evaluate('fixture.navigation'),['review'],'failed creation preserves saved Review');
        assert.equal(await evaluate('document.querySelector(".new-session-composer [role=alert]")?.textContent'),
          "Couldn't start a new session.", 'failed creation stays beside the draft');
        assert.equal(await evaluate(`Array.from(document.querySelectorAll('.toast-message')).some(node => node.textContent === "Couldn't start a new session.")`),
          false, 'the rejected request is reported once');
        await evaluate('fixture.failCreation=false;document.querySelector(".new-session-confirm").click()');
        await waitFor('document.querySelector("[data-shell-region=terminal]") && document.querySelector(".shell-context h1")?.textContent==="new-created"');
        await waitFor('fixture.navigation.length===2');
        assert.deepEqual(await evaluate('fixture.navigation'),['review','terminal'],'completed creation saves Terminal exactly once');
        await evaluate('fixture.menu({action:"focus",panelId:"terminal"})');
        await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
        assert.deepEqual(await evaluate('fixture.navigation'),['review','terminal'],'later focus-only Terminal stays read-only');
        await evaluate('fixture.lifecycle({state:"opening"})');
        await evaluate('fixture.lifecycle({state:"ready",workspace:{path:"/tmp/test",workspaceIdentity:"/tmp/test",lastActiveSessionId:"new-created",activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor('document.querySelector(".shell-context h1")?.textContent==="new-created"');
        await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),false,'reopening does not apply an old Review destination to the new session');
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-terminal-noop') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await evaluate('fixture.menu({action:"focus",panelId:"terminal"})');
        await waitFor('document.activeElement?.classList.contains("xterm-helper-textarea")');
        assert.deepEqual(await evaluate('fixture.navigation'),[],'focusing the current Terminal cannot change recency');
        await evaluate('fixture.deferRead=true;fixture.resolveRead=null');
        await click('review');
        await waitFor('!!fixture.resolveRead');
        await evaluate('fixture.menu({action:"focus",panelId:"terminal"})');
        await waitFor('document.activeElement?.classList.contains("xterm-helper-textarea")');
        await evaluate('fixture.resolveRead("# Cancelled entry")');
        await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
        assert.deepEqual(await evaluate('fixture.navigation'),[],'cancelling pending entry is not a completed central navigation');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),false);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-active-save-queue') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected && fixture.rememberedId==="created" && document.querySelectorAll("#sessions-list [data-session-id]").length===4');
        const baseline = await evaluate('fixture.activeWriteIds.length');
        await evaluate('document.getElementById("sessions-list").focus();fixture.holdNextActiveWrite=true');
        const selected = [];
        for (let index = 0; index < 3; index++) {
          const target = await evaluate(`(() => {
            const list = document.getElementById("sessions-list");
            const rows = [...list.querySelectorAll("[data-session-id]")];
            const next = rows[rows.indexOf(list.querySelector("[data-selected=true]")) + 1];
            list.dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowDown",bubbles:true,cancelable:true}));
            return next.dataset.sessionId;
          })()`);
          selected.push(target);
          await waitFor('document.querySelector("#sessions-list [data-selected=true]").dataset.sessionId===' + JSON.stringify(target));
          if (index === 0) await waitFor('!!fixture.releaseActiveWrite');
        }
        assert.equal(await evaluate('fixture.activeWriteIds.length'), baseline+1, "only the first save is in flight");
        await evaluate('fixture.releaseActiveWrite()');
        await waitFor('fixture.rememberedId===' + JSON.stringify(selected[2]));
        assert.deepEqual(await evaluate('fixture.activeWriteIds.slice(' + baseline + ')'), [selected[0], selected[2]],
          "obsolete queued background writes are skipped, and the final selection is saved");
        assert.equal(await evaluate('document.activeElement.id'), "sessions-list");
        // The real App/controller must remember only the burst's final selection,
        // rather than saving or mounting each intermediate destination.
        const writesBeforeBurst = await evaluate('fixture.activeWriteIds.length');
        await evaluate(`(async()=>{
          const list=document.getElementById('sessions-list');
          for(let i=0;i<3;i++){
            list.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowUp',bubbles:true,cancelable:true}));
            await Promise.resolve();
          }
        })()`);
        await waitFor('fixture.rememberedId==="created" && fixture.runtime()?.wrapper.style.visibility==="visible"');
        assert.deepEqual(await evaluate('fixture.activeWriteIds.slice('+writesBeforeBurst+')'),['created'],'only the final queued arrow destination is persisted');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-review-native-focus') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await evaluate('fixture.runtime().terminal.focus();fixture.menu({action:"focus",panelId:"review"})');
        await waitFor('document.querySelector(".review-plan-content")');
        await evaluate('document.querySelector("[data-review-return]").click()');
        await waitFor('document.activeElement?.classList.contains("xterm-helper-textarea")');
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-shared-request') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await click('review');
        await waitFor('document.querySelector(".review-plan-content")');
        await click('details');
        await waitFor('document.querySelector("[data-shell-region=inspector]")');
        await evaluate('document.querySelector(".session-info summary").click()');
        await evaluate(`fixture.clickBoth=()=>{document.querySelector('[data-review-request]').click();Array.from(document.querySelectorAll('.resume-option')).find(button=>button.textContent.includes('Request independent review')).click()};fixture.clickBoth()`);
        assert.equal(await evaluate('fixture.prompts'),1,'two visible controls share one in-flight request');
        await evaluate('fixture.finishPrompt()');
        await waitFor('!document.querySelector("[data-review-request]").disabled');
        await evaluate(`Array.from(document.querySelectorAll('.resume-option')).find(button=>button.textContent.includes('Request independent review')).click();document.querySelector('[data-review-request]').click()`);
        assert.equal(await evaluate('fixture.prompts'),2,'settled requests allow a later request from either control');
        await evaluate('fixture.rejectPrompt(new Error("Request failed"))');
        await waitFor('!document.querySelector("[data-review-request]").disabled');
        await evaluate('fixture.clickBoth()');
        assert.equal(await evaluate('fixture.prompts'),3,'failed requests also release the shared guard');
        await evaluate('fixture.oldPrompt=fixture.finishPrompt;fixture.lifecycle({state:"opening"})');
        await evaluate('fixture.lifecycle({state:"ready",workspace:{path:"/tmp/new",workspaceIdentity:"/tmp/new",lastActiveSessionId:"created",activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor('document.querySelector(".shell-workspace-control [title]")?.title==="/tmp/new" && fixture.runtime()?.terminal.element?.isConnected');
        await click('review');
        await waitFor('document.querySelector(".review-plan-content")');
        await evaluate('document.querySelector("[data-review-request]").click()');
        assert.equal(await evaluate('fixture.prompts'),4,'a new workspace generation does not inherit an old pending guard');
        await evaluate('fixture.oldPrompt()');
        await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
        await click('details');
        await waitFor('document.querySelector("[data-shell-region=inspector]")');
        await evaluate('if (!document.querySelector(".session-info").open) document.querySelector(".session-info summary").click()');
        await evaluate(`Array.from(document.querySelectorAll('.resume-option')).find(button=>button.textContent.includes('Request independent review')).click()`);
        assert.equal(await evaluate('fixture.prompts'),4,'old settlement cannot release the new generation guard');
        await evaluate('fixture.finishPrompt()');
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-composer-origin') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await click('review');
        await waitFor('document.querySelector(".review-plan-content")');
        await evaluate('fixture.menu({action:"new-session"})');
        await waitFor('document.querySelector("[data-shell-region=new-session]")');
        await evaluate('fixture.menu({action:"focus",panelId:"review"})');
        await waitFor('!document.querySelector("[data-shell-region=new-session]") && document.querySelector("[data-shell-region=review]")');
        await click('details');
        await waitFor('document.querySelector("[data-shell-region=inspector]")');
        await evaluate('fixture.menu({action:"new-session"})');
        await waitFor('document.querySelector("[data-shell-region=new-session]") && !document.querySelector("[data-shell-region=inspector]")');
        await evaluate(`Array.from(document.querySelectorAll('[data-shell-region=new-session] button')).find(button=>button.textContent==='Cancel').click()`);
        await waitFor('document.querySelector("[data-shell-region=review]") && document.querySelector("[data-shell-region=inspector]")');
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-stale-read-restore') {
        await waitFor('!!fixture.rejectRead');
        await evaluate('fixture.menu({action:"focus",panelId:"detail"})');
        await waitFor('document.querySelector("[data-shell-region=inspector]") && document.activeElement?.matches("[data-shell-page-heading]")');
        await evaluate('fixture.rejectRead(new Error("Superseded restore failure"))');
        await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),true);
        assert.equal(await evaluate('document.activeElement?.matches("[data-shell-page-heading]")'),true);
        assert.equal(await evaluate('document.body.innerText.includes("Review could not be restored") || document.body.innerText.includes("no longer available")'),false);
        assert.deepEqual(await evaluate('fixture.navigation'),[]);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-composer-return') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await click('review');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Current plan")');
        await evaluate('fixture.originalRuntime=fixture.runtime();fixture.navigationBeforeComposer=fixture.navigation.length');
        for (const width of [1280,1000,640]) {
          win.setContentSize(width,700);
          await waitFor(`innerWidth===${width} && document.querySelector('.shell-layout').clientWidth===${width}`);
          await evaluate('fixture.menu({action:"new-session"})');
          await waitFor('document.querySelector("[data-shell-region=new-session]") && !document.querySelector("[data-shell-region=new-session]").hidden');
          await evaluate(`Array.from(document.querySelectorAll('[data-shell-region=new-session] button')).find(button=>button.textContent==='Cancel').click()`);
          await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Current plan")');
          assert.equal(await evaluate('fixture.navigation.length'),await evaluate('fixture.navigationBeforeComposer'),'transient composer never persists Terminal');
        }
        await evaluate('document.querySelector("[data-review-return]").click()');
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        assert.equal(await evaluate('fixture.runtime()===fixture.originalRuntime'),true);
        assert.equal(await evaluate('fixture.posts'),0);
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-initial-error') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await evaluate('fixture.unreadable=true');
        await click('review');
        await waitFor('document.querySelector("[data-shell-region=review]")?.textContent.includes("no longer available")');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=terminal]")'),false);
        assert.deepEqual(await evaluate('fixture.navigation'),[],'failed reads cannot persist a validated Review destination');
        await evaluate(`fixture.unreadable=false;const retry=Array.from(document.querySelectorAll('[data-shell-region=review] button')).find(button=>button.textContent==='Retry');retry.focus();retry.click()`);
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Current plan")');
        assert.deepEqual(await evaluate('fixture.navigation'),[],'Retry remains read-only');
        await waitFor('document.activeElement?.matches("[data-shell-review-heading]")');
        await evaluate('document.querySelector("[data-review-return]").click()');
        await waitFor('document.querySelector("[data-shell-region=terminal]")');
        assert.equal(await evaluate('document.body.innerText.includes("no longer available")'),false);
        await evaluate('fixture.deferRead=true;fixture.resolveRead=null');
        await click('review');
        await waitFor('!!fixture.resolveRead');
        await evaluate('fixture.menu({action:"focus",panelId:"detail"});fixture.rejectRead(new Error("Superseded failure"))');
        await waitFor('document.querySelector("[data-shell-region=inspector]")');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),false,'superseded failure cannot open Review');
        assert.equal(await evaluate('document.body.innerText.includes("no longer available")'),false,'superseded failure cannot leak an alert into Details');
        await evaluate('fixture.resolveRead=null');
        await click('review');
        await waitFor('!!fixture.resolveRead');
        await evaluate('fixture.rejectOldRead=fixture.rejectRead;fixture.lifecycle({state:"opening"})');
        await evaluate('fixture.deferRead=false;fixture.lifecycle({state:"ready",workspace:{path:"/tmp/new",workspaceIdentity:"/tmp/new",lastActiveSessionId:"created",activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor('document.querySelector(".shell-workspace-control [title]")?.title==="/tmp/new" && fixture.runtime()?.terminal.element?.isConnected');
        await evaluate('fixture.rejectOldRead(new Error("Previous workspace failure"))');
        await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),false,'stale rejection cannot attach to a reused session ID');
        assert.equal(await evaluate('document.body.innerText.includes("no longer available")'),false);
        assert.equal(await evaluate('fixture.navigation.includes("review")'),false);
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-details-request') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await click('details');
        await evaluate('document.querySelector(".session-info summary").click()');
        await waitFor('Array.from(document.querySelectorAll(".resume-option")).some(button=>button.textContent.includes("Request independent review"))');
        await evaluate(`(()=>{const button=Array.from(document.querySelectorAll('.resume-option')).find(button=>button.textContent.includes('Request independent review'));button.click();button.click()})()`);
        assert.equal(await evaluate('fixture.prompts'),1,'Details guards clicks before React rerenders');
        await evaluate('fixture.finishPrompt()');
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-navigation-recovery') {
        await waitFor('document.body.textContent.includes("Saved navigation could not be read")');
        assert.equal(await evaluate('fixture.navigation.length'),0,'corrupt navigation is preserved during hydration');
        await evaluate('document.querySelector("[data-rebuild-navigation]").click();document.querySelector("[data-rebuild-navigation]").click()');
        await waitFor('fixture.navigationRebuilds===1&&!document.querySelector("[data-rebuild-navigation]").disabled');
        assert.equal(await evaluate('!!document.querySelector("[data-rebuild-navigation]")'),true,'cancel preserves recovery');
        await evaluate('fixture.cancelNavigationRebuild=false;document.querySelector("[data-rebuild-navigation]").click()');
        await waitFor('fixture.navigationRebuilds===2&&!document.querySelector("[data-rebuild-navigation]")');
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-opening-navigation') {
        await waitFor('document.querySelector("[data-shell-region=review]")');
        await evaluate('fixture.lifecycle({state:"opening"})');
        await evaluate('document.querySelector("[data-shell-command=details]").focus();fixture.menu({action:"focus",panelId:"terminal"})');
        await waitFor('document.activeElement?.matches("[data-shell-terminal-focus]")');
        await evaluate('fixture.lifecycle({state:"ready",workspace:{path:"/tmp/other",workspaceIdentity:"/tmp/other",lastActiveSessionId:"created",activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor('document.querySelector(".shell-context h1")?.textContent==="created"');
        await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),false,'navigation during opening supersedes saved Review');
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-replay-cancel') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected && document.querySelectorAll("#sessions-list [data-session-id]").length===4');
        await evaluate('document.getElementById("sessions-list").focus()');
        for (let index = 0; index < 3; index++) {
          await evaluate('document.getElementById("sessions-list").dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowDown",bubbles:true,cancelable:true}))');
          await waitFor('fixture.replayRequests.length===' + (index + 1));
          if (index > 0) {
            assert.equal(await evaluate('fixture.replayRequests[' + (index - 1) + '].signal?.aborted ?? false'), true,
              'navigating to another historical session cancels its predecessor');
          }
        }
        assert.equal(await evaluate('fixture.replayRequests[2].signal?.aborted'), false);
        assert.equal(await evaluate('fixture.replayRequests[2].id===document.querySelector("#sessions-list [data-selected=true]").dataset.sessionId'), true);
        await evaluate('fixture.replayRequests[2].resolve()');
        await waitFor(`document.querySelector('[aria-label="Saved terminal output"] .xterm-rows')?.textContent.includes("latest saved output")`);
        assert.equal(await evaluate('document.activeElement.id'), 'sessions-list');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-review-history') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await evaluate(`Array.from(document.querySelectorAll('[data-session-id]')).find(row=>row.textContent.includes('other')).click()`);
        await waitFor(`document.querySelector('[aria-label="Saved terminal output"]')`);
        await click('review');
        await waitFor('document.querySelector(".review-plan-content")');
        assert.equal(await evaluate('!!document.querySelector("[data-review-request]")'),false,'remembered sessions cannot receive prompts');
        await evaluate('document.querySelector("[data-review-return]").click()');
        await waitFor(`document.querySelector('[aria-label="Saved terminal output"]')`);
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario.startsWith('app-review-pending-enrichment')) {
        await waitFor('fixture.workspaceSocket?.onmessage && fixture.releaseSessions');
        await evaluate(`fixture.workspaceFrame({type:"snapshot", sequence:0, capability:"status-enrichment-v1",
          sessions:fixture.sessionList.map(({branch,repoRoot,hasOpenablePlan,...row})=>({...row,cwd:"",
            enrichmentRevision:"r1",enrichment:{state:"pending",checkedAt:null}}))})`);
        await waitFor('document.querySelector(".shell-context h1")?.textContent==="created"');
        const restoresReview = scenario.endsWith("-restore");
        if (!restoresReview) {
          await click('details');
          await waitFor('document.querySelector(".session-detail [role=status]")?.textContent.includes("Checking Git and documents")');
          assert.equal(await evaluate('document.querySelector("[data-session-plan]").disabled'), true);
          assert.equal(await evaluate('document.querySelector("[data-review-changes]").disabled'), true);
        }
        assert.equal(await evaluate('fixture.reads.length'), 0);
        if (scenario.endsWith("-race-restore")) await evaluate('fixture.deferRead=true');
        await evaluate(`fixture.workspaceFrame({type:"session-enrichment-delta",base:0,sequence:1,changed:[{
          id:"created",revision:"r1",data:{cwd:"/tmp/test",branch:"feature",repoRoot:"/tmp/test",hasOpenablePlan:true},
          state:"ready",checkedAt:Date.now()
        }]})`);
        if (scenario.endsWith("-race-restore")) {
          await waitFor('fixture.reads.length===1 && !!fixture.resolveRead && document.querySelector("[data-shell-command=review]")');
          await evaluate(`fixture.workspaceFrame({type:"session-status-delta",base:1,sequence:2,removed:[],
            changed:fixture.sessionList.filter(row=>row.id==="created").map(({cwd,branch,repoRoot,hasOpenablePlan,...row})=>({
              ...row,enrichmentRevision:"r2"
            }))})`);
          await waitFor('!document.querySelector("[data-shell-command=review]")');
          await evaluate('fixture.deferRead=false;fixture.resolveRead("# Previous plan")');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'), false);
          await evaluate(`fixture.workspaceFrame({type:"session-enrichment-delta",base:2,sequence:3,changed:[{
            id:"created",revision:"r2",data:{cwd:"/tmp/test",branch:"feature",repoRoot:"/tmp/test",hasOpenablePlan:true},
            state:"ready",checkedAt:Date.now()
          }]})`);
          await waitFor('document.querySelector("[data-shell-region=review]")?.textContent.includes("Current plan")');
          assert.equal(await evaluate('fixture.reads.length'), 2);
          assert.equal(await evaluate('document.body.innerText.includes("Previous plan")'), false);
        } else if (restoresReview) {
          await waitFor('document.querySelector("[data-shell-region=review]")?.textContent.includes("Current plan")');
          assert.equal(await evaluate('fixture.reads.length'), 1);
          assert.equal(await evaluate('document.body.innerText.includes("Review could not be restored")'), false);

          await evaluate(`fixture.workspaceFrame({type:"session-status-delta",base:1,sequence:2,removed:[],
            changed:fixture.sessionList.filter(row=>row.id==="created").map(({cwd,branch,repoRoot,hasOpenablePlan,...row})=>({
              ...row,enrichmentRevision:"r2"
            }))})`);
          await waitFor('document.querySelector("[data-shell-region=review]")?.textContent.includes("Loading plan")');
          assert.equal(await evaluate('document.querySelector("[data-review-refresh]").disabled'), true);
          assert.equal(await evaluate('fixture.reads.length'), 1);
          await evaluate(`fixture.workspaceFrame({type:"session-enrichment-delta",base:2,sequence:3,changed:[{
            id:"created",revision:"r2",data:{cwd:"/tmp/test",branch:"feature",repoRoot:"/tmp/test",hasOpenablePlan:true},
            state:"ready",checkedAt:Date.now()
          }]})`);
          await waitFor('document.querySelector("[data-shell-region=review]")?.textContent.includes("Current plan")');
          assert.equal(await evaluate('fixture.reads.length'), 2);
        } else {
          await waitFor('document.querySelector("[data-session-plan]")?.disabled===false && document.querySelector("[data-review-changes]")?.disabled===false');
          await evaluate(`fixture.branchEnrichment = (revision, branch, title) => ({
            id:"created",revision,state:"ready",checkedAt:Date.now(),
            data:{cwd:"/tmp/test",branch,repoRoot:"/tmp/test",hasOpenablePlan:true,
              planDocuments:{branch,sharedSessions:1,steps:[
                {kind:"design",title,available:true,pinned:true,selectionId:"d".repeat(64)},
                {kind:"implementation",available:false,pinned:false}
              ]}}
          });
          window.orkworks.useLatestPlanDocument = () => new Promise((_resolve, reject) => {
            fixture.rejectLatest = reject;
          });
          fixture.workspaceFrame({type:"session-enrichment-delta",base:1,sequence:2,
            changed:[fixture.branchEnrichment("r1","feature","Previous design")]})`);
          await waitFor('document.querySelector(".branch-documents > summary")');
          await evaluate('document.querySelector(".branch-documents > summary").click()');
          await waitFor('document.querySelector(".branch-documents")?.open');
          await evaluate('document.querySelector(".branch-document-latest").click()');
          await waitFor('fixture.rejectLatest && document.querySelector(".branch-document-latest").disabled');
          await evaluate(`fixture.workspaceFrame({type:"session-status-delta",base:2,sequence:3,removed:[],
            changed:fixture.sessionList.filter(row=>row.id==="created").map(({cwd,branch,repoRoot,hasOpenablePlan,...row})=>({
              ...row,enrichmentRevision:"r2"
            }))})`);
          await waitFor('document.querySelector(".session-detail [role=status]")?.textContent.includes("Checking Git and documents")');
          assert.equal(await evaluate('document.querySelector(".branch-documents")?.open'), true, 'the disclosure stays expanded during the check');
          assert.equal(await evaluate('document.querySelector(".branch-documents")?.textContent.includes("Previous design")'), false);
          assert.equal(await evaluate('!!document.querySelector("[data-document-kind=design]:enabled")'), false);
          await evaluate(`fixture.workspaceFrame({type:"session-enrichment-delta",base:3,sequence:4,
            changed:[fixture.branchEnrichment("r2","next-work","Current design")]})`);
          await waitFor('document.querySelector("[data-document-kind=design]")?.textContent.includes("Current design")');
          assert.equal(await evaluate('document.querySelector("[data-document-kind=design]").checkVisibility()'), true, 'current documents appear without reopening the disclosure');
          const latestDisabled = await evaluate('document.querySelector(".branch-document-latest").disabled');
          await evaluate(`fixture.rejectLatest(new Error("Previous branch changed"));
            new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))`);
          assert.equal(await evaluate('!!document.querySelector(".branch-documents [role=alert]")'), false, 'the previous branch error stays out of the current disclosure');
          assert.equal(latestDisabled, false, 'the previous branch action leaves the current controls enabled');
        }
        await evaluate('fixture.releaseSessions()');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-review-restore') {
        await waitFor('document.querySelector("[data-shell-region=review]")?.textContent.includes("Current plan")');
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.navigation'),[],'restoring presentation does not write defaults');
        await evaluate('document.querySelector("[data-review-return]").click()');
        await waitFor('document.querySelector("[data-shell-region=terminal]")');
        await waitFor('document.activeElement?.classList.contains("xterm-helper-textarea")');
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review-short-chrome') {
        // Match the production root, rather than the fixture's default 650px height.
        await evaluate('document.getElementById("root").style.height="100%"');
        const measurements = [];
        const resize = async (width, height, zoom) => {
          win.webContents.setZoomFactor(zoom);
          win.setContentSize(width, height);
          const cssWidth=width/zoom;
          const mode=cssWidth>=1180?'wide':cssWidth>=860?'medium':'compact';
          await waitFor(`innerWidth===${cssWidth} && innerHeight===${height/zoom} && document.querySelector('.shell-layout').clientWidth===${cssWidth} && document.querySelector('.shell-layout').dataset.mode===${javascriptLiteral(mode)}`);
        };
        const measure = async (surface, selector) => {
          for (const [width, height, zoom] of [[1280,700,1],[640,700,1],[1000,570,2],[720,570,2]]) {
            await resize(width,height,zoom);
            const geometry = await evaluate(`(()=>{
              const heightOf=selector=>Math.round(document.querySelector(selector)?.getBoundingClientRect().height??0);
              const content=document.querySelector(${javascriptLiteral(selector)}), c=content.getBoundingClientRect(), region=content.closest('[data-shell-region]').getBoundingClientRect();
              const visibleContent=Math.max(0,Math.round(Math.min(c.bottom,region.bottom,innerHeight)-Math.max(c.top,region.top,0)));
              const bounds=el=>{const r=el.getBoundingClientRect();return r.width>0&&r.height>0&&r.left>=0&&r.right<=innerWidth+1&&r.top>=0&&r.bottom<=innerHeight+1};
              const controls=[...document.querySelectorAll('.shell-preferences-notice button,.shell-toolbar button,.shell-toolbar summary')]
                .filter(el=>el.checkVisibility()).map(el=>({label:el.getAttribute('aria-label')||el.textContent.trim(),inBounds:bounds(el)}));
              const counts=[...document.querySelectorAll('.shell-toolbar [data-actions-source]')].map(el=>({text:el.textContent.trim(),inBounds:bounds(el)}));
              return {viewport:[innerWidth,innerHeight],notice:heightOf('.shell-preferences-notice'),toolbar:heightOf('.shell-toolbar'),reviewHeader:heightOf('[data-shell-region=review] .shell-region-header'),reviewActions:heightOf('.review-actions'),content:heightOf(${javascriptLiteral(selector)}),visibleContent,controls,counts};
            })()`);
            const sample={surface,zoom,...geometry};
            if(surface==='review') {
              // Tabbing must reach every Review action and the existing scrollable document,
              // even when the extra short viewport cannot show all chrome at once.
              await evaluate('document.querySelector("[data-review-return]").focus()');
              const reachable=[];
              const tab = (shift=false) => {
                const modifiers=shift?['shift']:[];
                win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab',modifiers});
                win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab',modifiers});
              };
              const recordFocus = async selector => {
                await waitFor(`document.activeElement.matches(${javascriptLiteral(selector)})`);
                reachable.push(await evaluate(`(()=>{const el=document.activeElement,r=el.getBoundingClientRect(),region=el.closest('[data-shell-region]').getBoundingClientRect();const visible=Math.max(0,Math.round(Math.min(r.bottom,region.bottom,innerHeight)-Math.max(r.top,region.top,0)));return {selector:${javascriptLiteral(selector)},height:Math.round(r.height),visible}})()`));
              };
              await recordFocus('[data-review-return]');
              for(const selector of ['[data-review-refresh]','[data-review-request]','.review-plan-content']) {
                tab();
                await recordFocus(selector);
              }
              sample.independentDocumentScroll=await evaluate(`(()=>{const doc=document.querySelector('.review-plan-content'),outer=doc.closest('[data-shell-region]'),before=outer.scrollTop;doc.scrollTop=doc.scrollHeight;const ok=doc.scrollTop>0&&outer.scrollTop===before;doc.scrollTop=0;return ok})()`);
              if(zoom===2) {
                sample.reviewOverflow=await evaluate('getComputedStyle(document.querySelector("[data-shell-region=review]")).overflowY');
                for(const selector of ['[data-review-request]','[data-review-refresh]','[data-review-return]']) {
                  tab(true);
                  await recordFocus(selector);
                }
              }
              sample.reviewReachable=reachable;
              await evaluate('document.querySelector("[data-shell-region=review]").scrollTop=0');
            }
            measurements.push(sample);
          }
          await resize(1280,700,1);
        };
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await waitFor('document.querySelector(".shell-preferences-notice")');
        await evaluate('fixture.originalRuntime=fixture.runtime();void 0');
        await measure('terminal','.terminal-container');
        await evaluate('fixture.menu({action:"new-session"})');
        await waitFor('document.querySelector("[data-shell-region=new-session]:not([hidden]) .new-session-composer")');
        await measure('composer','.new-session-composer');
        await evaluate('document.querySelector(".new-session-cancel").focus();document.activeElement.click()');
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await evaluate('fixture.plan="# Current plan\\n\\n"+Array.from({length:70},(_,i)=>"Requirement "+(i+1)).join("\\n\\n")');
        await click('review');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Current plan")');
        await measure('review','.review-plan-content');
        if (process.env.ORKWORKS_CAPTURE_SHORT_CHROME) {
          const {writeFileSync}=await import('node:fs');
          writeFileSync(process.env.ORKWORKS_CAPTURE_SHORT_CHROME,JSON.stringify(measurements,null,2));
        }
        for (const sample of measurements) {
          const context=sample.surface+' '+sample.viewport.join('x')+' zoom '+sample.zoom;
          assert.ok(sample.toolbar<=65,context+' keeps one toolbar row: '+sample.toolbar);
          assert.ok(sample.content>0,context+' has central content space: '+JSON.stringify(sample));
          assert.ok(sample.controls.every(control=>control.inBounds),context+' toolbar and notice controls remain in bounds: '+JSON.stringify(sample.controls));
          assert.equal(sample.counts.length,2,context+' keeps both Actions source counts');
          assert.ok(sample.counts.every(count=>count.text&&count.inBounds),context+' keeps both source counts visible');
          if(sample.zoom===2) assert.ok(sample.content>=40,context+' retains at least a small usable content scrollport');
          if(sample.surface==='review') {
            for(const control of sample.reviewReachable) assert.ok(control.height>0&&control.visible>=control.height-1,context+' keyboard focus reveals '+JSON.stringify(control));
            assert.ok(sample.independentDocumentScroll,context+' document keeps its independent reading position');
            if(sample.zoom===2) assert.equal(sample.reviewOverflow,'auto',context+' Review chrome can scroll when needed');
          } else {
            assert.ok(sample.visibleContent>=sample.content-1,context+' entire central viewport is available');
          }
        }
        await evaluate('document.querySelector("[data-review-return]").focus();document.activeElement.click()');
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        assert.equal(await evaluate('fixture.runtime()===fixture.originalRuntime'),true);
        assert.equal(await evaluate('fixture.posts'),0);
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario === 'app-review') {
        const resizeReview = async width => {
          win.setContentSize(width,700);
          const mode = width >= 1180 ? 'wide' : width >= 860 ? 'medium' : 'compact';
          await waitFor(`innerWidth===${width} && document.querySelector('.shell-layout').clientWidth===${width} && document.querySelector('.shell-layout').dataset.mode==='${mode}'`);
        };
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await waitFor('document.querySelector("[data-shell-command=review]")');
        await evaluate('fixture.originalRuntime=fixture.runtime();fixture.writesBefore=fixture.activeWrites');
        await click('review');
        await waitFor('document.querySelector("[data-shell-region=review]")?.textContent.includes("Current plan")');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=terminal]")'),false);
        await waitFor('document.activeElement?.matches("[data-shell-review-heading]")');
        await evaluate('fixture.readsBeforeReselect=fixture.reads.length;fixture.navigationBeforeReselect=fixture.navigation.length');
        await click('review');
        await evaluate('fixture.menu({action:"focus",panelId:"review"})');
        await waitFor('document.activeElement?.matches("[data-shell-review-heading]")');
        assert.equal(await evaluate('fixture.reads.length'),await evaluate('fixture.readsBeforeReselect'),'reselecting Review focuses without rereading');
        assert.equal(await evaluate('fixture.navigation.length'),await evaluate('fixture.navigationBeforeReselect'),'reselecting Review cannot change recency');
        assert.ok(await evaluate('(()=>{const h=document.querySelector("[data-shell-review-heading]");return h.title===h.textContent && h.title.length>150})()'));
        for (const width of [1000,640,360,1280]) {
          await resizeReview(width);
          await assertHeaderRow('[data-shell-region=review] header');
          await waitFor('innerWidth==='+width);
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),true);
          assert.equal(await evaluate('document.querySelectorAll(".review-plan-content").length'),1);
          assert.ok(await evaluate('(()=>{const b=document.querySelector("[data-review-return]").getBoundingClientRect();return b.width>0&&b.right<=innerWidth})()'));
        }
        await win.webContents.setZoomFactor(2);
        await waitFor('innerWidth===640 && document.querySelector(".shell-layout").clientWidth===640 && document.querySelector(".shell-layout").dataset.mode==="compact"');
        await assertHeaderRow('[data-shell-region=review] header');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),true);
        assert.ok(await evaluate('(()=>{const b=document.querySelector("[data-review-return]").getBoundingClientRect();return b.width>0&&b.right<=innerWidth&&b.bottom<=innerHeight&&document.documentElement.scrollWidth<=innerWidth})()'),'return remains reachable at 200% zoom');
        await win.webContents.setZoomFactor(1);
        await waitFor('innerWidth===1280 && document.querySelector(".shell-layout").clientWidth===1280 && document.querySelector(".shell-layout").dataset.mode==="wide"');
        await evaluate('fixture.output("output while reading\\r\\n")');
        if (process.env.ORKWORKS_CAPTURE_REVIEW) {
          const {writeFileSync} = await import('node:fs');
          writeFileSync(process.env.ORKWORKS_CAPTURE_REVIEW,(await win.webContents.capturePage()).toPNG());
        }
        assert.equal(await evaluate('fixture.prompts'),0);
        assert.equal(await evaluate('fixture.activeWrites===fixture.writesBefore'),true,'reading does not select/acknowledge');
        await evaluate('document.querySelector("[data-shell-review-heading]").focus();document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        await waitFor('document.activeElement?.dataset.shellCommand==="review"');
        assert.equal(await evaluate('fixture.runtime()===fixture.originalRuntime'),true);
        assert.equal(await evaluate('fixture.socketCount'),1);
        assert.match(await evaluate('fixture.runtime().terminal.buffer.active.getLine(0).translateToString()'),/output while reading/);
        await click('details');
        await waitFor('document.querySelector("[data-session-plan]")');
        await evaluate('document.querySelector("[data-session-plan]").click()');
        await waitFor('document.querySelector("[data-shell-region=review]")');
        await evaluate('fixture.navigationBeforeRefresh=fixture.navigation.length;fixture.plan="# Revised plan";document.querySelector("[data-review-refresh]").click()');
        await waitFor('document.querySelector(".review-change-notice[role=status]")?.textContent.includes("Plan changed")');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Revised plan")');
        assert.equal(await evaluate('fixture.prompts'),0,'refresh does not request review');
        assert.equal(await evaluate('fixture.navigation.length'),await evaluate('fixture.navigationBeforeRefresh'),'refresh cannot update navigation recency');
        await evaluate('fixture.deferRead=true;fixture.resolveRead=null;document.querySelector("[data-review-refresh]").click()');
        await waitFor('!!fixture.resolveRead');
        await click('details');
        await waitFor('document.querySelector("[data-shell-region=inspector]")');
        await evaluate('fixture.resolveRead("# Revised plan")');
        await waitFor('!document.querySelector("[data-review-refresh]").disabled');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),true,'refresh cannot close a newer inspection');
        await evaluate('fixture.deferRead=false;document.querySelector("[data-shell-return]").click()');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Revised plan")');
        await resizeReview(640);
        await click('details');
        await waitFor('document.querySelector("[data-shell-region=utility]")');
        assert.match(await evaluate('document.querySelector("[data-shell-return]").textContent'),/Back to Review/);
        await evaluate('document.querySelector("[data-shell-return]").click()');
        await waitFor('document.querySelector("[data-shell-region=review]")');
        await resizeReview(1280);
        await evaluate('document.querySelector("[data-review-return]").click()');
        await waitFor('document.activeElement?.classList.contains("xterm-helper-textarea")');
        await click('review');
        await waitFor('document.querySelector("[data-shell-region=review]")');

        await evaluate('document.querySelector("[data-review-request]").click();document.querySelector("[data-review-request]").click()');
        await waitFor('fixture.prompts===1');
        assert.equal(await evaluate('fixture.promptSession'),'created');
        await evaluate('fixture.finishPrompt();fixture.unreadable=true;document.querySelector("[data-review-refresh]").click()');
        await waitFor('document.querySelector("[data-shell-region=review]")?.textContent.includes("no longer available")');
        assert.equal(await evaluate('!!document.querySelector(".review-plan-content")'),false,'unreadable refresh removes stale content');
        await evaluate(`fixture.unreadable=false;const retry=Array.from(document.querySelectorAll('[data-shell-region=review] button')).find(button=>button.textContent==='Retry');retry.focus();retry.click()`);
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Revised plan")');
        assert.equal(await evaluate('fixture.prompts'),1,'Retry reads content without submitting another prompt');
        await evaluate('fixture.unreadable=false;document.querySelector("[data-review-return]").click()');
        await waitFor('document.querySelector("[data-shell-region=terminal]")');
        await evaluate('fixture.deferRead=true');
        await click('review');
        await waitFor('!!fixture.resolveRead');
        await click('terminal');
        await evaluate('fixture.resolveRead("# Too late")');
        await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),false,'return fences pending entry');
        await evaluate('fixture.resolveRead=null');
        await click('review');
        await waitFor('!!fixture.resolveRead');
        await click('details');
        await evaluate('fixture.resolveRead("# Superseded by inspection")');
        await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),false,'pending entry cannot replace newer inspection');
        await click('details');
        await evaluate('fixture.deferRead=false;fixture.menu({action:"focus",panelId:"review"})');
        await waitFor('document.querySelector("[data-shell-region=review]")');
        await evaluate(`Array.from(document.querySelectorAll('[data-session-id]')).find(row=>row.textContent.includes('other')).click()`);
        await waitFor('document.querySelector("[data-shell-region=terminal]")');
        assert.equal(await evaluate('!!document.querySelector(".review-plan-content")'),false,'selection removes the previous subject');
        await evaluate('fixture.menu({action:"focus",panelId:"review"})');
        await waitFor('document.querySelector(".review-plan-content")?.textContent.includes("Other session plan")');
        assert.equal(await evaluate('fixture.reads.at(-1)'),'other','Review reads the exact selected session');
        assert.equal(await evaluate('document.querySelector(".review-plan-content").textContent.includes("Revised plan")'),false);
        await evaluate('document.querySelector("[data-review-return]").click()');
        await waitFor('document.querySelector("[data-shell-region=terminal]")');
        await evaluate('fixture.deferRead=true;fixture.resolveRead=null;fixture.menu({action:"focus",panelId:"review"})');
        await waitFor('!!fixture.resolveRead');
        await evaluate('fixture.lifecycle({state:"opening"})');
        await evaluate('fixture.resolveRead("# Previous workspace document")');
        await evaluate('fixture.deferRead=false;fixture.lifecycle({state:"ready",workspace:{path:"/tmp/new",workspaceIdentity:"/tmp/new",lastActiveSessionId:"other",activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor('document.querySelector(".shell-context h1")?.textContent==="other"');
        await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
        assert.equal(await evaluate('!!document.querySelector("[data-shell-region=review]")'),false);
        assert.equal(await evaluate('document.body.textContent.includes("Previous workspace document")'),false,'old generation bytes never paint after workspace switch');
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario.startsWith('app-creation-draft-')) {
        const setPrompt = value => evaluate(`(() => {const prompt=document.querySelector('#nsd-prompt');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(prompt,${javascriptLiteral(value)});prompt.dispatchEvent(new Event('input',{bubbles:true}));})()`);
        const activeTools = ['app-creation-draft-selection','app-creation-draft-predispatch'].includes(scenario) ? ['codex','generic-shell'] : ['generic-shell'];
        const switchWorkspace = async path => {
          await evaluate('fixture.lifecycle({state:"closing"})');
          await waitFor('!document.querySelector("#nsd-prompt")');
          await evaluate(`fixture.lifecycle({state:"ready",workspace:{path:${javascriptLiteral(path)},workspaceIdentity:${javascriptLiteral(path)},lastActiveSessionId:null,activeHarnessIds:${javascriptLiteral(activeTools)}},historyDiagnostic:null})`);
          await waitFor('document.querySelector("#nsd-prompt")');
        };
        const prompt = '  My interrupted task\nKeep exact spacing  ';
        await waitFor('document.querySelector("#nsd-prompt")&&!document.querySelector(".new-session-confirm").disabled');
        if (scenario === 'app-creation-draft-invalid') {
          await setPrompt(prompt);
          await evaluate('fixture.invalidCreation=true;document.querySelector(".new-session-confirm").click()');
          await waitFor('fixture.posts===1&&!document.querySelector(".new-session-confirm").disabled');
          assert.equal(await evaluate('document.querySelector(".new-session-composer [role=alert]")?.textContent'), "Couldn't start a new session.");
          assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'),prompt);
          assert.equal(await evaluate('document.querySelectorAll("[data-session-id]").length'),0);
          await switchWorkspace('/tmp/other');
          await switchWorkspace('/tmp/test');
          await waitFor('document.querySelector("[data-draft-recover]")');
          assert.match(await evaluate('document.querySelector("[data-draft-recovery]").textContent'),/Start outcome unconfirmed/);
          await evaluate('document.querySelector("[data-draft-recover]").click()');
          await waitFor(`document.querySelector('#nsd-prompt').value===${javascriptLiteral(prompt)}`);
          assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'),true);
          await evaluate('document.querySelector("[data-draft-acknowledge]").click()');
          await waitFor('!document.querySelector(".new-session-confirm").disabled');
          await evaluate('fixture.invalidCreation=false;document.querySelector(".new-session-confirm").click()');
          await waitFor('fixture.posts===2');
          assert.equal(await evaluate('fixture.creationRequest.initialPrompt'),prompt.trim());
          await waitFor('document.querySelector("[data-shell-region=terminal]")');
          assert.deepEqual(await evaluate('fixture.errors'), []);
          return;
        }
        if (scenario === 'app-creation-draft-budget') {
          await setPrompt('x'.repeat(260 * 1024));
          await evaluate('document.querySelector(".new-session-confirm").click()');
          await waitFor('[...document.querySelectorAll("button")].some(button=>button.textContent==="Start without recovery")');
          assert.equal(await evaluate('fixture.posts'), 0, 'overflow warns before dispatch');
          await evaluate('fixture.failCreation=true; fixture.creationStatus=409;fixture.deferCreation=true; const button=[...document.querySelectorAll("button")].find(button=>button.textContent==="Start without recovery");button.focus();button.click();button.click()');
          await waitFor('fixture.posts===1&&typeof fixture.releaseCreation==="function"');
          await waitFor('document.activeElement===document.body');
          await evaluate('fixture.deferCreation=false;fixture.releaseCreation()');
          await waitFor('fixture.posts===1&&!document.querySelector(".new-session-confirm").disabled');
          assert.equal(await evaluate('document.activeElement.id'),'nsd-prompt','failed bypass restores focus to the prompt when its button disappears');
          assert.equal(await evaluate('document.querySelector("#nsd-prompt").value.length'),260 * 1024);
          assert.equal(await evaluate('fixture.creationRequest.initialPrompt.length'), 260 * 1024);
          await switchWorkspace('/tmp/other');
          await switchWorkspace('/tmp/test');
          assert.equal(await evaluate('!!document.querySelector("[data-draft-recover]")'), false, 'explicit bypass retains no draft');
          await setPrompt('Discard this attempt');
          await evaluate('document.querySelector(".new-session-confirm").click();document.querySelector(".new-session-confirm").click()');
          await waitFor('fixture.posts===2&&!document.querySelector(".new-session-confirm").disabled');
          await switchWorkspace('/tmp/other');
          await switchWorkspace('/tmp/test');
          await waitFor('document.querySelector("[data-draft-discard]")');
          await evaluate('document.querySelector("[data-draft-discard]").click()');
          await waitFor('!document.querySelector("[data-draft-recover]")');
          assert.equal(await evaluate('fixture.posts'),2);
          assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'),'');
          assert.deepEqual(await evaluate('fixture.errors'), []);
          return;
        }
        if (scenario === 'app-creation-draft-predispatch') {
          await waitFor('[...document.querySelector("#nsd-harness").options].some(option=>option.value==="codex")');
          await evaluate('const select=document.querySelector("#nsd-harness");select.value="codex";select.dispatchEvent(new Event("change",{bubbles:true}))');
          await waitFor('!document.querySelector(".new-session-confirm").disabled&&document.querySelector("#nsd-harness").value==="codex"');
          await setPrompt(prompt);
          await evaluate('fixture.deferDetection=true;document.querySelector(".new-session-confirm").click()');
          await waitFor('typeof fixture.releaseDetection==="function"');
          assert.equal(await evaluate('fixture.posts'),0);
          await evaluate('fixture.deferDetection=false');
          await switchWorkspace('/tmp/other');
          await switchWorkspace('/tmp/test');
          await waitFor('document.querySelector("[data-draft-recover]")');
          assert.match(await evaluate('document.querySelector("[data-draft-recovery]").textContent'),/Not submitted/);
          await evaluate('fixture.releaseDetection()');
          await evaluate('document.querySelector("[data-draft-recover]").click()');
          await waitFor(`document.querySelector('#nsd-prompt').value===${javascriptLiteral(prompt)}`);
          assert.equal(await evaluate('fixture.posts'),0,'old availability response cannot dispatch after a transition');
          await waitFor('!document.querySelector(".new-session-confirm").disabled');
          await evaluate('document.querySelector(".new-session-confirm").click()');
          await waitFor('fixture.posts===1');
          assert.equal(await evaluate('fixture.creationRequest.initialPrompt'),prompt.trim());
          await waitFor('document.querySelector("[data-shell-region=terminal]")');
          assert.deepEqual(await evaluate('fixture.errors'), []);
          return;
        }
        if (scenario === 'app-creation-draft-selection') {
          const choose = (selector, value) => evaluate(`(() => {const el=document.querySelector(${javascriptLiteral(selector)});el.value=${javascriptLiteral(value)};el.dispatchEvent(new Event('change',{bubbles:true}));})()`);
          const selectionWarning = '[...document.querySelectorAll("button")].find(button=>["Use tool defaults","Use default effort"].includes(button.textContent))?.closest(".new-session-draft-recovery")';
          const resetButton = selectionWarning + '?.querySelector("button")';
          await waitFor('[...document.querySelector("#nsd-harness").options].some(option=>option.value==="codex")');
          assert.equal(await evaluate('document.querySelector("output#nsd-tool-status")?.textContent'), '', 'automatic detection stays quiet');
          await choose('#nsd-harness','codex');
          await waitFor('[...document.querySelector("#nsd-model").options].some(option=>option.value==="fixture-model")');
          await choose('#nsd-model','fixture-model');
          await waitFor('document.querySelector("#nsd-effort")');
          await choose('#nsd-effort','high');
          await setPrompt(prompt);
          assert.equal(await evaluate('document.querySelector(".new-session-tool-setup")'), null, 'an available coding tool hides setup');
          const usageButton = '.new-session-tool-usage button';
          await waitFor('document.querySelector(' + javascriptLiteral(usageButton) + ')');
          await evaluate('fixture.getUsageSettings = window.orkworks.getSettings; window.orkworks.getSettings = () => new Promise(resolve => { fixture.releaseUsageSettings = () => resolve(fixture.getUsageSettings()); });');
          await evaluate('document.querySelector(' + javascriptLiteral(usageButton) + ').focus()');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Space'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Space'});
          await waitFor('typeof fixture.releaseUsageSettings === "function"');
          await evaluate('document.querySelector("#nsd-prompt").focus()');
          assert.equal(await evaluate('document.activeElement.id'), 'nsd-prompt');
          await evaluate('fixture.holdNextProviderLookup=true;window.orkworks.getSettings = fixture.getUsageSettings; fixture.releaseUsageSettings()');
          await waitFor('typeof fixture.finishOldLookup==="function"');
          await waitFor('document.activeElement.matches(".settings-tool-usage button")');
          assert.equal(await evaluate('document.querySelector(".settings-nav-button--active").textContent'), 'Coding tools');
          assert.equal(await evaluate('fixture.quotaMethod'), undefined, 'opening Usage leaves Refresh explicit');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Space'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Space'});
          await waitFor('document.querySelector(".settings-tool-usage")?.textContent.includes("75% remaining")');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Escape'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Escape'});
          await waitFor('!document.querySelector(".settings-modal") && document.activeElement.matches(' + javascriptLiteral(usageButton) + ')');
          assert.deepEqual(await evaluate('["#nsd-harness","#nsd-model","#nsd-effort","#nsd-prompt"].map(selector=>document.querySelector(selector).value)'), ['codex','fixture-model','high',prompt]);
          await waitFor('document.querySelector("#nsd-harness").title.includes("capped")');
          await evaluate('fixture.finishOldLookup()');
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))');
          assert.match(await evaluate('document.querySelector("#nsd-harness").title'), /capped/,
            'an earlier Settings response cannot overwrite current composer capacity');
          assert.equal(await evaluate('fixture.posts'), 0, 'checking allowance does not launch a session');
          // Restore ordinary provider labels before measuring the ordinary composer.
          await evaluate('delete fixture.finishOldLookup;document.querySelector(' + javascriptLiteral(usageButton) + ').click()');
          await waitFor('document.activeElement.matches(".settings-tool-usage button")');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Escape'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Escape'});
          await waitFor('!document.querySelector(".settings-modal") && !document.querySelector("#nsd-harness").title.includes("capped")');
          await captureReplay('composer-wide');
          const wideStartVisible = await evaluate('(()=>{const frame=document.querySelector(".new-session-composer").getBoundingClientRect();const button=document.querySelector(".new-session-confirm").getBoundingClientRect();return button.top>=Math.max(0,frame.top)-1&&button.bottom<=Math.min(frame.bottom,innerHeight)+1})()');
          await win.setContentSize(1000,570);
          win.webContents.setZoomFactor(2);
          await waitFor('innerWidth===500 && innerHeight===285');
          await evaluate('document.querySelector(".new-session-composer").scrollTop=0');
          await captureReplay('composer-compact');
          await evaluate('document.querySelector("#nsd-prompt").focus();document.querySelector("#nsd-prompt").scrollIntoView({block:"nearest"})');
          await captureReplay('composer-compact-prompt');
          const composerLayout = await evaluate(`(() => {
            const composer = document.querySelector(".new-session-composer");
            const title = document.querySelector("#new-session-title");
            const intro = document.querySelector(".new-session-introduction");
            const location = document.querySelector(".new-session-location-context");
            const workspace = document.querySelector(".new-session-workspace-context");
            const textarea = document.querySelector("#nsd-prompt");
            const start = document.querySelector(".new-session-confirm");
            const frame = composer.getBoundingClientRect();
            const prompt = textarea.getBoundingClientRect();
            const visiblePrompt = Math.min(prompt.bottom, frame.bottom, innerHeight) - Math.max(prompt.top, frame.top, 0);
            start.scrollIntoView({block:"nearest"});
            const button = start.getBoundingClientRect();
            return {
              promptPrimary: parseFloat(getComputedStyle(title).fontSize)>parseFloat(getComputedStyle(intro).fontSize),
              separateLocation: location && getComputedStyle(location).display==="block",
              workspace: workspace?.textContent,
              noHorizontalOverflow: composer.scrollWidth <= composer.clientWidth + 1,
              visiblePrompt: visiblePrompt >= Math.min(90, prompt.height),
              startReachable: button.left >= frame.left && button.right <= frame.right + 1 && button.top >= Math.max(frame.top,0) - 1 && button.bottom <= Math.min(frame.bottom,innerHeight) + 1,
            };
          })()`);
          await captureReplay("composer-compact-start");
          assert.deepEqual(composerLayout, {
            promptPrimary:true, separateLocation:true, workspace:"Workspace: /tmp/test",
            noHorizontalOverflow:true, visiblePrompt:true, startReachable:true,
          });
          assert.equal(wideStartVisible,true,'Start is visible at the ordinary desktop size without scrolling');
          assert.equal(await evaluate('fixture.posts'),0, 'resizing and viewing choices do not start a session');
          win.webContents.setZoomFactor(1);
          await win.setContentSize(1280,700);
          await waitFor('innerWidth===1280 && document.querySelector("#nsd-prompt")');
          await evaluate('fixture.failCreation=true;fixture.creationStatus=409;document.querySelector(".new-session-confirm").click()');
          await waitFor('fixture.posts===1&&!document.querySelector(".new-session-confirm").disabled');
          assert.equal(await evaluate('fixture.creationRequest.reasoningEffort'),'high');
          await evaluate('fixture.modelAvailable=false;fixture.deferModels=true;fixture.modelResolvers=[]');
          await switchWorkspace('/tmp/other');
          await switchWorkspace('/tmp/test');
          await waitFor('document.querySelector("[data-draft-recover]")');
          await evaluate('document.querySelector("[data-draft-recover]").click()');
          await waitFor(`document.querySelector('#nsd-prompt').value===${javascriptLiteral(prompt)}`);
          await waitFor('document.querySelector("#nsd-model-status").textContent.includes("Checking available models")');
          assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'),true);
          assert.equal(await evaluate('fixture.posts'),1,'unavailable model or effort does not silently launch');
          assert.equal(await evaluate('!!(' + resetButton + ')'),false,'pending lookup must not offer a reset');
          assert.equal(await evaluate('[...document.querySelectorAll("output, [role=status]")].some(status=>status.textContent.includes("The recovered model")||status.textContent.includes("The recovered reasoning effort"))'),false);
          await evaluate('fixture.deferModels=false;fixture.modelResolvers.splice(0).forEach(resolve=>resolve())');
          await waitFor(selectionWarning);
          assert.match(await evaluate(selectionWarning + '.textContent'), /The recovered model “fixture-model” is unavailable/);
          assert.match(await evaluate(selectionWarning + '.textContent'), /Saved reasoning effort: high/);
          assert.equal(await evaluate(resetButton + '.textContent'),'Use tool defaults');
          await evaluate(resetButton + '.focus();' + resetButton + '.click()');
          await waitFor('!document.querySelector(".new-session-confirm").disabled');
          assert.equal(await evaluate('document.querySelector("#nsd-model").value'),'');
          assert.equal(await evaluate('document.activeElement.id'),'nsd-prompt');
          assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'),prompt);
          assert.equal(await evaluate('fixture.posts'),1,'choosing tool defaults does not start a session');
          // The same retained draft can be rechecked against a model with different supported efforts.
          await evaluate('fixture.modelAvailable=true;fixture.effortAvailable=false');
          await switchWorkspace('/tmp/other');
          await switchWorkspace('/tmp/test');
          await waitFor('document.querySelector("[data-draft-recover]")');
          await evaluate('document.querySelector("[data-draft-recover]").click()');
          await waitFor(selectionWarning);
          assert.match(await evaluate(selectionWarning + '.textContent'), /The recovered reasoning effort “high” is unavailable for “fixture-model”/);
          assert.equal(await evaluate('document.querySelector("#nsd-model").value'),'fixture-model');
          assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'),true);
          assert.equal(await evaluate('fixture.posts'),1);
          assert.equal(await evaluate(resetButton + '.textContent'),'Use default effort');
          await evaluate(resetButton + '.focus();' + resetButton + '.click()');
          await waitFor('!document.querySelector(".new-session-confirm").disabled');
          assert.equal(await evaluate('document.activeElement.id'),'nsd-prompt');
          assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'),prompt);
          assert.equal(await evaluate('document.querySelector("#nsd-model").value'),'fixture-model');
          assert.equal(await evaluate('document.querySelector("#nsd-effort").value'),'');
          assert.equal(await evaluate('fixture.posts'),1,'choosing default effort does not start a session');
          await evaluate('document.querySelector(".new-session-confirm").click()');
          await waitFor('fixture.posts===2&&!document.querySelector(".new-session-confirm").disabled');
          assert.equal(await evaluate('fixture.creationRequest.harnessId'),'codex');
          assert.equal(await evaluate('fixture.creationRequest.model'),'fixture-model');
          assert.equal(await evaluate('fixture.creationRequest.reasoningEffort??null'),null);
          await evaluate('fixture.toolDetected=false');
          await switchWorkspace('/tmp/other');
          await switchWorkspace('/tmp/test');
          await waitFor('document.querySelector("[data-draft-recover]")');
          await evaluate('document.querySelector("[data-draft-recover]").click()');
          await waitFor('document.querySelector("#nsd-harness").value==="codex" && document.querySelector("#nsd-harness").selectedOptions[0].textContent.includes("unavailable")');
          assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'),true);
          assert.equal(await evaluate('document.querySelector("#nsd-harness").disabled'),false,'an unavailable recovered tool can be replaced with the available alternative');
          assert.equal(await evaluate('!!document.querySelector("#nsd-harness + svg")'),true);
          assert.equal(await evaluate('fixture.posts'),2);
          await choose('#nsd-harness','generic-shell');
          await waitFor('!document.querySelector(".new-session-confirm").disabled');
          await evaluate('fixture.failCreation=false;document.querySelector(".new-session-confirm").click()');
          await waitFor('fixture.posts===3');
          assert.equal(await evaluate('fixture.creationRequest.harnessId'),'generic-shell');
          assert.equal(await evaluate('fixture.creationRequest.initialPrompt'),prompt.trim());
          await waitFor('document.querySelector("[data-shell-region=terminal]")');
          assert.deepEqual(await evaluate('fixture.errors'), []);
          return;
        }
        await setPrompt(prompt);
        if (scenario === 'app-creation-draft-late') {
          await evaluate('fixture.deferCreation=true;document.querySelector(".new-session-confirm").click()');
          await waitFor('fixture.posts===1&&typeof fixture.releaseCreation==="function"');
        } else {
          await evaluate('fixture.failCreation=true;fixture.creationStatus=409;document.querySelector(".new-session-confirm").click()');
          await waitFor('fixture.posts===1&&!document.querySelector(".new-session-confirm").disabled');
          assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), prompt);
        }
        await switchWorkspace('/tmp/other');
        assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), '');
        assert.equal(await evaluate('!!document.querySelector("[data-draft-recover]")'), false);
        await setPrompt('Unsent different workspace draft');
        await switchWorkspace('/tmp/test');
        await waitFor('document.querySelector("[data-draft-recover]")');
        assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), '', 'recovery is explicit');
        assert.match(await evaluate('document.querySelector("[data-draft-recovery]").textContent'), scenario === 'app-creation-draft-late' ? /Start outcome unconfirmed/ : /Workspace unavailable/);
        assert.match(await evaluate('document.querySelector("[data-draft-recovery]").textContent'), /\/tmp\/test/);
        if (scenario === 'app-creation-draft-recovery') {
          await setPrompt('Different text');
          await evaluate('document.querySelector("[data-draft-recover]").focus();document.querySelector("[data-draft-recover]").click()');
          await waitFor('document.querySelector("[data-draft-replace]")');
          assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), 'Different text');
          assert.equal(await evaluate('document.activeElement.matches("button") && document.activeElement.textContent === "Keep current draft"'), true);
          await evaluate('document.activeElement.click()');
          await waitFor('document.querySelector("[data-draft-recover]")');
          assert.equal(await evaluate('document.activeElement.matches("[data-draft-recover]")'), true);
          assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), 'Different text');
          assert.equal(await evaluate('fixture.posts'), 1);
          await evaluate('document.activeElement.click()');
          await waitFor('document.querySelector("[data-draft-replace]")');
          await evaluate('document.querySelector("[data-draft-replace]").click()');
          assert.equal(await evaluate('document.activeElement.id'), 'nsd-prompt');
        } else {
          await evaluate('document.querySelector("[data-draft-recover]").click()');
        }
        await waitFor(`document.querySelector('#nsd-prompt').value===${javascriptLiteral(prompt)}`);
        assert.equal(await evaluate('fixture.posts'), 1, 'restoration never launches');
        assert.equal(await evaluate('Object.values(localStorage).some(value=>value.includes("My interrupted task"))'), false);
        if (scenario === 'app-creation-draft-late') {
          await waitFor('document.querySelector("[data-draft-acknowledge]")');
          assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'), true);
          await evaluate('document.querySelector("[data-draft-acknowledge]").click()');
          await waitFor('!document.querySelector(".new-session-confirm").disabled');
          await setPrompt('Edited recovered text');
          await evaluate('fixture.deferCreation=false;fixture.releaseCreation()');
          await waitFor('document.querySelector("[data-draft-outcome]")?.textContent.includes("accepted")');
          assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), 'Edited recovered text');
          assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'), true, 'late acceptance requires a fresh acknowledgment');
          assert.equal(await evaluate('fixture.posts'), 1);
          await evaluate('document.querySelector("[data-draft-acknowledge]").click()');
          await waitFor('!document.querySelector(".new-session-confirm").disabled');
        } else {
          await switchWorkspace('/tmp/other');
          assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), '');
          assert.equal(await evaluate('!!document.querySelector("[data-draft-recover]")'), false, 'unsent draft in other workspace was discarded');
          await switchWorkspace('/tmp/test');
          await waitFor('document.querySelector("[data-draft-recover]")');
          await evaluate('document.querySelector("[data-draft-recover]").click()');
          await waitFor(`document.querySelector('#nsd-prompt').value===${javascriptLiteral(prompt)}`);
          await evaluate('fixture.failCreation=false');
        }
        await evaluate('document.querySelector(".new-session-confirm").click()');
        await waitFor('fixture.posts===2');
        assert.equal(await evaluate('fixture.creationRequest.initialPrompt'), scenario === 'app-creation-draft-late' ? 'Edited recovered text' : prompt.trim());
        await waitFor('document.querySelector("[data-shell-region=terminal]")');
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-tool-setup') {
        const setup = 'document.querySelector(".new-session-tool-setup")';
        const listPending = '!!fixture.releaseList && document.querySelector("#nsd-prompt")';
        await waitFor(listPending);
        assert.equal(await evaluate(setup), null, 'waiting for the tool list is not a negative result');
        await evaluate('fixture.releaseList(false)');
        await waitFor(setup + '?.innerText.includes("Could not load")');
        assert.equal(await evaluate(setup + '.querySelector("a")'), null, 'a failed list request does not suggest installation');
        const retry = '[...document.querySelectorAll(".new-session-tool-setup button")].find(button=>button.textContent==="Retry detection")';
        assert.ok(await evaluate('!!(' + retry + ')'), 'a failed tool list can be retried in place');
        await evaluate('fixture.releaseList=null;(' + retry + ').click()');
        await waitFor(listPending);
        assert.equal(await evaluate('!!(' + retry + ')'), false, 'only one list retry at a time');
        await evaluate('fixture.releaseList(false)');
        await waitFor(setup + '?.innerText.includes("Could not load")');
        await evaluate('fixture.releaseList=null;(' + retry + ').click()');
        await waitFor(listPending);
        await evaluate('fixture.releaseList(true)');
        await waitFor('!!fixture.releaseDetection && document.querySelector("#nsd-prompt")');
        assert.equal(await evaluate(setup), null, 'checking is not a negative result');
        await evaluate('fixture.toolDetected=false;fixture.deferDetection=false;fixture.releaseDetection()');
        await waitFor(setup);
        assert.match(await evaluate(setup + '.innerText'), /no enabled coding tool was detected/i);
        assert.equal(await evaluate(setup + '.querySelector("a").href'), 'https://rambolarsen.github.io/orkworks/docs/user/coding-tools.html#before-your-first-session');
        assert.ok(await evaluate('!!document.querySelector(".new-session-tool-usage button")'), 'usage stays accessible');
        await captureReplay('tool-setup');
        await evaluate(`(() => {
          const prompt = document.querySelector('#nsd-prompt');
          Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(prompt,'Keep my draft');
          prompt.dispatchEvent(new Event('input',{bubbles:true}));
          fixture.deferDetection=true;
          fixture.releaseDetection=null;
        })()`);
        await evaluate('(' + retry + ').focus()');
        win.webContents.sendInputEvent({type:'keyDown',keyCode:'Space'});
        win.webContents.sendInputEvent({type:'keyUp',keyCode:'Space'});
        await waitFor('!!fixture.releaseDetection');
        assert.equal(await evaluate('!!(' + retry + ')'), false, 'only one detection retry at a time');
        assert.ok(await evaluate('document.querySelector(".new-session-header").innerText.includes("Checking coding tools")'));
        assert.equal(await evaluate('document.querySelector("#nsd-harness").value'), 'generic-shell');
        await evaluate('fixture.toolDetected=true;fixture.deferDetection=false;fixture.releaseDetection()');
        await waitFor('[...document.querySelector("#nsd-harness").options].some(option=>option.value==="codex"&&!option.disabled)');
        assert.equal(await evaluate(setup), null);
        const status = 'document.querySelector("output#nsd-tool-status")?.textContent';
        await waitFor(status + '==="Codex is now available."');
        assert.equal(await evaluate('document.querySelector("#nsd-harness").value'), 'generic-shell');
        await captureReplay('tool-available');
        assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), 'Keep my draft');
        assert.equal(await evaluate('document.activeElement.id'), 'nsd-prompt');
        assert.equal(await evaluate('fixture.posts'), 0);
        const toolButtons = 'document.querySelectorAll("#nsd-tool-status button")';
        assert.equal(await evaluate(toolButtons + '.length'), 1);
        await evaluate(toolButtons + '[0].click()');
        await waitFor(status + '===""');
        assert.equal(await evaluate('document.querySelector("#nsd-harness").value'), 'codex');
        assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), 'Keep my draft');
        assert.equal(await evaluate('document.activeElement.id'), 'nsd-prompt');
        assert.equal(await evaluate('fixture.posts'), 0);
        async function retryInWorkspace(path) {
          await evaluate('fixture.lifecycle({state:"opening"})');
          await waitFor('!document.querySelector("#nsd-prompt")');
          await evaluate('window.orkworks.getHarnessIntegrationStatus=async()=>({ok:false,error:"offline"});fixture.lifecycle({state:"ready",workspace:{path:"' + path + '",workspaceIdentity:"' + path + '",lastActiveSessionId:null,activeHarnessIds:["codex","copilot","generic-shell"]},historyDiagnostic:null})');
          await waitFor(setup + '?.innerText.includes("Could not check")');
          assert.equal(await evaluate(status), '', 'the previous workspace confirmation is cleared');
          assert.equal(await evaluate(setup + '.querySelector("a")'), null);
          await evaluate('window.orkworks.getHarnessIntegrationStatus=async()=>({ok:true,status:{toolDetected:false}});(' + retry + ').click()');
          await waitFor(setup + '?.innerText.includes("No enabled coding tool")');
          assert.equal(await evaluate(status), '', 'an unsuccessful retry must not confirm availability');
          await evaluate('window.orkworks.getHarnessIntegrationStatus=async()=>({ok:true,status:{toolDetected:true}});(' + retry + ').click()');
          await waitFor(status + '?.includes("now available")');
          assert.equal(await evaluate(status), 'Codex and GitHub Copilot are now available.');
          assert.equal(await evaluate('document.querySelector("#nsd-harness").value'), 'generic-shell');
        }
        await retryInWorkspace('/tmp/menu');
        await evaluate('const picker=document.querySelector("#nsd-harness");picker.value="codex";picker.dispatchEvent(new Event("change",{bubbles:true}))');
        await waitFor(status + '===""');
        await retryInWorkspace('/tmp/before-switch');
        await retryInWorkspace('/tmp/other');
        await win.setContentSize(450, 580);
        await waitFor('innerWidth === 450');
        await captureReplay('tools-available');
        assert.ok(await evaluate('document.querySelector("#nsd-tool-status").scrollWidth <= document.querySelector("#nsd-tool-status").clientWidth'));
        assert.deepEqual(await evaluate('[...' + toolButtons + '].map(button=>button.textContent)'), ['Codex', 'GitHub Copilot']);
        await evaluate(toolButtons + '[1].focus()');
        win.webContents.sendInputEvent({type:'keyDown',keyCode:'Space'});
        win.webContents.sendInputEvent({type:'keyUp',keyCode:'Space'});
        await waitFor(status + '===""');
        assert.equal(await evaluate('document.querySelector("#nsd-harness").value'), 'copilot');
        assert.equal(await evaluate('document.activeElement.id'), 'nsd-prompt');
        assert.equal(await evaluate('fixture.posts'), 0);
        assert.deepEqual(await evaluate('fixture.errors'), []);
        return;
      } else if (scenario === 'app-new-session') {
        await waitFor('document.querySelector("[data-shell-region=new-session] textarea")');
        await waitFor('document.querySelector("#nsd-harness")?.options.length===1');
        assert.equal(await evaluate('document.querySelector("#nsd-harness").disabled'),true);
        assert.equal(await evaluate('!!document.querySelector("#nsd-harness + svg")'),false);
        assert.equal(await evaluate('fixture.posts'),0,'empty workspace never launches automatically');
        assert.equal(await evaluate('!!document.querySelector("[role=dialog]")'),false);
        await evaluate(`(()=>{const prompt=document.querySelector('#nsd-prompt');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(prompt,'My initial task');prompt.dispatchEvent(new Event('input',{bubbles:true}));})()`);
        const setupButton = 'document.querySelector(".new-session-tool-setup button")';
        await waitFor(setupButton);
        assert.match(await evaluate('document.querySelector(".new-session-tool-setup").innerText'), /no coding tools are enabled/i);
        assert.doesNotMatch(await evaluate('document.querySelector(".new-session-tool-setup").innerText'), /Retry detection/);
        await evaluate(setupButton + '.focus();document.activeElement.click()');
        await waitFor('document.querySelector(".settings-nav-button--active")?.textContent==="Coding tools"');
        win.webContents.sendInputEvent({type:'keyDown',keyCode:'Escape'});
        win.webContents.sendInputEvent({type:'keyUp',keyCode:'Escape'});
        await waitFor('!document.querySelector(".settings-modal") && document.activeElement===' + setupButton);
        assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), 'My initial task');
        await evaluate('document.querySelector("#nsd-prompt").focus();fixture.menu({action:"getting-started"})');
        await waitFor('document.querySelector("dialog:modal")?.innerText.includes("Getting Started")');
        win.webContents.sendInputEvent({type:'keyDown',keyCode:'Escape'});
        win.webContents.sendInputEvent({type:'keyUp',keyCode:'Escape'});
        await waitFor('!document.querySelector("dialog:modal") && document.activeElement.id === "nsd-prompt"');
        assert.equal(await evaluate('document.activeElement.value'), 'My initial task');
        assert.equal(await evaluate('fixture.posts'), 0);
        await evaluate(`(() => {
          for (const method of ['setItem', 'removeItem']) {
            const original = Storage.prototype[method];
            Storage.prototype[method] = function (key, ...args) {
              if (key.startsWith('orkworks-new-session-')) {
                fixture.preferenceWriteFailed = true;
                throw new DOMException('Fixture storage write refused', 'SecurityError');
              }
              return original.call(this, key, ...args);
            };
          }
          fixture.failCreation = true;
          document.querySelector('.new-session-confirm').click();
        })()`);
        await waitFor('fixture.preferenceWriteFailed&&!document.querySelector(".new-session-confirm").disabled');
        assert.equal(await evaluate('fixture.posts'),1,'failed preference persistence still submits creation');
        assert.equal(await evaluate('fixture.creationRequest.initialPrompt'),'My initial task');
        assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'),'My initial task','failed creation retains the prompt');
        assert.equal(await evaluate('document.querySelector(".new-session-composer [role=alert]")?.textContent'), "Couldn't start a new session.");
        await evaluate('fixture.creationStatus=409;document.querySelector(".new-session-confirm").click()');
        await waitFor('fixture.posts===2&&!document.querySelector(".new-session-confirm").disabled');
        assert.equal(await evaluate('document.querySelector(".new-session-composer [role=alert]")?.textContent'), "Couldn't start a new session. Check that the intended workspace is open and try again.");
        assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), 'My initial task', 'workspace conflict retains the current draft');
        assert.equal(await evaluate('fixture.creationRequest.initialPrompt'), 'My initial task');
        assert.equal(await evaluate('document.querySelectorAll("[data-session-id]").length'), 0, 'rejection creates no session row');
        await evaluate('fixture.lifecycle({state:"ready",workspace:{path:"/tmp/other",workspaceIdentity:"/tmp/other",lastActiveSessionId:null,activeHarnessIds:["generic-shell"]},historyDiagnostic:null})');
        await waitFor('document.querySelector("#nsd-prompt").value===""');
        await evaluate('document.querySelector(".new-session-cancel").click()');
        await waitFor('!document.querySelector("[data-shell-region=new-session]")');
        await evaluate('fixture.menu({action:"new-session"})');
        await waitFor('document.querySelector("#nsd-prompt")');
        await evaluate('fixture.failCreation=false;document.querySelector(".new-session-confirm").click()');
        await waitFor('document.querySelector("[data-shell-region=terminal]")');
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        assert.equal(await evaluate('fixture.posts'),3);
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario.startsWith('preferences-')) {
        if (scenario === 'preferences-migration') {
          await waitFor('document.querySelector(".shell-preferences-notice [type=button]")');
          assert.match(await evaluate('document.querySelector("[role=status]").textContent'),/saved panel arrangement is retained/);
          assert.equal(await evaluate('fixture.preferenceWrites'),0,'hydration never saves');
          await evaluate('document.querySelector(".shell-preferences-notice button").click()');
          await waitFor('fixture.preferenceWrites===1');
          await evaluate('fixture.remountPreferences()');
          await waitFor('fixture.preferenceReads>=2');
          await evaluate('new Promise(resolve=>setTimeout(resolve,50))');
          assert.equal(await evaluate('!!document.querySelector(".shell-preferences-notice")'),false,'acknowledged migration does not repeat');
        } else {
          await waitFor('document.querySelector("[role=alert]")');
          await evaluate('document.querySelector(".shell-preferences-notice button").click()');
          await waitFor('fixture.rebuildCalls===1');
          assert.deepEqual(await evaluate('fixture.noticeCommands'),['reset-layout'],'recovery notice requests the shared shell command');
          assert.equal(await evaluate('!!document.querySelector("[role=alert]")'),true,'cancel keeps recovery available');
          await evaluate('fixture.cancelRebuild=false;document.querySelector(".shell-preferences-notice button").click()');
          await waitFor('fixture.rebuildCalls===2&&!document.querySelector("[role=alert]")');
          assert.equal(await evaluate('fixture.resetCalls'),0,'invalid records use the confirmed rebuild API');
        }
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      } else if (scenario !== 'baseline') {
        await waitFor('fixture.runtime()?.terminal.element?.isConnected');
        if (scenario === 'inspector-dismissal') {
          const nativeClick = async selector => {
            const point = await evaluate('(()=>{const r=document.querySelector('+javascriptLiteral(selector)+').getBoundingClientRect();return {x:Math.round(r.left+r.width/2),y:Math.round(r.top+r.height/2)}})()');
            win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...point});
            win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...point});
            await evaluate('new Promise(resolve=>requestAnimationFrame(resolve))');
          };
          for (const command of ['actions']) {
            await click(command);
            await waitFor('document.querySelector("[data-shell-region=inspector]")');
            await nativeClick('[data-shell-region=inspector] h2');
            assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),true,command+' content keeps the inspector open');
            await nativeClick('.shell-inspector-host [role=separator]');
            assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),true,command+' resize handle keeps the inspector open');
            await nativeClick('[data-shell-terminal-focus]');
            assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),false,'outside click hides unpinned '+command);
            assert.equal(await evaluate('document.activeElement.hasAttribute("data-shell-terminal-focus")'),true,'outside click retains its focus target');
            await click(command);
            await waitFor('document.querySelector("[data-shell-pin]")');
            await evaluate('document.querySelector("[data-shell-pin]").click()');
            await waitFor('document.querySelector("[data-shell-pin]").getAttribute("aria-pressed")==="true"');
            await nativeClick('[data-shell-terminal-focus]');
            assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),true,'outside click preserves pinned '+command);
            await evaluate('document.querySelector("[data-shell-pin]").click()');
            await waitFor('document.querySelector("[data-shell-pin]").getAttribute("aria-pressed")==="false"');
            await evaluate('(()=>{const button=document.querySelector('+javascriptLiteral('[data-shell-command='+command+']')+');button.dispatchEvent(new PointerEvent("pointerdown",{bubbles:true}));button.click()})()');
            await waitFor('!document.querySelector("[data-shell-region=inspector]")');
            await win.setContentSize(1000,700);
            await waitFor('document.querySelector(".shell-layout").dataset.mode==="medium"');
            await click(command);
            await waitFor('document.querySelector("[data-shell-region=utility]")');
            await nativeClick('[data-shell-terminal-focus]');
            assert.equal(await evaluate('!!document.querySelector("[data-shell-region=utility]")'),true,'outside click preserves responsive '+command+' page');
            await evaluate('document.querySelector("[data-shell-return]").click()');
            await waitFor('document.querySelector("[data-shell-region=terminal]")');
            await win.setContentSize(1280,700);
            await waitFor('document.querySelector(".shell-layout").dataset.mode==="wide"');
          }
          assert.equal(await evaluate('fixture.selections'),0);
          assert.equal(await evaluate('fixture.input.length'),0);
        } else if (scenario === 'inspector-toolbar-focus') {
          const tab = async (command, shift = false) => {
            const modifiers = shift ? ['shift'] : [];
            win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab',modifiers});
            win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab',modifiers});
            await waitFor('document.activeElement.dataset.shellCommand==='+javascriptLiteral(command));
            await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
            const focus = await evaluate(`(() => {
              const target = document.activeElement;
              const r = target.getBoundingClientRect();
              const hit = document.elementFromPoint(r.left+r.width/2, r.top+r.height/2);
              return {command:target.dataset.shellCommand, visible:target.contains(hit), hit:hit?.tagName};
            })()`);
            assert.ok(focus.command===command && focus.visible, command+' must be visible when keyboard focus reaches it: '+JSON.stringify(focus));
          };
          await evaluate('fixture.setSessionState({branch:"feature"})');
          await waitFor('document.querySelector("[data-shell-command=changes]:enabled")');
          await click('details');
          await waitFor('document.querySelector(".shell-inspector-host--overlay")');
          await evaluate('document.querySelector("[data-shell-command=changes]").focus()');
          assert.equal(await evaluate('!!document.querySelector(".shell-inspector-host--overlay")'),true,'the overlay stays open while focus is clear of it');
          await tab('actions');
          await waitFor('!document.querySelector(".shell-inspector-host--overlay")');

          await evaluate('fixture.setEmpty(true)');
          await waitFor('!document.querySelector("[data-shell-command=changes]") && !document.querySelector(".xterm-helper-textarea")');
          await click('details');
          await waitFor('document.querySelector(".shell-inspector-host--overlay")');
          await evaluate('document.querySelector(".shell-inspector-host [role=separator]").focus()');
          await tab('details', true);
          await waitFor('!document.querySelector(".shell-inspector-host--overlay")');

          await click('details');
          await waitFor('document.querySelector("[data-shell-pin]")');
          await evaluate('document.querySelector("[data-shell-pin]").click()');
          await waitFor('document.querySelector("[data-shell-pin][aria-pressed=true]")');
          await evaluate('document.querySelector(".shell-inspector-host [role=separator]").focus()');
          await tab('details', true);
          assert.equal(await evaluate('!!document.querySelector("[data-shell-pin][aria-pressed=true]")'),true,'pinned Details stays open');

          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact" && document.querySelector("[data-shell-region=utility]")');
          await evaluate('document.querySelector(".shell-toolbar [data-shell-command=details]").focus()');
          await tab('next-action', true);
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=utility]")'),true,'the compact Details page stays open');
          assert.deepEqual(await evaluate('fixture.input'),[],'toolbar navigation sends no terminal input');
        } else if (scenario === 'inspector-overlay') {
          const mainWidth = await evaluate('document.querySelector(".shell-main").getBoundingClientRect().width');
          await click('details');
          await waitFor('document.querySelector("[data-shell-region=inspector]")');
          assert.equal(await evaluate('document.querySelector(".shell-main").getBoundingClientRect().width'), mainWidth, 'overlay must not shrink central view');
          assert.equal(await evaluate('document.querySelector("[data-shell-region=inspector]").getBoundingClientRect().right'), await evaluate('document.querySelector(".shell-main").getBoundingClientRect().right'));
          assert.match(await evaluate('getComputedStyle(document.querySelector("[data-shell-region=inspector]")).backgroundColor'), /0\.96/);
          const assertCornerControls = async () => {
            const geometry = await evaluate(`(()=>{
              const pane=document.querySelector('[data-shell-region=inspector]');
              const header=pane.querySelector('header');
              const rect=element=>{const r=element.getBoundingClientRect();return {top:r.top,right:r.right,bottom:r.bottom}};
              return {header:rect(header),pin:rect(header.querySelector('[data-shell-pin]')),close:rect(header.querySelector('[data-shell-return]'))};
            })()`);
            assert.ok(Math.abs(geometry.pin.top - geometry.close.top) <= 1, 'pin and close share the top row');
            assert.ok(geometry.close.top - geometry.header.top <= 12, 'controls stay at the top of the header');
            assert.ok(geometry.header.right - geometry.close.right <= 16, 'close stays at the right edge');
            assert.ok(geometry.pin.right < geometry.close.right, 'pin precedes close');
          };
          await assertCornerControls();
          await evaluate('fixture.command("actions",true)');
          await waitFor('document.querySelector("[data-shell-region=inspector] h2").textContent==="Actions"');
          await evaluate('document.querySelector(".shell-utility-scope").textContent="Workspace: /Users/developer/workspace/a-project-with-a-long-directory-name"');
          await assertCornerControls();
          await evaluate('fixture.command("details",true)');
          await waitFor('document.querySelector("[data-shell-region=inspector] h2").textContent==="Details"');
          // Overflowing detail content scrolls below the stationary controls.
          await evaluate(`(()=>{const pane=document.querySelector('[data-shell-region=inspector]');const content=document.createElement('div');content.className='panel-content';content.style.overflowY='auto';content.innerHTML='<div style="height:2000px">Long details</div>';pane.append(content);content.scrollTop=300})()`);
          assert.equal(await evaluate('document.querySelector("[data-shell-region=inspector] > .panel-content").scrollTop'),300);
          await assertCornerControls();
          await evaluate('document.querySelector("[data-shell-region=inspector] > .panel-content").remove()');
          const outsideClick = async () => {
            const point = await evaluate('(()=>{const r=document.querySelector("[data-shell-terminal-focus]").getBoundingClientRect();return {x:Math.round(r.left+10),y:Math.round(r.top+10)}})()');
            win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...point});
            win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...point});
            await evaluate('new Promise(resolve=>requestAnimationFrame(resolve))');
          };
          const separatorPoint = await evaluate('(()=>{const r=document.querySelector(".shell-inspector-host [role=separator]").getBoundingClientRect();return {x:Math.round(r.left+r.width/2),y:Math.round(r.top+40)}})()');
          win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...separatorPoint});
          win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...separatorPoint});
          await evaluate('new Promise(resolve=>requestAnimationFrame(resolve))');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),true,'resize handle preserves unpinned Details');
          await outsideClick();
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),false,'outside click hides unpinned Details');
          assert.notEqual(await evaluate('document.activeElement.dataset.shellCommand'),'details','outside click does not restore invoker focus');
          const togglePoint = await evaluate('(()=>{const r=document.querySelector("[data-shell-command=details]").getBoundingClientRect();return {x:Math.round(r.left+r.width/2),y:Math.round(r.top+r.height/2)}})()');
          win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...togglePoint});
          win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...togglePoint});
          await evaluate('new Promise(resolve=>requestAnimationFrame(resolve))');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),true,'Details toggle opens normally after outside dismissal');
          // The overlay can cover the toolbar toggle; exercise its event sequence directly.
          await evaluate('(()=>{const button=document.querySelector("[data-shell-command=details]");button.dispatchEvent(new PointerEvent("pointerdown",{bubbles:true}));button.click()})()');
          await waitFor('!document.querySelector("[data-shell-region=inspector]")');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),false,'Details toggle closes without reopening');
          await click('details');
          await waitFor('document.querySelector("[data-shell-region=inspector]")');
          // A real click on non-interactive inspector content must keep Escape in its region.
          const panelPoint = await evaluate('(()=>{const r=document.querySelector("[data-shell-region=inspector]").getBoundingClientRect();return {x:Math.round(r.left+40),y:Math.round(r.bottom-40)}})()');
          win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...panelPoint});
          win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...panelPoint});
          await evaluate('new Promise(resolve=>requestAnimationFrame(resolve))');
          assert.equal(await evaluate('!!document.activeElement.closest("[data-shell-region=inspector]")'),true,'clicking inspector content retains focus in the inspector');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Escape'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Escape'});
          await waitFor('!document.querySelector("[data-shell-region=inspector]")');
          assert.equal(await evaluate('document.activeElement.dataset.shellCommand'),'details');
          await click('details');
          await waitFor('document.querySelector("[data-shell-region=inspector]")');
          await evaluate('document.querySelector("[data-shell-region=inspector] h2").focus();document.activeElement.addEventListener("keydown",event=>event.preventDefault(),{once:true});document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true,cancelable:true}))');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),true,'handled Escape belongs to nested control');
          await evaluate('document.querySelector(".shell-inspector-host [role=separator]").dispatchEvent(new KeyboardEvent("keydown",{key:"End",bubbles:true}))');
          await waitFor('document.querySelector(".shell-inspector-host [role=separator]").getAttribute("aria-valuenow")==="420"');
          assert.equal(await evaluate('document.querySelector(".shell-main").getBoundingClientRect().width'),mainWidth,'overlay resizing preserves central width');
          if (process.env.ORKWORKS_CAPTURE_INSPECTOR) {
            const {writeFileSync}=await import('node:fs');
            writeFileSync(process.env.ORKWORKS_CAPTURE_INSPECTOR+'-overlay.png',(await win.webContents.capturePage()).toPNG());
          }
          await evaluate('document.querySelector("[data-shell-command=details]").focus();document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),true,'Escape outside inspector preserves it');
          await evaluate('document.querySelector("[data-shell-pin]").click()');
          await waitFor('document.querySelector("[data-shell-pin]").getAttribute("aria-pressed")==="true"');
          await outsideClick();
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),true,'outside click preserves pinned Details');
          assert.ok(await evaluate('document.querySelector(".shell-main").getBoundingClientRect().width') < mainWidth);
          const pinnedBackground = await evaluate('getComputedStyle(document.querySelector("[data-shell-region=inspector]")).backgroundColor');
          assert.match(pinnedBackground,/^rgb\(/,'pinned inspector is fully opaque');
          assert.notEqual(pinnedBackground,await evaluate('getComputedStyle(document.querySelector("[data-shell-region=sessions]")).backgroundColor'),'pinned inspector remains distinct from the shared canvas');
          await assertCornerControls();
          if (process.env.ORKWORKS_CAPTURE_INSPECTOR) {
            const {writeFileSync}=await import('node:fs');
            writeFileSync(process.env.ORKWORKS_CAPTURE_INSPECTOR+'-pinned.png',(await win.webContents.capturePage()).toPNG());
          }
          await evaluate('document.querySelector("[data-shell-pin]").focus();document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          await waitFor('!document.querySelector("[data-shell-region=inspector]")');
          assert.equal(await evaluate('document.activeElement.dataset.shellCommand'),'details');
          await click('details');
          await waitFor('document.querySelector("[data-shell-pin]")');
          assert.equal(await evaluate('document.querySelector("[data-shell-pin]").getAttribute("aria-pressed")'),'true');
          await evaluate('document.querySelector("[data-shell-pin]").click()');
          await waitFor('document.querySelector("[data-shell-pin]").getAttribute("aria-pressed")==="false"');
          assert.equal(await evaluate('document.querySelector(".shell-main").getBoundingClientRect().width'),mainWidth);
          await evaluate('document.querySelector("[data-shell-page-heading]").focus();document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          await waitFor('!document.querySelector("[data-shell-region=inspector]")');
          assert.equal(await evaluate('document.activeElement.dataset.shellCommand'),'details');
          assert.equal(await evaluate('fixture.input.length'),0);
          await click('recommendations');
          await waitFor('document.querySelector(".recommendations-panel")');
          assert.equal(await evaluate('!!document.querySelector("main .recommendations-panel")'),true,'Recommendations occupies the main pane');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'),false);
          await evaluate('document.querySelector("[data-shell-page-heading]").focus();document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          await waitFor('!document.querySelector("[data-shell-region=inspector]")');
          assert.equal(await evaluate('document.activeElement.dataset.shellCommand'),'recommendations');
          await click('details');
          await waitFor('document.querySelector("[data-shell-pin]")');
          await evaluate('document.querySelector("[data-shell-pin]").click()');
          await waitFor('document.querySelector("[data-shell-pin]").getAttribute("aria-pressed")==="true"');
          await evaluate('document.querySelector(".shell-inspector-host [role=separator]").focus();document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          await waitFor('!document.querySelector("[data-shell-region=inspector]")');
          assert.equal(await evaluate('document.activeElement.dataset.shellCommand'),'details');
        } else if (scenario === 'toolbar-summary') {
          const surface = name => `document.querySelector(".shell-context-surface")?.textContent===${javascriptLiteral(name)}`;
          const resizeTo = async (width, mode) => {
            await win.setContentSize(width, 700);
            await waitFor(`window.innerWidth===${width} && document.querySelector(".shell-layout").dataset.mode===${javascriptLiteral(mode)}`);
          };
          await waitFor('document.querySelector("[data-shell-terminal-focus]")?.textContent==="coding"');
          assert.equal(await evaluate('document.querySelector("[data-shell-terminal-focus]").title'), 'coding', 'the whole selected session title remains available');
          assert.ok(await evaluate(surface('Terminal')), 'initial central surface is explicit');
          assert.ok(await evaluate(`(()=>{
            const title=document.querySelector('.shell-context h1').getBoundingClientRect();
            const scope=document.querySelector('.shell-context-scope').getBoundingClientRect();
            return scope.left>=title.right && scope.top<title.bottom;
          })()`),'title and context share one line');
          const scope = () => evaluate('document.querySelector(".shell-context-scope").textContent.trim()');
          const waitForTool = name => waitFor(`document.querySelector(".shell-context-scope")?.textContent.trim()===${javascriptLiteral('Terminal \u00b7 '+name)}`);
          assert.equal(await scope(), 'Terminal \u00b7 Codex', 'registered tool name replaces the backend id');
          for (const [fields, label] of [
            ['{harness:undefined,harnessId:"generic-shell"}', 'Shell'],
            ['{harness:"custom-tool",harnessId:"custom-tool"}', 'My Coding Tool'],
            ['{harness:undefined,harnessId:"not-registered"}', 'not-registered'],
            ['{harness:undefined,harnessId:undefined}', 'Unknown coding tool'],
          ]) {
            await evaluate(`fixture.setSessionState(${fields})`);
            await waitForTool(label);
          }
          const longName = 'LongCustomToolName'.repeat(16);
          await resizeTo(360, 'compact');
          await evaluate('fixture.setSessionState({harness:"long-custom",harnessId:"long-custom"})');
          await waitForTool(longName);
          const longScope = await evaluate(`(()=>{const el=document.querySelector('.shell-context-scope');return {title:el.title,overflow:getComputedStyle(el).overflowX,wrap:getComputedStyle(el).whiteSpace}})()`);
          assert.deepEqual(longScope, {title:longName,overflow:'hidden',wrap:'nowrap'}, 'long registry names are bounded and fully recoverable');
          await evaluate('fixture.setSessionState({})');
          await waitForTool('Codex');
          await resizeTo(1280, 'wide');
          assert.ok(await evaluate('parseFloat(getComputedStyle(document.querySelector(".shell-session-controls")).borderTopWidth)>0'), 'session commands are visually grouped apart from workspace controls');
          await evaluate('fixture.setSessionState({hasOpenablePlan:true,branch:"feature"})');
          await waitFor('document.querySelector("[data-shell-command=review]:enabled")');
          await click('review');
          await waitFor('document.querySelector("[data-shell-region=review]")');
          assert.ok(await evaluate(surface('Review')));
          const reviewBackground = () => evaluate('getComputedStyle(document.querySelector("[data-shell-command=review]")).backgroundColor');
          const selectedReviewBackground = await reviewBackground();
          assert.notEqual(selectedReviewBackground, 'rgba(0, 0, 0, 0)', 'visible Review is highlighted');
          await resizeTo(640, 'compact');
          await click('actions');
          await waitFor(surface('Actions'));
          assert.equal(await reviewBackground(), 'rgba(0, 0, 0, 0)', 'retained Review is not highlighted behind a compact Actions page');
          await evaluate('document.querySelector("[data-shell-return]").click()');
          await waitFor(surface('Review'));
          assert.equal(await reviewBackground(), selectedReviewBackground, 'return restores the visible Review highlight');
          await click('terminal');
          await waitFor(surface('Terminal'));
          await click('changes');
          await waitFor(surface('Changes'));
          await click('terminal');
          await waitFor(surface('Terminal'));
          await evaluate('fixture.setSessionState({})');
          await resizeTo(640, 'compact');
          const summaryPoint = await evaluate('(()=>{const group=document.querySelector(".shell-actions-controls").getBoundingClientRect();const next=document.querySelector("[data-shell-command=next-action]").getBoundingClientRect();return {x:Math.round(group.right-next.width-12),y:Math.round(group.top+group.height/2)}})()');
          win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...summaryPoint});
          win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...summaryPoint});
          await waitFor('document.querySelector(".actions-overview")');
          assert.ok(await evaluate(surface('Actions')), 'compact utility page is named as the central surface');
          assert.equal(await evaluate('fixture.selections'),0,'opening the summary does not select a session');
          assert.equal(await evaluate('fixture.input.length'),0,'opening the summary never sends terminal input');
          await evaluate('document.querySelector("[data-shell-return]").click()');
          await waitFor('document.activeElement.dataset.shellCommand==="actions"');
          assert.ok(await evaluate(surface('Terminal')));
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab'});
          await waitFor('document.activeElement.dataset.shellCommand==="next-action"');
          assert.equal(await evaluate('document.activeElement.getAttribute("aria-label")||document.activeElement.textContent'),'Show next action');
          for (const [width, mode] of [[1280,'wide'],[640,'compact'],[360,'compact']]) {
            await resizeTo(width, mode);
            await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
            const bounds = await evaluate(`(() => {
              const selectors=['[data-shell-terminal-focus]','[data-shell-command=actions]','[data-actions-counts]','[data-shell-command=next-action]','[data-shell-command=details]'];
              return selectors.map(selector=>{const r=document.querySelector(selector).getBoundingClientRect();return {selector,left:r.left,right:r.right,top:r.top,bottom:r.bottom,width:r.width}});
            })()`);
            for (const rect of bounds) assert.ok(rect.width>0&&rect.left>=0&&rect.right<=width&&rect.top>=0&&rect.bottom<=700,`${rect.selector} reachable at ${width}px: ${JSON.stringify(rect)}`);
            assert.ok(await evaluate('(()=>{const group=document.querySelector(".shell-actions-controls").getBoundingClientRect();const next=document.querySelector("[data-shell-command=next-action]").getBoundingClientRect();return Math.abs(group.right-next.right)<=2})()'),`next action uses the trailing edge at ${width}px`);
            for (const [status,want] of [['loading','loading'],['unavailable','unavailable'],['partial','1 known (partial)'],['ready','1']]) {
              await evaluate(`fixture.setSessionSourceStatus(${javascriptLiteral(status)})`);
              await waitFor(`document.querySelector('[data-actions-source="sessions"] strong')?.textContent===${javascriptLiteral(want)}`);
              assert.ok((await evaluate('document.querySelector("[data-shell-command=actions]").getAttribute("aria-description")')).includes('Session attention: '+want));
              assert.match(await evaluate('document.querySelector("[data-actions-source=recommendations]").textContent'),/Recommendations.*unavailable/);
            }
          }
          await resizeTo(640, 'compact');
          await evaluate('fixture.setSessionState({lifecycle:"dead",status:"ended",memoryState:"resumable",resumeStrategy:"exact",hasOpenablePlan:true,repoRoot:"/tmp/test",branch:"feature",resumeOptions:[{strategy:"exact",available:true,label:"Exact",preferred:true},{strategy:"latest_cwd",available:true,label:"Latest in folder"}]})');
          await waitFor('document.querySelector("[data-shell-resume]")');
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          const endedRows = await evaluate('(()=>{const bounds=selector=>{const r=document.querySelector(selector).getBoundingClientRect();return {top:r.top,bottom:r.bottom}};return {actions:bounds("[data-shell-command=actions]"),details:bounds("[data-shell-command=details]"),resume:bounds("[data-shell-resume]")}})()');
          assert.ok(Math.abs((endedRows.details.top+endedRows.details.bottom)-(endedRows.actions.top+endedRows.actions.bottom))<=2,`Details shares the ended-session Actions row: ${JSON.stringify(endedRows)}`);
          assert.equal(endedRows.resume.bottom,0,'Resume lives in the closed More menu');
          assert.ok(await evaluate('document.querySelector("[data-toolbar-more]")?.checkVisibility()'));
          assert.ok(await evaluate('document.querySelector(".shell-toolbar").offsetHeight<65'),'one row for ended sessions');
          await evaluate('document.querySelector("[data-shell-command=actions]").focus()');
          for (const command of ['next-action','details']) {
            win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab'});
            win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab'});
            await waitFor(`document.activeElement.dataset.shellCommand===${javascriptLiteral(command)}`);
          }
          assert.deepEqual(await evaluate('fixture.resumed'),[],'layout and keyboard navigation never resume a session');
          await evaluate('fixture.setSessionState({})');
          await waitFor('!document.querySelector("[data-shell-resume]")&&fixture.runtime()?.terminal.element?.isConnected');
          win.webContents.debugger.attach('1.3');
          try {
            await win.webContents.debugger.sendCommand('Emulation.setEmulatedMedia',{features:[{name:'prefers-reduced-motion',value:'reduce'}]});
            assert.equal(await evaluate('matchMedia("(prefers-reduced-motion: reduce)").matches'),true);
            await click('next-action');
            await waitFor('document.activeElement.dataset.actionKey==="session:other"');
            await evaluate('document.querySelector("[data-shell-return]").click()');
            await waitFor('document.activeElement.dataset.shellCommand==="next-action"');
          } finally { win.webContents.debugger.detach(); }
          assert.equal(await evaluate('fixture.selections'),0);
          assert.equal(await evaluate('fixture.input.length'),0);
          assert.deepEqual(await evaluate('fixture.errors'),[]);
          await evaluate('fixture.setEmpty(true)');
          await waitForTool('No session selected');
        } else if (scenario === 'actions-sources') {
          await waitFor('document.querySelector("[data-shell-command=actions]")?.getAttribute("aria-description").includes("Recommendations: 2")');
          await click('actions');
          await waitFor('document.querySelector(".actions-overview")');
          assert.deepEqual(await evaluate('Array.from(document.querySelectorAll("[data-action-key]")).map(el=>el.dataset.actionKey)'),['session:coding','session:other','recommendation:r2','recommendation:r1']);
          await evaluate(`(()=>{const row=document.querySelector('[data-action-key="recommendation:r1"]').closest('.actions-row');[...row.querySelectorAll('span')].find(element=>element.textContent==='Recommendation').click()})()`);
          await waitFor('document.querySelector("[data-actions-detail] h3")?.textContent==="r1"');
          assert.deepEqual(await evaluate('fixture.openedRecommendations'),[],'source metadata only inspects recommendations');
          assert.equal(await evaluate('document.querySelector("[data-action-key=\\"recommendation:r1\\"]").getAttribute("aria-label")'),'r1');
          assert.equal(await evaluate('document.querySelector("[data-action-key=\\"recommendation:r1\\"]").getAttribute("aria-description")'),'Recommendation');
          await evaluate('fixture.setSessionSourceStatus("unavailable")');
          await waitFor('document.querySelector("[data-shell-command=actions]").getAttribute("aria-description").includes("Session attention: unavailable")');
          await click('next-action');
          await waitFor('document.activeElement.dataset.actionKey === "recommendation:r2"');
          await evaluate('document.querySelector("[data-actions-detail] button").click()');
          assert.deepEqual(await evaluate('fixture.openedRecommendations'),['r2']);
          await evaluate('fixture.setSessionState({harnessId:"generic-shell",harness:"generic-shell"});fixture.command("recommendations",true)');
          await waitFor('document.querySelector("main [data-shell-page-heading]")?.textContent==="Recommendations"');
          await click('actions');

          await evaluate('fixture.partial=true;fixture.setBackendStatus("unreachable")');
          await waitFor('document.querySelector("[data-shell-command=actions]").getAttribute("aria-description").includes("Recommendations: unavailable")');
          await evaluate('fixture.setBackendStatus("connected")');
          await waitFor('document.querySelector("[data-shell-command=actions]").getAttribute("aria-description").includes("Recommendations: 2 known (partial)")');
          await click('next-action');
          await waitFor('document.activeElement.dataset.actionKey === "recommendation:r2"');
          assert.equal(await evaluate('document.querySelector("[data-actions-detail] h3")?.textContent'),'r2','known partial-source items remain inspectable');
          await evaluate('fixture.pauseRecommendations=true;fixture.setBackendStatus("unreachable")');
          await waitFor('document.querySelector("[data-shell-command=actions]").getAttribute("aria-description").includes("Recommendations: unavailable")');
          await evaluate('fixture.setBackendStatus("connected")');
          await waitFor('fixture.pendingRecommendations.length===1');
          await evaluate('fixture.advanceWorkspace()');
          await waitFor('fixture.pendingRecommendations.length===2');
          await evaluate('fixture.pendingRecommendations[0]({recommendations:[fixture.recommendation("old")],diagnostics:[]})');
          await evaluate('new Promise(resolve=>requestAnimationFrame(resolve))');
          assert.equal(await evaluate('Array.from(document.querySelectorAll("[data-action-key]")).some(el=>el.dataset.actionKey==="recommendation:old")'),false);
          await evaluate('fixture.pendingRecommendations[1]({recommendations:[fixture.recommendation("new")],diagnostics:[]})');
          await waitFor('document.querySelector("[data-shell-command=actions]").getAttribute("aria-description").includes("Recommendations: 1")');
          await evaluate('fixture.pauseRecommendations=false;fixture.partial=false;fixture.emptyRecommendations=true;fixture.setEmpty(true);fixture.setSessionSourceStatus("ready");fixture.advanceWorkspace()');
          await waitFor('document.querySelector("[data-shell-command=actions]").getAttribute("aria-description").includes("Recommendations: 0")');
          await evaluate('document.querySelector(".actions-overview").focus()');
          for (const [status,title,value] of [
            ['loading','Loading actions','loading'],
            ['unavailable','Actions unavailable','unavailable'],
            ['partial','No actions in available data','0 known (partial)'],
            ['ready','No current actions','0'],
          ]) {
            await evaluate('fixture.setSessionSourceStatus('+javascriptLiteral(status)+')');
            await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
            assert.equal(await evaluate('document.querySelector(".actions-empty h3")?.textContent'),title,'empty state distinguishes '+status+' source data');
            assert.deepEqual(await evaluate('Array.from(document.querySelectorAll(".actions-source-summary > div")).map(el=>[el.querySelector("dt").textContent,el.querySelector("dd").textContent])'),[['Session attention',value],['Recommendations','0']]);
            assert.equal(await evaluate('document.activeElement.classList.contains("actions-overview")'),true,'source updates preserve focus');
          }
          await evaluate('fixture.setSessionSourceStatus("partial");fixture.pauseRecommendations=true;fixture.setBackendStatus("unreachable")');
          await waitFor('document.querySelector(".actions-empty h3")?.textContent==="Actions unavailable"');
          await evaluate('fixture.setBackendStatus("connected")');
          await waitFor('fixture.pendingRecommendations.length===3');
          await waitFor('document.querySelector(".actions-empty h3")?.textContent==="Loading actions"');
          await evaluate('fixture.setSessionSourceStatus("unavailable")');
          await waitFor('document.querySelector(".actions-empty h3")?.textContent==="Actions unavailable"');
          await evaluate('fixture.setSessionSourceStatus("ready")');
          await waitFor('document.querySelector(".actions-empty h3")?.textContent==="Loading actions"');
          await evaluate('fixture.pendingRecommendations[2]({recommendations:[],diagnostics:[{code:"partial",message:"missing source"}]})');
          await waitFor('document.querySelector(".actions-empty h3")?.textContent==="No actions in available data"');
          await win.setContentSize(360,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          assert.equal(await evaluate('(()=>{const summary=document.querySelector(".actions-source-summary");const empty=document.querySelector(".actions-empty");return summary.scrollWidth<=summary.clientWidth+1&&empty.scrollWidth<=empty.clientWidth+1})()'),true,'source summary and empty copy fit a narrow page');
          assert.equal(await evaluate('fixture.selections'),0);
          assert.equal(await evaluate('fixture.input.length'),0);
          assert.deepEqual(await evaluate('fixture.errors'),[]);
        } else if (scenario === 'actions-short-window') {
          // A fixed utility header must not leave a scrollport too short for Open.
          await evaluate('document.getElementById("root").style.height="100%";document.getElementById("root").style.paddingTop="38px";fixture.setSessionState({attention:"needs_you",detectedQuestion:"Ready to continue?"})');
          await waitFor('document.querySelector("[data-shell-command=actions]").getAttribute("aria-description").includes("Session attention: 2")');
          await evaluate('void Object.assign(document.documentElement.dataset,{theme:"dark",palette:"high-contrast"})');
          for (const [width,height,zoom] of [[1000,570,2],[720,480,2],[640,700,1]]) {
            win.webContents.setZoomFactor(zoom);
            win.setContentSize(width,height);
            await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
            await click('next-action');
            await waitFor('document.activeElement.hasAttribute("data-action-key")');
            win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab'});
            win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab'});
            await waitFor('document.activeElement===document.querySelector("[data-actions-detail] button")');
            await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
            // The hidden window can move focus without applying Chromium's focus-visible modality.
            win.webContents.debugger.attach('1.3');
            try {
              await win.webContents.debugger.sendCommand('DOM.enable');
              await win.webContents.debugger.sendCommand('CSS.enable');
              const {root}=await win.webContents.debugger.sendCommand('DOM.getDocument');
              const {nodeId}=await win.webContents.debugger.sendCommand('DOM.querySelector',{nodeId:root.nodeId,selector:'[data-actions-detail] button'});
              await win.webContents.debugger.sendCommand('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:['focus-visible']});
              assert.equal(await evaluate('getComputedStyle(document.activeElement).outlineColor'),
                'rgb(255, 211, 61)', 'Open uses the High Contrast dark keyboard focus color');
            } finally { win.webContents.debugger.detach(); }
            const geometry=await evaluate(`(()=>{
              const button=document.activeElement,r=button.getBoundingClientRect();
              let top=0,bottom=innerHeight,left=0,right=innerWidth;
              const clips=[];
              for(let parent=button.parentElement;parent;parent=parent.parentElement){
                const style=getComputedStyle(parent),p=parent.getBoundingClientRect();
                if(/auto|scroll|hidden|clip/.test(style.overflowY)){top=Math.max(top,p.top+parent.clientTop);bottom=Math.min(bottom,p.top+parent.clientTop+parent.clientHeight);clips.push({className:parent.className,top:p.top,height:parent.clientHeight});}
                if(/auto|scroll|hidden|clip/.test(style.overflowX)){left=Math.max(left,p.left+parent.clientLeft);right=Math.min(right,p.left+parent.clientLeft+parent.clientWidth);}
              }
              return {button:r.toJSON(),top,bottom,left,right,clips};
            })()`);
            assert.ok(geometry.button.top-4>=geometry.top&&geometry.button.bottom+4<=geometry.bottom&&geometry.button.left-4>=geometry.left&&geometry.button.right+4<=geometry.right,
              'Open and its full focus outline fit all clipping ancestors at '+JSON.stringify({width,height,zoom,geometry}));
            assert.equal(await evaluate('fixture.selections'),0,'reaching Open does not select a session');
            await evaluate('document.querySelector("[data-shell-return]").focus()');
            await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
            assert.ok(await evaluate('(()=>{const b=document.activeElement,r=b.getBoundingClientRect();return b.hasAttribute("data-shell-return")&&r.top>=0&&r.bottom<=innerHeight&&document.elementFromPoint(r.left+r.width/2,r.top+r.height/2)?.closest("button")===b})()'),'return remains visible and hit-testable after focusing it');
            await evaluate('document.activeElement.click()');
            await waitFor('!document.querySelector(".actions-overview")');
          }
          assert.deepEqual(await evaluate('fixture.input'),[]);
          assert.deepEqual(await evaluate('fixture.errors'),[]);
        } else if (scenario === 'actions') {
          await waitFor('document.querySelector("[data-shell-command=actions]")?.getAttribute("aria-description").includes("Session attention: 1")');
          const longTitle = await evaluate(`(()=>{
            const label=document.querySelector('[data-session-id=other] .session-row-label');
            return {truncated:label.clientWidth>0&&label.scrollWidth>label.clientWidth,text:label.textContent,tooltip:label.getAttribute('title')};
          })()`);
          assert.equal(longTitle.truncated,true,'the long session title is visibly truncated');
          assert.equal(longTitle.tooltip,longTitle.text,'the native tooltip exposes the full untruncated title');
          const sidebarWidth = async width => {
            await evaluate('fixture.setPreferences(old=>({...old,sessionsWidth:'+width+'}))');
            await waitFor('document.querySelector("[data-shell-region=sessions]").getBoundingClientRect().width==='+width);
          };
          const rowSpace = async id => evaluate(`(()=>{
            const row=document.querySelector('[data-session-id='+${javascriptLiteral(id)}+']');
            const label=row.querySelector('.session-row-label'),age=row.querySelector('.session-row-time');
            const signal=row.querySelector('.session-row-attention, .session-row-worktree-warning');
            const tool=row.querySelector('.session-row-tool'),more=row.querySelector('.session-row-more');
            const inside=el=>{const r=el.getBoundingClientRect(),b=row.getBoundingClientRect();return r.width>0&&r.left>=b.left&&r.right<=b.right};
            const title=label.getBoundingClientRect(), secondary=row.querySelector('.session-row-secondary').getBoundingClientRect();
            const icon=tool.getBoundingClientRect(),status=row.querySelector('.status-indicator')?.getBoundingClientRect();
            const activity=row.querySelector('.session-row-activity');
            return {height:row.getBoundingClientRect().height,title:label.clientWidth,age:age.clientWidth,ageText:age.textContent,
              toolLeading:icon.right<title.left && icon.top<title.bottom && icon.bottom>secondary.top,
              statusBelow:status && status.top>=title.bottom && status.left===title.left,
              activity:activity?.innerText,ageRight:age.getBoundingClientRect().right===secondary.right,
              separate:inside(label)&&title.bottom<=secondary.top&&title.right<=more.getBoundingClientRect().left,
              signal:signal?.textContent,signalVisible:signal?inside(signal):null,tool:inside(tool),more:inside(more)&&more.clientWidth===24};
          })()`);
          await sidebarWidth(200);
          await assertHeaderRow('.shell-sessions-header');
          assert.ok(await evaluate('document.querySelector("[data-shell-command=jump-to-session] svg")?.checkVisibility()'));
          await captureReplay('sessions-header-narrow');
          const narrow=await rowSpace('other');
          assert.ok(narrow.title>=120 && narrow.separate,'the narrow title uses the space above the status: '+JSON.stringify(narrow));
          assert.ok(narrow.age<=1&&narrow.ageText,'only crowded rows yield their visual age, retaining its text');
          assert.ok(narrow.signalVisible&&narrow.tool&&narrow.more,'attention, tool, and More remain in the row');
          assert.equal(narrow.height,45,'a single attention indicator retains the compact height');
          const ordinary=await rowSpace('coding');
          assert.ok(ordinary.separate && ordinary.age>1 && ordinary.toolLeading && ordinary.statusBelow &&
            ordinary.activity==='Idle' && ordinary.ageRight && ordinary.height===45,'tool leads with activity below and time at right: '+JSON.stringify(ordinary));
          await evaluate('fixture.setPreferences(old=>({...old,density:"high"}));fixture.setSessionOverrides({other:{favorited:true,attentionReason:"approval"}})');
          await waitFor('document.querySelector("[data-session-id=other] .session-row-favorite")');
          const dense=await rowSpace('other');
          assert.ok(dense.separate && dense.title>=105 && dense.height===40 && dense.signalVisible && dense.more,
            'the favorite and longer status fit a dense row: '+JSON.stringify(dense));
          await captureReplay('session-title-dense');
          await evaluate('fixture.setPreferences(old=>({...old,density:"low"}))');
          await evaluate('fixture.setSessionOverrides({coding:{managedWorktree:{root:"/tmp/test",cleanupStatus:"retained_dirty"}}})');
          await waitFor('document.querySelector("[data-session-id=coding] .session-row-worktree-warning")');
          const recovery=await rowSpace('coding');
          assert.ok(recovery.separate && recovery.signalVisible && recovery.more && recovery.age<=1 && recovery.height===45,
            'a single worktree warning fits below the title: '+JSON.stringify(recovery));
          await evaluate('fixture.setSessionOverrides({other:{capacityCheckPending:true,managedWorktree:{root:"/tmp/test",cleanupStatus:"removal_failed"}}})');
          await waitFor('document.querySelector("[data-session-id=other] .session-row-checking") && document.querySelector("[data-session-id=other] .session-row-worktree-warning")');
          const simultaneousWarnings = async () => evaluate(`(()=>{
            const row=document.querySelector('[data-session-id=other]');
            const selectors=['.session-row-label','.session-row-attention','.session-row-checking','.session-row-worktree-warning','.session-row-tool','.session-row-more'];
            const elements=selectors.map(selector=>row.querySelector(selector));
            const bounds=elements.map(el=>el.getBoundingClientRect());
            const r=row.getBoundingClientRect();
            const fits=b=>b.width>0&&b.height>0&&b.left>=r.left&&b.right<=r.right&&b.top>=r.top&&b.bottom<=r.bottom;
            const overlap=(a,b)=>a.left<b.right&&a.right>b.left&&a.top<b.bottom&&a.bottom>b.top;
            return {title:bounds[0].width,warningText:elements.slice(1,4).map(el=>el.textContent),allFit:bounds.every(fits),overlap:bounds.some((a,i)=>bounds.slice(i+1).some(b=>overlap(a,b))),height:r.height,ordinaryHeight:document.querySelector('[data-session-id=coding]').getBoundingClientRect().height};
          })()`);
          for (const width of [200,320]) {
            await sidebarWidth(width);
            const crowded=await simultaneousWarnings();
            assert.ok(crowded.title>=width-80&&crowded.allFit&&!crowded.overlap&&crowded.height>crowded.ordinaryHeight,'simultaneous warnings remain readable without covering title or More at '+width+'px: '+JSON.stringify(crowded));
            assert.deepEqual(crowded.warningText,['Needs you','Checking capacity','Worktree cleanup failed']);
          }
          await captureReplay('session-title-warnings');
          await sidebarWidth(200);
          await evaluate('fixture.setSessionOverrides({})');
          await waitFor('!document.querySelector("[data-session-id=other] .session-row-worktree-warning")');
          await sidebarWidth(320);
          const expanded=await rowSpace('other');
          assert.ok(expanded.separate && expanded.title>=240 && expanded.toolLeading && expanded.statusBelow && expanded.ageRight && expanded.age>1 && expanded.signalVisible && expanded.more,
            'expanded sidebar restores metadata without displacing the title: '+JSON.stringify(expanded));
          await captureReplay('session-activity-wide');
          await sidebarWidth(240);
          await evaluate('fixture.setSessionState({detectedQuestion:["First?","","Second?"].join(String.fromCharCode(10))})');
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          const attentionBefore = await evaluate('document.querySelectorAll(".session-row--unread.session-row--loud").length');
          assert.equal(attentionBefore,1);
          await click('next-action');
          await waitFor('document.activeElement.dataset.actionKey === "session:other"');
          assert.equal(await evaluate('fixture.selections'),0);
          assert.equal(await evaluate('fixture.input.length'),0);
          assert.equal(await evaluate('fixture.activeSessionId'),'coding');
          assert.equal(await evaluate('document.querySelectorAll(".session-row--unread.session-row--loud").length'),attentionBefore,'inspection preserves unread and unacknowledged attention');
          assert.equal(await evaluate('fixture.prompts'),0);
          assert.match(await evaluate('document.querySelector(".actions-overview").textContent'),/Needs You/);
          if (process.env.ORKWORKS_CAPTURE_ACTIONS) {
            const {writeFileSync}=await import('node:fs');
            writeFileSync(process.env.ORKWORKS_CAPTURE_ACTIONS+'-wide.png',(await win.webContents.capturePage()).toPNG());
          }
          await evaluate('document.querySelector("[data-shell-return]").click()');
          await waitFor('document.activeElement.dataset.shellCommand === "next-action"');
          await click('sessions');
          await waitFor('!document.querySelector("[data-shell-region=sessions]")');
          assert.match(await evaluate('document.querySelector("[data-shell-command=actions]").getAttribute("aria-description")'),/Session attention: 1/);
          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await click('next-action');
          await waitFor('document.activeElement.dataset.actionKey === "session:other"');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=utility]")'),true);
          if (process.env.ORKWORKS_CAPTURE_ACTIONS) {
            const {writeFileSync}=await import('node:fs');
            writeFileSync(process.env.ORKWORKS_CAPTURE_ACTIONS+'-compact.png',(await win.webContents.capturePage()).toPNG());
          }
          const sourcePoint = await evaluate(`(()=>{
            const row=document.querySelector('[data-action-key="session:coding"]').closest('.actions-row');
            const source=[...row.querySelectorAll('span')].find(element=>element.textContent==='Session');
            const r=source.getBoundingClientRect();return {x:Math.round(r.left+r.width/2),y:Math.round(r.top+r.height/2)};
          })()`);
          win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,...sourcePoint});
          win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,...sourcePoint});
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          assert.equal(await evaluate('document.querySelector("[data-actions-detail] h3")?.textContent'),'coding','source metadata clicks inspect their own action');
          assert.equal(await evaluate('document.querySelector("[data-action-key=\\"session:coding\\"]").getAttribute("aria-label")'),'coding','source metadata does not change the action name');
          assert.equal(await evaluate('document.querySelector("[data-action-key=\\"session:coding\\"]").getAttribute("aria-description")'),'Session');
          await waitFor('document.querySelector("[data-actions-detail] h3")?.textContent=== "coding"');
          await win.setContentSize(1280,700);
          await waitFor('document.querySelector("[data-shell-region=inspector]")');
          assert.equal(await evaluate('document.querySelector("[data-actions-detail] h3")?.textContent'), 'coding', 'responsive host changes retain the inspected identity');
          const rowGeometry = await evaluate(`(()=>{
            const button=document.querySelector('[data-action-key="session:other"]');
            const title=button.querySelector('.actions-row-title');
            const source=button.querySelector('.actions-row-source');
            const r=button.getBoundingClientRect(),s=source.getBoundingClientRect();
            return {rowOverflows:button.scrollWidth>button.clientWidth+1,titleOverflows:title.scrollWidth>title.clientWidth+1,sourceInside:s.left>=r.left&&s.right<=r.right&&s.top>=r.top&&s.bottom<=r.bottom};
          })()`);
          assert.equal(rowGeometry.rowOverflows,false,'long action rows stay within the narrow inspector');
          assert.equal(rowGeometry.titleOverflows,false,'unbroken action titles wrap within their row');
          assert.equal(rowGeometry.sourceInside,true,'source metadata stays inside the full row hit area');
          const summaryGeometry = await evaluate(`(()=>{
            const summary=[...document.querySelectorAll('[data-actions-detail] p')].find(element=>element.textContent.startsWith('First?'));
            const text=summary.firstChild;
            const first=document.createRange();first.setStart(text,0);first.setEnd(text,6);
            const second=document.createRange();second.setStart(text,text.textContent.indexOf('Second?'));second.setEnd(text,text.textContent.length);
            const a=first.getBoundingClientRect(),b=second.getBoundingClientRect();
            return {lines:summary.textContent.split(String.fromCharCode(10)),firstTop:a.top,firstHeight:a.height,secondTop:b.top,overflows:summary.scrollWidth>summary.clientWidth+1};
          })()`);
          assert.deepEqual(summaryGeometry.lines,['First?','','Second?']);
          assert.ok(summaryGeometry.secondTop-summaryGeometry.firstTop>=2*summaryGeometry.firstHeight,'inspection preserves blank lines between summary paragraphs');
          assert.equal(summaryGeometry.overflows,false,'summary fits the narrow inspector');
          await evaluate('fixture.setSessionState({attention:"working"})');
          await waitFor('!document.querySelector("[data-actions-detail]")');
          assert.equal(await evaluate('fixture.selections'),0);
          assert.match(await evaluate('document.querySelector(".actions-overview").textContent'),/unavailable or changed/);
          assert.equal(await evaluate('Array.from(document.querySelectorAll(".actions-overview button")).some(button=>button.textContent.startsWith("Open "))'),false,'stale inspection has no Open action');
          await evaluate('fixture.setSessionState({})');
          await evaluate('new Promise(resolve=>requestAnimationFrame(resolve))');
          assert.equal(await evaluate('!!document.querySelector("[data-actions-detail]")'),false,'stale inspection cannot reactivate when its revision returns');
          await evaluate('document.querySelector("[data-action-key=\\"session:coding\\"]").click()');
          await waitFor('document.querySelector("[data-actions-detail]")');
          await evaluate('fixture.setEmpty(true)');
          await waitFor('!document.querySelector("[data-actions-detail]")');
          assert.match(await evaluate('document.querySelector(".actions-overview").textContent'),/coding.*unavailable or changed/);
          await evaluate('fixture.setEmpty(false);fixture.advanceWorkspace()');
          await waitFor('!document.querySelector("[data-actions-detail]")');
          await evaluate('document.querySelector("[data-shell-return]").click()');
          await waitFor('document.querySelector("[data-shell-region=terminal]")');
          await waitFor('document.activeElement.hasAttribute("data-shell-terminal-focus") || document.activeElement.classList.contains("xterm-helper-textarea")');
          await click('actions');
          await waitFor('document.querySelector(".actions-overview")');
          await evaluate('fixture.setExtraActionCount(24)');
          await waitFor('document.querySelectorAll("[data-action-key]").length===26');
          await evaluate('document.querySelector("[data-action-key=\\"session:coding\\"]").click()');
          await waitFor('document.querySelector("[data-actions-detail] h3")?.textContent==="coding"');
          for (const width of [1280,360]) {
            await win.setContentSize(width,700);
            await waitFor(width===1280?'document.querySelector("[data-shell-region=inspector]")':'document.querySelector(".shell-layout").dataset.mode==="compact"');
            const inspectionGeometry=await evaluate(`(()=>{
              const trigger=document.querySelector('[data-action-key="session:coding"]');
              const detail=document.querySelector('[data-actions-detail]');
              const next=document.querySelector('[data-action-key="session:extra-0"]');
              const a=trigger.getBoundingClientRect(),b=detail.getBoundingClientRect(),c=next.getBoundingClientRect();
              return {gap:b.top-a.bottom,detailBottom:b.bottom,nextTop:c.top,overflows:detail.scrollWidth>detail.clientWidth+1};
            })()`);
            assert.ok(inspectionGeometry.gap>=0&&inspectionGeometry.gap<40,'inspection stays beside its selected row in a long list');
            assert.ok(inspectionGeometry.detailBottom<=inspectionGeometry.nextTop,'the next action follows the inspected details');
            assert.equal(inspectionGeometry.overflows,false);
            await evaluate('document.querySelector("[data-action-key=\\"session:coding\\"]").focus()');
            win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab'});
            win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab'});
            await waitFor('document.activeElement===document.querySelector("[data-actions-detail] button")');
            const paletteActions = await evaluate(`(() => {
              const root = document.documentElement;
              const previous = ['data-theme', 'data-palette'].map(name => root.getAttribute(name));
              const probe = document.createElement('span');
              probe.hidden = true;
              document.body.append(probe);
              const tokenColor = token => {
                probe.style.color = 'var(--' + token + ')';
                return getComputedStyle(probe).color;
              };
              const selected = document.querySelector('[data-action-key="session:coding"]');
              const peer = document.querySelector('[data-action-key="session:extra-0"]');
              const inspection = document.querySelector('[data-actions-detail]');
              const open = inspection.querySelector('button');
              const paint = element => {
                const style = getComputedStyle(element);
                return [style.backgroundColor, style.color, style.borderTopColor];
              };
              try {
                const samples = [];
                for (const palette of fixture.appearancePalettes) {
                  for (const mode of ['dark', 'light']) {
                    Object.assign(root.dataset, {theme: mode, palette});
                    const primary = tokenColor('text-primary');
                    const secondary = tokenColor('text-secondary');
                    const muted = tokenColor('text-muted');
                    const border = tokenColor('border-default');
                    samples.push({
                      palette, mode,
                      rows: [paint(selected), paint(peer), paint(open)],
                      expectedRows: [
                        [tokenColor('surface-3'), primary, border],
                        [tokenColor('surface-2'), primary, border],
                        [tokenColor('surface-2'), primary, border],
                      ],
                      detail: [
                        getComputedStyle(inspection).backgroundColor,
                        getComputedStyle(inspection).borderTopColor,
                        getComputedStyle(inspection.querySelector('h3')).color,
                        getComputedStyle(inspection.querySelector('.actions-detail-source')).color,
                        getComputedStyle(selected.querySelector('.actions-row-source')).color,
                      ],
                      expectedDetail: [tokenColor('surface-1'), tokenColor('border-subtle'), primary, muted, secondary],
                      state: [
                        selected.getAttribute('aria-pressed'), peer.getAttribute('aria-pressed'),
                        selected.getAttribute('aria-label'), selected.getAttribute('aria-description'),
                        inspection.querySelector('h3').textContent, open.textContent,
                        document.activeElement === open,
                      ],
                    });
                  }
                }
                return samples;
              } finally {
                probe.remove();
                for (const [index, name] of ['data-theme', 'data-palette'].entries()) {
                  if (previous[index] === null) root.removeAttribute(name);
                  else root.setAttribute(name, previous[index]);
                }
              }
            })()`);
            assert.equal(paletteActions.length, 16);
            for (const sample of paletteActions) {
              const context = width + 'px ' + sample.palette + ' ' + sample.mode;
              assert.deepEqual(sample.rows, sample.expectedRows, context + ' row and Open control colors');
              assert.deepEqual(sample.detail, sample.expectedDetail, context + ' inspection and source metadata colors');
              assert.deepEqual(sample.state, ['true', 'false', 'coding', 'Session', 'coding', 'Open live terminal', true], context + ' selected action and focus');
              assert.notEqual(sample.rows[0][0], sample.rows[1][0], context + ' selected row is distinguishable');
            }
            for (const theme of ['dark','light']) {
              await evaluate(`document.documentElement.dataset.theme=${javascriptLiteral(theme)};new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))`);
              const cues=await evaluate(`(()=>{
                const selected=document.querySelector('[data-action-key="session:coding"]');
                const peer=document.querySelector('[data-action-key="session:extra-0"]');
                const a=getComputedStyle(selected),b=getComputedStyle(peer);
                return {pressed:selected.getAttribute('aria-pressed'),selectedFill:a.backgroundColor,peerFill:b.backgroundColor,selectedBorder:a.borderColor,peerBorder:b.borderColor,hoverCapable:matchMedia('(hover: hover)').matches};
              })()`);
              assert.equal(cues.pressed,'true','inspection remains selected when keyboard focus moves to Open');
              assert.notEqual(cues.selectedFill,cues.peerFill,'inspected row retains a distinct fill without keyboard focus');
              assert.equal(cues.selectedBorder,cues.peerBorder,'inspection retains the same neutral border as other action rows');
              // Force the pseudo-state in the hidden window, without assuming the host has a hover-capable pointer.
              win.webContents.debugger.attach('1.3');
              try {
                await win.webContents.debugger.sendCommand('DOM.enable');
                await win.webContents.debugger.sendCommand('CSS.enable');
                const {root}=await win.webContents.debugger.sendCommand('DOM.getDocument');
                const {nodeId}=await win.webContents.debugger.sendCommand('DOM.querySelector',{nodeId:root.nodeId,selector:'[data-action-key="session:extra-0"]'});
                await win.webContents.debugger.sendCommand('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:['hover']});
                const hovered=await evaluate(`(()=>{
                  const selected=document.querySelector('[data-action-key="session:coding"]');
                  const peer=document.querySelector('[data-action-key="session:extra-0"]');
                  return {selectedFill:getComputedStyle(selected).backgroundColor,peerFill:getComputedStyle(peer).backgroundColor,pressed:peer.getAttribute('aria-pressed'),openFocused:document.activeElement===document.querySelector('[data-actions-detail] button')};
                })()`);
                if (cues.hoverCapable) {
                  assert.notEqual(hovered.peerFill,cues.peerFill,'hover gives an uninspected action visible feedback on hover-capable hosts');
                } else {
                  assert.equal(hovered.peerFill,cues.peerFill,'no-hover hosts do not acquire a sticky hover fill');
                }
                assert.notEqual(hovered.peerFill,cues.selectedFill,'hover remains distinct from the inspected row');
                assert.equal(hovered.selectedFill,cues.selectedFill);
                assert.equal(hovered.pressed,'false','hover does not inspect an action');
                assert.equal(hovered.openFocused,true,'hover does not move keyboard focus');
                await win.webContents.debugger.sendCommand('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:[]});
                assert.equal(await evaluate('getComputedStyle(document.querySelector("[data-action-key=\\"session:extra-0\\"]")).backgroundColor'),cues.peerFill,'leaving hover restores the uninspected row');
              } finally { win.webContents.debugger.detach(); }
            }
          }
          await evaluate('delete document.documentElement.dataset.theme');
          assert.equal(await evaluate('fixture.selections'),0,'long-list inspection and keyboard navigation do not select a session');
          await evaluate('fixture.setExtraActionCount(0)');
          await waitFor('document.querySelectorAll("[data-action-key]").length===2');
          await evaluate('document.querySelector("[data-action-key=\\"session:other\\"]").click()');
          await waitFor('document.querySelector("[data-actions-detail] button")');
          assert.equal(await evaluate('fixture.selections'),0,'inspection alone never selects a session');
          await evaluate('document.querySelector("[data-actions-detail] button").focus()');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Enter'});
          win.webContents.sendInputEvent({type:'char',keyCode:String.fromCharCode(13)});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Enter'});
          await waitFor('fixture.activeSessionId==="other" && !document.querySelector(".actions-overview")');
          assert.equal(await evaluate('fixture.selections'),1,'explicit Open selects only the inspected session');
          assert.equal(await evaluate('fixture.input.length'),0);
          assert.deepEqual(await evaluate('fixture.errors'),[]);
        } else if (scenario === 'resume-session') {
          const pressSessionEnter = async () => {
            await evaluate('document.querySelector("#sessions-list").focus()');
            win.webContents.sendInputEvent({type:'keyDown',keyCode:'Enter'});
            win.webContents.sendInputEvent({type:'keyUp',keyCode:'Enter'});
          };
          assert.equal(await evaluate('!!document.querySelector("[data-shell-resume]")'),false,'live sessions have no resume action');
          await pressSessionEnter();
          await waitFor('document.activeElement.matches(".xterm-helper-textarea")');
          assert.deepEqual(await evaluate('fixture.resumed'),[]);
          await evaluate('fixture.keepOtherLive=true;fixture.setSessionState({lifecycle:"dead",status:"ended",memoryState:"resumable",resumeStrategy:"exact",sessionState:"closed",sessionActionToken:"fixture-token",resumeOptions:[{strategy:"exact",available:true,label:"Exact",preferred:true},{strategy:"latest_cwd",available:true,label:"Latest in folder"},{strategy:"latest_repo",available:false,label:"Latest in repo",reason:"Not supported"}]})');
          await waitFor('document.querySelector("[data-shell-resume]")');
          await evaluate('document.querySelector("#sessions-list").focus()');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab'});
          await waitFor('document.activeElement.matches("button[data-shell-resume]")');
          assert.deepEqual(await evaluate('fixture.resumed'),[],'moving focus does not resume the session');
          await evaluate('document.querySelector("#sessions-list").focus()');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'F10',modifiers:['shift']});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'F10',modifiers:['shift']});
          await waitFor('document.activeElement.matches("[role=menuitem]") && document.activeElement.textContent==="Resume"');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab'});
          await waitFor('!document.querySelector("[role=menu]") && document.activeElement.matches("button[data-shell-resume]")');
          assert.deepEqual(await evaluate('fixture.resumed'),[],'leaving the row menu moves focus without resuming');

          await evaluate('document.querySelector("[data-session-id=coding] .session-row-more").click()');
          await waitFor('document.activeElement.matches("[role=menuitem]")');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab'});
          await waitFor('!document.querySelector("[role=menu]") && document.activeElement.hasAttribute("data-shell-settings")');
          assert.ok(await evaluate(`(() => {
            const main = document.querySelector('[data-shell-resume]');
            const arrow = document.querySelector('.shell-toolbar [data-resume-toggle]');
            const primary = getComputedStyle(main), dropdown = getComputedStyle(arrow);
            return primary.backgroundColor === dropdown.backgroundColor
              && primary.color === dropdown.color
              && dropdown.borderLeftStyle !== 'none' && parseFloat(dropdown.borderLeftWidth) > 0
              && parseFloat(dropdown.borderTopRightRadius) > 0
              && main.getBoundingClientRect().right === arrow.getBoundingClientRect().left;
          })()`), 'Resume and its options form one accent split button with a divider and rounded outer edge');
          const setSessionFilter = async value => {
            await evaluate(`(() => {
              const filter = document.querySelector('.session-state-filter select');
              filter.value = ${javascriptLiteral(value)};
              filter.dispatchEvent(new Event('change', {bubbles:true}));
            })()`);
          };
          await setSessionFilter('active');
          await waitFor('!document.querySelector("[data-session-id=coding]") && document.querySelector("[data-session-id=other]")');
          await evaluate('document.querySelector("#sessions-list").focus()');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab'});
          await waitFor('document.activeElement.id!=="sessions-list"');
          assert.equal(await evaluate('document.activeElement.hasAttribute("data-shell-settings")'),true,'Tab follows the list order when the selected row is filtered out');
          assert.deepEqual(await evaluate('fixture.resumed'),[],'Tab does not activate Resume');
          await pressSessionEnter();
          await waitFor('document.activeElement.hasAttribute("data-shell-terminal-focus")');
          assert.deepEqual(await evaluate('fixture.resumed'),[],'Enter does not resume a session hidden by the filter');
          await setSessionFilter('all');
          await waitFor('document.querySelector("[data-session-id=coding]")');
          await evaluate('fixture.keepOtherLive=false');
          await pressSessionEnter();
          await waitFor('fixture.resumed.length===1');
          assert.deepEqual(await evaluate('fixture.resumed'),[{id:'coding',strategy:'exact'}],'Enter resumes the preferred exact session');
          await evaluate('fixture.setResuming(["coding"])');
          await waitFor('document.querySelector("[data-shell-resume]").disabled');
          await evaluate('document.querySelector("#sessions-list").focus()');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab'});
          await waitFor('document.activeElement.hasAttribute("data-shell-settings")');
          assert.match(await evaluate('document.querySelector("[data-shell-resume]").textContent'),/Resuming/);
          assert.match(await evaluate('document.querySelector("[data-session-id=coding]").textContent'),/Resuming/);
          assert.equal(await evaluate('document.querySelector("[data-resume-toggle]").disabled'),true);
          await pressSessionEnter();
          await waitFor('document.activeElement.hasAttribute("data-shell-terminal-focus")');
          assert.equal(await evaluate('fixture.resumed.length'),1,'pending resume suppresses another Enter');
          await click('details');
          await waitFor('document.querySelector(".session-detail .resume-split-button")');
          assert.equal(await evaluate('[...document.querySelectorAll(".session-detail .resume-split-button button")].every(button=>button.disabled)'),true,'Details uses the same pending state');
          await evaluate('fixture.setResuming([]);fixture.setPreferences(old=>({...old,inspectorWidth:280}))');
          await waitFor('!document.querySelector("[data-shell-resume]").disabled');
          await evaluate('document.querySelector(".session-detail [data-resume-toggle]").click()');
          await waitFor('document.querySelector(".session-detail [data-resume-options]")');
          assert.ok(await evaluate('(()=>{const panel=document.querySelector(".session-detail").getBoundingClientRect();const menu=document.querySelector(".session-detail [data-resume-options]").getBoundingClientRect();return menu.left>=panel.left&&menu.right<=panel.right})()'),'Details choices stay inside the narrow inspector scrollport');
          await evaluate('document.querySelector(".session-detail [data-resume-strategy=latest_cwd]").click()');
          await waitFor('document.querySelector("[data-resume-warning]")?.open');
          await evaluate('const cancel=document.querySelector("[data-resume-warning] button");cancel.dispatchEvent(new PointerEvent("pointerdown",{bubbles:true}));cancel.click()');
          await waitFor('!document.querySelector("[data-resume-warning]")');
          assert.equal(await evaluate('!!document.querySelector(".session-detail")'),true,'warning interaction preserves its Details inspector');
          assert.equal(await evaluate('fixture.resumed.length'),1,'cancelling the Details warning does not resume');
          await click('details');
          await evaluate('fixture.resumed=[];document.querySelector("[data-resume-toggle]").click()');
          await waitFor('document.querySelector("[data-resume-options]")');
          assert.deepEqual(await evaluate('fixture.resumed'),[],'opening choices does not resume');
          await evaluate('window.dispatchEvent(new Event("resize"))');
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          assert.equal(await evaluate('Boolean(document.querySelector("[data-resume-options]"))'), true, 'no-op resize must not dismiss Resume choices');
          {
            const [origW, origH] = win.getContentSize();
            win.setContentSize(origW - 40, origH);
            await waitFor('!document.querySelector("[data-resume-options]")');
            win.setContentSize(origW, origH);
            await waitFor(`innerWidth === ${origW} && innerHeight === ${origH}`);
            await evaluate('document.querySelector("[data-resume-toggle]").click()');
            await waitFor('document.querySelector("[data-resume-options]")');
          }
          if (process.env.ORKWORKS_CAPTURE_RESUME) {
            await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
            const {writeFileSync}=await import('node:fs');
            writeFileSync(process.env.ORKWORKS_CAPTURE_RESUME+'-menu.png',(await win.webContents.capturePage()).toPNG());
          }
          assert.equal(await evaluate('document.querySelector("[data-resume-strategy=latest_repo]").disabled'),true);
          assert.match(await evaluate('document.querySelector("[data-resume-options]").textContent'),/Not supported/);
          await evaluate('document.querySelector("[data-resume-strategy=exact]").click()');
          assert.deepEqual(await evaluate('fixture.resumed'),[{id:'coding',strategy:'exact'}]);
          await waitFor('!document.querySelector("[data-resume-options]")');
          await evaluate('document.querySelector("[data-resume-toggle]").click()');
          await waitFor('document.querySelector("[data-resume-options]")');
          await evaluate('document.querySelector("[data-resume-options]").dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true,cancelable:true}))');
          await waitFor('!document.querySelector("[data-resume-options]")');
          assert.equal(await evaluate('document.activeElement.hasAttribute("data-resume-toggle")'),true);
          await win.setContentSize(360,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await waitFor('document.querySelector("[data-toolbar-more]")');
          await evaluate('document.querySelector("[data-toolbar-more][aria-expanded=false]")?.click()');
          await waitFor('document.querySelector("[data-resume-toggle]").checkVisibility()');
          await evaluate('document.querySelector("[data-resume-toggle]").click()');
          await waitFor('document.querySelector("[data-resume-options]")');
          assert.ok(await evaluate('(()=>{const r=document.querySelector("[data-resume-options]").getBoundingClientRect();return r.x>=0&&r.right<=innerWidth})()'),'choices stay inside compact viewport');
          await evaluate('fixture.select("other")');
          await waitFor('document.querySelector(".shell-context h1").textContent==="other"');
          assert.equal(await evaluate('!!document.querySelector("[data-resume-options]")'),false,'changing session closes stale choices');
          await evaluate('document.querySelector("[data-resume-toggle]").click()');
          await waitFor('document.querySelector("[data-resume-options]")');
          await evaluate('document.querySelector("[data-resume-strategy=latest_cwd]").click()');
          await waitFor('document.querySelector("[data-resume-warning]")?.open');
          assert.deepEqual(await evaluate('fixture.resumed'),[{id:'coding',strategy:'exact'}],'fallback requires confirmation');
          assert.match(await evaluate('document.querySelector("[data-resume-warning]").textContent'),/different session/);
          assert.equal(await evaluate('document.activeElement.textContent'),'Cancel');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab'});
          await waitFor('document.activeElement.hasAttribute("data-resume-confirm")');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab',modifiers:['shift']});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab',modifiers:['shift']});
          await waitFor('document.activeElement.textContent==="Cancel"');
          if (process.env.ORKWORKS_CAPTURE_RESUME) {
            await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
            const {writeFileSync}=await import('node:fs');
            writeFileSync(process.env.ORKWORKS_CAPTURE_RESUME+'-warning.png',(await win.webContents.capturePage()).toPNG());
          }
          await evaluate('document.activeElement.click()');
          await waitFor('!document.querySelector("[data-resume-warning]")');
          assert.equal(await evaluate('fixture.resumed.length'),1,'Cancel does not resume');
          await evaluate('document.querySelector("[data-resume-toggle]").click()');
          await waitFor('document.querySelector("[data-resume-options]")');
          await evaluate('document.querySelector("[data-resume-strategy=latest_cwd]").click()');
          await waitFor('document.querySelector("[data-resume-warning]")?.open');
          await evaluate('document.querySelector("[data-resume-confirm]").click()');
          assert.deepEqual(await evaluate('fixture.resumed'),[{id:'coding',strategy:'exact'},{id:'other',strategy:'latest_cwd'}]);
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=utility]")'),false,'choices do not navigate to Details');
          await evaluate('fixture.setSessionState({lifecycle:"dead",memoryState:"resumable",resumeStrategy:"latest_cwd",resumeOptions:[{strategy:"latest_cwd",available:true,label:"Latest in folder",preferred:true}]})');
          await waitFor('document.querySelector("[data-shell-resume]").textContent.includes("Latest in folder")');
          await click('sessions');
          await waitFor('document.activeElement.id==="sessions-list" && !document.querySelector("[data-shell-resume]")');
          await pressSessionEnter();
          await waitFor('document.querySelector("[data-resume-warning]")?.open');
          assert.equal(await evaluate('document.activeElement.textContent'),'Cancel');
          assert.equal(await evaluate('fixture.resumed.length'),2,'Enter from compact Sessions still requires fallback confirmation');
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'Escape'});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'Escape'});
          await waitFor('!document.querySelector("[data-resume-warning]") && document.activeElement.matches("[data-toolbar-more][aria-expanded=false]")');
          assert.equal(await evaluate('fixture.resumed.length'),2,'Escape cancels the requested fallback');
          await click('sessions');
          await waitFor('document.activeElement.id==="sessions-list"');
          await pressSessionEnter();
          await waitFor('document.querySelector("[data-resume-warning]")?.open');
          await evaluate('fixture.select("coding")');
          await waitFor('!document.querySelector("[data-resume-warning]")');
          await evaluate('fixture.setSessionState({lifecycle:"dead",memoryState:"unsupported",resumeStrategy:"none",resumeOptions:[{strategy:"exact",available:false,label:"Exact",reason:"Missing ID"}]})');
          await waitFor('!document.querySelector("[data-shell-resume]")');
          await click('sessions');
          await waitFor('document.activeElement.id==="sessions-list"');
          await pressSessionEnter();
          await waitFor('!document.querySelector("#sessions-list") && document.activeElement.hasAttribute("data-shell-terminal-focus")');
          assert.equal(await evaluate('fixture.resumed.length'),2,'unavailable resume keeps the existing terminal action');
          assert.deepEqual(await evaluate('fixture.errors'),[]);
        } else if (scenario === 'new-session') {
          await evaluate('fixture.originalRuntime=fixture.runtime();document.querySelector("[data-shell-create]").click()');
          await waitFor('document.querySelector("[data-shell-region=new-session] textarea")');
          assert.equal(await evaluate('!!document.querySelector("[role=dialog]")'),false);
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=sessions]")'),true);
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=terminal]")'),false);
          await waitFor('document.activeElement.id==="nsd-prompt"');
          await evaluate('document.querySelector(".new-session-cancel").focus();fixture.command("new-session")');
          await waitFor('document.activeElement.id==="nsd-prompt"');
          await click('recommendations');
          await waitFor('document.querySelector("[data-shell-region=new-session]").hidden');
          await evaluate('document.querySelector("[data-shell-create]").focus();document.querySelector("[data-shell-create]").click()');
          await waitFor('!document.querySelector("[data-shell-region=new-session]").hidden');
          await waitFor('document.activeElement.id==="nsd-prompt"');
          await evaluate('document.querySelector(".new-session-cancel").focus();fixture.setSessionState({status:"waiting"})');
          await waitFor('document.querySelector(".new-session-cancel")===document.activeElement');
          if (process.env.ORKWORKS_CAPTURE_COMPOSER) {
            await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
            const {writeFileSync} = await import('node:fs');
            writeFileSync(process.env.ORKWORKS_CAPTURE_COMPOSER+'-wide.png',(await win.webContents.capturePage()).toPNG());
          }
          await evaluate('fixture.output("while composing\\r\\n")');
          await evaluate('document.querySelector(".new-session-cancel").click()');
          await waitFor('fixture.runtime()?.terminal.element?.isConnected');
          assert.equal(await evaluate('fixture.runtime()===fixture.originalRuntime'),true);
          assert.equal(await evaluate('fixture.socketCount'),1);
          await evaluate('document.querySelector("[data-shell-create]").click()');
          await waitFor('document.querySelector("[data-shell-region=new-session]")');
          await click('terminal');
          await waitFor('document.querySelector("[data-shell-region=terminal]")');
          await evaluate('document.querySelector("[data-shell-create]").click()');
          await waitFor('document.querySelector("[data-shell-region=new-session]")');
          await waitFor('document.activeElement.id==="nsd-prompt"');
          await evaluate(`(()=>{const prompt=document.querySelector('#nsd-prompt');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(prompt,'Keyboard task');prompt.dispatchEvent(new Event('input',{bubbles:true}));})()`);
          for (const modifiers of [{shiftKey:true},{ctrlKey:true},{metaKey:true},{altKey:true},{isComposing:true}]) {
            assert.equal(await evaluate(`document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true,cancelable:true,...${javascriptLiteral(modifiers)}}))`),true,'modified or composing Enter keeps its default behavior');
            assert.equal(await evaluate('!!fixture.submitted'),false,'modified or composing Enter does not start a session');
          }
          assert.equal(await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true,cancelable:true}))'),false,'Enter submits instead of inserting a newline');
          await waitFor('fixture.submitted');
          assert.equal(await evaluate('fixture.submitted.initialPrompt'),'Keyboard task');
          assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'),true,'pending creation cannot be submitted twice');
          await evaluate('fixture.resolveCreate()');
          await waitFor('document.querySelector("[data-shell-region=terminal]")');
          await click('details');
          await waitFor('document.querySelector("[data-shell-region=inspector]")');
          await evaluate('document.querySelector("[data-shell-create]").click()');
          await waitFor('document.querySelector("[data-shell-region=new-session]")&&!document.querySelector("[data-shell-region=inspector]")');
          await evaluate('document.querySelector(".new-session-cancel").click()');
          await waitFor('document.querySelector("[data-shell-region=inspector]")');
          await click('details');
          await evaluate('document.querySelector("[data-shell-create]").click()');
          await waitFor('document.querySelector("[data-shell-region=new-session]")');
          await evaluate(`(()=>{const prompt=document.querySelector('#nsd-prompt');const set=Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set;set.call(prompt,'Keep this draft');prompt.dispatchEvent(new Event('input',{bubbles:true}));})()`);
          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await click('sessions');
          await waitFor('document.getElementById("sessions-list")===document.activeElement');
          await click('sessions');
          await waitFor('document.querySelector("[data-shell-region=new-session]")?.getClientRects().length');
          await waitFor('document.activeElement.id==="nsd-prompt"');
          assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'),'Keep this draft','compact session browsing preserves the draft');
          const bounds = await evaluate(`(()=>{const prompt=document.querySelector('#nsd-prompt').getBoundingClientRect();const model=document.querySelector('#nsd-model').getBoundingClientRect();const start=document.querySelector('.new-session-confirm').getBoundingClientRect();return {promptRight:prompt.right,modelRight:model.right,startBottom:start.bottom,width:innerWidth,height:innerHeight};})()`);
          assert.ok(bounds.promptRight<=bounds.width && bounds.modelRight<=bounds.width && bounds.startBottom<=bounds.height,'compact composer controls stay inside the viewport');
          if (process.env.ORKWORKS_CAPTURE_COMPOSER) {
            await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
            const {writeFileSync} = await import('node:fs');
            writeFileSync(process.env.ORKWORKS_CAPTURE_COMPOSER+'-compact.png',(await win.webContents.capturePage()).toPNG());
          }
          await evaluate('fixture.advanceWorkspace()');
          await waitFor('document.querySelector("#nsd-prompt").value===""');
          assert.deepEqual(await evaluate('fixture.errors'),[]);
        } else if (scenario === 'sidebar-controls') {
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=sessions] [data-shell-command=recommendations]")'),true,'workspace navigation belongs to the sidebar');
          const moreTarget = async () => evaluate(`(()=>{
            const button=document.querySelector('[data-session-id=coding] .session-row-more');
            const r=button.getBoundingClientRect();const row=button.closest('.session-row').getBoundingClientRect();
            return {width:r.width,height:r.height,rowHeight:row.height,x:Math.round(r.left+r.width/2),y:Math.ceil(r.top+1),inside:r.top>=row.top&&r.bottom<=row.bottom};
          })()`);
          const more=await moreTarget();
          assert.equal(more.rowHeight,45,'normal row height is unchanged');
          assert.deepEqual([more.width,more.height,more.inside],[24,24,true],'ellipsis has a larger hit area within the same row');
          await evaluate('fixture.setPreferences(old=>({...old,density:"high"}))');
          await waitFor('document.querySelector(".shell-layout").dataset.density==="high"');
          const denseMore=await moreTarget();
          assert.deepEqual([denseMore.width,denseMore.height,denseMore.rowHeight,denseMore.inside],[24,24,40,true],'dense rows also retain their height and hit area');
          await evaluate('fixture.setPreferences(old=>({...old,density:"low"}))');
          await waitFor('document.querySelector(".shell-layout").dataset.density==="low"');
          win.webContents.sendInputEvent({type:'mouseMove',x:more.x,y:more.y});
          await waitFor('getComputedStyle(document.querySelector("[data-session-id=coding] .session-row-more")).backgroundColor!=="rgba(0, 0, 0, 0)"');
          win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,x:more.x,y:more.y});
          win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,x:more.x,y:more.y});
          await waitFor('document.querySelector("[role=menu]")');
          assert.equal(await evaluate('fixture.selections'),0,'edge click opens the menu without selecting the row');
          win.webContents.sendInputEvent({type:'mouseMove',x:500,y:100});
          await waitFor('(()=>{const b=document.querySelector("[data-session-id=coding] .session-row-more");return b.getAttribute("aria-expanded")==="true" && !b.matches(":hover") && getComputedStyle(b).backgroundColor!=="rgba(0, 0, 0, 0)"})()');
          await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          await waitFor('!document.querySelector("[role=menu]")');
          const scrollbar = await evaluate(`(()=>{
            const list=document.getElementById('sessions-list');
            list.scrollTop=0;
            const r=list.getBoundingClientRect();
            return {color:getComputedStyle(list).scrollbarColor,width:list.offsetWidth-list.clientWidth,x:Math.floor(r.right-4),y:Math.ceil(r.top+8),filterTop:document.querySelector(".session-state-filter").getBoundingClientRect().top};
          })()`);
          if (process.env.ORKWORKS_CAPTURE_SIDEBAR) {
            await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
            const {writeFileSync}=await import('node:fs');
            writeFileSync(process.env.ORKWORKS_CAPTURE_SIDEBAR,(await win.webContents.capturePage()).toPNG());
          }
          assert.equal(scrollbar.color,'auto','Sessions uses the existing themed scrollbar rather than the inherited native color');
          assert.equal(scrollbar.width,8,'the scrollbar keeps its eight-pixel hit area');
          const {x,y}=scrollbar;
          win.webContents.sendInputEvent({type:'mouseDown',button:'left',clickCount:1,x,y});
          win.webContents.sendInputEvent({type:'mouseMove',x,y:y+30,modifiers:['leftbuttondown']});
          win.webContents.sendInputEvent({type:'mouseUp',button:'left',clickCount:1,x,y:y+30});
          await waitFor('document.getElementById("sessions-list").scrollTop>0');
          const anchors = await evaluate(`(()=>{
            const sidebar=document.querySelector('[data-shell-region=sessions]');
            const list=document.getElementById('sessions-list');
            const footer=sidebar.querySelector('footer');
            const recommendations=sidebar.querySelector('[data-shell-command=recommendations]');
            list.scrollTop=list.scrollHeight;
            return {recommendations:recommendations.getBoundingClientRect().bottom,list:list.getBoundingClientRect().top,
              listBottom:list.getBoundingClientRect().bottom,footer:footer.getBoundingClientRect().top,
              footerBottom:footer.getBoundingClientRect().bottom,sidebarBottom:sidebar.getBoundingClientRect().bottom,
              filterTop:sidebar.querySelector('.session-state-filter').getBoundingClientRect().top,
              scrolled:list.scrollTop>0};
          })()`);
          assert.ok(anchors.recommendations<=anchors.list,'navigation stays above history');
          assert.ok(anchors.listBottom<=anchors.footer,'history cannot cover Settings');
          assert.ok(anchors.footerBottom<=anchors.sidebarBottom,'footer stays in the viewport');
          assert.ok(anchors.scrolled,'long history actually scrolls');
          assert.equal(anchors.filterTop,scrollbar.filterTop,'State filter stays in view above scrolling history');
          await evaluate('fixture.setSessionOverrides({...Object.fromEntries(Array.from({length:40},(_,i)=>["history-"+(i+40),{lifecycle:"dead",status:"ended",sessionState:"closed"}])),other:{attention:"needs_you",capacityCheckPending:true,managedWorktree:{root:"/tmp/test",cleanupStatus:"removal_failed"}}})');
          await waitFor('document.querySelectorAll("#sessions-list .session-group-header").length===2');
          const pinnedHeading = async scroll => evaluate(`(()=>{
            const list=document.getElementById('sessions-list');list.scrollTop=${scroll};
            const r=list.getBoundingClientRect();
            return document.elementFromPoint(r.left+10,r.top+8)?.closest('.session-group-header')?.querySelector('.session-group-heading-label')?.textContent??null;
          })()`);
          assert.equal(await pinnedHeading(200),'Active','the current group stays visible and shields the covered row');
          assert.equal(await pinnedHeading('list.scrollHeight'),'Earlier','the later group takes over as history scrolls');
          assert.equal(await evaluate(`(()=>{const select=document.querySelector('.session-state-filter select');const r=select.getBoundingClientRect();return document.elementFromPoint(r.left+r.width/2,r.top+r.height/2)===select})()`),true,'State filter remains unobscured and clickable');
          await evaluate('const list=document.getElementById("sessions-list");list.focus();list.scrollTop=list.scrollHeight');
          assert.equal(await evaluate('document.activeElement.id'),'sessions-list');
          await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowDown",bubbles:true}))');
          await waitFor('fixture.activeSessionId==="other"');
          assert.ok(await evaluate('document.querySelector("[data-session-id=other]").getBoundingClientRect().height>document.querySelector("[data-session-id=coding]").getBoundingClientRect().height'),'keyboard navigation reaches the expanded warning row');
          await waitFor(`(()=>{const row=document.querySelector('#sessions-list [data-selected="true"]').getBoundingClientRect();const panel=document.getElementById('sessions-list').getBoundingClientRect();const heading=document.elementFromPoint(panel.left+10,panel.top+8)?.closest('.session-group-header');return heading?.querySelector('.session-group-heading-label')?.textContent==='Active' && row.top>=heading.getBoundingClientRect().bottom && row.bottom<=panel.bottom})()`);
          await evaluate('document.querySelector("[data-shell-region=sessions] [data-shell-settings]").click()');
          assert.equal(await evaluate('fixture.settingsOpened'),1);
          await evaluate('document.querySelector("[data-shell-region=sessions] [data-shell-create]").click()');
          assert.equal(await evaluate('fixture.sessionsCreated'),1);
          await evaluate('document.querySelector(".titlebar-switch-button").click()');
          await waitFor('document.querySelector(".workspace-history-other-folder")');
          const picker = await evaluate(`(()=>{const r=document.querySelector('.workspace-history-panel').getBoundingClientRect();const sidebar=document.querySelector('[data-shell-region=sessions]').getBoundingClientRect();return {x:r.x,right:r.right,y:r.y,bottom:r.bottom,sidebarRight:sidebar.right};})()`);
          assert.ok(picker.y>=0&&picker.bottom<=700&&picker.x>=0&&picker.right<=picker.sidebarRight,'workspace switcher stays inside the sidebar viewport');
          await evaluate('document.querySelector(".titlebar-switch-button").click()');
          await click('recommendations');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          assert.equal(await evaluate('fixture.selections'),1,'sidebar utility navigation preserves the keyboard-selected session');
          await click('recommendations');
          await click('recommendations');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          await click('sessions');
          await waitFor('!document.querySelector("[data-shell-region=sessions]")');
          await evaluate('fixture.command("recommendations")');
          await waitFor('!document.querySelector("[data-shell-region=utility]")');
          assert.ok(await evaluate('document.activeElement===document.querySelector("[data-shell-region=rail] [data-shell-command=recommendations]")'),'collapsed sidebar returns focus to its visible rail control');
          await click('sessions');
          await waitFor('document.querySelector("[data-shell-region=sessions]")');
          await click('recommendations');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          await evaluate('document.querySelector("[data-shell-return]").click()');
          await waitFor('document.querySelector("[data-shell-region=terminal]")');
          assert.equal(await evaluate('document.activeElement.tagName'),'SUMMARY','responsive target loss returns to the visible workspace summary');
          await win.setContentSize(1280,700);
          await waitFor('document.querySelector("[data-shell-region=sessions]")');
          await click('sessions');
          await waitFor('!document.querySelector("[data-shell-region=sessions]")');
          await evaluate('document.querySelector(".shell-navigation-menu summary").click()');
          assert.equal(await evaluate(`(()=>{const picker=document.createElement('div');picker.className='workspace-picker-screen';document.body.append(picker);const r=document.querySelector('.shell-navigation-popover').getBoundingClientRect();const covered=document.elementFromPoint(r.x+10,r.y+10)?.closest('.workspace-picker-screen')===picker;picker.remove();return covered;})()`),true,'full-screen picker covers an open shell menu');
          assert.ok(await evaluate('document.querySelector(".shell-navigation-menu [data-shell-command=recommendations]").getClientRects().length>0'),'hidden sidebar retains reachable navigation');
          await evaluate('const summary=document.querySelector(".shell-navigation-menu summary");summary.focus();summary.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          assert.equal(await evaluate('document.querySelector(".shell-navigation-menu").open'),false,'Escape dismisses the fallback menu');
          assert.equal(await evaluate('document.activeElement.tagName'),'SUMMARY','menu dismissal restores trigger focus');
          await evaluate('document.querySelector(".shell-navigation-menu summary").click()');
          await evaluate('const button=document.querySelector(".shell-navigation-menu [data-shell-command=recommendations]");button.focus();button.click()');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          assert.equal(await evaluate('document.querySelector(".shell-navigation-menu").open'),false,'choosing a utility dismisses the menu');
          await evaluate('fixture.command("recommendations")');
          await waitFor('!document.querySelector("[data-shell-region=utility]")');
          assert.equal(await evaluate('document.activeElement.tagName'),'SUMMARY','utility return focuses the dismissed menu trigger');
          for (const action of ['[data-shell-settings]', '[data-shell-create]']) {
            await evaluate('document.querySelector(".shell-navigation-menu summary").click()');
            await evaluate('document.querySelector(".shell-navigation-menu '+action+'").click()');
            assert.equal(await evaluate('document.querySelector(".shell-navigation-menu").open'),false,'dialog actions dismiss the menu');
          }
          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await click('sessions');
          await waitFor('document.getElementById("sessions-list")===document.activeElement');
          assert.ok(await evaluate('document.querySelector("[data-shell-region=sessions] [data-shell-settings]").getBoundingClientRect().bottom<=innerHeight'),'compact footer remains reachable');
          await evaluate('document.querySelector(".titlebar-switch-button").focus();document.querySelector(".titlebar-switch-button").click()');
          await waitFor('document.querySelector(".workspace-history-other-folder")');
          await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=sessions]")'),true,'Escape closes the workspace picker without leaving compact Sessions');
        } else if (scenario === 'workspace-navigation') {
          await evaluate('window.orkworks.getWorkspaceHistory=async()=>({pinned:["/archive/other"],recent:["/tmp/test","/tmp/other"],diagnostic:null})');
          await click('sessions');
          await waitFor('!document.querySelector("[data-shell-region=sessions]")');
          const switcher = 'document.querySelector(".titlebar-switch-button")';
          const openPicker = async () => {
            await evaluate('document.querySelector(".shell-navigation-menu summary").click()');
            assert.equal(await evaluate(switcher + '.getAttribute("aria-expanded")'), 'false');
            await evaluate(switcher + '.click()');
            await waitFor('document.querySelector(".workspace-history-row-open:not(:disabled)")');
            assert.equal(await evaluate(switcher + '.getAttribute("aria-expanded")'), 'true');
            assert.equal(await evaluate(`document.getElementById(${switcher}.getAttribute("aria-controls"))?.matches(".workspace-history-panel")`), true);
          };
          await openPicker();
          assert.deepEqual(await evaluate(`Array.from(document.querySelectorAll(".workspace-history-row-open"), button => ({
            path: button.title,
            showsPath: button.innerText.includes(button.title),
          }))`), [
            { path: '/archive/other', showsPath: true },
            { path: '/tmp/test', showsPath: false },
            { path: '/tmp/other', showsPath: true },
          ], 'locations distinguish duplicate labels across Pinned and Recent');
          const press = keyCode => {
            win.webContents.sendInputEvent({type:'keyDown',keyCode});
            win.webContents.sendInputEvent({type:'keyUp',keyCode});
          };
          const otherRow = `document.querySelector('.workspace-history-row-open[title="/tmp/other"]')?.closest('li')`;
          const otherAction = label => `${otherRow}?.querySelector('button[aria-label="${label}"]')`;
          const focusAction = label => evaluate(otherAction(label)+'.focus()');
          const focusedAction = label => evaluate(otherAction(label)+'===document.activeElement');
          const otherFolderFocused = 'document.activeElement.matches(".workspace-history-other-folder")';
          assert.equal(await evaluate(`(() => {
            const current = document.querySelector('.workspace-history-row-open[title="/tmp/test"]');
            return current.disabled && current.closest('li').querySelectorAll('.workspace-history-row-action:enabled').length === 2;
          })()`), true, 'the current workspace keeps Pin and Remove available');
          await focusAction('Pin workspace');
          assert.equal(await focusedAction('Pin workspace'),true,'the fixture starts on Pin workspace');
          press('Space');
          await waitFor('fixture.pins===1');
          await waitFor(otherAction('Unpin workspace'));
          assert.equal(await focusedAction('Unpin workspace'),true,'pinning keeps focus on the moved row');
          assert.equal(await evaluate('document.querySelector(".shell-navigation-menu").open'),true,'pinning preserves outer menu');
          press('Space');
          await waitFor(otherAction('Pin workspace'));
          assert.equal(await focusedAction('Pin workspace'),true,'unpinning keeps focus on the moved row');
          await evaluate('fixture.deferWorkspacePin=true');
          press('Space');
          await waitFor('typeof fixture.finishWorkspacePin==="function"');
          press('Tab');
          await waitFor(otherAction('Remove from history')+'===document.activeElement');
          press('Tab');
          await waitFor(otherFolderFocused);
          await evaluate('fixture.finishWorkspacePin()');
          await waitFor(otherAction('Unpin workspace'));
          assert.equal(await evaluate(otherFolderFocused),true,'a late result leaves the new control focused');
          await focusAction('Remove from history');
          press('Space');
          await waitFor('!('+otherRow+')');
          assert.equal(await evaluate(otherFolderFocused),true,'removing the focused row moves focus to Open other folder');
          await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          await waitFor('!document.querySelector(".workspace-history-panel")');
          assert.equal(await evaluate(switcher + '.getAttribute("aria-expanded")'), 'false');
          assert.equal(await evaluate(switcher + '.hasAttribute("aria-controls")'), false);
          assert.equal(await evaluate('document.activeElement.className'),'titlebar-switch-button','nested Escape returns focus to workspace switcher');
          assert.equal(await evaluate('document.querySelector(".shell-navigation-menu").open'),true,'nested Escape preserves outer disclosure');
          await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          assert.equal(await evaluate('document.querySelector(".shell-navigation-menu").open'),false,'second Escape dismisses outer disclosure');
          await openPicker();
          await evaluate(`document.querySelector('.workspace-history-row-open[title="/archive/other"]').click()`);
          await waitFor('fixture.workspaceOpens===1');
          assert.equal(await evaluate('fixture.openedWorkspacePath'), '/archive/other');
          assert.equal(await evaluate('document.querySelector(".shell-navigation-menu").open'),false,'workspace selection dismisses outer menu');
          await openPicker();
          await evaluate('const other=document.querySelector(".workspace-history-other-folder");other.focus();other.click()');
          assert.equal(await evaluate('document.querySelector(".shell-navigation-menu").open'),false,'Open other workspace dismisses outer menu even if dialog is cancelled');
          assert.equal(await evaluate('document.activeElement.tagName'),'SUMMARY','cancelled workspace dialog retains a visible focus target');
          await evaluate('document.querySelector(".shell-navigation-menu summary").click();fixture.advanceWorkspace()');
          await waitFor('fixture.workspaceGeneration===2');
          assert.equal(await evaluate('document.querySelector(".shell-navigation-menu").open'),false,'programmatic workspace generation also dismisses menu');

          await evaluate('window.orkworks.getWorkspaceHistory=async()=>{throw new Error("history read failed")};');
          await evaluate('document.querySelector(".shell-navigation-menu summary").click(); document.querySelector(".titlebar-switch-button").click()');
          await waitFor('fixture.workspaceHistoryError==="Couldn\'t load workspace history."');
          assert.equal(await evaluate('!!document.querySelector(".workspace-history-empty")'), false, 'unreadable history is not reported as empty');
          const folderOpens = await evaluate('fixture.workspaceFolderOpens');
          await evaluate('document.querySelector(".workspace-history-other-folder").click()');
          await waitFor(`fixture.workspaceFolderOpens===${folderOpens + 1}`);

          await evaluate(`fixture.workspaceHistoryError=null; fixture.retryHistoryReads=0;
            window.orkworks.getWorkspaceHistory=async()=> {
              if (++fixture.retryHistoryReads===1) throw new Error("history read failed");
              return new Promise(resolve=>{fixture.finishRetryHistory=resolve});
            };`);
          await evaluate('document.querySelector(".shell-navigation-menu summary").click(); document.querySelector(".titlebar-switch-button").click()');
          await waitFor('fixture.workspaceHistoryError!==null');
          const retryHistory = 'document.querySelector(".workspace-history-retry")';
          assert.equal(await evaluate(retryHistory + '?.textContent.trim()'), 'Retry history');
          await evaluate(retryHistory + '.focus(); ' + retryHistory + '.click()');
          await waitFor('typeof fixture.finishRetryHistory==="function"');
          assert.equal(await evaluate(retryHistory + '===document.activeElement'), true);
          assert.equal(await evaluate(retryHistory + '.getAttribute("aria-disabled")'), 'true');
          await evaluate(retryHistory + '.click()');
          assert.equal(await evaluate('fixture.retryHistoryReads'), 2, 'repeat clicks do not start another read');
          assert.equal(await evaluate('!!document.querySelector(".workspace-history-other-folder:enabled")'), true);
          await evaluate('fixture.finishRetryHistory({pinned:["/tmp/recovered"],recent:[],diagnostic:null})');
          await waitFor(`document.querySelector('.workspace-history-row-open[title="/tmp/recovered"]')`);
          assert.equal(await evaluate('!!'+retryHistory), false);
          await waitFor(otherFolderFocused);
        } else if (scenario === 'short-sidebar') {
          await win.setContentSize(1280,500);
          win.webContents.setZoomFactor(2);
          await evaluate('document.getElementById("root").style.height="calc(100vh - 38px)"');
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await click('sessions');
          await waitFor('document.querySelector("[data-shell-region=sessions]")');
          assert.equal(await evaluate('getComputedStyle(document.querySelector("[data-shell-region=sessions]")).overflowY'),'auto','short sidebar offers user scrolling');
          for (const selector of ['[data-shell-command=recommendations]', '[data-shell-settings]']) {
            const visible=await evaluate(`(()=>{const b=document.querySelector('[data-shell-region=sessions] ${selector}');b.scrollIntoView({block:'center'});const r=b.getBoundingClientRect();return r.top>=0&&r.bottom<=innerHeight&&document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)?.closest('button')===b;})()`);
            assert.ok(visible,'short zoomed sidebar keeps '+selector+' reachable');
          }
          assert.ok(await evaluate('document.querySelector("[data-shell-region=sessions]").scrollTop>0'),'footer reached by scrolling sidebar');
          await evaluate('fixture.setPreferences(old=>({...old,density:"high"}))');
          await waitFor('document.querySelector(".shell-layout").dataset.density==="high"');
          await evaluate('document.querySelector("[data-session-id=other] .session-row-select").click()');
          await waitFor('fixture.activeSessionId==="other"');
          const clipped = await evaluate(`(() => {
            const sidebar = document.querySelector('[data-shell-region=sessions]');
            const list = document.getElementById('sessions-list');
            // Stress the nested scrollports with enough inner height for a whole row.
            list.parentElement.style.minHeight = '180px';
            list.focus({ preventScroll: true });
            list.scrollTop = 0;
            sidebar.scrollTop = 0;
            const row = list.querySelector('[data-session-id=coding]');
            const r = row.getBoundingClientRect(), l = list.getBoundingClientRect(), s = sidebar.getBoundingClientRect();
            return { inList: r.top >= l.top + parseFloat(getComputedStyle(list).scrollPaddingTop) &&
              r.bottom + parseFloat(getComputedStyle(row).scrollMarginBottom) <= l.bottom,
              clipped: r.top < s.top || r.bottom > Math.min(s.bottom, innerHeight), row: r.toJSON(), list: l.toJSON(), sidebar: s.toJSON() };
          })()`);
          assert.ok(clipped.inList && clipped.clipped, 'selected target must be inside list but outside sidebar: ' + JSON.stringify(clipped));
          await evaluate('document.getElementById("sessions-list").dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowUp",bubbles:true,cancelable:true}))');
          await waitFor(`(() => {
            const row = document.querySelector('[data-session-id=coding][data-selected=true]');
            const sidebar = document.querySelector('[data-shell-region=sessions]');
            const r = row?.getBoundingClientRect(), s = sidebar.getBoundingClientRect();
            return r && r.top >= s.top && r.bottom <= Math.min(s.bottom, innerHeight);
          })()`);
        } else if (scenario === 'sessions-toggle') {
          await click('sessions');
          await waitFor('!document.querySelector("[data-shell-region=sessions]")');
          await click('sessions');
          await waitFor('document.getElementById("sessions-list")===document.activeElement');
          await click('sessions');
          await waitFor('!document.querySelector("[data-shell-region=sessions]")');
          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await click('sessions');
          await waitFor('document.getElementById("sessions-list")===document.activeElement');
          await click('sessions');
          await waitFor('document.querySelector("[data-shell-region=terminal]")');
          assert.equal(await evaluate('document.activeElement.dataset.shellCommand'),'sessions','repeated Sessions returns focus to its remounted invoker');
          for (const close of ['back','escape']) {
            await click('sessions');
            await waitFor('document.getElementById("sessions-list")===document.activeElement');
            if (close==='back') await evaluate('document.querySelector("[data-shell-return]").click()');
            else await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
            await waitFor('document.querySelector("[data-shell-region=terminal]")');
            assert.equal(await evaluate('document.activeElement.dataset.shellCommand'),'sessions','closing compact Sessions restores its invoker');
          }
          await evaluate('fixture.setEmpty(true)');
          await waitFor('!document.getElementById("sessions-list")');
          await click('sessions');
          await waitFor('document.querySelector("[data-shell-region=sessions]")');
          assert.equal(await evaluate('document.activeElement.textContent'),'Sessions','empty compact Sessions focuses its heading');
          assert.equal(await evaluate('document.querySelector("[data-shell-region=sessions] .empty-state-text").textContent'),'No sessions yet. Select New session to get started.');
          await evaluate('document.querySelector("[data-shell-return]").click()');
          await waitFor('document.querySelector("[data-shell-region=terminal]")');
          assert.equal(await evaluate('document.activeElement.dataset.shellCommand'),'sessions','empty page returns to Sessions invoker');
        } else if (scenario === 'session-group-context') {
          const ago = days => new Date(Date.now() - days * 24 * 60 * 60 * 1000).toISOString();
          const history = days => ({lifecycle:'dead',status:'ended',sessionState:'closed',lastActivityAt:ago(days)});
          const initial = {
            coding:{branch:'feature/first',worktreeBinding:{root:'/parent/task-tree',commonDir:'/repo/.git'}},
            other:{attention:'needs_you',branch:'feature/second'},
            'extra-0':history(0), 'extra-1':history(2), 'extra-2':history(3), 'extra-3':history(20),
          };
          await evaluate(`fixture.setExtraActionCount(4);fixture.setSessionOverrides(${javascriptLiteral(initial)})`);
          await waitFor('document.querySelectorAll("#sessions-list [data-session-id]").length===6');
          const counts = () => evaluate(`[...document.querySelectorAll('.session-group-heading')].map(h=>[h.getAttribute('aria-label'),h.querySelector('.session-group-count')?.textContent])`);
          const allCounts = [['Active: 2 sessions shown','2 shown'],['Today: 1 session shown','1 shown'],['This week: 2 sessions shown','2 shown'],['Earlier: 1 session shown','1 shown']];
          assert.deepEqual(await counts(), allCounts);
          const rowIds = () => evaluate('[...document.querySelectorAll("#sessions-list [data-session-id]")].map(row=>row.dataset.sessionId)');
          const initialOrder = await rowIds();
          const initialHeight = await evaluate('document.querySelector("[data-session-id=coding]").getBoundingClientRect().height');
          assert.equal(await evaluate('document.querySelector("[data-session-id=coding] .session-row-select").getAttribute("aria-description")'), 'Recorded branch: feature/first; Recorded worktree: task-tree');
          assert.equal(await evaluate('document.querySelector("[data-session-id=coding] .session-row-label").title'), 'coding\nRecorded branch: feature/first; Recorded worktree: task-tree');
          await evaluate('fixture.contextRow=document.querySelector("[data-session-id=coding]");document.getElementById("sessions-list").focus()');
          await evaluate(`fixture.setSessionOverrides(${javascriptLiteral({...initial,coding:{branch:'feature/renamed',worktreeBinding:{root:'/parent/next-tree',commonDir:'/repo/.git'}}})})`);
          await waitFor('document.querySelector("[data-session-id=coding] .session-row-select").getAttribute("aria-description")?.includes("next-tree")');
          assert.equal(await evaluate('document.querySelector("[data-session-id=coding]")===fixture.contextRow'), true, 'location refresh preserves row identity');
          assert.deepEqual(await rowIds(), initialOrder);
          assert.equal(await evaluate('document.querySelector("[data-session-id=coding]").getBoundingClientRect().height'), initialHeight);
          assert.equal(await evaluate('document.activeElement.id'), 'sessions-list');
          assert.equal(await evaluate('fixture.activeSessionId'), 'coding');
          assert.equal(await evaluate('fixture.selections'), 0);
          const filter = value => evaluate(`(()=>{const select=document.querySelector('.session-state-filter select');select.focus();select.value=${javascriptLiteral(value)};select.dispatchEvent(new Event('change',{bubbles:true}));})()`);
          await filter('closed');
          await waitFor('document.querySelectorAll("#sessions-list [data-session-id]").length===4');
          assert.deepEqual(await counts(), allCounts.slice(1));
          await evaluate('fixture.setSessionSourceStatus("partial")');
          await waitFor('document.querySelector(".session-status-overview").textContent.includes("Partial")');
          assert.deepEqual(await counts(), allCounts.slice(1), 'counts describe shown rows, never missing history');
          assert.equal(await evaluate('fixture.activeSessionId'), 'coding');
          await click('jump-to-session');
          await waitFor('document.querySelectorAll("#session-jump-results [role=option]").length===6');
          assert.equal(await evaluate('!!document.querySelector("#session-jump-coding")'), true, 'Jump to Session searches all loaded sessions regardless of sidebar filter');
          await evaluate('fixture.command("terminal")');
          await waitFor('!document.querySelector(".session-jump-dialog")');
          await evaluate('fixture.setSessionSourceStatus("ready");fixture.setPreferences(old=>({...old,sessionsWidth:200}))');
          await waitFor('document.querySelector("[data-shell-region=sessions]").getBoundingClientRect().width<=201');
          assert.equal(await evaluate(`[...document.querySelectorAll('.session-group-heading')].every(h=>h.scrollWidth<=h.clientWidth && Math.abs(h.getBoundingClientRect().height-parseFloat(getComputedStyle(h).lineHeight))<1)`), true, 'compact counts keep the existing single-line header geometry');
          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await click('sessions');
          await waitFor('document.querySelector(".session-state-filter select")?.value==="closed"');
          assert.deepEqual(await counts(), allCounts.slice(1));
          assert.equal(await evaluate('fixture.selections'), 0);
          assert.deepEqual(await evaluate('fixture.resumed'), []);
          assert.deepEqual(await evaluate('fixture.errors'), []);
        } else if (scenario === 'session-attention-filter') {
          await evaluate('fixture.setExtraActionCount(4);fixture.setSessionOverrides({other:{attention:"needs_you",attentionReason:"approval"},"extra-0":{attention:"blocked"},"extra-1":{attention:"failed"},"extra-2":{attention:"capped"},"extra-3":{lifecycle:"dead",sessionState:"closed",attention:"needs_you"}})');
          await waitFor('document.querySelectorAll("#sessions-list [data-session-id]").length===6');
          const filter = value => evaluate(`(()=>{const select=document.querySelector('.session-state-filter select');select.focus();select.value=${javascriptLiteral(value)};select.dispatchEvent(new Event('change',{bubbles:true}));})()`);
          const ids = () => evaluate('[...document.querySelectorAll("#sessions-list [data-session-id]")].map(row=>row.dataset.sessionId)');
          assert.equal(await evaluate('document.querySelector(".session-state-filter option[value=attention]").textContent'), 'Needs attention');
          const overviewCounts = () => evaluate(`Object.fromEntries([...document.querySelectorAll('.session-status-overview [data-session-status] strong')].map(el=>[el.parentElement.dataset.sessionStatus,Number(el.textContent)]))`);
          assert.deepEqual(await overviewCounts(), {working:0,attention:3,idle:1,capped:1,other:0});
          const overviewButton = 'button[data-session-status=attention]';
          const assertFilterRow = async () => {
            const layout = await evaluate(`(()=>{
              const overview=document.querySelector('.session-status-overview');
              const select=document.querySelector('.session-state-filter select');
              const box=select.getBoundingClientRect(), pane=overview.getBoundingClientRect();
              const center=r=>r.top+r.height/2;
              const items=[...overview.querySelectorAll('button,select,[data-session-status]')].filter(el=>el.checkVisibility());
              return {aligned:items.every(el=>Math.abs(center(el.getBoundingClientRect())-center(box))<2),
                contained:items.every(el=>{const r=el.getBoundingClientRect();return r.left>=pane.left-1&&r.right<=pane.right+1}),
                overflow:overview.scrollWidth>overview.clientWidth+1, width:box.width};
            })()`);
            assert.ok(layout.aligned && layout.contained && !layout.overflow && layout.width>=100,
              'State, attention and visible counts share one row: '+JSON.stringify(layout));
          };
          await evaluate('fixture.setPreferences(old=>({...old,sessionsWidth:200}))');
          await waitFor('document.querySelector("[data-shell-region=sessions]").getBoundingClientRect().width===200');
          await assertFilterRow();
          await captureReplay('session-overview-wide');
          const key = keyCode => {
            win.webContents.sendInputEvent({type:'keyDown',keyCode});
            if (keyCode==='Enter') win.webContents.sendInputEvent({type:'char',keyCode:String.fromCharCode(13)});
            win.webContents.sendInputEvent({type:'keyUp',keyCode});
          };
          await evaluate('document.querySelector("[data-counts-more]").focus()');
          key('Enter');
          await waitFor('document.querySelector("[data-session-status=working]").checkVisibility()');
          await captureReplay('session-counts-open');
          key('Tab');
          await waitFor('document.activeElement.matches(".session-status-overview .shell-toolbar-commands")');
          key('Escape');
          await waitFor('document.activeElement.matches("[data-counts-more][aria-expanded=false]")');
          assert.equal(await evaluate('fixture.selections'),0);
          assert.match(await evaluate(`document.querySelector(${javascriptLiteral(overviewButton)}).getAttribute('aria-label')`), /1 needing input.*1 blocked.*1 failed/);
          await evaluate(`document.querySelector(${javascriptLiteral(overviewButton)}).focus()`);
          assert.equal(await evaluate(`document.querySelector(${javascriptLiteral(overviewButton)}).tabIndex`), 0, 'native filter button participates in keyboard traversal');
          assert.equal(await evaluate(`document.querySelector(${javascriptLiteral(overviewButton)})===document.activeElement`), true);
          await evaluate(`document.querySelector(${javascriptLiteral(overviewButton)}).click()`);
          await waitFor('document.querySelector(".session-state-filter select").value==="attention"');
          assert.equal(await evaluate(`document.querySelector(${javascriptLiteral(overviewButton)})===document.activeElement`), true);
          assert.equal(await evaluate(`document.querySelector(${javascriptLiteral(overviewButton)}).getAttribute('aria-pressed')`), 'true');
          await evaluate(`document.querySelector(${javascriptLiteral(overviewButton)}).click()`);
          await waitFor('document.querySelector(".session-state-filter select").value==="all"');
          assert.equal(await evaluate('fixture.selections'), 0);
          await evaluate('fixture.setSessionSourceStatus("partial")');
          await waitFor('document.querySelector(".session-status-overview").textContent.includes("Partial")');
          assert.deepEqual(await overviewCounts(), {working:0,attention:3,idle:1,capped:1,other:0});
          assert.match(await evaluate(`document.querySelector(${javascriptLiteral(overviewButton)}).getAttribute('aria-label')`), /partial/i);
          for (const status of ['loading','unavailable']) {
            await evaluate(`fixture.setSessionSourceStatus(${javascriptLiteral(status)})`);
            await waitFor(`document.querySelector('.session-status-overview').textContent.toLowerCase().includes(${javascriptLiteral(status)})`);
            assert.deepEqual(await overviewCounts(), {}, 'unknown source must not invent counts');
            assert.match(await evaluate(`document.querySelector(${javascriptLiteral(overviewButton)}).getAttribute('aria-label')`), /^Needs attention\b/, 'accessible name retains the visible button label');
            assert.equal(await evaluate(`document.querySelector(${javascriptLiteral(overviewButton)})===document.activeElement`), true, 'readiness does not remove focused filter shortcut');
          }
          await evaluate('fixture.setSessionSourceStatus("ready");fixture.setBackendStatus("unreachable")');
          await waitFor('document.querySelector(".session-status-overview").textContent.includes("unavailable")');
          assert.deepEqual(await overviewCounts(), {});
          await evaluate('fixture.setBackendStatus("connected")');
          await waitFor('document.querySelector("button[data-session-status=attention] strong")?.textContent==="3"');
          await filter('attention');
          await waitFor('document.querySelectorAll("#sessions-list [data-session-id]").length===3');
          assert.deepEqual(await ids(), ['other','extra-0','extra-1']);
          assert.equal(await evaluate('fixture.activeSessionId'), 'coding');
          assert.equal(await evaluate('fixture.selections'), 0, 'filtering does not select or acknowledge a session');
          assert.deepEqual(await evaluate('fixture.resumed'), []);
          assert.equal(await evaluate('document.activeElement.getAttribute("aria-label")'), 'Session state');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=terminal]")'), true);
          await click('jump-to-session');
          await waitFor('document.querySelectorAll("#session-jump-results [role=option]").length>=4');
          assert.match(await evaluate('document.querySelector(".session-jump-scope").textContent'), /All loaded sessions/);
          assert.equal(await evaluate('!!document.querySelector("#session-jump-coding") && !!document.querySelector("#session-jump-other") && !!document.querySelector("#session-jump-extra-0") && !!document.querySelector("#session-jump-extra-1")'), true);
          await evaluate('fixture.command("terminal")');
          await waitFor('!document.querySelector(".session-jump-dialog") && fixture.runtime()?.terminal.textarea===document.activeElement');
          await evaluate('document.getElementById("sessions-list").focus()');
          assert.equal(await evaluate('document.activeElement.id'), 'sessions-list');
          await evaluate('fixture.setSessionSourceStatus("partial");fixture.setSessionOverrides({})');
          await waitFor('!document.getElementById("sessions-list")');
          assert.equal(await evaluate('document.activeElement.getAttribute("aria-label")'), 'Session state', 'losing the last matching row returns keyboard focus to State');
          assert.match(await evaluate('document.querySelector(".session-list-panel").textContent'), /No matching sessions in the loaded list/);
          assert.equal(await evaluate('fixture.activeSessionId'), 'coding');
          await evaluate('fixture.setSessionSourceStatus("ready");fixture.setSessionOverrides({other:{attention:"blocked"}})');
          await waitFor('document.querySelectorAll("#sessions-list [data-session-id]").length===1');
          await evaluate('fixture.command("terminal")');
          await waitFor('fixture.runtime()?.terminal.textarea===document.activeElement');
          await evaluate('fixture.setSessionSourceStatus("unavailable");fixture.setSessionOverrides({})');
          await waitFor('!document.getElementById("sessions-list")');
          assert.equal(await evaluate('fixture.runtime()?.terminal.textarea===document.activeElement'), true, 'empty attention view never steals terminal focus');
          await evaluate('fixture.setSessionSourceStatus("ready");fixture.setSessionOverrides({other:{attention:"blocked"}})');
          await waitFor('document.querySelectorAll("#sessions-list [data-session-id]").length===1');
          await win.setContentSize(1000,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="medium"');
          assert.deepEqual(await ids(), ['other']);
          assert.equal((await overviewCounts()).attention, 1);
          assert.equal(await evaluate('(()=>{const el=document.querySelector(".session-status-overview");return el.scrollWidth<=el.clientWidth})()'), true);
          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await click('sessions');
          await waitFor('document.querySelector(".session-state-filter select")?.value==="attention"');
          assert.deepEqual(await ids(), ['other']);
          assert.equal((await overviewCounts()).attention, 1);
          await waitFor('document.querySelector("[data-session-status=working]").checkVisibility() && !document.querySelector("[data-counts-more]")');
          await assertFilterRow();
          const metadataBelowTitle = () => evaluate(`(()=>{
            const row=document.querySelector('[data-session-id=other]');
            return row.querySelector('.session-row-label').getBoundingClientRect().bottom <=
              row.querySelector('.session-row-secondary').getBoundingClientRect().top;
          })()`);
          assert.equal(await metadataBelowTitle(), false, 'the wide Sessions page retains inline metadata');
          await captureReplay('session-overview-compact');
          win.webContents.setZoomFactor(2);
          await waitFor('innerWidth===320 && document.querySelector("[data-counts-more]")');
          await assertFilterRow();
          assert.ok(await evaluate(`(()=>{
            const summary=document.querySelector('.shell-actions-counts');
            return summary.offsetHeight<=26 && summary.scrollWidth<=summary.clientWidth &&
              summary.querySelectorAll('svg').length===2 && summary.title.includes('Recommendations');
          })()`),'separate workspace counts fit one row at 200% zoom');
          assert.equal(await metadataBelowTitle(), true, 'zooming to 320 CSS pixels gives the title its own line');
          await captureReplay('session-overview-zoom');
          win.webContents.setZoomFactor(1);
          await waitFor('innerWidth===640');
          assert.equal(await evaluate('fixture.selections'), 0);
          await evaluate('fixture.advanceWorkspace()');
          await waitFor('!document.querySelector("[data-shell-region=sessions]")');
          await click('sessions');
          await waitFor('document.querySelector(".session-state-filter select")?.value==="all"');
          assert.equal(await evaluate('fixture.selections'), 0);
          await evaluate('fixture.setEmpty(true)');
          await waitFor('document.querySelector("button[data-session-status=attention] strong")?.textContent==="0"');
          assert.deepEqual(await overviewCounts(), {working:0,attention:0,idle:0,capped:0,other:0});
          await evaluate('fixture.setSessionSourceStatus("partial")');
          await waitFor('document.querySelector(".session-status-overview").textContent.includes("Partial")');
          assert.equal((await overviewCounts()).attention, 0, 'zero known only in explicitly partial data');
          await win.setContentSize(1280,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="wide"');
          await evaluate('fixture.setPreferences(old=>({...old,sessionsWidth:200}));fixture.setEmpty(false);fixture.setSessionState({attention:"needs_you"});fixture.setExtraActionCount(120);fixture.setSessionOverrides({})');
          await waitFor('document.querySelector("button[data-session-status=attention] strong")?.textContent==="122"');
          await filter('attention');
          await assertFilterRow();
          assert.equal(await evaluate('getComputedStyle(document.querySelector("button[data-session-status=attention] strong"),"::after").content'), '"+"');
          await captureReplay('session-overview-partial');
          assert.deepEqual(await evaluate('fixture.errors'), []);
        } else if (scenario === 'sessions-queued-arrows') {
          await evaluate('fixture.setExtraActionCount(6);fixture.setSessionState({sessionState:"active",sessionActionToken:"fixture-token"})');
          await waitFor('document.querySelectorAll("#sessions-list [data-session-id]").length===8');
          const ids = await evaluate('[...document.querySelectorAll("#sessions-list [data-session-id]")].map(row=>row.dataset.sessionId)');
          const selected = id => 'fixture.activeSessionId===' + JSON.stringify(id);
          const select = async id => {
            await evaluate('fixture.select('+JSON.stringify(id)+')');
            await waitFor(selected(id)+' && fixture.runtime()?.wrapper.style.visibility==="visible"');
            await evaluate('fixture.selections=0');
          };
          const burst = (keys, tail = '') => evaluate(`(async()=>{
            const list=document.getElementById('sessions-list');list.focus();
            for(const key of ${JSON.stringify(keys)}) {
              list.dispatchEvent(new KeyboardEvent('keydown',{key:key==='ShiftF10'?'F10':key,shiftKey:key==='ShiftF10',bubbles:true,cancelable:true}));
              // Chromium can run discrete-event microtasks between keydowns in one input task.
              await Promise.resolve();
            }
            ${tail}
          })()`);
          const settle = () => evaluate('new Promise(resolve=>setTimeout(resolve,0))');
          await select(ids[0]);
          const sockets = await evaluate('fixture.socketCount');
          await burst(['ArrowUp','ArrowDown','ArrowDown','ArrowDown','ArrowUp']);
          await waitFor(selected(ids[2])+' && fixture.runtime()?.wrapper.style.visibility==="visible"');
          assert.equal(await evaluate('fixture.selections'),1,'queued arrows commit only the final clamped destination');
          assert.equal(await evaluate('fixture.socketCount'),sockets+1,'intermediate live terminals are not attached');
          assert.equal(await evaluate('document.activeElement.id'),'sessions-list');
          await evaluate('fixture.selections=0');
          await burst(['ArrowDown','ArrowUp']);
          await settle();
          assert.equal(await evaluate('fixture.selections'),0,'opposite queued movements cancel without a selection');

          await select(ids.at(-1));
          await burst(['ArrowDown','ArrowUp','ArrowUp','ArrowDown']);
          await waitFor(selected(ids.at(-2)));
          assert.equal(await evaluate('fixture.selections'),1,'movement clamps at the lower boundary too');

          await select(ids[0]);
          await burst(['ArrowDown','Tab']);
          await waitFor(selected(ids[1]));
          assert.equal(await evaluate('fixture.selections'),1,'Tab commits the pending destination before leaving the list');

          await select(ids[2]);
          await burst(['ArrowDown','Enter']);
          await waitFor(selected(ids[3])+' && document.activeElement===fixture.runtime()?.terminal.textarea');
          assert.equal(await evaluate('fixture.selections'),1,'Enter flushes the intended destination before focusing its terminal');

          await evaluate('fixture.selections=0');
          await burst(['ArrowDown','ShiftF10']);
          await waitFor(selected(ids[4])+' && document.querySelector("[role=menu]")?.getAttribute("aria-label")==='+JSON.stringify('Actions for '+ids[4]));
          assert.equal(await evaluate('fixture.selections'),1,'keyboard menu targets the pending destination');
          await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          await waitFor('!document.querySelector("[role=menu]")');

          await select(ids[0]);
          await burst(['ArrowDown'], 'document.querySelector("#sessions-list [data-session-id='+ids[3]+'] .session-row-select").click()');
          await waitFor(selected(ids[3]));
          await settle();
          assert.equal(await evaluate('fixture.selections'),1,'a direct row click supersedes pending arrows');

          await select(ids[0]);
          await burst(['ArrowDown'], 'document.querySelector("[data-shell-settings]").focus()');
          assert.equal(await evaluate('document.activeElement.hasAttribute("data-shell-settings")'),true);
          await settle();
          assert.equal(await evaluate(selected(ids[0])),true,'a pending arrow must not select after focus leaves Sessions');
          assert.equal(await evaluate('fixture.selections'),0);

          await select(ids[0]);
          await burst(['ArrowDown'], 'fixture.flushBoundary(()=>fixture.advanceWorkspace())');
          await settle();
          assert.equal(await evaluate(selected(ids[0])),true,'workspace generation change cancels pending movement');
          assert.equal(await evaluate('fixture.selections'),0);

          await select(ids[0]);
          await burst(['ArrowDown'], 'fixture.flushBoundary(()=>fixture.select('+JSON.stringify(ids[4])+'))');
          await waitFor(selected(ids[4]));
          await settle();
          assert.equal(await evaluate('fixture.selections'),0,'an external selection supersedes pending arrows');

          await select(ids[0]);
          await burst(['ArrowDown'], 'fixture.flushBoundary(()=>{const f=document.querySelector(\'select[aria-label="Session state"]\');f.value="attention";f.dispatchEvent(new Event("change",{bubbles:true}))})');
          await waitFor('!document.getElementById("sessions-list")');
          await settle();
          assert.equal(await evaluate(selected(ids[0])),true,'filter change cancels pending movement');
          assert.equal(await evaluate('fixture.selections'),0);
          await evaluate('(()=>{const f=document.querySelector(\'select[aria-label="Session state"]\');f.value="all";f.dispatchEvent(new Event("change",{bubbles:true}))})()');
          await waitFor('!!document.getElementById("sessions-list")');

          const historical = ids.at(-1);
          await evaluate('fixture.setSessionOverrides('+JSON.stringify({[historical]:{lifecycle:'dead',status:'ended',sessionState:'closed',memoryState:'resumable',resumeStrategy:'exact',resumeOptions:[{strategy:'exact',available:true,label:'Exact',preferred:true}]}})+')');
          await waitFor('document.querySelector("#sessions-list [data-session-id='+historical+']").classList.contains("session-row--remembered")');
          await select(ids.at(-2));
          await burst(['ArrowDown','Tab']);
          await waitFor(selected(historical)+' && document.activeElement.matches("button[data-shell-resume]:enabled")');
          assert.deepEqual(await evaluate('fixture.resumed'),[],'Tab focuses the newly selected Resume action without resuming');
          await evaluate('fixture.setSessionOverrides({})');
          await waitFor('!document.querySelector("[data-shell-resume]")');

          await select(ids[0]);
          await burst(['ArrowDown','ArrowDown','ArrowDown','ArrowDown'],
            'fixture.flushBoundary(()=>fixture.setExtraActionCount(2));list.dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowDown",bubbles:true,cancelable:true}))');
          await settle();
          assert.equal(await evaluate(selected(ids[1])),true,'after a committed removal, the next arrow starts from the committed selection');
          assert.equal(await evaluate('fixture.selections'),1);
          await evaluate('fixture.setExtraActionCount(6)');
          await waitFor('document.querySelectorAll("#sessions-list [data-session-id]").length===8');

          await select(ids[0]);
          await burst(['ArrowDown','ArrowDown','ArrowDown','ArrowDown'],
            'fixture.flushBoundary(()=>fixture.setExtraActionCount(2));fixture.flushBoundary(()=>fixture.setExtraActionCount(6))');
          await settle();
          assert.equal(await evaluate(selected(ids[0])),true,'a removed target does not revive its old pending selection when reinserted');
          assert.equal(await evaluate('fixture.selections'),0);

          await select(ids[0]);
          await burst(['ArrowDown','ArrowDown','ArrowDown'], 'fixture.flushBoundary(()=>fixture.setExtraActionCount(0))');
          await waitFor('document.querySelectorAll("#sessions-list [data-session-id]").length===2');
          await settle();
          assert.equal(await evaluate(selected(ids[0])),true,'a removed pending target cannot become selected');
          assert.equal(await evaluate('fixture.selections'),0);
        } else if (scenario === 'sessions-browse') {
          const tab = (modifiers = []) => {
            win.webContents.sendInputEvent({type:'keyDown',keyCode:'Tab',modifiers});
            win.webContents.sendInputEvent({type:'keyUp',keyCode:'Tab',modifiers});
          };
          const assertSessionsTabOrder = async () => {
            tab();
            await waitFor('document.activeElement.hasAttribute("data-shell-settings")');
            tab(['shift']);
            await waitFor('document.activeElement.id==="sessions-list"');
          };
          await evaluate('fixture.setExtraActionCount(4);fixture.setSessionState({sessionState:"active",sessionActionToken:"fixture-token"})');
          await waitFor('document.querySelectorAll(".session-row-more").length===6');
          await evaluate('document.getElementById("sessions-list").focus()');
          await assertSessionsTabOrder();
          win.webContents.sendInputEvent({type:'keyDown',keyCode:'F10',modifiers:['shift']});
          win.webContents.sendInputEvent({type:'keyUp',keyCode:'F10',modifiers:['shift']});
          await waitFor('document.activeElement.matches("[role=menuitem]") && document.activeElement.textContent==="Close"');
          await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          await waitFor('document.activeElement.id==="sessions-list"');
          await evaluate('fixture.setExtraActionCount(80);fixture.setSessionOverrides(Object.fromEntries([["extra-0",{attention:"needs_you"}],...Array.from({length:79},(_,i)=>["extra-"+(i+1),{lifecycle:"dead",status:"ended",sessionState:"closed"}])]))');
          await waitFor('document.querySelectorAll("#sessions-list [data-session-id]").length===82 && document.querySelector("[data-actions-source=sessions] strong")?.textContent==="1"');
          const key = async name => evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:' + JSON.stringify(name) + ',bubbles:true}))');
          const paletteRows = await evaluate(`(() => {
            const root = document.documentElement;
            const previous = [root.getAttribute('data-theme'), root.getAttribute('data-palette')];
            const probe = document.createElement('span');
            probe.hidden = true;
            document.body.append(probe);
            const tokenColor = token => {
              probe.style.color = 'var(--' + token + ')';
              return getComputedStyle(probe).color;
            };
            try {
              const samples = [];
              for (const palette of fixture.appearancePalettes) {
                for (const mode of ['dark', 'light']) {
                  Object.assign(root.dataset, {theme: mode, palette});
                  const selected = document.querySelector('[data-session-id=coding]');
                  const attention = document.querySelector('[data-session-id=extra-0]');
                  const remembered = document.querySelector('[data-session-id=extra-1]');
                  const indicator = attention.querySelector('.status-indicator');
                  const label = attention.querySelector('.session-row-attention');
                  const selectedStyle = getComputedStyle(selected);
                  probe.style.boxShadow = 'inset 0 0 0 1px var(--border-default)';
                  samples.push({
                    palette, mode,
                    selection: [selectedStyle.backgroundColor, selectedStyle.boxShadow],
                    expectedSelection: [tokenColor('surface-3'), getComputedStyle(probe).boxShadow],
                    attention: [getComputedStyle(indicator).color, getComputedStyle(label).color],
                    expectedAttention: tokenColor('attention-needs-you'),
                    rememberedTitle: getComputedStyle(remembered.querySelector('.session-row-label')).color,
                    timestamp: getComputedStyle(remembered.querySelector('.session-row-time')).color,
                    selectedTime: getComputedStyle(selected.querySelector('.session-row-time')).color,
                    expectedMetadata: tokenColor('text-secondary'),
                    muted: tokenColor('text-muted'),
                    states: [
                      selected.querySelector('.session-row-select').getAttribute('aria-pressed'),
                      attention.querySelector('.session-row-select').getAttribute('aria-pressed'),
                      indicator.getAttribute('aria-label'), label.textContent,
                      remembered.classList.contains('session-row--remembered'),
                      getComputedStyle(remembered).opacity,
                    ],
                  });
                }
              }
              return samples;
            } finally {
              probe.remove();
              for (const [index, name] of ['data-theme', 'data-palette'].entries()) {
                if (previous[index] === null) root.removeAttribute(name);
                else root.setAttribute(name, previous[index]);
              }
            }
          })()`);
          assert.equal(paletteRows.length, 16);
          for (const sample of paletteRows) {
            const context = sample.palette + ' ' + sample.mode;
            assert.deepEqual(sample.selection, sample.expectedSelection, context + ' selected row');
            assert.deepEqual(sample.attention, [sample.expectedAttention, sample.expectedAttention], context + ' attention indicator and text');
            assert.equal(sample.rememberedTitle, sample.expectedMetadata, context + ' remembered title');
            assert.equal(sample.timestamp, sample.muted, context + ' timestamp');
            assert.equal(sample.selectedTime, sample.expectedMetadata, context + ' selected timestamp');
            assert.deepEqual(sample.states, ['true', 'false', 'Needs you', 'Needs you', true, '1'], context + ' accessible row state');
          }
          const readsBeforeBrowsing = await evaluate('fixture.summaryReads');
          assert.ok(readsBeforeBrowsing > 0, 'the initial Actions overview read the probe');
          const historyReadsBeforeBrowsing = await evaluate('fixture.historyTimestampReads');
          assert.ok(historyReadsBeforeBrowsing >= 79, 'the initial list read the recorded-session timestamps');
          await evaluate(`(() => {
            const list = document.getElementById('sessions-list');
            list.scrollTop = 0;
            fixture.revealCalls = [];
            const reveal = HTMLElement.prototype.scrollIntoView;
            HTMLElement.prototype.scrollIntoView = function (...args) {
              if (this.matches('#sessions-list [data-session-id]')) fixture.revealCalls.push(this.dataset.sessionId);
              return reveal.apply(this, args);
            };
          })()`);
          await waitFor(`(() => {
            const list = document.getElementById('sessions-list');
            const bounds = list.getBoundingClientRect();
            const top = bounds.top + parseFloat(getComputedStyle(list).scrollPaddingTop);
            return ['coding', 'other'].every(id => {
              const row = list.querySelector('[data-session-id=' + id + ']');
              const rect = row.getBoundingClientRect();
              return rect.top >= top && rect.bottom + parseFloat(getComputedStyle(row).scrollMarginBottom) <= bounds.bottom;
            });
          })()`);
          await key('ArrowDown');
          await waitFor('fixture.selections===1 && fixture.activeSessionId==="other"');
          await key('ArrowUp');
          await waitFor('fixture.selections===2 && fixture.activeSessionId==="coding"');
          await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
          assert.deepEqual(await evaluate('fixture.revealCalls'), [], 'visible rows require no synchronous scrollIntoView during arrow navigation');
          assert.equal(await evaluate('fixture.summaryReads'), readsBeforeBrowsing, 'browsing reuses the Actions overview for unchanged workspace data');
          assert.equal(await evaluate('fixture.historyTimestampReads'), historyReadsBeforeBrowsing,
            'ordinary arrows skip grouping the closed Jump to Session picker');
          // Restoring a selection outside list-focused browsing retains the
          // original synchronous reveal for the surrounding shell layout.
          await evaluate('document.querySelector("[data-shell-settings]").focus({preventScroll:true});fixture.select("other")');
          await waitFor('fixture.activeSessionId==="other" && fixture.revealCalls.includes("other")');
          await evaluate('fixture.select("coding")');
          await waitFor('fixture.activeSessionId==="coding" && fixture.revealCalls.includes("coding")');
          assert.deepEqual(await evaluate('fixture.revealCalls'), ['other', 'coding']);
          await click('jump-to-session');
          await waitFor('document.querySelectorAll("#session-jump-results [role=option]").length===82');
          assert.ok(await evaluate('fixture.historyTimestampReads') > historyReadsBeforeBrowsing,
            'opening Jump to Session prepares the current grouped history');
          assert.equal(await evaluate('document.querySelector("#session-jump-results [role=option]")?.id'), 'session-jump-coding');
          await key('Escape');
          await waitFor('!document.querySelector(".session-jump-dialog")');
          await evaluate('fixture.setExtraActionCount(4);fixture.setSessionOverrides({});fixture.selections=0');
          await waitFor('document.querySelectorAll("#sessions-list [data-session-id]").length===6 && document.querySelector("[data-actions-source=sessions] strong")?.textContent==="0"');
          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await click('sessions');
          await waitFor('document.getElementById("sessions-list")===document.activeElement');
          await assertSessionsTabOrder();
          await key('ArrowDown');
          await waitFor('fixture.selections===1');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=sessions]")'),true,'arrow selection keeps compact Sessions mounted');
          assert.equal(await evaluate('document.activeElement.id'),'sessions-list');
          await key('ArrowUp');
          await waitFor('fixture.selections===2');
          await key('Enter');
          await waitFor('fixture.runtime()?.terminal.textarea===document.activeElement');
        } else if (scenario === 'region-focus') {
          // Highlight the actual keyboard destination, rather than any focused toolbar control.
          const assertFocusedRegion = async expected => {
            if (expected === 'terminal') {
              const gutter = await evaluate(`(()=>{
                const header=document.querySelector('.shell-toolbar').getBoundingClientRect();
                const main=document.querySelector('.shell-main').getBoundingClientRect();
                return header.left-main.left;
              })()`);
              assert.ok(Math.abs(gutter)<1,'terminal header focus background reaches the divider; uncovered gutter: '+gutter);
              await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
              const seam = await evaluate(`(()=>{
                const header=document.querySelector('.shell-toolbar').getBoundingClientRect();
                const separator=document.querySelector('.shell-grid > .shell-region-separator');
                const rect=separator.getBoundingClientRect();
                return {left:Math.ceil(rect.left),right:Math.floor(header.left),top:Math.ceil(header.top),bottom:Math.floor(header.bottom),resizable:document.elementFromPoint(rect.left+rect.width/2,header.top+1)?.closest('[role="separator"]')===separator};
              })()`);
              const screenshot=await win.webContents.capturePage();
              const pixelScale=screenshot.getSize().width/await evaluate('innerWidth');
              const pixel=(x,y)=>screenshot.crop({x:Math.floor((x+0.5)*pixelScale),y:Math.floor((y+0.5)*pixelScale),width:1,height:1}).toBitmap().subarray(0,4);
              for(const y of [seam.top+1,seam.bottom-1]) {
                const reference=pixel(seam.right+1,y);
                for(let x=seam.left;x<seam.right;x++) {
                  assert.deepEqual(pixel(x,y),reference,'header background and underline cover separator pixel '+x+','+y);
                }
              }
              assert.equal(seam.resizable,true,'background fill preserves the separator hit target');
            }
            const cues = await evaluate(`(()=>{
              const highlighted = selector => {
                const header = document.querySelector(selector);
                return !!header && getComputedStyle(header).boxShadow !== 'none';
              };
              const inspector = document.querySelector('[data-shell-region=inspector] > header h2');
              return {
                sessions: highlighted('.shell-sessions-header'),
                terminal: highlighted('.shell-toolbar'),
                inspector: !!inspector && getComputedStyle(inspector,'::before').backgroundColor !== 'rgba(0, 0, 0, 0)',
                framed: [...document.querySelectorAll('[data-shell-region=sessions], .shell-main, [data-shell-region=inspector]')].some(region => parseFloat(getComputedStyle(region).borderTopWidth) > 0),
              };
            })()`);
            assert.deepEqual(cues,{sessions:expected==='sessions',terminal:expected==='terminal',inspector:expected==='inspector',framed:false},'visible keyboard destination without an enclosing frame');
          };
          const captureFocus = async label => {
            if (!process.env.ORKWORKS_CAPTURE_FOCUS) return;
            await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
            const {writeFileSync}=await import('node:fs');
            writeFileSync(process.env.ORKWORKS_CAPTURE_FOCUS+'-'+label+'.png',(await win.webContents.capturePage()).toPNG());
          };
          const assertSessionsHeadingCentered = async () => {
            const offset = await evaluate(`(()=>{
              const header=document.querySelector('.shell-sessions-header').getBoundingClientRect();
              const heading=document.querySelector('.shell-sessions-header h2').getBoundingClientRect();
              return (heading.top+heading.bottom-header.top-header.bottom)/2;
            })()`);
            assert.ok(Math.abs(offset)<=1,'Sessions heading is vertically centered in its focus background; offset: '+offset+'px');
          };
          assert.equal(await evaluate('document.querySelector(".shell-layout").textContent.includes("Keyboard focus")'),false,'focus cues add no explanatory text');
          const before = await evaluate('document.querySelector(".shell-main").getBoundingClientRect().toJSON()');
          assert.equal(await evaluate('getComputedStyle(document.querySelector("[data-shell-region=sessions]")).backgroundColor'),await evaluate('getComputedStyle(document.querySelector("[data-shell-region=terminal]")).backgroundColor'),'sidebar and terminal share one canvas');
          await evaluate('document.getElementById("sessions-list").focus()');
          await assertFocusedRegion('sessions');
          await assertSessionsHeadingCentered();
          await captureFocus('sessions');
          await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true}))');
          await waitFor('fixture.runtime()?.terminal.textarea===document.activeElement');
          await assertFocusedRegion('terminal');
          await captureFocus('terminal');
          assert.deepEqual(await evaluate('document.querySelector(".shell-main").getBoundingClientRect().toJSON()'),before,'focus cue does not resize terminal');

          await evaluate('document.querySelector("[data-shell-command=details]").focus()');
          await assertFocusedRegion(null);

          await click('details');
          await waitFor('document.querySelector("[data-shell-region=inspector]")');
          await evaluate('document.querySelector("[data-shell-region=inspector] [data-shell-page-heading]").focus()');
          await assertFocusedRegion('inspector');
          await evaluate('document.activeElement.blur()');
          await assertFocusedRegion(null);
          assert.equal(await evaluate('fixture.activeSessionId'),'coding','focus changes preserve session selection');
          assert.equal(await evaluate('fixture.selections'),0);
          assert.deepEqual(await evaluate('fixture.input'),[],'focus changes send no terminal input');
          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          await evaluate('document.querySelector("[data-shell-region=utility] [data-shell-page-heading]").focus()');
          await assertFocusedRegion(null);
          await click('sessions');
          await waitFor('document.getElementById("sessions-list")===document.activeElement');
          await assertFocusedRegion('sessions');
          await assertSessionsHeadingCentered();
          await win.setContentSize(1280,360);
          await evaluate('document.getElementById("root").style.height="calc(100vh - 38px)"');
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="wide"');
          await evaluate('document.querySelector("[data-shell-settings]").focus();const sidebar=document.querySelector("[data-shell-region=sessions]");sidebar.scrollTop=sidebar.scrollHeight');
          assert.ok(await evaluate('document.querySelector("[data-shell-region=sessions]").scrollTop>0'),'short sidebar actually scrolls');
          await assertFocusedRegion(null);
          await evaluate('document.getElementById("sessions-list").focus();const sidebar=document.querySelector("[data-shell-region=sessions]");sidebar.scrollTop=sidebar.scrollHeight');
          await assertFocusedRegion('sessions');
          await assertSessionsHeadingCentered();
          const shortHeader = await evaluate('(()=>{const sidebar=document.querySelector("[data-shell-region=sessions]").getBoundingClientRect();const header=document.querySelector(".shell-sessions-header").getBoundingClientRect();return {top:header.top,bottom:header.bottom,regionTop:sidebar.top,regionBottom:sidebar.bottom}})()');
          assert.ok(shortHeader.top>=shortHeader.regionTop && shortHeader.bottom<=shortHeader.regionBottom,'Sessions focus cue stays in the visible short sidebar');
          await captureFocus('sessions-short');
          await win.setContentSize(1280,700);
          await evaluate('fixture.setEmpty(true)');
          await waitFor('!document.getElementById("sessions-list")');
          await evaluate('fixture.command("sessions",true)');
          await waitFor('document.activeElement?.hasAttribute("data-shell-sessions-heading")');
          await assertFocusedRegion('sessions');
          await assertSessionsHeadingCentered();
          await captureFocus('sessions-empty');
          await evaluate('document.querySelector(".session-state-filter select").focus()');
          await assertFocusedRegion(null);
          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await evaluate('fixture.command("sessions",true)');
          await waitFor('document.activeElement?.hasAttribute("data-shell-sessions-heading")');
          await assertFocusedRegion('sessions');
          await assertSessionsHeadingCentered();
          await win.setContentSize(560,700);
          win.webContents.setZoomFactor(2);
          await waitFor('innerWidth===280 && document.querySelector(".shell-layout").clientWidth===280');
          await assertHeaderRow('.shell-sessions-header');
          assert.ok(await evaluate('(()=>{const h=document.querySelector("[data-shell-sessions-heading]");return h.scrollWidth<=h.clientWidth})()'),'the Sessions title still fits beside Back at 200% zoom');
          await captureReplay('sessions-header-page');
          win.webContents.setZoomFactor(1);
          await win.setContentSize(640,700);
          await waitFor('innerWidth===640');
          await evaluate('document.querySelector("[data-shell-region=sessions] [data-shell-return]").focus()');
          await assertFocusedRegion(null);
        } else if (scenario === 'focus') {
          await win.setContentSize(640,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="compact"');
          await click('sessions');
          await waitFor('document.getElementById("sessions-list")===document.activeElement');
          await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true}))');
          await waitFor('fixture.runtime()?.terminal.textarea===document.activeElement');
          await click('details');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          await click('terminal');
          await waitFor('fixture.runtime()?.terminal.textarea===document.activeElement');
        } else if (scenario === 'utility-sessions-focus') {
          await win.setContentSize(1000,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="medium"');
          await click('details');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          await evaluate('fixture.command("sessions")');
          await waitFor('document.getElementById("sessions-list")===document.activeElement');
          await evaluate('fixture.command("sessions")');
          await waitFor('!document.querySelector("[data-shell-region=sessions]")');
          assert.equal(await evaluate('document.activeElement.hasAttribute("data-shell-page-heading")'),true,'hiding Sessions focuses the remaining utility');
          assert.equal(await evaluate('document.activeElement.textContent'),'Details');
        } else if (scenario === 'reset-confirmation') {
          await win.setContentSize(1000,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="medium"');
          await evaluate('fixture.command("recommendations")');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          await evaluate('fixture.command("reset-layout")');
          await waitFor('typeof fixture.finishReset==="function"');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=utility]")'),true,'pending confirmation preserves current page');
          await evaluate('fixture.finishReset(false);void 0');
          await evaluate('new Promise(resolve=>requestAnimationFrame(resolve))');
          assert.equal(await evaluate('!!document.querySelector("[data-shell-region=utility]")'),true,'cancel preserves current page');
          await evaluate('fixture.finishReset=null;fixture.command("reset-layout")');
          await waitFor('typeof fixture.finishReset==="function"');
          await evaluate('fixture.finishReset(true);void 0');
          await waitFor('!document.querySelector("[data-shell-region=utility]")');
          await waitFor('fixture.runtime()?.terminal.textarea===document.activeElement');
        } else if (scenario === 'utility-scope') {
          for (const width of [1280,1000,640,360]) {
            await win.setContentSize(width,700);
            await waitFor(`document.querySelector(".shell-layout").dataset.mode==="${width>=1180?'wide':width>=860?'medium':'compact'}"`);
            for (const destination of ['recommendations','actions']) {
              await evaluate('fixture.command('+javascriptLiteral(destination)+')');
              await waitFor('document.querySelector("[data-shell-page-heading]")');
              assert.match(await evaluate('document.querySelector("[data-shell-page-heading]").parentElement.textContent'),/Workspace: \/tmp\/test/);
              if (destination === 'recommendations') {
                const row = await evaluate(`(()=>{
                  const toolbar=document.querySelector('.shell-toolbar');
                  const heading=toolbar.querySelector('[data-shell-page-heading]');
                  if (!heading) return null;
                  const scope=toolbar.querySelector('.shell-utility-scope');
                  const center=el=>{const r=el.getBoundingClientRect();return r.top+r.height/2};
                  const items=[scope,...toolbar.querySelectorAll('button,summary,[data-actions-source]')].filter(el=>el.checkVisibility());
                  return {aligned:items.every(el=>Math.abs(center(el)-center(heading))<2),
                    scope:heading.title,full:scope.textContent,overflow:toolbar.scrollWidth>toolbar.clientWidth+1};
                })()`);
                assert.ok(row?.aligned,'Recommendations title, path and controls share one row at '+width);
                assert.equal(row.scope,row.full,'the full path remains available on hover');
                assert.equal(row.overflow,false,'no horizontal scroll at '+width);
                if (width===360 || width===1280) {
                  assert.equal(await evaluate('!!document.querySelector("[data-toolbar-more]")'),width===360,'More only when needed');
                }
              } else {
                await assertHeaderRow('.shell-region-header:has([data-shell-page-heading])');
                assert.ok(await evaluate('(()=>{const scope=document.querySelector(".shell-utility-scope");return scope.title===scope.textContent})()'));
              }
              await evaluate('fixture.command('+javascriptLiteral(destination)+')');
              await waitFor('!document.querySelector("[data-shell-page-heading]")');
            }
          }
        } else if (scenario === 'empty-terminal-return') {
          await win.setContentSize(1000,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="medium"');
          await evaluate('fixture.select(null)');
          await waitFor('fixture.activeSessionId===null');
          await evaluate('const heading=document.querySelector("[data-shell-terminal-focus]");heading.focus();fixture.command("actions");void 0');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          await evaluate('fixture.command("actions")');
          await waitFor('!document.querySelector("[data-shell-region=utility]")');
          assert.equal(await evaluate('document.activeElement===document.querySelector("[data-shell-terminal-focus]")'),true);
        } else if (scenario === 'hidden-resize') {
          await win.setContentSize(1000,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="medium"');
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))');
          await evaluate('fixture.detachedFits=0;fixture.oldGrid=[fixture.runtime().terminal.cols,fixture.runtime().terminal.rows];const handle=fixture.runtime();const fit=handle.fitAddon.fit.bind(handle.fitAddon);handle.fitAddon.fit=()=>{if(!handle.wrapper.isConnected)fixture.detachedFits++;fit()};void 0');
          await click('details');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          await evaluate('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>requestAnimationFrame(resolve))))');
          assert.equal(await evaluate('fixture.detachedFits'),0,'detached presentation must not fit the live PTY');
          assert.deepEqual(await evaluate('[fixture.runtime().terminal.cols,fixture.runtime().terminal.rows]'),await evaluate('fixture.oldGrid'));
          await click('terminal');
          await waitFor('fixture.runtime()?.terminal.element?.isConnected');
          await win.setContentSize(1050,700);
          await waitFor('fixture.runtime().terminal.cols>fixture.oldGrid[0]');
        } else if (scenario === 'terminal-output-gap') {
          await win.setContentSize(1000,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="medium" && fixture.runtime()?.terminal.element?.isConnected');
          const notice = '.terminal-output-gap[role="status"]:not(:empty)';
          await evaluate(`(() => {
            fixture.originalRuntime = fixture.runtime();
            const {terminal, ws} = fixture.originalRuntime;
            terminal.focus();
            ws.onmessage({data: JSON.stringify({type: 'replay-start', cursor: 0})});
            fixture.output('before');
            ws.onmessage({data: JSON.stringify({type: 'replay-end', cursor: 1})});
            fixture.output(' retained');
            ws.onmessage({data: JSON.stringify({type: 'terminal-output-gap', fromCursor: 1, toCursor: 1, checkpoint: []})});
          })()`);
          await waitFor('fixture.runtime().terminal.buffer.active.getLine(0)?.translateToString(true)==="before retained"');
          assert.equal(await evaluate(`document.querySelectorAll(${JSON.stringify(notice)}).length`), 0);

          const outcomes = await evaluate(`(async () => {
            const {terminal, ws} = fixture.originalRuntime;
            const gap = checkpoint => ws.onmessage({data: JSON.stringify({type: 'terminal-output-gap', fromCursor: 2, toCursor: 4, checkpoint})});
            const writeBytes = bytes => ws.onmessage({data: new Uint8Array(bytes).buffer});
            const firstLine = () => new Promise(resolve => terminal.write(new Uint8Array(), () => resolve(terminal.buffer.active.getLine(0).translateToString(true))));
            fixture.output(String.fromCharCode(27) + ']2;cut-off title');
            gap([27, 91, 63, 50, 48, 48, 52, 104]);
            fixture.output('after control string');
            const afterControl = await firstLine();
            const bracketedPasteMode = terminal.modes.bracketedPasteMode;
            writeBytes([0xe2, 0x82]);
            gap([0xe2, 0x82]);
            writeBytes([0xac, 0x21]);
            const afterUtf8 = await firstLine();
            const status = document.querySelector(${JSON.stringify(notice)});
            terminal.input('still typing');
            return {afterControl, bracketedPasteMode, afterUtf8, focused: document.activeElement === terminal.textarea,
              notice: status?.textContent, count: document.querySelectorAll(${JSON.stringify(notice)}).length,
              statusAboveTerminal: !!status && status.getBoundingClientRect().bottom <= terminal.element.getBoundingClientRect().top};
          })()`);
          assert.deepEqual(outcomes, {afterControl: 'after control string', bracketedPasteMode: true, afterUtf8: '€!',
            focused: true, notice: 'Some terminal output could not be recovered.', count: 1, statusAboveTerminal: true});
          assert.deepEqual(await evaluate('fixture.input'), ['still typing']);
          await click('details');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          assert.equal(await evaluate(`document.querySelector(${JSON.stringify(notice)})`), null);
          await click('terminal');
          await waitFor(`document.querySelector(${JSON.stringify(notice)})?.checkVisibility({visibilityProperty:true})`);
          assert.equal(await evaluate('fixture.runtime() === fixture.originalRuntime'), true);
          await evaluate('fixture.select("other")');
          await waitFor('fixture.runtime()?.id==="other" && getComputedStyle(fixture.runtime().wrapper).visibility==="visible"');
          assert.equal(await evaluate(`fixture.originalRuntime.wrapper.querySelector(${JSON.stringify(notice)}).checkVisibility({visibilityProperty:true})`), false);
          assert.equal(await evaluate(`fixture.runtime().wrapper.querySelector(${JSON.stringify(notice)})`), null);
          await evaluate('fixture.select("coding")');
          await waitFor(`fixture.originalRuntime.wrapper.querySelector(${JSON.stringify(notice)}).checkVisibility({visibilityProperty:true})`);
          await evaluate('fixture.setBackendStatus("unreachable")');
          await waitFor('fixture.originalRuntime.disposed');
          await evaluate(`fixture.originalRuntime.ws.onmessage({data: JSON.stringify({type: 'terminal-output-gap', fromCursor: 4, toCursor: 5, checkpoint: []})})`);
          await evaluate('fixture.setBackendStatus("connected")');
          await waitFor('fixture.runtime()?.terminal.element?.isConnected');
          assert.equal(await evaluate(`document.querySelectorAll(${JSON.stringify(notice)}).length`), 0);
        } else if (scenario === 'terminal-copy-context-menu') {
          win.setContentSize(1300, 700);
          await waitFor('innerWidth === 1300 && innerHeight === 700');
          await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
          await waitFor('fixture.runtime()?.terminal.element?.isConnected');
          await evaluate(`
            fixture.clipboardWrites = [];
            Object.defineProperty(navigator, "clipboard", { value: {
              writeText: async text => { fixture.clipboardWrites.push(text); }
            } });
            fixture.output("alpha beta gamma\\r\\nsecond line\\x1b[?1000h\\x1b[?1002h\\x1b[?1006h");
          `);
          await waitFor('fixture.runtime().terminal.modes.mouseTrackingMode !== "none"');

          // Select text and verify Ctrl+Shift+C copies without clearing selection or sending PTY bytes.
          await evaluate(`(() => {
            const term = fixture.runtime().terminal;
            term.focus();
            term.select(0, 0, 10);
            term.textarea.dispatchEvent(new KeyboardEvent("keydown", { key: "C", code: "KeyC", ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true }));
          })()`);
          await waitFor('fixture.clipboardWrites.length === 1');
          assert.equal(await evaluate('fixture.clipboardWrites[0]'), 'alpha beta');
          assert.equal(await evaluate('fixture.runtime().terminal.hasSelection()'), true);
          assert.deepEqual(await evaluate('fixture.input'), []);

          // Ctrl+C with active selection copies and clears selection without sending SIGINT.
          await evaluate(`(() => {
            const term = fixture.runtime().terminal;
            term.textarea.dispatchEvent(new KeyboardEvent("keydown", { key: "c", code: "KeyC", ctrlKey: true, bubbles: true, cancelable: true }));
          })()`);
          await waitFor('fixture.clipboardWrites.length === 2');
          assert.equal(await evaluate('fixture.clipboardWrites[1]'), 'alpha beta');
          assert.equal(await evaluate('fixture.runtime().terminal.hasSelection()'), false);
          assert.deepEqual(await evaluate('fixture.input'), []);

          // Ctrl+C with no selection sends SIGINT (\x03) to the PTY.
          await evaluate(`(() => {
            const term = fixture.runtime().terminal;
            term.textarea.dispatchEvent(new KeyboardEvent("keydown", { key: "c", code: "KeyC", keyCode: 67, which: 67, ctrlKey: true, bubbles: true, cancelable: true }));
          })()`);
          await waitFor('fixture.input.length === 1');
          assert.equal(await evaluate('fixture.input[0]'), '\x03');

          // Right-click while mouse tracking is active must not leak mouse bytes to PTY and opens context menu.
          await evaluate(`(() => {
            const screen = fixture.runtime().terminalHost.querySelector(".xterm-screen");
            const rect = screen.getBoundingClientRect();
            screen.dispatchEvent(new MouseEvent("mousedown", { button: 2, buttons: 2, clientX: rect.left + 20, clientY: rect.top + 20, bubbles: true, cancelable: true }));
            screen.dispatchEvent(new MouseEvent("contextmenu", { button: 2, clientX: rect.left + 20, clientY: rect.top + 20, bubbles: true, cancelable: true }));
          })()`);
          await waitFor('document.querySelector(".terminal-context-menu")');
          assert.equal(await evaluate('fixture.input.length'), 1, 'right-click must not send mouse tracking bytes to PTY');
          assert.notEqual(await evaluate('fixture.runtime().terminal.textarea.style.zIndex'), '1000', 'xterm rightClickHandler must not park textarea over terminal');
          assert.equal(await evaluate('document.querySelector("[data-terminal-menu-action=copy]").disabled'), true);
          assert.equal(await evaluate('document.querySelector("[data-terminal-menu-action=paste]").disabled'), false);

          // A no-op resize event (unchanged viewport dimensions) must not dismiss the terminal context menu.
          await evaluate('window.dispatchEvent(new Event("resize"))');
          await evaluate('new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))');
          assert.equal(await evaluate('Boolean(document.querySelector(".terminal-context-menu"))'), true, 'no-op resize must not dismiss terminal context menu');

          // Select All selects buffer text, dismisses menu, and returns focus to terminal.
          await evaluate('document.querySelector("[data-terminal-menu-action=select-all]").click()');
          await waitFor('!document.querySelector(".terminal-context-menu")');
          assert.equal(await evaluate('fixture.runtime().terminal.hasSelection()'), true);
          assert.equal(await evaluate('document.activeElement === fixture.runtime().terminal.textarea'), true);

          // Reopen context menu -> Copy enabled -> copies selected text without sending PTY bytes.
          await evaluate(`(() => {
            const screen = fixture.runtime().terminalHost.querySelector(".xterm-screen");
            const rect = screen.getBoundingClientRect();
            screen.dispatchEvent(new MouseEvent("contextmenu", { button: 2, clientX: rect.left + 20, clientY: rect.top + 20, bubbles: true, cancelable: true }));
          })()`);
          await waitFor('document.querySelector("[data-terminal-menu-action=copy]") && !document.querySelector("[data-terminal-menu-action=copy]").disabled');
          await evaluate('document.querySelector("[data-terminal-menu-action=copy]").click()');
          await waitFor('fixture.clipboardWrites.length === 3');
          assert.match(await evaluate('fixture.clipboardWrites[2]'), /alpha beta gamma/);
          assert.equal(await evaluate('fixture.input.length'), 1);

          // Reopen context menu -> Paste invokes native paste while live; Ctrl+Shift+V also invokes paste.
          await evaluate(`(() => {
            const screen = fixture.runtime().terminalHost.querySelector(".xterm-screen");
            const rect = screen.getBoundingClientRect();
            screen.dispatchEvent(new MouseEvent("contextmenu", { button: 2, clientX: rect.left + 20, clientY: rect.top + 20, bubbles: true, cancelable: true }));
          })()`);
          await waitFor('document.querySelector("[data-terminal-menu-action=paste]")');
          await evaluate('document.querySelector("[data-terminal-menu-action=paste]").click()');
          await waitFor('fixture.nativePasteCalls === 1');
          await evaluate(`(() => {
            const term = fixture.runtime().terminal;
            term.textarea.dispatchEvent(new KeyboardEvent("keydown", { key: "V", code: "KeyV", ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true }));
          })()`);
          await waitFor('fixture.nativePasteCalls === 2');

          // Ended session disables Paste in context menu and suppresses Ctrl+Shift+V.
          await evaluate('fixture.runtime().ws.onmessage({ data: JSON.stringify({ type: "ended", status: "ended" }) }); void 0');
          await waitFor('fixture.runtime().ended === true');
          await evaluate(`(() => {
            const term = fixture.runtime().terminal;
            term.textarea.dispatchEvent(new KeyboardEvent("keydown", { key: "V", code: "KeyV", ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true }));
            const screen = fixture.runtime().terminalHost.querySelector(".xterm-screen");
            const rect = screen.getBoundingClientRect();
            screen.dispatchEvent(new MouseEvent("contextmenu", { button: 2, clientX: rect.left + 20, clientY: rect.top + 20, bubbles: true, cancelable: true }));
          })()`);
          await waitFor('document.querySelector("[data-terminal-menu-action=paste]")?.disabled === true');
          assert.equal(await evaluate('fixture.nativePasteCalls'), 2);

          // Escape dismisses context menu; Shift-drag starts a fresh selection even when mouse tracking is off.
          await evaluate('document.querySelector(".terminal-context-menu").dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }))');
          await waitFor('!document.querySelector(".terminal-context-menu")');
          await evaluate(`(() => {
            const term = fixture.runtime().terminal;
            term.clearSelection();
            const screen = fixture.runtime().terminalHost.querySelector(".xterm-screen");
            const rect = screen.getBoundingClientRect();
            screen.dispatchEvent(new MouseEvent("mousedown", { button: 0, buttons: 1, detail: 1, shiftKey: true, clientX: rect.left + 1, clientY: rect.top + 6, bubbles: true, cancelable: true }));
            document.dispatchEvent(new MouseEvent("mousemove", { button: 0, buttons: 1, shiftKey: true, clientX: rect.left + 80, clientY: rect.top + 6, bubbles: true, cancelable: true }));
            document.dispatchEvent(new MouseEvent("mouseup", { button: 0, buttons: 0, shiftKey: true, clientX: rect.left + 80, clientY: rect.top + 6, bubbles: true, cancelable: true }));
          })()`);
          await waitFor('fixture.runtime().terminal.hasSelection() === true');
          assert.match(await evaluate('fixture.runtime().terminal.getSelection()'), /alpha/);
          assert.deepEqual(await evaluate('fixture.errors'), []);
        } else if (scenario === 'terminal-launch-color') {
          await waitFor('fixture.runtime()?.terminal.element?.isConnected');
          assert.equal(await evaluate('new URL(fixture.runtime().ws.url).searchParams.get("terminalColorReplyVersion")'), '1');
          assert.equal(await evaluate('fixture.runtime().terminal.options.minimumContrastRatio'), 1);
          await evaluate('fixture.appearance("light", "primer", false)');
          assert.equal(await evaluate('fixture.runtime().terminal.options.minimumContrastRatio'), 1);
          await evaluate('fixture.appearance("light", "primer")');
          assert.equal(await evaluate('fixture.runtime().terminal.options.minimumContrastRatio'), 4.5);
          await evaluate('fixture.appearance("dark")');
          assert.equal(await evaluate('fixture.runtime().terminal.options.minimumContrastRatio'), 1);
          await evaluate(`(() => {
            const handle = fixture.originalRuntime = fixture.runtime();
            fixture.replayColor = (handle, terminalColorMode, terminalColorReplyPalette) => handle.ws.onmessage({
              data: JSON.stringify({type:'replay-start', cursor:0, terminalColorMode, terminalColorReplyPalette}),
            });
            const write = handle.terminal.write.bind(handle.terminal);
            handle.terminal.write = (...args) => {
              fixture.themeAtFirstWrite ??= handle.terminal.options.theme.background;
              fixture.contrastAtFirstWrite ??= handle.terminal.options.minimumContrastRatio;
              fixture.suppressedAtFirstWrite ??= handle.terminal.options.suppressForegroundBackgroundReports;
              write(...args);
            };
            fixture.appearance('light', 'primer', false);
            fixture.replayColor(handle, 'light', 'phosphor-v1');
            fixture.inputBeforeColorQuery = fixture.input.length;
            fixture.output(String.fromCharCode(27) + ']11;?' + String.fromCharCode(7));
            fixture.output('launch-color=0;15');
            fixture.replayColor(handle, 'dark');
          })()`);
          assert.equal(await evaluate('fixture.themeAtFirstWrite'), '#f7f8f9');
          assert.equal(await evaluate('fixture.contrastAtFirstWrite'), 4.5);
          assert.equal(await evaluate('fixture.suppressedAtFirstWrite'), true);
          await waitFor('fixture.runtime().terminal.buffer.active.getLine(0)?.translateToString(true)==="launch-color=0;15"');
          assert.equal(await evaluate('fixture.input.length'), await evaluate('fixture.inputBeforeColorQuery'));
          assert.equal(await evaluate('fixture.runtime().terminalColorMode'), 'light');
          const gapInput = await evaluate(`(async () => {
            const {terminal, ws} = fixture.runtime();
            const before = fixture.input.length;
            ws.onmessage({data: JSON.stringify({
              type: 'terminal-output-gap', fromCursor: 1, toCursor: 3,
              checkpoint: [27, 91, 63, 50, 48, 48, 52, 104],
            })});
            const esc = String.fromCharCode(27);
            fixture.output(esc + ']10;?' + esc + String.fromCharCode(92) + 'gap output');
            await new Promise(resolve => terminal.write(new Uint8Array(), resolve));
            const recovered = terminal.buffer.active.getLine(0)?.translateToString(true);
            terminal.input('after gap', true);
            return {
              recovered, bracketedPaste: terminal.modes.bracketedPasteMode,
              input: fixture.input.slice(before),
            };
          })()`);
          assert.deepEqual(gapInput, {
            recovered: 'gap output', bracketedPaste: true, input: ['after gap'],
          });
          // Exercise real xterm rendering (DOM normally, WebGL when explicitly requested).
          if (process.env.ORKWORKS_SHELL_WEBGL === '1') await waitFor('fixture.runtime().terminal.element.querySelectorAll("canvas").length > 0');
          const samples = await evaluate(`(async () => {
            const {terminal} = fixture.runtime();
            const esc = String.fromCharCode(27);
            const sample = [
              esc + '[38;2;205;214;244mPrompt: do the task',
              esc + '[38;2;205;214;244mstatus = "ready"',
              esc + '[38;2;205;214;244;48;2;223;247;223m+ addition        ',
              esc + '[38;2;205;214;244;48;2;255;225;225m- removal         ',
            ];
            fixture.output(esc + '[2J' + esc + '[H' + sample.map((row, i) => esc + '[' + (i+1) + ';1H' + row + esc + '[0m').join(''));
            await new Promise(resolve => terminal.write(new Uint8Array(), resolve));
            await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
            const screen = terminal.element.querySelector('.xterm-screen').getBoundingClientRect();
            return {screen: screen.toJSON(), cols: terminal.cols, rows: terminal.rows,
              rawForeground: terminal.buffer.active.getLine(1).getCell(0).getFgColor(),
              webgl: terminal.element.querySelectorAll('canvas').length > 0};
          })()`);
          assert.equal(samples.rawForeground, 0xcdd6f4, 'rendering must not rewrite output colors');
          if (process.env.ORKWORKS_SHELL_WEBGL === '1') assert.equal(samples.webgl, true, 'native WebGL renderer attached');
          const viewportWidth = await evaluate('innerWidth');
          const cellWidth = samples.screen.width / samples.cols;
          const cellHeight = samples.screen.height / samples.rows;
          const luminance = rgb => rgb.map(n => n/255).map(n => n <= .04045 ? n/12.92 : ((n+.055)/1.055)**2.4)
            .reduce((sum, n, i) => sum + n*[.2126,.7152,.0722][i],0);
          const contrast = (a,b) => (Math.max(luminance(a),luminance(b))+.05)/(Math.min(luminance(a),luminance(b))+.05);
          const expectedBackgrounds = [[247,248,249],[247,248,249],[223,247,223],[255,225,225]];
          const sampleFrame = async () => {
            const shot = await win.webContents.capturePage();
            const scale = shot.getSize().width / viewportWidth;
            return expectedBackgrounds.map((expectedBg, row) => {
              const crop = shot.crop({x: Math.ceil(samples.screen.left * scale),
                y: Math.ceil((samples.screen.top+row*cellHeight)*scale),
                width: Math.floor(17*cellWidth*scale), height: Math.floor(cellHeight*scale)-1});
              const pixels = crop.toBitmap();
              const frequencies = new Map();
              for (let i = 0; i < pixels.length; i += 4) {
                const color = [pixels[i+2],pixels[i+1],pixels[i]].join(',');
                frequencies.set(color, (frequencies.get(color)??0)+1);
              }
              const colors = [...frequencies].sort((a,b)=>b[1]-a[1]);
              const bg = colors[0][0].split(',').map(Number);
              // Subpixel antialiasing can make a blended edge color more frequent
              // than solid glyph pixels. Require repeated ink rather than an isolated
              // artifact, then measure the strongest observed interior contrast.
              const ink = colors.slice(1).filter(([,count])=>count>=4)
                .map(([color])=>color.split(',').map(Number))
                .sort((a,b)=>contrast(bg,b)-contrast(bg,a))[0];
              return { bg, ink, matchesBackground: bg.every((n,i)=>Math.abs(n-expectedBg[i])<=8), ratio: ink ? contrast(bg,ink) : 0 };
            });
          };
          // The GPU compositor can lag the terminal's write callback by a frame.
          // Bound the retry to actual sampled output; a persistent contrast failure still fails.
          const deadline = Date.now()+2000;
          let rendered;
          do {
            rendered = await sampleFrame();
            if (rendered.every(row=>row.matchesBackground && row.ratio>=4.3)) break;
            await new Promise(resolve=>setTimeout(resolve,30));
          } while (Date.now()<deadline);
          assert.ok(rendered.every(row=>row.matchesBackground && row.ratio>=4.3),
            'rendered contrast (pixel sampling tolerance): '+JSON.stringify(rendered));
          await evaluate('fixture.appearance("dark", "nord")');
          assert.equal(await evaluate('fixture.runtime().terminal.options.theme.background'), '#f7f8f9');
          assert.equal(await evaluate('fixture.runtime().terminal.options.minimumContrastRatio'), 4.5);
          await evaluate('fixture.appearance("dark"); fixture.select("other")');
          await waitFor('fixture.runtime()?.id==="other" && fixture.runtime()?.wrapper.style.visibility==="visible"');
          assert.equal(await evaluate('fixture.runtime().wrapper.parentElement.style.getPropertyValue("--live-term-bg")'), '');
          assert.equal(await evaluate('fixture.runtime().terminal.options.minimumContrastRatio'), 1);
          await evaluate('fixture.originalRuntime.ws.readyState=WebSocket.CLOSING; fixture.select("coding")');
          await waitFor('fixture.runtime()?.id==="coding" && fixture.runtime()?.wrapper.style.visibility==="visible"');
          await evaluate('fixture.replayColor(fixture.runtime(),"light","phosphor-v1"); fixture.replayColor(fixture.originalRuntime,"dark")');
          assert.equal(await evaluate('fixture.originalRuntime.disposed'), true);
          assert.equal(await evaluate('fixture.runtime().terminalColorMode'), 'light');
          assert.equal(await evaluate('fixture.runtime().terminal.options.suppressForegroundBackgroundReports'), true);
          assert.equal(await evaluate('fixture.runtime().wrapper.parentElement.style.getPropertyValue("--live-term-bg")'), '#f7f8f9');
          assert.equal(await evaluate('fixture.runtime().terminal.options.minimumContrastRatio'), 4.5);
          await evaluate('fixture.select("other")');
          await waitFor('fixture.runtime()?.id==="other" && fixture.runtime()?.wrapper.style.visibility==="visible"');
          await evaluate('fixture.replayColor(fixture.runtime(),"dark"); fixture.appearance("light")');
          assert.equal(await evaluate('fixture.runtime().terminalColorMode'), 'dark');
          assert.equal(await evaluate('fixture.runtime().terminal.options.suppressForegroundBackgroundReports'), false);
          assert.equal(await evaluate('fixture.runtime().terminal.options.theme.background.slice(0, 7)'), '#111319');
          assert.equal(await evaluate('fixture.runtime().terminal.options.minimumContrastRatio'), 1);
          assert.equal(await evaluate('fixture.runtime().wrapper.parentElement.style.getPropertyValue("--live-term-bg")'), '#111319');
          const legacyReplies = await evaluate(`(async () => {
            const {terminal, ws} = fixture.runtime();
            const before = fixture.input.length;
            const beforeOnSocket = ws.input.length;
            const esc = String.fromCharCode(27);
            ws.onmessage({data: new TextEncoder().encode(
              esc + ']10;?' + esc + String.fromCharCode(92) + esc + ']11;?' + String.fromCharCode(7)
            ).buffer});
            await new Promise(resolve => terminal.write(new Uint8Array(), resolve));
            return { replies: ws.input.slice(beforeOnSocket), total: fixture.input.length - before };
          })()`);
          assert.deepEqual(legacyReplies, {
            replies: [
              '\x1b]10;rgb:c9c9/cece/d6d6\x1b\\',
              '\x1b]11;rgb:1111/1313/1919\x1b\\',
            ],
            total: 2,
          });
          await evaluate('fixture.replayColor(fixture.runtime(),"dark","phosphor-v2")');
          assert.equal(await evaluate('fixture.runtime().unavailable && fixture.runtime().terminal.options.disableStdin'), true);
          await evaluate('fixture.refusedRuntime=fixture.runtime(); fixture.refusedRuntime.ws.readyState=WebSocket.CLOSING; fixture.select("coding")');
          await waitFor('fixture.runtime()?.id==="coding" && fixture.runtime()?.wrapper.style.visibility==="visible"');
          await evaluate('fixture.select("other")');
          await waitFor('fixture.runtime()?.id==="other" && fixture.runtime()!==fixture.refusedRuntime && fixture.runtime()?.wrapper.style.visibility==="visible"');
          const inputBeforeOutOfOrder = await evaluate('fixture.input.length');
          await evaluate(`fixture.output(String.fromCharCode(27) + ']11;?' + String.fromCharCode(7))`);
          assert.equal(await evaluate('fixture.runtime().unavailable'), true);
          assert.equal(await evaluate('fixture.input.length'), inputBeforeOutOfOrder);
        } else if (scenario === 'terminal-warm-browse-fit') {
          const fittedGrid = '(() => {const h=fixture.runtime(), size=h?.fitAddon.proposeDimensions();return !!size && h.terminal.cols===size.cols && h.terminal.rows===size.rows})()';
          await waitFor('fixture.runtime()?.terminal.element?.isConnected');
          await waitFor(fittedGrid);
          await evaluate(`fixture.startPromotionProbe=()=>{
            fixture.promotionDelays=[];
            const schedule=window.setTimeout;
            window.setTimeout=(callback,delay,...args)=>{
              if(new Error().stack?.includes("deferWebglPromotion")) fixture.promotionDelays.push(delay);
              return schedule(callback,delay,...args);
            };
            fixture.restorePromotionProbe=()=>{window.setTimeout=schedule;};
          };fixture.startPromotionProbe()`);
          await evaluate('fixture.originalRuntime=fixture.runtime();fixture.originalSocket=fixture.originalRuntime.ws;fixture.originalGrid=[fixture.originalRuntime.terminal.cols,fixture.originalRuntime.terminal.rows];fixture.select("other")');
          await waitFor('fixture.activeSessionId==="other" && fixture.runtime()?.terminal.element?.isConnected');
          await evaluate('fixture.restorePromotionProbe()');
          assert.deepEqual(await evaluate('fixture.promotionDelays'),[80], 'cold attachment keeps the default WebGL delay');
          // Change the pane while the first, already-open terminal is detached.
          // The previous grid can still fit until Chromium delivers the resize.
          win.setContentSize(1080,700);
          await waitFor('innerWidth===1080 && innerHeight===700 && document.getElementById("sessions-list") && '+fittedGrid);
          await evaluate(`(() => {
            const h=fixture.originalRuntime;
            fixture.attachObservations=0;fixture.immediateFits=0;fixture.detachedFits=0;
            fixture.focusFits=0;fixture.holdBackgroundFits=true;
            let attaching=false, focusing=false;
            // Make immediate Enter deterministic even if observers deliver early.
            document.addEventListener('focusin', event=>{
              if(event.target!==h.terminal.textarea) return;
              focusing=true;queueMicrotask(()=>focusing=false);
            },true);
            const observe=h.resizeObserver.observe.bind(h.resizeObserver);
            h.resizeObserver.observe=(...args)=>{
              fixture.attachObservations++;attaching=true;
              // Observer delivery and queued fit frames occur after this turn.
              queueMicrotask(()=>attaching=false);
              return observe(...args);
            };
            const fit=h.fitAddon.fit.bind(h.fitAddon);
            h.fitAddon.fit=(...args)=>{
              if(attaching) fixture.immediateFits++;
              if(focusing) fixture.focusFits++;
              if(!h.wrapper.isConnected || h.wrapper.style.display==='none') fixture.detachedFits++;
              if(fixture.holdBackgroundFits && !attaching && !focusing) return;
              return fit(...args);
            };
            fixture.startPromotionProbe();
            const list=document.getElementById('sessions-list');list.focus();
            list.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowUp',bubbles:true,cancelable:true}));
          })()`);
          await waitFor('fixture.activeSessionId==="coding" && fixture.originalRuntime.wrapper.isConnected && fixture.attachObservations===1');
          await evaluate('fixture.restorePromotionProbe()');
          assert.deepEqual(await evaluate('fixture.promotionDelays'),[250],
            'warm list browsing waits for slower arrow taps to settle before promoting WebGL');
          assert.equal(await evaluate('fixture.immediateFits'),0,'warm list-focused browsing skips the synchronous attach fit');
          assert.equal(await evaluate('fixture.runtime()===fixture.originalRuntime && fixture.runtime().ws===fixture.originalSocket && fixture.socketCount===2'),true,'warm browse reuses the terminal and socket');
          assert.equal(await evaluate('document.activeElement.id'),'sessions-list');
          assert.equal(await evaluate(fittedGrid),false,'the selected warm terminal still has its previous grid with background fits held');
          await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true,cancelable:true}))');
          await waitFor('fixture.runtime()?.terminal.textarea===document.activeElement');
          // Hidden fixture windows update activeElement but do not dispatch
          // native focus events. Exercise that event path without stealing OS focus.
          await evaluate('if(!document.hasFocus()) document.activeElement.dispatchEvent(new FocusEvent("focusin",{bubbles:true}))');
          assert.equal(await evaluate('fixture.focusFits'),1,'terminal focus fits before any background fit');
          assert.equal(await evaluate(fittedGrid),true,'the newly focused terminal has its current grid');
          await evaluate('fixture.holdBackgroundFits=false');
          assert.ok(await evaluate('fixture.runtime().terminal.cols!==fixture.originalGrid[0]'),'the settled selected terminal fits the resized pane');
          await evaluate('fixture.entryGrid=[fixture.runtime().terminal.cols,fixture.runtime().terminal.rows];fixture.select("other")');
          await waitFor('fixture.activeSessionId==="other" && fixture.runtime()?.terminal.element?.isConnected');
          win.setContentSize(1300,700);
          await waitFor('innerWidth===1300 && innerHeight===700 && '+fittedGrid);
          // Clicking a row is also list-focused browsing, not entering the terminal.
          await evaluate('document.querySelector("[data-session-id=coding] .session-row-select").click()');
          await waitFor('fixture.activeSessionId==="coding" && fixture.originalRuntime.wrapper.isConnected && fixture.attachObservations===2');
          assert.equal(await evaluate('fixture.immediateFits'),0,'list-focused click also skips the synchronous attach fit');
          assert.equal(await evaluate('document.activeElement.id'),'sessions-list');
          await waitFor(fittedGrid);
          assert.ok(await evaluate('fixture.runtime().terminal.cols!==fixture.entryGrid[0]'),'the selected terminal refits after layout even without entering it');
          await evaluate('fixture.select("other")');
          await waitFor('fixture.activeSessionId==="other" && fixture.runtime()?.terminal.element?.isConnected');
          // Control the interval between selections without relying on CI frame timing.
          await evaluate(`fixture.switchTime=performance.now()+1000;
            performance.now=()=>fixture.switchTime;
            fixture.runtime().terminal.focus();fixture.startPromotionProbe();fixture.select("coding")`);
          await waitFor('fixture.activeSessionId==="coding" && fixture.attachObservations===3');
          assert.deepEqual(await evaluate('fixture.promotionDelays'),[80], 'an isolated warm switch keeps the default delay');
          assert.equal(await evaluate('fixture.immediateFits'),1,'programmatic attachment retains immediate fit');
          await evaluate('fixture.switchTime+=140;fixture.select("other")');
          await waitFor('fixture.activeSessionId==="other" && fixture.promotionDelays.length>=2');
          await evaluate('fixture.switchTime+=140;fixture.select("coding")');
          await waitFor('fixture.activeSessionId==="coding" && fixture.attachObservations===4');
          assert.deepEqual(await evaluate('fixture.promotionDelays'),[80,250,250], 'a warm burst defers only GPU promotion');
          assert.equal(await evaluate('fixture.immediateFits'),2,'a rapid switch still fits immediately');
          await evaluate('fixture.switchTime+=140;fixture.advanceWorkspace();fixture.select("other")');
          await waitFor('fixture.activeSessionId==="other" && fixture.promotionDelays.length>=4');
          assert.deepEqual(await evaluate('fixture.promotionDelays'),[80,250,250,80], 'a new workspace starts with no burst');
          await evaluate('fixture.restorePromotionProbe();delete performance.now');
          assert.equal(await evaluate('fixture.detachedFits'),0,'detached terminals are never fitted by stale work');
          assert.equal(await evaluate('fixture.socketCount'),2);
        } else if (scenario === 'terminal-renderer-lifecycle') {
          // Only this scenario needs diagnostics; the headless replay image
          // intentionally includes only its own fixture dependencies.
          const { observeReplayGrid } = await import('./fixtures/replayGridDiagnostics.mjs');
          await waitFor('fixture.runtime()?.terminal.element?.isConnected');
          await evaluate('fixture.originalRuntime=fixture.runtime();fixture.originalSocket=fixture.originalRuntime.ws;fixture.originalGrid=[fixture.originalRuntime.terminal.cols,fixture.originalRuntime.terminal.rows];fixture.originalRelease=fixture.originalRuntime.releaseWebgl;fixture.output(["before-hidden",...Array.from({length:80},(_,i)=>"history-"+i),""].join(String.fromCharCode(13,10)));void 0');
          await waitFor('fixture.originalRuntime.terminal.buffer.active.getLine(80)?.translateToString(true)==="history-79" && fixture.originalRuntime.terminal.buffer.active.baseY>5');
          await evaluate('fixture.originalRuntime.terminal.scrollToLine(5)');
          await waitFor('fixture.originalRuntime.terminal.buffer.active.viewportY===5');
          const nativeWebgl = process.env.ORKWORKS_SHELL_WEBGL === '1';
          const fittedGrid = '(() => {const handle=fixture.runtime(),size=handle.fitAddon.proposeDimensions();return !!size && handle.terminal.cols===size.cols && handle.terminal.rows===size.rows})()';
          if (nativeWebgl) {
            await waitFor('[...fixture.originalRuntime.terminal.element.querySelectorAll(".xterm-screen > canvas")].map(c=>c.getContext("webgl2")).some(ctx=>ctx && !ctx.isContextLost())');
            await evaluate('fixture.firstContext=[...fixture.originalRuntime.terminal.element.querySelectorAll(".xterm-screen > canvas")].map(c=>c.getContext("webgl2")).find(Boolean);void 0');
            assert.equal(await evaluate('!!fixture.firstContext'), true, 'native WebGL renderer attached');
            await waitFor(fittedGrid);
            await evaluate('fixture.originalGrid=[fixture.originalRuntime.terminal.cols,fixture.originalRuntime.terminal.rows]');
          }
          await evaluate('fixture.select("other")');
          await waitFor('fixture.activeSessionId==="other" && fixture.runtime()?.wrapper.style.visibility==="visible"');
          assert.equal(await evaluate('fixture.originalRuntime.wrapper.style.display'), 'none');
          assert.equal(await evaluate('fixture.originalRuntime.releaseWebgl===undefined'), true, 'inactive terminal releases its renderer');
          if (nativeWebgl) await waitFor('fixture.firstContext.isContextLost()');
          await evaluate('fixture.originalSocket.onmessage({data:new TextEncoder().encode("while-hidden"+String.fromCharCode(13,10)).buffer});void 0');
          await waitFor('fixture.originalRuntime.terminal.buffer.active.getLine(81)?.translateToString(true)==="while-hidden"');
          assert.deepEqual(await evaluate('[fixture.originalRuntime.terminal.cols,fixture.originalRuntime.terminal.rows]'), await evaluate('fixture.originalGrid'));
          await evaluate('fixture.select("coding")');
          await waitFor('fixture.activeSessionId==="coding" && fixture.runtime()?.wrapper.style.visibility==="visible"');
          assert.equal(await evaluate('fixture.runtime()===fixture.originalRuntime && fixture.runtime().ws===fixture.originalSocket'), true);
          assert.equal(await evaluate('fixture.runtime().wrapper.style.display'), '');
          assert.equal(await evaluate('typeof fixture.runtime().releaseWebgl==="function" && fixture.runtime().releaseWebgl!==fixture.originalRelease'), true);
          assert.equal(await evaluate('fixture.socketCount'), 2, 'renderer switching never reconnects healthy terminal sockets');
          assert.equal(await evaluate('fixture.runtime().terminal.buffer.active.viewportY'), 5, 'scrollback position survives renderer recreation');
          if (nativeWebgl) {
            await waitFor('[...fixture.runtime().terminal.element.querySelectorAll(".xterm-screen > canvas")].map(c=>c.getContext("webgl2")).some(ctx=>ctx && ctx!==fixture.firstContext && !ctx.isContextLost())');
            await waitFor(fittedGrid);
            assert.equal(await evaluate('fixture.runtime().terminal.buffer.active.viewportY'), 5, 'WebGL promotion preserves scrollback position');
          }
          await evaluate('fixture.originalSocket.onmessage({data:new TextEncoder().encode(String.fromCharCode(27)+"[?1049h"+"alternate-before").buffer});void 0');
          await waitFor('fixture.runtime().terminal.buffer.active.type==="alternate"');
          await evaluate('fixture.select("other")');
          await waitFor('fixture.activeSessionId==="other" && fixture.originalRuntime.releaseWebgl===undefined');
          await evaluate('fixture.originalSocket.onmessage({data:new TextEncoder().encode(String.fromCharCode(13,10)+"alternate-hidden").buffer});void 0');
          await evaluate('fixture.select("coding")');
          await waitFor('fixture.activeSessionId==="coding" && fixture.runtime()?.wrapper.style.visibility==="visible"');
          await waitFor('fixture.runtime().terminal.buffer.active.type==="alternate" && Array.from({length:fixture.runtime().terminal.buffer.active.length},(_,i)=>fixture.runtime().terminal.buffer.active.getLine(i)?.translateToString(true)).includes("alternate-hidden")');
          await evaluate('fixture.originalSocket.onmessage({data:new TextEncoder().encode(String.fromCharCode(27)+"[?1049l").buffer});void 0');
          await waitFor('fixture.runtime().terminal.buffer.active.type==="normal" && fixture.runtime().terminal.buffer.active.getLine(81)?.translateToString(true)==="while-hidden"');
          assert.equal(await evaluate('fixture.runtime().terminal.buffer.active.getLine(0)?.translateToString(true)'), 'before-hidden');
          await win.setContentSize(1000,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="medium"');
          await click('details');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          await waitFor('fixture.originalRuntime.releaseWebgl===undefined');
          await evaluate('fixture.originalSocket.onmessage({data:new TextEncoder().encode("while-detached"+String.fromCharCode(13,10)).buffer});void 0');
          await waitFor('fixture.originalRuntime.terminal.buffer.active.getLine(82)?.translateToString(true)==="while-detached"');
          await click('terminal');
          await waitFor('fixture.runtime()?.wrapper.style.visibility==="visible" && typeof fixture.runtime().releaseWebgl==="function"');
          assert.equal(await evaluate('fixture.runtime()===fixture.originalRuntime && fixture.runtime().ws===fixture.originalSocket && fixture.socketCount===2'), true);
          // Force replay completion before the selected terminal's pending promotion.
          await evaluate('fixture.select("other")');
          await waitFor('fixture.runtime()?.id==="other" && fixture.runtime()?.wrapper.style.visibility==="visible"');
          await evaluate(`
            fixture.replayTrace=(${observeReplayGrid.toString()})(fixture);
            fixture.holdReplayFits();fixture.holdPromotion();fixture.replayTrace.mark('promotion-held');
            window.fetch=async url=>{
              if(typeof url==='string' && url.endsWith('/terminal-output'))fixture.replayTrace.mark('replay-fetch');
              return new Response(JSON.stringify({lines:['recorded replay'],cols:40,rows:12}),{headers:{'Content-Type':'application/json'}});
            };
            const ws=fixture.runtime().ws;ws.readyState=WebSocket.CLOSED;ws.onclose();void 0
          `);
          try {
            await waitFor('fixture.runtime().terminal.cols===40 && fixture.runtime().terminal.rows===12 && fixture.runtime().terminal.buffer.active.getLine(0)?.translateToString(true)==="recorded replay"');
          } catch (error) {
            try {
              console.error('[replay-grid-diagnostic]', JSON.stringify(await evaluate('fixture.replayTrace.report()', false)));
            } catch {
              console.error('[replay-grid-diagnostic] renderer snapshot unavailable');
            }
            throw error;
          }
          assert.equal(await evaluate('fixture.hostFits.length'), 1, 'host observer queued a fit');
          assert.ok(await evaluate('fixture.panelFits.length > 0'), 'panel resize queued a fit');
          for (const [queue, label] of [['hostFits', 'host observer'], ['panelFits', 'panel resize']]) {
            await evaluate(`fixture.${queue}.forEach(callback=>callback(performance.now()));void 0`);
            assert.deepEqual(await evaluate('[fixture.runtime().terminal.cols,fixture.runtime().terminal.rows]'), [40,12], `queued ${label} fit preserves the recorded replay grid`);
          }
          await evaluate('fixture.replayTrace.dispose()');
          await evaluate('fixture.promote()');
          assert.deepEqual(await evaluate('[fixture.runtime().terminal.cols,fixture.runtime().terminal.rows]'), [40,12], 'deferred promotion preserves the recorded replay grid');
        } else if (scenario === 'terminal-reattach' || scenario === 'terminal-reattach-closing') {
          await win.setContentSize(1300,700);
          await waitFor('fixture.runtime()?.terminal.element?.isConnected');
          const closing = scenario === 'terminal-reattach-closing';
          await evaluate('fixture.output("before drop");fixture.droppedRuntime=fixture.runtime();void 0');
          if (!closing) {
            await evaluate('const socket=fixture.droppedRuntime.ws;socket.readyState=WebSocket.CLOSED;socket.onclose();void 0');
            assert.equal(await evaluate('fixture.droppedRuntime.terminal.options.disableStdin'), true);
          }
          assert.equal(await evaluate('fixture.droppedRuntime.ended'), false);

          await evaluate('document.querySelector("[data-session-id=other] .session-row-select").click()');
          await waitFor('fixture.activeSessionId==="other" && fixture.runtime()?.wrapper.style.visibility==="visible"');
          await evaluate('fixture.otherRuntime=fixture.runtime();void 0');
          if (closing) await evaluate('fixture.droppedRuntime.ws.readyState=WebSocket.CLOSING');
          await evaluate('document.querySelector("[data-session-id=coding] .session-row-select").click()');
          await waitFor('fixture.activeSessionId==="coding" && fixture.runtime()?.wrapper.style.visibility==="visible"');
          assert.equal(await evaluate('fixture.runtime()===fixture.droppedRuntime'), false, 'returning to a live session must replace its closing or closed transport');
          assert.equal(await evaluate('fixture.droppedRuntime.disposed'), true);
          if (closing) await evaluate('const socket=fixture.droppedRuntime.ws;socket.readyState=WebSocket.CLOSED;socket.onclose();void 0');
          assert.equal(await evaluate('fixture.runtime().terminal.options.disableStdin'), false);
          assert.equal(await evaluate('fixture.socketCount'), 3);
          await evaluate('fixture.runtime().terminal.input("after-drop",true)');
          assert.deepEqual(await evaluate('fixture.input'), ['after-drop']);

          await evaluate('document.querySelector("[data-session-id=other] .session-row-select").click()');
          await waitFor('fixture.activeSessionId==="other" && fixture.runtime()?.wrapper.style.visibility==="visible"');
          assert.equal(await evaluate('fixture.runtime()===fixture.otherRuntime'), true, 'healthy transport is reused');
          assert.equal(await evaluate('fixture.socketCount'), 3);
        } else if (scenario === 'backend-loss') {
          await win.setContentSize(1000,700);
          await waitFor('document.querySelector(".shell-layout").dataset.mode==="medium"');
          await click('details');
          await waitFor('document.querySelector("[data-shell-region=utility]")');
          await evaluate('fixture.oldRuntime=fixture.runtime();fixture.setBackendStatus("unreachable")');
          await waitFor('fixture.oldRuntime.disposed');
          await evaluate('fixture.setBackendStatus("connected")');
          await click('terminal');
          await waitFor('fixture.runtime()?.terminal.element?.isConnected');
          assert.notEqual(await evaluate('fixture.runtime()===fixture.oldRuntime'),true);
          assert.equal(await evaluate('fixture.socketCount'),2);
          assert.equal(await evaluate('fixture.runtime().unavailable'),false);
        } else if (scenario === 'document-offline-switch') {
          await evaluate('fixture.setPreferences(old=>({...old,inspectorWidth:280}))');
          await click('details');
          await waitFor('document.querySelector("[data-shell-mode=document]")');
          const header = '.shell-region--inspector header';
          await assertHeaderRow(header);
          await evaluate('document.querySelector("[data-panel-more]").click()');
          await waitFor('document.querySelector("[data-shell-mode=document]").checkVisibility()');
          await captureReplay('inspector-header-menu');
          assert.ok(await evaluate(`(()=>{
            const button=document.querySelector('[data-shell-mode=document]'), r=button.getBoundingClientRect();
            return document.elementFromPoint(r.left+r.width/2,r.top+r.height/2)===button;
          })()`),'the open menu is reachable above the inspector content');
          await evaluate('document.querySelector("[data-shell-mode=document]").focus();document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Escape",bubbles:true}))');
          await waitFor('document.activeElement.matches("[data-panel-more][aria-expanded=false]")');
          await evaluate('fixture.setPreferences(old=>({...old,inspectorWidth:460}))');
          await waitFor('!document.querySelector("[data-panel-more]") && document.querySelector("[data-shell-mode=document]").checkVisibility()');
          await assertHeaderRow(header);
          await evaluate('fixture.setPreferences(old=>({...old,inspectorWidth:280}))');
          await waitFor('document.querySelector("[data-panel-more]")');
          await evaluate('document.querySelector("[data-panel-more]").click()');
          await evaluate('fixture.setBackendStatus("unreachable")');
          await evaluate('document.querySelector("[data-shell-mode=document]").click()');
          await waitFor('document.querySelector("[data-document-preview]")?.textContent.includes("backend is disconnected")');
          await waitFor('document.querySelector("[data-panel-more]")?.getAttribute("aria-expanded")==="false"');
          await assertHeaderRow(header);
          assert.equal(await evaluate('fixture.previewRefreshes || 0'), 0);
        }
        assert.deepEqual(await evaluate('fixture.errors'),[]);
        return;
      }
      await waitFor('document.querySelector("[data-shell-region=terminal]")');
      await waitFor('fixture.runtime()?.terminal.element?.isConnected');
      assert.equal(await evaluate('document.querySelectorAll("[data-shell-region]").length'), 2);
      await evaluate('(()=>{const button=document.querySelector("[data-shell-command=details]");button.focus();button.click()})()');
      await waitFor('document.querySelector("[data-shell-region=inspector]")');
      assert.equal(await evaluate('fixture.selections'), 0, 'inspection must not select or acknowledge');
      assert.equal(await evaluate('fixture.prompts'), 0, 'inspection cannot submit a prompt');
      assert.equal(await evaluate('document.querySelectorAll("[role=separator]").length'), 2);
      await evaluate('document.querySelector("[role=separator]").focus()');
      await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"ArrowRight",bubbles:true}))');
      await waitFor('document.querySelector("[role=separator]").getAttribute("aria-valuenow") === "256"');
      await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Home",bubbles:true}))');
      await waitFor('document.querySelector("[role=separator]").getAttribute("aria-valuenow") === "200"');
      const separator = await evaluate('(()=>{const r=document.querySelector("[role=separator]").getBoundingClientRect();return {x:Math.round(r.x+r.width/2),y:Math.round(r.y+r.height/2)}})()');
      win.webContents.sendInputEvent({type:'mouseDown',...separator,button:'left',clickCount:1});
      win.webContents.sendInputEvent({type:'mouseMove',x:separator.x+32,y:separator.y});
      win.webContents.sendInputEvent({type:'mouseUp',x:separator.x+32,y:separator.y,button:'left',clickCount:1});
      await waitFor('document.querySelector("[role=separator]").getAttribute("aria-valuenow") === "232"');
      assert.equal(await evaluate('!!document.querySelector("[data-shell-region=inspector]")'), false, 'resizing Sessions dismisses unpinned Details while the resize completes');
      await evaluate('(()=>{const button=document.querySelector("[data-shell-command=details]");button.focus();button.click()})()');
      await waitFor('document.querySelector("[data-shell-region=inspector] h2").textContent === "Details"');
      assert.equal(await evaluate('document.querySelectorAll("[data-shell-region=inspector]").length'), 1);
      await evaluate('(()=>{const button=document.querySelector("[data-shell-command=details]");button.focus();button.click()})()');
      await waitFor('!document.querySelector("[data-shell-region=inspector]")');
      assert.equal(await evaluate('document.activeElement.dataset.shellCommand'), 'details');

      await evaluate('fixture.originalRuntime=fixture.runtime(); fixture.output("before hiding\\r\\n")');
      await win.setContentSize(1000, 700);
      await evaluate('(()=>{const button=document.querySelector("[data-shell-command=details]");button.focus();button.click()})()');
      await waitFor('document.querySelector("[data-shell-region=utility]")');
      assert.equal(await evaluate('!!document.querySelector("[data-shell-region=sessions]")'), true);
      assert.equal(await evaluate('!!document.querySelector("[data-shell-region=terminal]")'), false);
      await evaluate('fixture.output("output while hidden\\r\\n")');
      await evaluate('(()=>{const button=document.querySelector("[data-shell-return]");button.focus();button.click()})()');
      await waitFor('document.querySelector("[data-shell-region=terminal]")');
      assert.equal(await evaluate('document.activeElement.dataset.shellCommand'), 'details');

      await waitFor('fixture.runtime()?.terminal.element?.isConnected');
      assert.equal(await evaluate('fixture.runtime()===fixture.originalRuntime'),true);
      assert.equal(await evaluate('fixture.socketCount'),1);
      await waitFor('Array.from({length:fixture.runtime().terminal.buffer.active.length},(_,i)=>fixture.runtime().terminal.buffer.active.getLine(i).translateToString()).join("\\n").includes("output while hidden")');
      assert.equal(await evaluate('fixture.input.length'),0,'navigation must not reach the PTY');
      await win.setContentSize(640, 700);
      await waitFor('document.querySelector(".shell-layout").dataset.mode === "compact"');
      await evaluate('(()=>{const button=document.querySelector("[data-shell-command=sessions]");button.focus();button.click()})()');
      await waitFor('document.getElementById("sessions-list") === document.activeElement');
      assert.equal(await evaluate('document.querySelectorAll("[data-shell-region]").length'), 1);
      await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true}))');
      await waitFor('document.querySelector("[data-shell-region=terminal]")');
      assert.equal(await evaluate('fixture.runtime()===fixture.originalRuntime'), true);
      assert.equal(await evaluate('fixture.socketCount'), 1);
      await evaluate('(()=>{const button=document.querySelector("[data-shell-command=details]");button.focus();button.click()})()');
      await waitFor('document.querySelector("[data-shell-region=utility]")');
      await evaluate('document.activeElement.dispatchEvent(new KeyboardEvent("keydown", {key:"Escape",bubbles:true}))');
      await waitFor('document.querySelector("[data-shell-region=terminal]")');
      assert.equal(await evaluate('document.activeElement.dataset.shellCommand'), 'details');
      assert.equal(await evaluate('fixture.selections'), 0);
      assert.equal(await evaluate('fixture.prompts'), 0);
      assert.deepEqual(await evaluate('fixture.errors'), []);
      await win.setContentSize(1280, 700);
      await waitFor('document.querySelector(".shell-layout").dataset.mode === "wide"');
      win.webContents.setZoomFactor(2);
      await waitFor('document.querySelector(".shell-layout").dataset.mode === "compact"');
      assert.equal(await evaluate('document.querySelectorAll("[data-shell-region]").length'), 1);
      assert.equal(await evaluate('fixture.runtime()===fixture.originalRuntime'), true);
      win.webContents.setZoomFactor(1);
      await waitFor('document.querySelector(".shell-layout").dataset.mode === "wide"');
      console.log('Fixed shell responsive destinations, resizing, zoom, and focus checks passed');

    } catch (error) {
      exitCode = 1;
      console.error('Shell scenario failed:', error);
      progress('capturing failure');
      try { await captureReplay('failure'); } catch (captureError) { console.error('Replay capture failed:', captureError); }
    } finally {
      progress(`exiting app: ${exitCode}`);
      app.exit(exitCode);
    }
  }).catch(error => { console.error(error); app.exit(1); });
} else {
  const { default: test } = await import('node:test');
  const { assertShellSubprocess, runShellSubprocess } = await import('./fixtures/shellSubprocess.mjs');
  const { createRequire } = await import('node:module');
  const { mkdirSync, mkdtempSync, writeFileSync, rmSync } = await import('node:fs');
  const { tmpdir } = await import('node:os');
  const { join, resolve } = await import('node:path');
  const { build } = await import('esbuild');
  function replayOutput(scenario, requested) {
    const links = scenario === 'app-review-terminal-links';
    const replay = ['app-review-replay', 'app-review-terminal-fill'].includes(scenario);
    const optional = ['jump-to-session','app-getting-started','app-tool-setup','app-settings-keyboard','session-attention-filter','app-creation-draft-selection','actions','region-focus','document-offline-switch'].includes(scenario);
    if (!links && requested && (replay || optional)) {
      const path = resolve(requested);
      mkdirSync(path, { recursive: true });
      return { path, temporary: false };
    }
    if (!links && !replay) return undefined;
    const prefix = links ? 'orkworks-terminal-links-artifacts-' : 'orkworks-replay-artifacts-';
    return { path: mkdtempSync(join(tmpdir(), prefix)), temporary: true };
  }

  function finishReplay(output, verify) {
    try {
      verify();
    } catch (error) {
      if (output) console.error('Replay artifacts:', output.path);
      throw error;
    }
    if (output?.temporary) {
      rmSync(output.path, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    } else if (output) {
      console.log('Replay artifacts:', output.path);
    }
  }

  test('successful shell runs release only auto-created replay folders', async () => {
    const { existsSync } = await import('node:fs');
    const requested = mkdtempSync(join(tmpdir(), 'orkworks-output-test-'));
    try {
      for (const scenario of ['app-review-replay', 'app-review-terminal-links']) {
        const output = replayOutput(scenario);
        try {
          writeFileSync(join(output.path, 'subprocess.log'), 'test');
          assert.throws(() => finishReplay(output, () => { throw new Error('failed'); }), /failed/);
          assert.ok(existsSync(output.path));
          finishReplay(output, () => {});
          assert.ok(!existsSync(output.path));
        } finally {
          rmSync(output.path, { recursive: true, force: true });
        }
      }
      finishReplay(replayOutput('app-review-replay', requested), () => {});
      assert.ok(existsSync(requested));
      assert.equal(replayOutput('actions'), undefined);
    } finally {
      rmSync(requested, { recursive: true, force: true });
    }
  });
  for (const scenario of ['app-settings-keyboard','app-coding-tools-keyboard','app-review-nav-shortcuts','app-review-terminal-fill','app-review-branch-recovery','app-review-inert-improvement','app-review-replay','recommendations-inbox','recommendation-breakdown-actions','recommendation-card-inbox','recommendation-evidence-detail','recommendation-outcome-history','recommendation-action-dismiss','recommendation-action-dismiss-failed','app-review-branch-documents','app-review-round-trip','jump-to-session','session-menu','session-title','copy-continuation-prompt','startup-bug-report','session-attention-override','session-attention-reason','session-capacity-inherited','session-capacity-checking','session-capped-aging','session-capped-evidence','peon-capture-inspector','app-skills-picker','app-getting-started','app-workspace-picker-connecting','app-peon-health','app-workspace-hook-notice','app-session-attention-alerts','app-session-auto-archive-alerts','app-session-alert-resume-warning','app-startup-composer','app-tool-setup','app-review-terminal-links','recommendation-status-error','app-review-changes','open-session-app','compact-menus','sidebar-icon-rail','app-review-archived-stale','recommendations-main','skills-main','inspector-dismissal','inspector-toolbar-focus','inspector-overlay','toolbar-summary','actions-sources','actions-short-window','actions','app-review-cancel-workspace','app-review-create-persistence','app-review-terminal-noop','app-review-active-save-queue','app-review-native-focus','app-review-shared-request','app-review-composer-origin','app-review-stale-read-restore','app-review-composer-return','app-review-short-chrome','app-review-initial-error','app-review-details-request','app-review-navigation-recovery','app-review-opening-navigation','app-review-history','app-review-replay-cancel','app-review-pending-enrichment','app-review-pending-enrichment-restore','app-review-pending-enrichment-race-restore','app-review-restore','app-review','resume-session','app-new-session','app-creation-draft-recovery','app-creation-draft-late','app-creation-draft-budget','app-creation-draft-selection','app-creation-draft-predispatch','app-creation-draft-invalid','new-session','workspace-navigation','short-sidebar','sidebar-controls','baseline','region-focus','focus','sessions-toggle','sessions-queued-arrows','sessions-browse','session-attention-filter','session-group-context','terminal-copy-context-menu','terminal-launch-color','terminal-warm-browse-fit','terminal-renderer-lifecycle','terminal-reattach','terminal-reattach-closing','terminal-output-gap','backend-loss','document-offline-switch','utility-sessions-focus','hidden-resize','empty-terminal-return','preferences-migration','preferences-recovery','reset-confirmation','utility-scope']) test('fixed shell: '+scenario, async () => {
    const require = createRequire(import.meta.url);
    const root = fileURLToPath(new URL('../', import.meta.url));
    const alertScenario = ['app-session-attention-alerts', 'app-session-auto-archive-alerts', 'app-session-alert-resume-warning'].includes(scenario);
    const settingsUsage = scenario === 'app-settings-keyboard';
    const harnesses = [];
    if (settingsUsage || ['app-tool-setup', 'app-creation-draft-selection', 'app-creation-draft-predispatch'].includes(scenario)) {
      harnesses.push({id:'codex', name:'Codex', retired:false, launch:{kind:'command-template', command:'codex', args:[], modelPrefix:null}, defaultModel:null, integration:settingsUsage ? {kind:'codex'} : null});
      if (settingsUsage || scenario === 'app-tool-setup') {
        harnesses.push({id:'copilot', name:'GitHub Copilot', retired:false, launch:{kind:'command-template', command:'copilot', args:[], modelPrefix:null}, defaultModel:null, integration:null});
      }
      harnesses.push({id:'generic-shell', name:'Shell', retired:false, launch:{kind:'platform-shell', login:true}, defaultModel:null, integration:null});
    }
    const activeHarnessIds = scenario === 'app-tool-setup' ? ['codex','generic-shell']
      : harnesses.length ? harnesses.map(tool => tool.id)
      : scenario === 'app-coding-tools-keyboard' ? [] : ['generic-shell'];
    const directory = mkdtempSync(join(tmpdir(), 'orkworks-shell-'));
    try {
      const output = replayOutput(scenario, process.env.ORKWORKS_REPLAY_ARTIFACT_DIR);
      const replayArtifacts = output?.path;
      if (settingsUsage) {
        const { renderOrklorePreview } = await import('../vite.config.mjs');
        writeFileSync(join(directory, 'orklorePreview.html'), renderOrklorePreview());
      }
      const bundle = await build({
        stdin: { contents: `
          import React, {useCallback, useMemo, useRef, useState} from 'react';
          import {createRoot} from 'react-dom/client';
          import {flushSync} from 'react-dom';
          import ApplicationShell from './src/components/ApplicationShell';
          import App from './src/App';
          import Toggle from './src/components/Toggle';
          import NewSessionDialog from './src/components/NewSessionDialog';
          import {WorkspaceHistoryDropdown} from './src/components/WorkspaceHistoryDropdown';
          import ShellPreferencesNotice from './src/components/ShellPreferencesNotice';
          import {useShellPreferences} from './src/useShellPreferences';
          import {publishWorkspaceUpdateSignal} from './src/workspaceUpdateSignals';
          import './src/styles/tokens.css';
          import './src/App.css';
          import {getTerminal, getLiveTerminalCount, hideTerminal, showTerminal} from './src/terminalStore';
          import {APPEARANCE_PALETTE_OPTIONS, applyAppearance} from './src/theme';
          import {Terminal as FixtureTerminal} from '@xterm/xterm';
          const fixture = window.fixture = {selections:0,prompts:0,settingsOpened:0,sessionsCreated:0,errors:[],ready:true};
          if (${javascriptLiteral(scenario)} === 'sessions-queued-arrows') fixture.flushBoundary=flushSync;
          if (${javascriptLiteral(scenario)} === 'app-review-terminal-links') {
            fixture.linkTrace=[];
            fixture.traceLink=value=>{fixture.linkTrace.push({at:performance.now(),...value});fixture.linkTrace=fixture.linkTrace.slice(-32)};
            fixture.linkState=()=>{const terminal=fixture.linkTerminal;const screen=terminal?.element?.querySelector('.xterm-screen');return {cols:terminal?.cols,rows:terminal?.rows,line:terminal?.buffer.active.getLine(0)?.translateToString(true),screen:screen?.getBoundingClientRect().toJSON(),transform:terminal?.element?.style.transform,pointer:screen?.classList.contains('xterm-cursor-pointer')}};
            const register=FixtureTerminal.prototype.registerLinkProvider;
            FixtureTerminal.prototype.registerLinkProvider=function(provider){
              fixture.linkTerminal=this;
              return register.call(this,{provideLinks:(y,callback)=>provider.provideLinks(y,links=>{fixture.traceLink({type:'provider',y,links:links?.map(({text,range})=>({text,range})),state:fixture.linkState()});callback(links)})});
            };
            document.addEventListener('mousemove',event=>fixture.traceLink({type:'move',x:event.clientX,y:event.clientY,target:event.target?.className,state:fixture.linkState()}),true);
            // Gate only the synthetic replay record; the real terminal parser,
            // renderer and link provider still process it after explicit release.
            const writeln=FixtureTerminal.prototype.writeln;
            FixtureTerminal.prototype.writeln=function(...args){
              if(fixture.holdReplayWrite && this!==fixture.runtime()?.terminal){fixture.releaseReplayWrite=()=>{fixture.holdReplayWrite=false;writeln.apply(this,args)};return;}
              return writeln.apply(this,args);
            };
          }
          if (${javascriptLiteral(scenario)} === 'terminal-renderer-lifecycle') {
            // Retain real observer delivery, but let the test deliberately queue
            // the host and panel fits before replay and release them afterward.
            const NativeResizeObserver = window.ResizeObserver;
            const resizeCallbacks = new WeakMap();
            window.ResizeObserver = class extends NativeResizeObserver {
              constructor(callback) { super(callback); resizeCallbacks.set(this, callback); }
            };
            const holdFrames = trigger => {
              const schedule = window.requestAnimationFrame;
              const frames = [];
              window.requestAnimationFrame = callback => { frames.push(callback); return -frames.length; };
              try { trigger(); } finally { window.requestAnimationFrame = schedule; }
              return frames;
            };
            fixture.holdReplayFits = () => {
              const observer = fixture.runtime().resizeObserver;
              fixture.hostFits = holdFrames(() => resizeCallbacks.get(observer)([], observer));
              fixture.panelFits = holdFrames(() => window.dispatchEvent(new Event('resize')));
            };
          }
          window.addEventListener('error', e => fixture.errors.push(e.error?.stack || e.message));
          window.addEventListener('unhandledrejection', e => fixture.errors.push(String(e.reason)));
          fixture.socketCount=0;fixture.input=[];fixture.pins=0;fixture.workspaceOpens=0;
          window.WebSocket=class {
            static OPEN=1; static CLOSING=2; static CLOSED=3; readyState=1; bufferedAmount=0;
            input=[];
            constructor(url){
              if(String(url).includes("/workspace/updates")){
                if(${javascriptLiteral(scenario)}.startsWith('app-review-pending-enrichment') || ${alertScenario}){
                  fixture.workspaceSocket=this;
                  fixture.workspaceFrame=frame=>this.onmessage({data:JSON.stringify({version:1,instance:"fixture",
                    generation:1,workspace:"/tmp/test",...frame})});
                }else queueMicrotask(()=>this.onerror?.());
                return;
              }
              this.url=String(url);
              fixture.socketCount++;fixture.socket=this;
              queueMicrotask(()=>{
                this.onopen?.();
                if (!['terminal-launch-color','terminal-output-gap'].includes(${javascriptLiteral(scenario)})) {
                  this.onmessage?.({data:JSON.stringify({type:'replay-start',cursor:0})});
                }
              });
            }
            send(payload){
              if(payload==="refresh")return;
              const message=JSON.parse(payload);
              if(message.type==='input'){
                this.input.push(message.data);
                fixture.input.push(message.data);
              }
            }
            close(){}
          };
          fixture.output=text=>fixture.socket.onmessage({data:new TextEncoder().encode(text).buffer});
          fixture.runtime=()=>getTerminal(fixture.activeSessionId||'coding');
          fixture.appearance=(mode,palette='phosphor',terminalFollowsLightMode=true)=>applyAppearance({mode,palette,resolvedTheme:mode,terminalFollowsLightMode});
          fixture.appearancePalettes=APPEARANCE_PALETTE_OPTIONS.map(option=>option.id);
          fixture.mountStatusSwitches = host => {
            const root = createRoot(host);
            flushSync(() => root.render(['needs-you', 'error', 'in-progress'].flatMap(state =>
              [false, true].map(checked => <Toggle key={state + checked} checked={checked}
                visualState={state} onChange={() => {}} ariaLabel={state + ' ' + checked}
                disabled={state === 'in-progress'} />))));
            return () => root.unmount();
          };
          fixture.runtimeCount=()=>getLiveTerminalCount();
          fixture.holdPromotion=()=>{
            const handle=fixture.runtime();hideTerminal(handle);
            const schedule=window.setTimeout;
            window.setTimeout=(callback,delay,...args)=>{
              if(delay===80){fixture.promote=()=>callback(...args);return 0;}
              return schedule(callback,delay,...args);
            };
            try{showTerminal(handle);}finally{window.setTimeout=schedule;}
          };
          window.orkworks = {platform:${javascriptLiteral(scenario)}==='terminal-copy-context-menu'?'win32':undefined,copyToClipboard:async text=>{fixture.clipboardWrites.push(text)},pasteIntoTerminal:async()=>{fixture.nativePasteCalls=(fixture.nativePasteCalls||0)+1},getSkillInventory:async()=>({skills:[],diagnostics:[],roots:[],apm:{available:true,compatible:true,path:"/usr/local/bin/apm",version:"0.33.0",executableOverride:null,message:"APM 0.33.0 supports reviewed installation."}}),pickSkillSource:async()=>'/tmp/skill',previewSkillAdd:async request=>{fixture.skillRequest=request;return null},notifyPanelVisibility:()=>{},getBackendUrl:()=>Promise.resolve('http://127.0.0.1:12345'),getWorkspaceHistory:async()=>({pinned:[],recent:['/tmp/test','/tmp/other'],diagnostic:null}),getBrainAnalysis:async ws=>({workspacePath:ws,configured:true,provider:'codex',model:'gpt-5.4',reasoningEffort:'medium',backgroundEnabled:false,unavailableReason:null,bundleVersion:'brain-5',run:null,latestSnapshot:null,previousSnapshot:null,snapshots:[]}),runBrainAnalysis:async()=>({outcome:'unavailable',runId:null,reason:'Stubbed in fixture'}),cancelBrainAnalysis:async()=>({cancelled:false,runId:null})};
          if(${scenario === 'app-getting-started'}) window.orkworks.getWorkspaceHistory=async()=>({pinned:[],recent:[],diagnostic:null});
          if(${scenario === 'app-skills-picker'}) window.orkworks.getWorkspaceHistory=async()=>new Promise(resolve=>{fixture.finishWorkspaceHistory=resolve});
          if(${scenario === 'app-workspace-picker-connecting'}) window.orkworks.getWorkspaceHistory=async()=>({pinned:[],recent:['/tmp/alpha-project','/tmp/beta-project'],diagnostic:null});
          fixture.nativeInspections=[];fixture.nativeOpened=[];
          window.orkworks.inspectSessionApp=async(...args)=>fixture.nativeInspections.push(args);
          window.orkworks.sessionApps={codex:true,claude:true,vscode:true,claudeSupported:true};
          window.orkworks.openSessionApp=async(...args)=>{if(fixture.nativeFailure)throw new Error('App refused');fixture.nativeOpened.push(args)};
          fixture.titleRequests=[];
          window.orkworks.sessionTitle=async request=>{fixture.titleRequests.push(request);if(fixture.deferTitle)await new Promise(resolve=>fixture.finishTitle=resolve);if(fixture.failTitle)throw new Error('Could not confirm title');return {title:request.action==='automatic'?'Automatic login topic':request.title,automatic:request.action!=='set'}};
          fixture.attentionOverrideRequests=[];
          window.orkworks.sessionAttentionOverride=async request=>{fixture.attentionOverrideRequests.push(request);if(fixture.failAttentionOverride)throw new Error('Could not update status');const attention=request.action==='set'?request.attention:null;fixture.setSessionOverrides({[request.sessionId]:{attention:attention??'idle',attentionSource:request.action==='set'?'user':'unknown'}});return {attention,automatic:request.action!=='set'}};
          window.orkworks.pinWorkspacePath=async path=>{
            fixture.pins++;
            if(fixture.deferWorkspacePin)await new Promise(resolve=>{fixture.finishWorkspacePin=resolve;});
            return {pinned:[path],recent:['/tmp/test'],diagnostic:null};
          };
          window.orkworks.unpinWorkspacePath=async()=>({pinned:[],recent:['/tmp/test','/tmp/other'],diagnostic:null});
          window.orkworks.forgetWorkspacePath=async()=>({pinned:[],recent:['/tmp/test'],diagnostic:null});
          window.orkworks.readGitChanges=async request=>{
            if(request.kind==='bases'){if(fixture.deferBases)await new Promise(resolve=>fixture.finishBases=resolve);const refs=fixture.baseRefs||['refs/heads/main','refs/heads/release'];return {refs,defaultRef:refs[0]||null,limited:false,unavailableReason:null};}
            const branchName=fixture.currentBranch||fixture.branch||'feature';
            const branchCommits=branchName==='feature-two'
              ? [{oid:'44444444dddddddddddddddddddddddddddddddd',shortOid:'44444444',subject:'Feature two commit',kind:'ordinary',parentCount:1,baselineOid:'00000000dddddddddddddddddddddddddddddddd'}]
              : [
                {oid:'33333333cccccccccccccccccccccccccccccccc',shortOid:'33333333',subject:'Merge feature',kind:'merge',parentCount:2,baselineOid:'22222222bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'},
                {oid:'22222222bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',shortOid:'22222222',subject:'Second change',kind:'ordinary',parentCount:1,baselineOid:'11111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'},
                {oid:'11111111aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',shortOid:'11111111',subject:'First change',kind:'ordinary',parentCount:1,baselineOid:'00000000dddddddddddddddddddddddddddddddd'},
              ];
            if(request.kind==='file'){
              let defaultPatch=request.snapshotId.includes('branch')?'+committed edit':'+working edit';
              if(request.snapshotId.includes('11111111'))defaultPatch='+commit-1 edit';
              else if(request.snapshotId.includes('22222222'))defaultPatch='+commit-2 edit';
              else if(request.snapshotId.includes('33333333'))defaultPatch='+merge-commit edit';
              else if(request.snapshotId.includes('44444444'))defaultPatch='+feature-two edit';
              let patchText=fixture.changePatch||defaultPatch;
              if(${javascriptLiteral(scenario)}==='app-review-round-trip'){
                if(request.snapshotId.includes('uncommitted')){
                  patchText=fixture.uncommittedPatch||('@@ -1,2 +1,82 @@\\n-old\\n+working-v1\\n'+Array.from({length:80},(_,i)=>'+workline'+i).join('\\n'));
                } else if(request.fileId==='second-file'){
                  patchText='@@ -1,1039 +1,1039 @@\\n'+Array.from({length:1039},(_,i)=>' const line'+i+' = '+i+';').join('\\n')+'\\n@@ -1040,2 +1040,12 @@\\n-const before = 0;\\n+const targetHunk1050 = "resume-here";\\n'+Array.from({length:40},(_,i)=>' const tail'+i+' = '+i+';').join('\\n');
                } else {
                  patchText='@@ -1,2 +1,3 @@\\n const a = 1;\\n+const firstFileChange = 2;';
                }
              }
              const result={snapshotId:request.snapshotId,fileId:request.fileId,patch:patchText,notice:null};
              if(fixture.deferPatch)await new Promise(resolve=>fixture.finishPatch=resolve);
              return result;
            }
            fixture.captureCount=(fixture.captureCount||0)+1;
            if(fixture.branchCommitRequests&&request.comparison==='branch')fixture.branchCommitRequests.push(request.commitOid||null);
            if(fixture.changeFailure)throw new Error('fixture refresh failed');
            const selectedCommit=request.comparison==='branch'&&request.commitOid?branchCommits.find(c=>c.oid===request.commitOid)||null:null;
            const snapTag=selectedCommit?(request.comparison+'-'+selectedCommit.shortOid):request.comparison;
            const files=${javascriptLiteral(scenario)}==='app-review-round-trip'
              ? (request.comparison==='branch'
                ? [{id:'first-file',path:'src/first.ts',oldPath:null,status:'Modified',additions:1,deletions:0,notice:null},{id:'second-file',path:'src/second.ts',oldPath:null,status:'Modified',additions:1050,deletions:1,notice:null}]
                : (fixture.omitWorkingFile
                  ? [{id:'other-working',path:'src/other-working.ts',oldPath:null,status:'Modified',additions:1,deletions:0,notice:null}]
                  : [{id:'working-file',path:'src/working.ts',oldPath:null,status:'Modified',additions:81,deletions:1,notice:null}]))
              : [{id:'file',path:'src/change.ts',oldPath:null,status:'Modified',additions:1,deletions:0,notice:null}];
            const result={
              snapshotId:snapTag+'-'+request.sessionId+'-'+fixture.captureCount,
              sessionId:request.sessionId,
              worktree:fixture.worktree||'/tmp/test',
              gitContextSource:fixture.worktree?'agent':'launch',
              branch:branchName,
              comparison:request.comparison,
              baseRef:request.baseRef||null,
              baseOid:'bbbbbbbb',
              baselineOid:selectedCommit?selectedCommit.baselineOid:'aaaaaaaa',
              headOid:'cccccccc',
              commitOid:selectedCommit?selectedCommit.oid:null,
              commitKind:selectedCommit?selectedCommit.kind:null,
              commitSubject:selectedCommit?selectedCommit.subject:null,
              commitParentCount:selectedCommit?selectedCommit.parentCount:null,
              commits:request.comparison==='branch'?branchCommits:[],
              commitsLimited:false,
              capturedAt:'2026-10-24T10:00:00Z',
              partial:!!fixture.partialChanges,
              notice:null,
              files,
            };
            if(${javascriptLiteral(scenario)}==='app-review-changes')result.files.push({id:'other-file',path:'src/other.ts',oldPath:null,status:'Modified',additions:1,deletions:0,notice:null});
            if(fixture.omitOtherFile)result.files=result.files.filter(f=>f.id!=='other-file');
            if(fixture.emptyChanges)result.files=[];
            if(fixture.deferChanges)await new Promise(resolve=>fixture.finishChanges=resolve);
            return result;
          };
          fixture.noticeCommands=[];fixture.preferenceWrites=0;fixture.preferenceReads=0;fixture.rebuildCalls=0;fixture.resetCalls=0;fixture.cancelRebuild=true;
          fixture.snapshot={preferences:{sessionsWidth:240,inspectorWidth:320,sessionsVisible:true,density:'low'},revision:0,diagnostic:${javascriptLiteral(scenario)}==='preferences-recovery'?'corrupt_record':null};
          Object.assign(window.orkworks,{
            getShellLayout:async()=>{fixture.preferenceReads++;return {...fixture.snapshot}},
            getLayout:async()=>'{}',
            saveShellLayout:async preferences=>{fixture.preferenceWrites++;fixture.snapshot={preferences,revision:fixture.snapshot.revision+1,diagnostic:null};return {ok:true}},
            resetShellLayout:async()=>{fixture.resetCalls++;return {ok:false}},
            rebuildShellLayout:async()=>{fixture.rebuildCalls++;if(fixture.cancelRebuild)return {ok:false,diagnostic:'user_cancelled'};fixture.snapshot.diagnostic=null;return {ok:true}}
          });
          if ((${javascriptLiteral(scenario)}.startsWith('app-'))) {
            if(${scenario === 'app-tool-setup'}) fixture.deferDetection=true;
            fixture.posts=0;fixture.navigation=[];fixture.navigationRebuilds=0;fixture.cancelNavigationRebuild=true;fixture.navigationDiagnostic=${javascriptLiteral(scenario)}.includes('navigation-recovery')?'corrupt_record':null;fixture.activeWrites=0;fixture.reads=[];
            fixture.plan='# Current plan';fixture.planSelections=[];fixture.documentKinds=[];fixture.documentSelectionIds=[];
            if(${javascriptLiteral(scenario)}==='app-review-terminal-links')fixture.plan='# Clicked document';fixture.savedSurface=${javascriptLiteral(scenario)}.includes('restore')||${javascriptLiteral(scenario)}==='app-review-opening-navigation'?'review':'terminal';
            const reviewSession=id=>({id,label:id,harness:'generic-shell',harnessId:'generic-shell',lifecycle:'alive',status:'running',cwd:'/tmp/test',created_at:'2026-10-13T10:00:00Z',memoryState:'live',resumeStrategy:'none',hasOpenablePlan:true,repoRoot:'/tmp/test',branch:'feature'});
            fixture.sessionList=${javascriptLiteral(scenario)}.startsWith('app-review')||${javascriptLiteral(scenario)}==='app-startup-composer'?[reviewSession('created'),reviewSession('other')]:[];
            if(${scenario === 'app-review-nav-shortcuts'}) {
              fixture.sessionList=[
                {...reviewSession('created'), attention:'working'},
                {...reviewSession('failed-sess'), attention:'failed'},
                {...reviewSession('blocked-sess'), attention:'blocked'},
                {...reviewSession('needs-sess'), attention:'needs_you'},
              ];
            }
            if(${scenario === 'app-review-branch-documents' || scenario === 'app-review-round-trip'})for(const session of fixture.sessionList)session.planDocuments={branch:'feature',sharedSessions:2,steps:[{kind:'design',title:'Design document',available:true,pinned:false,source:'git_history',selectionId:'d'.repeat(64)},{kind:'implementation',title:'Implementation document',available:true,pinned:${scenario === 'app-review-round-trip'},source:'agent_reported',selectionId:'a'.repeat(64)}]};
            if(${scenario === 'app-review-round-trip'})fixture.currentImplementation='# Pinned Implementation Plan\\n\\n'+Array.from({length:30},(_,i)=>'Requirement '+(i+1)+': Detailed acceptance requirement text that wraps cleanly across multiple lines when the desktop window is narrowed from wide to compact layout for keyboard review round trips.').join('\\n\\n');
            if (${alertScenario}) {
              fixture.focused=true;
              Object.defineProperty(document, "visibilityState", {get:()=>"visible"});
              document.hasFocus=()=>fixture.focused;
              fixture.sessionList=[{...reviewSession("created"),attention:"working"},{...reviewSession("other"),attention:"needs_you"}];
              let alertSequence=0;
              fixture.patchAlertSessions=patches=>{
                const changed=[];
                fixture.sessionList=fixture.sessionList.map(session=>{
                  if (!Object.hasOwn(patches,session.id)) return session;
                  const next={...session,...patches[session.id]};
                  changed.push(next);
                  return next;
                });
                const base=alertSequence++;
                fixture.workspaceFrame({type:"sessions-delta",base,sequence:alertSequence,changed,removed:[]});
              };
              fixture.patchAlertSession=(id, patch)=>fixture.patchAlertSessions({[id]:patch});
              fixture.setAttention=(id, attention)=>fixture.patchAlertSession(id,{attention});
              fixture.desktopAlerts=[];fixture.closedAlerts=[];fixture.desktopEnabled=${scenario === 'app-session-auto-archive-alerts'};
            }
            fixture.documentResets=[];
            if(${scenario === 'app-review-branch-recovery'})fixture.sessionList[0].planDocuments={branch:'feature',sharedSessions:2,steps:[],recoveryId:'a'.repeat(64),notice:'Saved choices could not be read. Reset to restore discovery.'};
            if(['app-review-terminal-links','app-review-replay'].includes(${javascriptLiteral(scenario)})){fixture.sessionList[0].hasOpenablePlan=false;fixture.sessionList[1].lifecycle='dead';fixture.sessionList[1].status='ended';}
            if(${javascriptLiteral(scenario)}==='app-review-stale-read-restore')fixture.deferRead=true;
            if(${scenario === 'app-review'})fixture.sessionList[0].label='Review session '+'x'.repeat(180);
            if(${javascriptLiteral(scenario)}==='app-review-archived-stale')fixture.sessionList[1].sessionState='archived';
            if(${javascriptLiteral(scenario)}==='app-review-history'){fixture.sessionList[1].lifecycle='dead';fixture.sessionList[1].status='ended';}
            if (${javascriptLiteral(scenario)} === 'app-review-replay-cancel') {
              fixture.replayRequests=[];
              fixture.sessionList[1] = {...fixture.sessionList[1], lifecycle:'dead', status:'ended'};
              fixture.sessionList.push(...['history-a','history-b'].map(id=>({...reviewSession(id),lifecycle:'dead',status:'ended'})));
            }
            if (${javascriptLiteral(scenario)} === 'app-review-active-save-queue') {
              fixture.activeWriteIds=[];
              fixture.sessionList.push(...['history-a','history-b'].map(id=>({...reviewSession(id),lifecycle:'dead',status:'ended'})));
            }
            fixture.runtime=()=>getTerminal('created');
            Object.assign(window.orkworks,{
              onBackendLifecycle:callback=>{fixture.lifecycle=callback;queueMicrotask(()=>callback(${['app-workspace-picker-connecting','app-getting-started'].includes(scenario)}?{state:'picker'}:{state:'ready',workspace:${javascriptLiteral(scenario)}==='app-skills-picker'?null:{path:'/tmp/test',workspaceIdentity:'/tmp/test',lastActiveSessionId:${javascriptLiteral(scenario)}.startsWith('app-review') || ${alertScenario}?'created':null,activeHarnessIds:${javascriptLiteral(activeHarnessIds)}},historyDiagnostic:null}));return ()=>{}},
              onUpdateStatus:()=>()=>{},onMenuCommand:callback=>{fixture.menu=callback;return ()=>{}},
              onSessionTrial: callback => {
                fixture.updateTrial = callback;
                fixture.trialStarts ??= [];
                fixture.trialStops ??= [];
                return () => { fixture.updateTrial = null; };
              },
              startSessionTrial: async (workspace, run) => {
                fixture.trialStarts.push({workspace, run});
                if (fixture.failTrial) throw Error("unavailable");
                if (fixture.delayTrial) await new Promise((resolve, reject) => { fixture.resolveTrial = resolve; fixture.cancelTrial = reject; });
              },
              stopSessionTrial: async run => {
                fixture.trialStops.push(run);
                if (fixture.delayTrial) {
                  fixture.cancelTrial(Error("cancelled"));
                  await new Promise(resolve => { fixture.finishStop = resolve; });
                }
                if (fixture.rejectStop) throw Error("unconfirmed");
              },
              workspaceInterest: async (path, change) => {
                if (path !== "/tmp/test") throw Error("wrong workspace");
                fixture.interestWrites ??= 0;
                if (change) {
                  if (fixture.rejectInterest || change.binding !== "current") throw Error("save failed");
                  fixture.interestWrites++;
                  fixture.interested = change.interested;
                }
                return { binding:"current", interested:fixture.interested ?? false };
              },
              getInitialWorkspace:async()=>({workspace:null,historyDiagnostic:null}),
              openWorkspace:async()=>new Promise(resolve=>{fixture.cancelWorkspacePicker=resolve}),
              openRememberedWorkspace:async path=>{fixture.openedRememberedPaths=fixture.openedRememberedPaths||[];fixture.openedRememberedPaths.push(path);return new Promise((resolve,reject)=>{fixture.resolveRememberedWorkspace=resolve;fixture.rejectRememberedWorkspace=reject})},
              getSettings:async()=>({debug:{showSessionIds:false,rendererHealthLogMs:0}}),
              getProviderModels:async id=>{
                if(id==='codex' && fixture.deferModels) await new Promise(resolve=>fixture.modelResolvers.push(resolve));
                return (${['app-creation-draft-selection','app-creation-draft-predispatch'].includes(scenario)} && id==='codex' && fixture.modelAvailable!==false)?{models:['fixture-model'],modelOptions:[{id:'fixture-model',reasoningEfforts:fixture.effortAvailable===false?[{id:'low',description:'Low'}]:[{id:'high',description:'High'}]}]}:{models:[]};
              },getHarnessIntegrationStatus:async()=>{if(fixture.deferDetection)await new Promise(resolve=>fixture.releaseDetection=resolve);return {ok:true,status:{toolDetected:fixture.toolDetected!==false}}},getWorkspaceNavigation:async()=>({lastCentralSurface:fixture.savedSurface,revision:0,diagnostic:fixture.navigationDiagnostic}),
              completeWorkspaceNavigation:async surface=>{if(["corrupt_record","unsupported_version"].includes(fixture.navigationDiagnostic))return {ok:false,diagnostic:fixture.navigationDiagnostic};fixture.navigation.push(surface);if(${javascriptLiteral(scenario)}==='app-review-create-persistence')fixture.savedSurface=surface;return {ok:true}},
              rebuildWorkspaceNavigation:async()=>{fixture.navigationRebuilds++;if(fixture.cancelNavigationRebuild)return {ok:false,diagnostic:'user_cancelled'};fixture.navigationDiagnostic=null;return {ok:true}},
              resetSavedPlanDocuments:async (id,recoveryId)=>{fixture.documentResets.push([id,recoveryId]);await new Promise((resolve,reject)=>{fixture.finishDocumentReset=resolve;fixture.rejectDocumentReset=reject})},
              selectTerminalPlan:async (id,path)=>{fixture.planSelections.push([id,path]);if(fixture.selectionFailure)throw new Error('Document is unavailable');if(fixture.deferSelection)await new Promise(resolve=>fixture.finishSelection=resolve);return fixture.selectedDocument},
              getPlanContent:async (id,kind,selectionId)=>{fixture.reads.push(id);if(kind){fixture.documentKinds.push(kind);fixture.documentSelectionIds.push(selectionId)}if(fixture.deferRead)return new Promise((resolve,reject)=>{fixture.resolveRead=resolve;fixture.rejectRead=reject});if(fixture.unreadable)throw new Error('Missing plan');if(${scenario === 'app-review-branch-documents' || scenario === 'app-review-round-trip'})return kind==='design'?fixture.previewMarkup||'# Design document':fixture.currentImplementation||'# Implementation document';return id==='other'?'# Other session plan':fixture.plan},
              requestPlanReview:async (id,kind,selectionId)=>{fixture.prompts++;fixture.promptSession=id;fixture.promptKind=kind;fixture.promptSelectionId=selectionId;await new Promise((resolve,reject)=>{fixture.finishPrompt=resolve;fixture.rejectPrompt=reject})},
            });
            if (${scenario === 'app-peon-health'}) {
              fixture.sessionList = [{...reviewSession('created'), peonDiagnostics:{
                schedulerState:'failed', reason:'provider_exhausted', errorSummary:'PRIVATE_DETAIL',
                lastAttemptAt:new Date(Date.now()-60000).toISOString(), lastSuccessfulInferenceAt:null,
              }}];
            }
            if (${scenario === 'app-workspace-hook-notice'}) {
              window.orkworks.getBackendToken=()=>"hook-notice-test-token";
              const setTimer = window.setTimeout.bind(window);
              const clearTimer = window.clearTimeout.bind(window);
              window.setTimeout = (callback, delay, ...args) => {
                if (delay !== 15000) return setTimer(callback, delay, ...args);
                fixture.hookRetry = callback;
                return -1;
              };
              window.clearTimeout = timer => {
                if (timer === -1) delete fixture.hookRetry;
                else clearTimer(timer);
              };
              fixture.runHookRetry = () => {
                const retry = fixture.hookRetry;
                delete fixture.hookRetry;
                retry();
              };
            }
            if (${['app-session-attention-alerts', 'app-session-auto-archive-alerts'].includes(scenario)}) {
              window.orkworks.saveDesktopSessionNotifications=async enabled=>{fixture.desktopEnabled=enabled};
              window.orkworks.showSessionAttentionNotification=(id,kind)=>new Promise(complete=>fixture.desktopAlerts.push({id,kind,complete}));
              window.orkworks.closeSessionAttentionNotification=async id=>{fixture.closedAlerts.push(id)};
            }
            if (${['app-peon-health','app-workspace-hook-notice','app-session-attention-alerts','app-session-auto-archive-alerts','app-settings-keyboard','app-coding-tools-keyboard','app-new-session','app-creation-draft-selection','app-review-nav-shortcuts'].includes(scenario)}) {
              window.orkworks.getSettings=async()=>({
                hotkeys:${scenario === 'app-settings-keyboard' ? '{newSession:"CmdOrCtrl+Shift+S"}' : '{}'},defaultHotkeys:{},retention:{version:2,autoArchiveAfterDays:7,autoArchiveActiveSessions:${scenario !== 'app-creation-draft-selection'},deleteArchivedAfterDays:30},desktopSessionNotifications:fixture.desktopEnabled,
                debug:{showSessionIds:false,rendererHealthLogMs:0},
                providers:{
                  version:2,revision:0,peonModel:null,ollamaBaseUrl:"http://localhost:11434",providers:${scenario === 'app-settings-keyboard' ? '[{id:"codex",model:"fixture-model",enabled:true,fallbackOrder:0,defaultState:"unknown",overrideState:null},{id:"ollama",model:"fixture-model",enabled:true,fallbackOrder:1,defaultState:"unknown",overrideState:null}]' : '[]'},
                  peonSelection:${scenario === 'app-settings-keyboard' ? '{ provider:"codex", model:"fixture-model" }' : 'null'},
                }
              });
              window.orkworks.verifyPeonProvider=async provider=>${scenario === 'app-settings-keyboard'} ? {
                ok:true,provider,generation:1,ollamaBaseUrl:null,
                capabilities:{connectivity:true,modelDiscovery:true,providerDefault:true,testInference:true},
                models:["fixture-model"],
                modelOptions:[{id:"fixture-model",displayName:"Fixture model",reasoningEfforts:[{id:"low",description:"Low"}],defaultReasoningEffort:"low"}],
              } : {ok:false};
              window.orkworks.getAppliedPeonProvider=async()=>({provider:null});
              if (${scenario === 'app-settings-keyboard'}) {
                fixture.retentionPreviewCalls = [];
                fixture.retentionSaves = 0;
                window.orkworks.saveRetention = async () => { fixture.retentionSaves++; return {ok:true}; };
                window.orkworks.previewBrainRetention = async (workspace, days) => {
                  fixture.retentionPreviewCalls.push([workspace, days]);
                  return {days,outcome:"available",reason:null,counts:{eligible:0,protected:0,tooYoung:0},rows:[],danglingReferences:0,recoverability:"unverified",diagnostics:"unavailable",legacyReports:"unavailable"};
                };
              }
              if (${scenario === 'app-settings-keyboard'}) window.orkworks.getGroupedHarnessIntegrationStatus=async (adapterId,targetId)=>({ok:true,group:{key:{adapterId,targetId},consumers:[{harnessId:'codex',harnessName:'Codex'}],status:{harnessId:'codex',enabled:true,toolDetected:true,registration:'installed',ownership:'ork_works',activation:'active',coverage:'full',diagnostics:[],confirmation:null}}});
            }
            window.fetch=async (url,options={})=>{
              const path=new URL(url).pathname;
              const response=value=>({ok:true,status:200,json:async()=>value});
              if(path==='/health' && ${javascriptLiteral(scenario)}==='app-workspace-picker-connecting') return new Promise(()=>{});
              if(path==='/sessions' && options.method==='POST'){
                fixture.posts++;
                fixture.creationRequest = JSON.parse(options.body);
                if(fixture.deferCreation)await new Promise(resolve=>fixture.releaseCreation=resolve);
                if(fixture.invalidCreation)return response({});
                if(fixture.failCreation)return {ok:false,status:fixture.creationStatus??500};
                const created={id:fixture.createdId||'created',label:fixture.createdId||'created',hasOpenablePlan:${javascriptLiteral(scenario)}==='app-review-create-persistence',harness:'generic-shell',harnessId:'generic-shell',lifecycle:'alive',status:'running',cwd:'/tmp',created_at:'2026-10-13T10:00:00Z',memoryState:'live',resumeStrategy:'none'};
                fixture.sessionList=[created];return response(created);
              }
              if(path.endsWith('/summary-log'))return response({entries:[]});
              if (${javascriptLiteral(scenario)} === 'app-review-replay-cancel' && path.endsWith('/terminal-output')) {
                const id=path.split('/')[2];
                return new Promise((resolve,reject)=>{
                  const signal=options.signal;
                  fixture.replayRequests.push({id,signal,resolve:()=>resolve(response({lines:['latest saved output'],cols:80,rows:24}))});
                  if (signal?.aborted) reject(signal.reason);
                  else signal?.addEventListener('abort',()=>reject(signal.reason),{once:true});
                });
              }
              if(path==='/sessions/other/terminal-output' && ${javascriptLiteral(scenario)}==='app-review-replay') {
                await new Promise(resolve=>fixture.releaseReplay=resolve);
                return response({lines:[{text:'earlier output\\r\\n'.repeat(40)+'\\x1b[2J\\x1b[H'+'0123456789'.repeat(12)+'Z\\x1b[3;1Hsecond-row\\x1b[5;1H\\x1b[38;2;205;214;244mcontrast-code\\x1b[0m\\x1b[6;1H\\x1b[38;2;205;214;244;48;2;223;247;223mcontrast-add\\x1b[0m\\x1b[7;1H\\x1b[38;2;205;214;244;48;2;255;225;225mcontrast-remove\\x1b[0m\\x1b[8;1H\\x1b[97mcontrast-ansi\\x1b[0m\\x1b[40;1Hlast-row',delimiter:''}],cols:120,rows:40});
              }
              if(path==='/sessions/other/terminal-output')return response({lines:[${javascriptLiteral(scenario)}==='app-review-terminal-links'?'specs/history.md':'saved output'],cols:80,rows:24});
              if(path==='/sessions'){fixture.sessionPolls=(fixture.sessionPolls||0)+1;if((${javascriptLiteral(scenario)}==='app-startup-composer' || ${javascriptLiteral(scenario)}.startsWith('app-review-pending-enrichment'))&&!fixture.sessionsReleased)await new Promise(resolve=>fixture.releaseSessions=()=>{fixture.sessionsReleased=true;resolve()});return response(fixture.sessionList);}
              if(path==='/workspace/integrations' && ${scenario === 'app-workspace-hook-notice'}) {
                if(new Headers(options.headers).get("x-orkworks-renderer-token")!=="hook-notice-test-token")return {ok:false,status:401};
                const state=fixture.hookState??"drifted";
                fixture.hookReads=(fixture.hookReads??0)+1;
                if(state==="unavailable"){
                  fixture.hookFailures=(fixture.hookFailures??0)+1;
                  return {ok:false,status:503};
                }
                const group=(state, harnessId="codex", harnessName="Codex")=>({
                  key:{adapterId:harnessId,targetId:"workspace"},consumers:[{harnessId,harnessName}],
                  status:{harnessId,enabled:true,toolDetected:true,registration:state==="drifted"?"drifted":"installed",
                    ownership:"ork_works",activation:state==="trust"?"needs_trust":"active",coverage:"limited",confirmation:null,
                    diagnostics:state==="drifted"?[{code:"owned_fragment_drifted",message:"Outdated"}]:[]}
                });
                if(fixture.deferHookStatus){
                  fixture.deferHookStatus=false;
                  return new Promise(resolve=>{fixture.releaseHookStatus=()=>resolve(response([group("drifted")]));});
                }
                return response(state === "drifted" ? [
                  group(state),
                  group(state, "antigravity", "Antigravity CLI"),
                  group(state, "claude", "Claude Code"),
                  group(state, "copilot", "GitHub Copilot CLI"),
                ] : [group(state)]);
              }
              if(path==='/harnesses' && ${scenario === 'app-tool-setup'} && !fixture.listLoaded) {
                const success = await new Promise(resolve => fixture.releaseList=resolve);
                if(!success) throw new Error('offline');
                fixture.listLoaded=true;
              }
              if(path==='/harnesses')return response({harnesses:${javascriptLiteral(harnesses)}.map(definition=>({definition,origin:'builtin',compatibility:{profile:null,sessionSignals:null,integration:null}})),documentRevision:null});
              if(path==='/harnesses/usage/refresh'){
                fixture.quotaMethod=options.method;
                fixture.quotaRefreshes=(fixture.quotaRefreshes??0)+1;
                const result=fixture.quotaFail
                  ? {ok:false,status:503,json:async()=>({})}
                  : response(fixture.quotaResponse??{codex:fixture.quotaUnavailable?null:{observedAt:'2026-12-14T12:00:00Z',windows:[{bucket:'codex',remainingPercent:75,minutes:300,resetsAt:1800000000}]}});

                if(fixture.deferQuotaRefresh){
                  fixture.quotaSignal=options.signal;
                  return new Promise(resolve=>{fixture.releaseQuota=()=>resolve(result);});
                }
                return result;
              }
              if(path==='/providers'){
                const available=response({providers:[],appliedRevision:null});
                if(fixture.holdNextProviderLookup){
                  fixture.holdNextProviderLookup=false;
                  return new Promise(resolve=>{fixture.finishOldLookup=()=>resolve(available);});
                }
                if(fixture.finishOldLookup)return response({appliedRevision:null,providers:[
                  {id:'codex',effectiveState:'capped',runtime:{resetHint:null}}
                ]});
                return available;
              }
              if(path==='/workspace/active-session'){
                fixture.activeWrites++;
                if (${javascriptLiteral(scenario)} === 'app-review-active-save-queue') {
                  const id=JSON.parse(options.body).sessionId;
                  fixture.activeWriteIds.push(id);
                  if (fixture.holdNextActiveWrite) {
                    fixture.holdNextActiveWrite=false;
                    await new Promise(resolve=>fixture.releaseActiveWrite=resolve);
                  }
                  fixture.rememberedId=id;
                }
                return response({});
              }
              throw new Error('Unexpected fixture request '+path);
            };
          }
          if (${javascriptLiteral(scenario)}==='app-review-inert-improvement') {
            for(const session of fixture.sessionList){session.harnessId='codex';session.harness='Codex';}
            fixture.hostile='<img data-inert-probe src=x onerror="window.modelScriptRan=true"> MODEL_DATA '+String.fromCharCode(96)+'pnpm test || true'+String.fromCharCode(96);
            fixture.accepted=[];
            fixture.recommendation={workspaceId:'/tmp/test',id:'recommendation-inert',type:'improve_workflow',status:'proposed',priority:'low',title:fixture.hostile,summary:fixture.hostile,reason:[fixture.hostile],evidence:[],repositoryEvidence:[],knowledgeEvidence:[],sourceSessionIds:[],targetSessionId:null,confidence:'medium',requiresApproval:true,dedupeKey:'proactive:v1:instructions:fixture',chainId:'fixture',chainDepth:0,createdAt:'2026-11-13T10:00:00Z',updatedAt:'2026-11-13T10:00:00Z',expiresAt:null,suggestedPrompt:null,assessment:{improvementReference:{version:2,intent:'implementation'}},workflowImprovement:{proposedImprovement:fixture.hostile,targetSurface:'instructions',observationIds:[],recurrenceCount:0,affectedSessionIds:[],impact:'low',expectedBenefit:fixture.hostile,supersedesRecommendationId:null,dismissalWatermark:null},completionPacket:null,audit:null,rollupMemberIds:[],rollupMemberDedupeKeys:[],rolledUpBy:null,proposedChange:null};
            window.orkworks.acceptAdviceRecommendation=async(_workspace,id,options)=>{fixture.accepted.push([id,options]);return {protocolVersion:3,...(fixture.recommendation.assessment.improvementReference.version===3?{id,status:'accepted',targetSessionId:options.sessionId}:{...fixture.recommendation,status:'accepted',targetSessionId:options.sessionId})}};
            const fetchBase=window.fetch;
            window.fetch=async(url,options)=>{
              const path=new URL(String(url)).pathname;
              if(path==='/taskmaster/recommendations')return {ok:true,status:200,json:async()=>({recommendations:[fixture.recommendation],diagnostics:[]})};
              if(path==='/taskmaster/recommendations/recommendation-inert')return {ok:true,status:200,json:async()=>fixture.recommendation};
              return fetchBase(url,options);
            };
          }
          if (${javascriptLiteral(scenario)}.startsWith('recommendation-action-')) {
            const brainCard={workspaceId:'/tmp/test',id:'brain-rec-1',type:'improve_workflow',status:'proposed',priority:'high',title:'Add deterministic verification script',summary:'Add a verify script for agents.',updatedAt:'2026-12-06T10:00:00Z',createdAt:'2026-12-06T10:00:00Z',dedupeKey:'brain:v2:verification:add-verify-script',reason:[],evidence:[],repositoryEvidence:[],knowledgeEvidence:[],sourceSessionIds:[],targetSessionId:null,confidence:'high',requiresApproval:true,chainId:'brain-rec-1',chainDepth:0,expiresAt:null,suggestedPrompt:null,rollupMemberIds:[],rollupMemberDedupeKeys:[],rollupGeneration:null,rolledUpBy:null,completionPacket:null,workflowImprovement:{proposedImprovement:'Add scripts/verify-repo.sh',targetSurface:'test',observationIds:[],recurrenceCount:0,affectedSessionIds:[],impact:'high',expectedBenefit:'Reliable checks before commit.',supersedesRecommendationId:null,dismissalWatermark:null},brainAnalysis:{snapshotId:'snap-1',conceptIds:['verification'],verificationHint:'Run verify script'}};
            let items=[brainCard];
            let history=[];
            fixture.recommendationActionCalls=0;
            fixture.deferRecommendationAction=async()=>{
              fixture.recommendationActionCalls++;
              await new Promise((resolve,reject)=>{
                fixture.finishRecommendationAction=()=>{history=items.map(item=>({...item,status:'dismissed'}));items=[];resolve();};
                fixture.failRecommendationAction=()=>reject(Error('Fixture dismiss failed'));
              });
              return {protocolVersion:3};
            };
            window.orkworks.getAdviceRecommendations=async()=>({protocolVersion:3,recommendations:items,diagnostics:[]});
            window.orkworks.getAdviceRecommendation=async(workspace,base,id)=>{const item=[...items,...history].find(item=>item.id===id);return item?{protocolVersion:3,...item}:{protocolVersion:3,requestError:{status:404}};};
            window.orkworks.getAdviceRecommendationInbox=async(workspace,base,view)=>({
              protocolVersion:3,workspaceId:workspace,view,totals:{toReview:items.length,inProgress:0,needsAttention:0,history:history.length},
              recommendations:view==='to-review'?items:view==='history'?history:[],diagnostics:[],
              historyWindow:view==='history'?{limit:50,hasOlder:false}:null
            });
            window.orkworks.dismissAdviceRecommendation=fixture.deferRecommendationAction;
          }
          if (['recommendation-card-inbox','recommendation-evidence-detail','recommendation-outcome-history'].includes(${javascriptLiteral(scenario)})) {
            fixture.recommendationMutations=0;fixture.openedRecommendations=[];fixture.cardDetailReads=[];
            fixture.cardInbox=Array.from({length:20},(_,i)=>({
              workspaceId:'/tmp/test',id:'card-'+i,type:'improve_workflow',status:'proposed',priority:i===0?'high':'low',
              title:'Recommendation '+i,summary:'Summary '+i,reason:['Reason '+i],evidence:[],repositoryEvidence:[],knowledgeEvidence:[],
              sourceSessionIds:[],targetSessionId:null,confidence:'medium',requiresApproval:true,dedupeKey:'proactive:v1:instructions:fixture-'+i,
              chainId:'card-'+i,chainDepth:0,createdAt:'2026-11-13T10:00:00Z',updatedAt:'2026-11-13T10:00:00Z',
              expiresAt:null,suggestedPrompt:null,assessment:{improvementReference:{version:3,intent:i===1?'investigation':'implementation'}},
              protocolVersion:3,verificationStatus:'unverified',
              workflowImprovement:{proposedImprovement:'Proposal '+i,targetSurface:'instructions',observationIds:[],recurrenceCount:0,
                affectedSessionIds:[],impact:'low',expectedBenefit:i===2?'':'Benefit '+i,supersedesRecommendationId:null,dismissalWatermark:null},
              completionPacket:i===2?{schemaVersion:1,evidenceVersion:1,packetId:'packet-fixture',sourceSessionId:'coding',
                observedAt:'2026-11-13T10:00:00Z',provenance:{sourceSessionId:'coding',workspaceId:'/tmp/test',workspaceSnapshotId:'snapshot',observedAt:'2026-11-13T10:00:00Z'},
                subject:{workspaceId:'/tmp/test',scope:'fixture',snapshotId:'snapshot',attribution:'unambiguous',changedPaths:['fixture.txt']},
                verification:null,review:null,missingEvidence:[],conflictingEvidence:[],action:{prompt:'Review fixture',model:null,scope:'fixture',role:'fix'},
                readiness:'findings_need_fix',revision:1,evidenceFingerprint:'a'.repeat(64),approval:null,supersedesPacketId:null,lineage:[],completionIdempotencyKey:null}:null,
              audit:null,rollupMemberIds:[],rollupMemberDedupeKeys:[],rollupGeneration:null,rolledUpBy:null,
              proposedChange:i===0?{summary:'Change fixture',targets:[{path:'AGENTS.md',action:'edit',instruction:'Review fixture',sensitive:true}],verification:'Run fixture checks'}:null,
            }));
            // Mixed target surfaces, explicit observation types and origins.
            fixture.cardInbox[3].workflowImprovement.targetSurface='documentation';
            fixture.cardInbox[4].workflowImprovement.targetSurface='test';
            fixture.cardInbox[4].dedupeKey='improve_workflow:v1:test:fixture-4';
            fixture.cardInbox[5].workflowImprovement.targetSurface='future';
            fixture.cardInbox[6].dedupeKey='rollup:v1:fixture-6';
            fixture.cardInbox[6].rollupMemberIds=['member-a','member-b'];
            fixture.cardInbox[6].evidence=[{kind:'verification_gap',problemArea:'untrusted description'}];
            fixture.cardInbox[7].type='cleanup';
            fixture.cardInbox[7].dedupeKey='cleanup:v1';
            if (${javascriptLiteral(scenario)}==='recommendation-evidence-detail') {
              const observation=(id,sequence,sessionId)=>({
                observationId:id,sequence,sessionId,kind:'repetition',description:'Reported '+id,evidence:'Observation text '+id,
                problemArea:'Testing',reportedImpact:'low',source:'agent',confidence:0.8,observedAt:'2026-11-13T10:00:00Z'
              });
              const cited=[observation('one',3,'other'),observation('two',4,'missing-session')];
              fixture.cardInbox[0]={...fixture.cardInbox[0],evidence:cited,
                repositoryEvidence:[{path:'AGENTS.md',sha256:'a'.repeat(64),observedAt:'2026-11-13T10:00:00Z',excerpt:'Repository fixture'}],
                knowledgeEvidence:[{pageId:'playbooks/verification.md',title:'Verification guidance',bundleVersion:'brain-fixture',status:'stable',sha256:'b'.repeat(64),excerpt:'Guidance fixture'}]};
              const exact={...fixture.cardInbox[4],assessment:undefined,verificationStatus:undefined,dedupeKey:'improve_workflow:v1:test:fixture-lineage',evidence:cited};
              fixture.predecessor={...exact,id:'dismissed-fixture',status:'dismissed',title:'Earlier fixture',evidence:[observation('old',2,'coding')],
                workflowImprovement:{...exact.workflowImprovement,dismissalWatermark:{dismissedAt:'2026-11-12T10:00:00Z',dismissedThroughSequence:2,observationIds:['old'],qualifyingCount:1,highestImpact:'low',affectedSessionIds:['coding']}}};
              fixture.cardInbox[4]={...exact,workflowImprovement:{...exact.workflowImprovement,supersedesRecommendationId:'dismissed-fixture',recurrenceCount:2,affectedSessionIds:['other','missing-session']}};
              const completedFamily={...exact,dedupeKey:'improve_workflow:v1:test:fixture-completion',chainId:'completion-family'};
              fixture.completedPredecessor={...completedFamily,id:'completed-fixture',status:'completed',title:'Completed fixture',updatedAt:'2026-11-12T10:00:00Z',evidence:[observation('completed-old',2,'coding')],
                workflowImprovement:{...completedFamily.workflowImprovement,observationIds:['completed-old'],recurrenceCount:1}};
              fixture.cardInbox[9]={...completedFamily,id:'card-9',title:'Later evidence fixture',chainDepth:1,
                workflowImprovement:{...completedFamily.workflowImprovement,supersedesRecommendationId:'completed-fixture',observationIds:['one','two'],recurrenceCount:2,affectedSessionIds:['other','missing-session']}};
              fixture.refreshCompletedLineage=(redacted=false)=>{
                fixture.completedPredecessor={...fixture.completedPredecessor,updatedAt:'2026-11-14T10:00:00Z',...(redacted?{assessment:{accessRedacted:true}}:{})};
                publishWorkspaceUpdateSignal('/tmp/test',true);
              };
              fixture.cardInbox[8]={...fixture.cardInbox[8],title:'Assessment evidence access changed',reason:[],
                assessment:{...fixture.cardInbox[8].assessment,accessRedacted:true},workflowImprovement:{...fixture.cardInbox[8].workflowImprovement,proposedImprovement:'',expectedBenefit:''}};
              fixture.refreshLineageEvidence=()=>{
                fixture.predecessor={...fixture.predecessor,assessment:{accessRedacted:true}};
                publishWorkspaceUpdateSignal('/tmp/test',true);
              };
            }
            fixture.otherInbox=[
              {...fixture.cardInbox[0],id:'accepted-fixture',title:'Accepted fixture',status:'accepted',targetSessionId:'coding'},
              {...fixture.cardInbox[0],id:'executing-fixture',title:'Executing fixture',status:'executing',targetSessionId:'unavailable'},
              {...fixture.cardInbox[0],id:'failed-fixture',title:'Failed fixture',status:'failed'},
              ...Array.from({length:53},(_,i)=>({...fixture.cardInbox[0],id:'history-'+i,title:'History '+i,updatedAt:i===0?'2026-12-02':fixture.cardInbox[0].updatedAt,status:['completed','dismissed','superseded','expired'][i%4]}))
            ];
            if (${javascriptLiteral(scenario)}==='recommendation-outcome-history') {
              const completedAt='2026-12-03T09:00:00Z';
              const legacy={...fixture.cardInbox[0],id:'completed-legacy',title:'Completed legacy fixture',status:'completed',updatedAt:completedAt,targetSessionId:'other',proposedChange:null};
              const packet={...fixture.cardInbox[2].completionPacket,readiness:'ready_for_user_review',
                verification:{command:'pnpm test',result:'passed',applicableRevision:'snapshot',observedAt:'2026-12-02T09:00:00Z'},
                review:{reviewerSessionId:'reviewer',reviewerIdentity:'fixture reviewer',independent:true,outcome:'no_findings',applicableRevision:'snapshot',observedAt:'2026-12-02T09:01:00Z'},
                approval:{approvedAt:'2026-12-02T09:02:00Z',approver:'user',revision:1,evidenceFingerprint:'a'.repeat(64),actionFingerprint:'b'.repeat(64),idempotencyKey:'fixture-key'},
                completionIdempotencyKey:'fixture-key'};
              const backed={...legacy,id:'completed-packet',title:'Completed packet fixture',
                assessment:undefined,verificationStatus:undefined,completionPacket:packet,sourceSessionIds:[packet.sourceSessionId],targetSessionId:'missing-session'};
              fixture.otherInbox=[
                legacy,backed,
                {...backed,id:'completed-failed-check',title:'Failed recorded check',completionPacket:{...packet,readiness:'verification_needed',verification:{...packet.verification,result:'failed'},review:null}},
                {...backed,id:'completed-inapplicable',title:'Wrong snapshot check',updatedAt:'2026-12-03',completionPacket:{...packet,readiness:'verification_needed',verification:{...packet.verification,applicableRevision:'old'},review:null}},
                {...backed,id:'completed-wrong-source',title:'Wrong packet source',sourceSessionIds:['different-session']},
                {...backed,id:'completed-redacted',title:'Assessment evidence access changed',assessment:{accessRedacted:true},reason:[],workflowImprovement:{...backed.workflowImprovement,proposedImprovement:'',expectedBenefit:''},
                  completionPacket:{...packet,verification:{...packet.verification,command:'Evidence access changed'}}},
                {...fixture.cardInbox[7],id:'completed-cleanup',title:'Completed cleanup fixture',status:'completed',updatedAt:completedAt,targetSessionId:null,
                  assessment:undefined,verificationStatus:undefined,audit:{scanned:4,healthy:2,staleAfterDays:14,entries:[{id:'flagged-one',title:'Flagged fixture',criteria:['stale']}]}},
                {...legacy,id:'dismissed-outcome',title:'Dismissed fixture',status:'dismissed'},
                {...legacy,id:'superseded-outcome',title:'Superseded fixture',status:'superseded'},
                {...legacy,id:'failed-outcome',title:'Failed fixture',status:'failed'},
              ];
            }
            fixture.finishAccepted=()=>{
              fixture.otherInbox=fixture.otherInbox.map(item=>item.id==='accepted-fixture'?{...item,status:'completed'}:item);
              publishWorkspaceUpdateSignal('/tmp/test',true);
            };
            fixture.inboxReads=0;
            window.orkworks.getAdviceRecommendationInbox=async(workspace,base,view)=>{
              fixture.inboxReads++;if(fixture.failInbox)throw Error('fixture inbox unavailable');
              if(fixture.inboxMissing)return {protocolVersion:3,requestError:{status:404}};
              const byView={
                'to-review':fixture.cardInbox,
                'in-progress':fixture.otherInbox.filter(item=>item.status==='accepted'||item.status==='executing'),
                'needs-attention':fixture.otherInbox.filter(item=>item.status==='failed'),
                'history':fixture.otherInbox.filter(item=>['completed','dismissed','superseded','expired'].includes(item.status))
              };
              const result={protocolVersion:3,workspaceId:workspace,view,
                totals:{toReview:byView['to-review'].length,inProgress:byView['in-progress'].length,needsAttention:byView['needs-attention'].length,history:byView.history.length},
                recommendations:view==='history'?byView.history.slice(0,50):byView[view],diagnostics:[],
                historyWindow:view==='history'?{limit:50,hasOlder:byView.history.length>50}:null};
              if(view==='history'&&fixture.holdHistory){fixture.holdHistory=false;await new Promise(resolve=>{fixture.releaseHistory=resolve});}
              if(view==='to-review'&&fixture.holdToReview){fixture.holdToReview=false;await new Promise(resolve=>{fixture.releaseToReview=resolve});}
              return result;
            };
            fixture.changeCardArea=targetSurface=>{
              fixture.cardInbox=fixture.cardInbox.map((item,i)=>i===4?{...item,workflowImprovement:{...item.workflowImprovement,targetSurface}}:item);
              publishWorkspaceUpdateSignal('/tmp/test',true);
            };
            fixture.refreshCardInbox=()=>{
              fixture.cardInbox=fixture.cardInbox.map((item,i)=>i===0?{...item,title:item.title+' refreshed'}:item);
              publishWorkspaceUpdateSignal('/tmp/test',true);
            };
            fixture.failLegacyList=()=>{fixture.legacyBroken=true;publishWorkspaceUpdateSignal('/tmp/test',true);};
            fixture.restoreLegacyList=()=>{fixture.legacyBroken=false;publishWorkspaceUpdateSignal('/tmp/test',true);};
            window.orkworks.getAdviceRecommendations=async()=>{
              if(fixture.holdLegacy){fixture.holdLegacy=false;await new Promise(resolve=>{fixture.releaseLegacy=resolve});fixture.legacyReleased=true;}
              if(fixture.legacyBroken){fixture.legacyFailed=true;fixture.legacyFailureReadCount=fixture.inboxReads;throw Error('legacy actionable list unavailable');}
              return {protocolVersion:3,recommendations:fixture.cardInbox,diagnostics:[]};
            };
            fixture.removeLinkedCard=()=>{
              fixture.cardInbox=fixture.cardInbox.filter(item=>item.id!=='card-3');
              publishWorkspaceUpdateSignal('/tmp/test',true);
            };
            window.orkworks.getAdviceRecommendation=async(_workspace,_base,id)=>{
              fixture.cardDetailReads.push(id);
              return id===fixture.predecessor?.id?fixture.predecessor:id===fixture.completedPredecessor?.id?fixture.completedPredecessor:fixture.cardInbox.find(item=>item.id===id);
            };
            for(const method of ['acceptAdviceRecommendation','dismissAdviceRecommendation']){
              window.orkworks[method]=async()=>{fixture.recommendationMutations++;throw Error('Unexpected recommendation mutation')};
            }
          }
          if (${javascriptLiteral(scenario)}==='recommendations-inbox') {
            fixture.brainCalls=[];fixture.settingsSections=[];
            const ids=['context-discovery','progressive-disclosure','instruction-scoping','architecture-awareness','domain-knowledge','environment-reproducibility','tool-accessibility','task-decomposition','verification','observability','change-safety','feedback-loops','durable-memory','human-oversight'];
            const olderSnap={id:'snap-old',startedAt:'2026-12-01T10:00:00Z',completedAt:'2026-12-01T10:01:00Z',provider:'codex',model:'gpt-5.4',reasoningEffort:'medium',gitHead:'1122334455667788',bundleVersion:'brain-5',summary:'Baseline assessment.',concepts:ids.map((conceptId,i)=>({conceptId,maturity:i<12?2:null,rationale:'Baseline evidence',nextStep:'Strengthen '+conceptId,evidencePaths:['AGENTS.md']})),coverage:12,overallScore:68,recommendationIds:[]};
            const latestSnap={id:'snap-new',startedAt:'2026-12-06T10:00:00Z',completedAt:'2026-12-06T10:01:00Z',provider:'codex',model:'gpt-5.4',reasoningEffort:'medium',gitHead:'abcdef1234567890',bundleVersion:'brain-5',summary:'Improved verification and docs.',concepts:ids.map((conceptId,i)=>({conceptId,maturity:i<12?3:null,rationale:'Updated evidence',nextStep:i<12?'Polish '+conceptId:'Add telemetry',evidencePaths:['AGENTS.md']})),coverage:12,overallScore:74,recommendationIds:['brain-linked']};
            const linked={workspaceId:'/real/test',id:'brain-linked',type:'improve_workflow',status:'proposed',priority:'high',
              title:'Add deterministic verification script',summary:'Single verification script for agents.',reason:['Improves verification.'],evidence:[],repositoryEvidence:[{path:'scripts/verify-repo.sh',sha256:'',excerpt:'',observedAt:'2026-12-06T10:01:00Z'}],knowledgeEvidence:[],
              sourceSessionIds:[],targetSessionId:null,confidence:'high',requiresApproval:true,dedupeKey:'brain:v2:verification:add-verify-script',
              chainId:'brain-linked',chainDepth:0,createdAt:'2026-12-06T10:01:00Z',updatedAt:'2026-12-06T10:01:00Z',
              expiresAt:null,suggestedPrompt:null,brainAnalysis:{snapshotId:latestSnap.id,gitHead:latestSnap.gitHead,conceptIds:['verification','change-safety'],verificationHint:'Run bash scripts/verify-repo.sh'},
              workflowImprovement:{proposedImprovement:'Create scripts/verify-repo.sh',targetSurface:'test',observationIds:[],recurrenceCount:0,affectedSessionIds:[],
                impact:'high',expectedBenefit:'Reliable verification',supersedesRecommendationId:null,dismissalWatermark:null},
              completionPacket:null,audit:null,rollupMemberIds:[],rollupMemberDedupeKeys:[],rollupGeneration:null,rolledUpBy:null,proposedChange:null};
            let currentRun=null;
            window.orkworks.getBrainAnalysis=async()=>({workspacePath:'/real/test',configured:true,provider:'codex',model:'gpt-5.4',reasoningEffort:'medium',backgroundEnabled:false,unavailableReason:null,bundleVersion:'brain-5',run:currentRun,latestSnapshot:latestSnap,previousSnapshot:olderSnap,snapshots:[olderSnap,latestSnap]});
            window.orkworks.runBrainAnalysis=async()=>{fixture.brainCalls.push('run');currentRun={id:'run-1',state:'running',isManual:true,provider:'codex',model:'gpt-5.4',reasoningEffort:'medium',startedAt:new Date().toISOString(),completedAt:null,error:null,snapshotId:null};return {outcome:'started',runId:'run-1',reason:null};};
            window.orkworks.cancelBrainAnalysis=async()=>{fixture.brainCalls.push('cancel');currentRun={id:'run-1',state:'cancelled',isManual:true,provider:'codex',model:'gpt-5.4',reasoningEffort:'medium',startedAt:new Date().toISOString(),completedAt:new Date().toISOString(),error:null,snapshotId:null};return {cancelled:true,runId:'run-1'};};
            window.orkworks.getAdviceRecommendations=async()=>({protocolVersion:3,recommendations:[linked],diagnostics:[]});
            window.orkworks.getAdviceRecommendationInbox=async(_workspace,_base,view)=>({protocolVersion:3,workspaceId:'/real/test',view,
              recommendations:view==='to-review'?[linked]:[],diagnostics:[],totals:{toReview:1,inProgress:0,needsAttention:0,history:0},
              historyWindow:view==='history'?{limit:50,hasOlder:false}:null});
          }
          if (${javascriptLiteral(scenario)}==='recommendation-breakdown-actions') {
            fixture.brainCalls=[];fixture.focusCalls=[];fixture.openedRecommendations=[];fixture.recommendationMutations=0;
            const ids=['context-discovery','progressive-disclosure','instruction-scoping','architecture-awareness','domain-knowledge','environment-reproducibility','tool-accessibility','task-decomposition','verification','observability','change-safety','feedback-loops','durable-memory','human-oversight'];
            const latestSnap={id:'snap-new',startedAt:'2026-12-06T10:00:00Z',completedAt:'2026-12-06T10:01:00Z',provider:'codex',model:'gpt-5.4',reasoningEffort:'medium',gitHead:'abcdef1234567890',bundleVersion:'brain-5',summary:'Improved verification and docs.',concepts:ids.map((conceptId,i)=>({conceptId,maturity:i<12?3:null,rationale:'Updated evidence',nextStep:conceptId==='progressive-disclosure'?null:(i<12?'Polish '+conceptId:'Add telemetry'),evidencePaths:['AGENTS.md']})),coverage:12,overallScore:74,recommendationIds:['brain-linked','brain-executing']};
            const makeBrainRec=(id,status,title,dedupeKey,conceptIds)=>({workspaceId:'/real/test',id,type:'improve_workflow',status,priority:'high',
              title,summary:title+' summary.',reason:['Improves '+conceptIds.join(', ')+'.'],evidence:[],repositoryEvidence:[{path:'scripts/verify-repo.sh',sha256:'',excerpt:'',observedAt:'2026-12-06T10:01:00Z'}],knowledgeEvidence:[],
              sourceSessionIds:[],targetSessionId:null,confidence:'high',requiresApproval:true,dedupeKey,
              chainId:id,chainDepth:0,createdAt:'2026-12-06T10:01:00Z',updatedAt:'2026-12-06T10:01:00Z',
              expiresAt:null,suggestedPrompt:null,brainAnalysis:{snapshotId:latestSnap.id,gitHead:latestSnap.gitHead,conceptIds,verificationHint:'Run bash scripts/verify-repo.sh'},
              workflowImprovement:{proposedImprovement:title,targetSurface:'test',observationIds:[],recurrenceCount:0,affectedSessionIds:[],
                impact:'high',expectedBenefit:'Reliable workflow',supersedesRecommendationId:null,dismissalWatermark:null},
              completionPacket:null,audit:null,rollupMemberIds:[],rollupMemberDedupeKeys:[],rollupGeneration:null,rolledUpBy:null,proposedChange:null});
            const linked=makeBrainRec('brain-linked','proposed','Add deterministic verification script','brain:v2:verification:add-verify-script',['verification','change-safety']);
            const executing=makeBrainRec('brain-executing','executing','Wire CI verification check into pre-push workflow','brain:v2:verification:wire-ci-prepush',['verification']);
            const observation={workspaceId:'/real/test',id:'obs-1',type:'improve_workflow',status:'proposed',priority:'medium',
              title:'Reuse test harness helper',summary:'Observed duplicate setup across sessions.',reason:['Seen in two sessions.'],evidence:[],repositoryEvidence:[],knowledgeEvidence:[],
              sourceSessionIds:[],targetSessionId:null,confidence:'medium',requiresApproval:true,dedupeKey:'improve_workflow:v1:test:reuse-test-harness',
              chainId:'obs-1',chainDepth:0,createdAt:'2026-12-06T10:00:00Z',updatedAt:'2026-12-06T10:00:00Z',
              expiresAt:null,suggestedPrompt:null,brainAnalysis:null,
              workflowImprovement:{proposedImprovement:'Extract helper',targetSurface:'test',observationIds:['o1'],recurrenceCount:2,affectedSessionIds:[],
                impact:'medium',expectedBenefit:'Less boilerplate',supersedesRecommendationId:null,dismissalWatermark:null},
              completionPacket:null,audit:null,rollupMemberIds:[],rollupMemberDedupeKeys:[],rollupGeneration:null,rolledUpBy:null,proposedChange:null};
            const toReview=[linked,observation];
            const inProgress=[executing];
            let currentRun=null;
            window.orkworks.getBrainAnalysis=async()=>({workspacePath:'/real/test',configured:true,provider:'codex',model:'gpt-5.4',reasoningEffort:'medium',backgroundEnabled:false,unavailableReason:null,bundleVersion:'brain-5',run:currentRun,latestSnapshot:latestSnap,previousSnapshot:null,snapshots:[latestSnap]});
            window.orkworks.runBrainAnalysis=async()=>{fixture.brainCalls.push('run');return {outcome:'started',runId:'run-full',reason:null};};
            window.orkworks.focusBrainAnalysis=async(workspacePath,request)=>{
              fixture.focusCalls.push({workspacePath,request});
              currentRun={id:'run-focus-1',state:'running',isManual:true,provider:'codex',model:'gpt-5.4',reasoningEffort:'medium',startedAt:new Date().toISOString(),completedAt:null,error:null,snapshotId:null,focusConceptId:request.conceptId,focusSnapshotId:request.snapshotId,outcomeNote:null,publishedRecommendationIds:[]};
              return {outcome:'started',runId:'run-focus-1',reason:null};
            };
            window.orkworks.cancelBrainAnalysis=async()=>{fixture.brainCalls.push('cancel');return {cancelled:true,runId:currentRun?.id??null};};
            window.orkworks.getAdviceRecommendations=async()=>({protocolVersion:3,recommendations:[...toReview,...inProgress],diagnostics:[]});
            window.orkworks.getAdviceRecommendationInbox=async(_workspace,_base,view)=>({protocolVersion:3,workspaceId:'/real/test',view,
              recommendations:view==='to-review'?[...toReview]:view==='in-progress'?[...inProgress]:[],diagnostics:[],
              totals:{toReview:toReview.length,inProgress:inProgress.length,needsAttention:0,history:0},
              historyWindow:view==='history'?{limit:50,hasOlder:false}:null});
            window.orkworks.getAdviceRecommendation=async(_workspace,_base,id)=>[...toReview,...inProgress].find(item=>item.id===id);
            for(const method of ['acceptAdviceRecommendation','dismissAdviceRecommendation']){
              window.orkworks[method]=async()=>{fixture.recommendationMutations++;throw Error('Unexpected recommendation mutation');};
            }
            fixture.completeFocusedRun=()=>{
              const created=makeBrainRec('brain-focused-1','proposed','Add repo map to AGENTS.md','brain:v2:context-discovery:add-repo-map',['context-discovery']);
              toReview.unshift(created);
              currentRun={...currentRun,state:'succeeded',completedAt:new Date().toISOString(),publishedRecommendationIds:['brain-focused-1']};
              window.dispatchEvent(new Event('orkworks:taskmaster-settings-saved'));
            };
          }
          if (${javascriptLiteral(scenario)}==='recommendation-status-error') {
            fixture.statusReads=0;
            window.orkworks.getBrainAnalysis=async ws=>{fixture.statusReads++;return {workspacePath:ws,configured:true,provider:'codex',model:'gpt-5.4',reasoningEffort:null,backgroundEnabled:false,unavailableReason:null,bundleVersion:'brain-5',run:null,latestSnapshot:null,previousSnapshot:null,snapshots:[]};};
            window.orkworks.getAdviceRecommendationInbox=async()=>{throw Error('Fixture recommendations failed (500)');};
            window.fetch=async()=>({ok:false,status:500,json:async()=>({})});
          }
          if (${javascriptLiteral(scenario)}==='actions-sources') {
            fixture.openedRecommendations=[];fixture.pendingRecommendations=[];
            fixture.recommendation=id=>({workspaceId:'/real/test',id,title:id,summary:'Summary '+id,status:'proposed',updatedAt:'2026-10-14',rollupMemberIds:[]});
            window.fetch=async url=>{
              if(new URL(url).pathname!=='/taskmaster/recommendations')throw new Error('Unexpected Actions request');
              const body=fixture.pauseRecommendations ? await new Promise(resolve=>fixture.pendingRecommendations.push(resolve)) : {recommendations:fixture.emptyRecommendations?[]:[fixture.recommendation('r2'),fixture.recommendation('r1')],diagnostics:fixture.partial?[{code:'partial',message:'missing source'}]:[]};
              return {ok:true,json:async()=>body};
            };
          }
          if (${javascriptLiteral(scenario)}==='session-menu') {
            fixture.openedRecommendations=[];
            fixture.summaryLogRequests=[];
            const setTimeout = window.setTimeout.bind(window);
            window.setTimeout = (callback, delay, ...args) => {
              const timer = setTimeout(callback, delay, ...args);
              if(delay===10000 && fixture.summaryLogMode==='timeout') {
                fixture.expireSummaryLog=()=>{window.clearTimeout(timer);callback(...args)};
              }
              return timer;
            };
            window.fetch=async (url,init)=>{
              const sessionId=new URL(url).pathname.split('/')[2];
              if(new URL(url).pathname.endsWith('/summary-log'))fixture.summaryLogRequests.push({sessionId,signal:init?.signal});
              if(fixture.summaryLogMode==='error')return {ok:false,status:500};
              if(fixture.summaryLogMode==='timeout') {
                fixture.waitingForSummaryLogTimeout=true;
                return new Promise((_resolve,reject)=>init.signal.addEventListener('abort',()=>reject(init.signal.reason),{once:true}));
              }
              const entries=fixture.summaryLogMode==='empty'?[]:[
                {timestamp:'2026-10-31T10:00:00Z',summary:'Checkpoint '+sessionId,source:'peon',confidence:0.91},
                {timestamp:'2026-10-31T10:00:00Z',summary:'Completed previous task',source:'agent_hook',confidence:null,recommendationId:'recommendation-retired-task'},
                {timestamp:'2026-10-31T09:00:00Z',summary:'Late imported checkpoint',source:'agent',confidence:0.8},
              ];
              const response={ok:true,json:async()=>({entries})};
              if(fixture.summaryLogMode==='deferred')return new Promise(resolve=>fixture.finishCodingSummaryLog=()=>resolve(response));
              return response;
            };
          }
          if (${javascriptLiteral(scenario)}==='peon-capture-inspector') {
            fixture.captureEvents=[];fixture.captureQualified=false;fixture.captureState='armed';
            window.orkworks.peonCapture={
              select:async subject=>{
                fixture.captureEvents.push(subject?'select:'+subject.sessionId:'deselect');
                if(subject&&!fixture.captureQualified)throw Error('Unqualified');
              },
              arm:async()=>{fixture.captureEvents.push('arm');fixture.captureState='armed';return {state:'armed',reason:null}},
              status:async()=>({state:fixture.captureState,reason:null}),
              preview:async()=>{fixture.captureEvents.push('preview');return JSON.stringify({payload:'<script>synthetic inert</script>'})},
              save:async(...args)=>{
                if(args.length)throw Error('Save has no renderer arguments');
                fixture.captureEvents.push('save');
                return new Promise(resolve=>{fixture.finishCaptureSave=resolve});
              },
              discard:async()=>{fixture.captureEvents.push('discard')},
              onInvalidated:callback=>{fixture.invalidateCapture=callback;return ()=>{fixture.invalidateCapture=()=>{}}},
            };
          }
          // Default synthetic advice IPC replies for scenarios that do not override them.
          const adviceReply=async value=>({...await value,protocolVersion:3});
          const adviceFetch=async path=>{const response=await window.fetch('http://127.0.0.1:12345'+path);if(!response.ok)throw Error('Fixture request failed '+response.status);return adviceReply(response.json());};
          window.orkworks.getAdviceRecommendations??=async()=>adviceFetch('/taskmaster/recommendations');
          window.orkworks.getAdviceRecommendation??=async(_workspace,_base,id)=>adviceFetch('/taskmaster/recommendations/'+encodeURIComponent(id));
          window.orkworks.acceptAdviceRecommendation??=async()=>({protocolVersion:3});
          window.orkworks.dismissAdviceRecommendation??=async()=>({protocolVersion:3});
          function Preferences() {const prefs=useShellPreferences();return <ShellPreferencesNotice {...prefs} onCommand={command=>{fixture.noticeCommands.push(command);void prefs.reset()}}/>;}
          function PreferencesHarness() {const [generation,setGeneration]=useState(0);fixture.remountPreferences=()=>setGeneration(n=>n+1);return <Preferences key={generation}/>;}
          function Harness() {
            const [sessionState,setSessionState]=useState({});fixture.setSessionState=setSessionState;const [sessionOverrides,setSessionOverrides]=useState({});fixture.setSessionOverrides=setSessionOverrides;fixture.resumed??=[];const [resumingSessionIds,setResumingSessionIds]=useState(new Set());fixture.setResuming=ids=>setResumingSessionIds(new Set(ids));
            const [sessionsSourceStatus,setSessionSourceStatus]=useState('ready');fixture.setSessionSourceStatus=setSessionSourceStatus;
            const [jumpShortcut,setJumpShortcut]=useState('CmdOrCtrl+Alt+P');fixture.setJumpShortcut=setJumpShortcut;
            const [inspector,setInspector]=useState(null);
            const [reviewing,setReviewing]=useState(false);fixture.openReview=()=>setReviewing(true);
            const [creating,setCreating]=useState(false);fixture.setCreating=setCreating;
            const [empty,setEmpty]=useState(false);fixture.setEmpty=setEmpty;
            const [extraActionCount,setExtraActionCount]=useState(0);fixture.setExtraActionCount=setExtraActionCount;
            const [generation,setGeneration]=useState(0);fixture.workspaceGeneration=generation;fixture.advanceWorkspace=()=>{if(${javascriptLiteral(scenario)}.endsWith('-main'))setInspector(null);setGeneration(n=>n+1)};
            const [backendStatus,setBackendStatus]=useState('connected');
            const commandHandlerRef=useRef(null);
            fixture.command=(command,reveal=false)=>commandHandlerRef.current?.(command,reveal);
            fixture.setBackendStatus=setBackendStatus;
            const [activeSessionId,setActiveSessionId]=useState('coding');
            fixture.activeSessionId=activeSessionId;
            fixture.select=setActiveSessionId;
            const [preferences,setPreferences]=useState({sessionsWidth:240,inspectorWidth:320,sessionsVisible:true,density:'low'});fixture.setPreferences=setPreferences;
            const onRegisterCommand=useCallback(handler=>{commandHandlerRef.current=handler;return ()=>{if(commandHandlerRef.current===handler)commandHandlerRef.current=null}},[]);
            const keepOtherLive=fixture.keepOtherLive;
            const items = useMemo(() => {
              if (empty) return [];
              const extras = ${javascriptLiteral(scenario)} === 'sidebar-controls'
                ? Array.from({length:80}, (_, i) => 'history-' + i)
                : Array.from({length:extraActionCount}, (_, i) => 'extra-' + i);
              return ['coding', 'other', ...extras].map((id, i) => {
                const override = sessionOverrides[id];
                const session = {
                  id, name:id, cwd:'/tmp/test', harnessId:'codex', harness:'codex', lifecycle:'alive', status:'running',
                  attention:['actions','toolbar-summary'].includes(${javascriptLiteral(scenario)}) && id==='other' ? 'needs_you' : 'idle',
                  ...sessionState, ...override,
                  ...(keepOtherLive && id==='other' ? {lifecycle:'alive',status:'running',sessionState:'active'} : {}),
                  label:${javascriptLiteral(scenario)}==='actions' && id==='other' ? 'Inspect a long action title '+'UnbrokenActionTitle'.repeat(8) : id,
                  createdAt:'2026-10-10T10:00:00Z',
                  ...(${javascriptLiteral(scenario)}==='peon-capture-inspector'
                    ? {created_at:'2026-10-10T10:00:00Z',lifecyclePhase:'active',sessionState:'active'}
                    : {}),
                  lastActivityAt:override?.lastActivityAt ?? (i ? '2026-10-10T09:00:00Z' : '2026-10-10T10:00:00Z'),
                };
                if (${javascriptLiteral(scenario)} === 'sessions-browse' && id === 'extra-0') {
                  Object.defineProperty(session, 'summary', {get() {
                    fixture.summaryReads = (fixture.summaryReads ?? 0) + 1;
                    return 'Workspace action';
                  }});
                }
                if (${javascriptLiteral(scenario)} === 'sessions-browse' && session.sessionState === 'closed') {
                  Object.defineProperty(session, 'lastOutputAt', {get() {
                    fixture.historyTimestampReads = (fixture.historyTimestampReads ?? 0) + 1;
                    return undefined;
                  }});
                }
                return session;
              });
            }, [empty, extraActionCount, sessionState, sessionOverrides, keepOtherLive]);
            return <ApplicationShell
              workspace={{
                info:{path:${javascriptLiteral(scenario)}==='utility-scope'?'/tmp/test/'+'LongWorkspaceDirectory'.repeat(12):'/tmp/test',workspaceIdentity:['open-session-app','skills-main','recommendations-inbox','recommendation-breakdown-actions','actions-sources'].includes(${javascriptLiteral(scenario)})?'/real/test':'/tmp/test'},
                control:<div className="shell-workspace-control"><span className="titlebar-text">test</span><WorkspaceHistoryDropdown triggerLabel="⇄" triggerClassName="titlebar-switch-button" triggerAriaLabel="Switch workspace" currentWorkspacePath="/tmp/test" isSwitching={false} onOpenPath={path=>{fixture.workspaceOpens++;fixture.openedWorkspacePath=path;setGeneration(n=>n+1)}} onOpenOtherFolder={()=>{fixture.workspaceFolderOpens=(fixture.workspaceFolderOpens??0)+1}} onError={message=>{fixture.workspaceHistoryError=message}}/></div>,
                generation,
                isSwitching:false,
                backendStatus,
                onOpen:()=>{},
                onBackendUnavailable:()=>{},
                onRetryBackend:()=>{},
              }}
              sessions={{
                items,
                sourceStatus:sessionsSourceStatus,
                activeId:activeSessionId,
                unreadIds:new Set(${javascriptLiteral(scenario)}==='actions'?['other']:[]),
                acknowledgedIds:new Set(),
                harnesses:['toolbar-summary','jump-to-session'].includes(${javascriptLiteral(scenario)}) ? [
                  {id:'codex',name:'Codex'}, {id:'generic-shell',name:'Shell'}, {id:'custom-tool',name:'My Coding Tool'},
                  {id:'long-custom',name:'LongCustomToolName'.repeat(16)},
                ] : ['open-session-app','compact-menus'].includes(${javascriptLiteral(scenario)}) ? [{id:'codex',origin:'builtin'},{id:'claude-code',origin:'builtin'}] : [],
                resumeTick:0,
                resumingIds:resumingSessionIds,
                onSelect:id=>{fixture.selections++;if(${javascriptLiteral(scenario)}.endsWith('-main'))setInspector(null);setActiveSessionId(id)},
                onContinueInFreshSession:${javascriptLiteral(scenario)}==='session-capacity-inherited'
                  ? session => { fixture.continuationSource = session.id; } : undefined,
                onResume:(id,strategy)=>fixture.resumed.push({id,strategy}),
                onAction:()=>{},
                onTitleUpdated:()=>{ fixture.statusRefreshes = (fixture.statusRefreshes || 0) + 1; },
                onApplyDebugAttention:()=>{},
                onFocusTerminal:()=>fixture.runtime()?.terminal.focus(),
              }}
              navigation={{
                centralSurface:reviewing ? {kind:"review",sessionId:activeSessionId,artifactId:"plan"} : {kind:"terminal",sessionId:activeSessionId},
                inspector,
                visibleSubjectId:['resume-session','session-title','session-menu','session-attention-override','session-attention-reason','session-capacity-inherited','session-capacity-checking','session-capped-aging','session-capped-evidence','peon-capture-inspector'].includes(${javascriptLiteral(scenario)})?activeSessionId:null,
                onInspect:setInspector,
                onRegisterCommand,
              }}
              review={{
                content:<p>Current plan</p>,
                onOpen:()=>setReviewing(true),
                onClose:()=>setReviewing(false),
              }}
              preview={{
                state:{target:${javascriptLiteral(scenario)}==='document-offline-switch'?{sessionId:'coding',generation,kind:'design',selectionId:'fixture-selection',title:'Fixture design'}:null,document:null,loading:false,error:null,disconnected:backendStatus!=='connected',activation:0},
                onOpen:async()=>{},onRefresh:()=>{fixture.previewRefreshes=(fixture.previewRefreshes??0)+1},onOpenReview:async()=>{},onClear:()=>{},
              }}
              composer={{
                content:creating ? <NewSessionDialog key={generation} harnesses={[]} providerRuntime={null} onConfirm={async opts=>{fixture.submitted=opts;fixture.finishCreate=new Promise(resolve=>fixture.resolveCreate=resolve);await fixture.finishCreate;setCreating(false);fixture.command("terminal")}} onCancel={()=>fixture.command("cancel-new-session")}/> : null,
                onCreate:()=>{fixture.sessionsCreated++;if(${javascriptLiteral(scenario)}==='new-session'){setCreating(true);fixture.command('new-session')}},
                onCancel:()=>setCreating(false),
              }}
              recommendations={{
                canFixWithAi:true,
                taskmasterReady:${javascriptLiteral(scenario)}.startsWith('recommendation-action-') || ['actions-sources','recommendation-status-error','recommendations-inbox','recommendation-breakdown-actions','recommendation-card-inbox','recommendation-evidence-detail','recommendation-outcome-history'].includes(${javascriptLiteral(scenario)}),
                onOpen:id=>{
                  fixture.openedRecommendations.push(id);
                  if (${javascriptLiteral(scenario)}==='recommendation-card-inbox') {
                    setInspector('recommendations');
                  }
                },
                onFixWithAi:()=>fixture.prompts++,
                onRunCleanup:()=>fixture.deferRecommendationAction ? fixture.deferRecommendationAction() : fixture.prompts++,
              }}
              preferences={{
                value:preferences,
                jumpToSessionShortcut:jumpShortcut,
                debugSettings:{showSessionIds:${javascriptLiteral(scenario)}==="peon-capture-inspector"},
                onChange:setPreferences,
                onReset:()=>new Promise(resolve=>{fixture.finishReset=resolve}),
                onOpenSettings:section=>{fixture.settingsOpened++;(fixture.settingsSections??=[]).push(section)},
              }}
            />;
          }
          createRoot(document.getElementById('root')).render(${javascriptLiteral(scenario)}.startsWith('preferences-')?<PreferencesHarness/>:${javascriptLiteral(scenario)}.startsWith('app-')?<App/>:<Harness/>);
        `, resolveDir: root, loader: 'tsx' },
        bundle: true, write: false, outdir: directory, format: 'iife', platform: 'browser',
        define: {
          'process.env.NODE_ENV': '"development"',
          __ORKLORE_SESSION_TRIAL__: String(settingsUsage && !process.env.ORKWORKS_REPLAY_ARTIFACT_DIR),
          __ORKLORE_PREVIEW_URL__: settingsUsage
            ? JSON.stringify('./orklorePreview.html')
            : 'false',
        },
        plugins: [{ name: 'lifecycle-fixture', setup(builder) {
          builder.onResolve({filter:/icon-dark\.svg\?no-inline$/},()=>({path:'icon',namespace:'fixture-icon'}));
          builder.onLoad({filter:/.*/,namespace:'fixture-icon'},()=>({contents:'export default \"data:image/svg+xml,<svg/>\"',loader:'js'}));
          if (process.env.ORKWORKS_SHELL_WEBGL !== '1') builder.onResolve({filter:/^@xterm\/addon-webgl$/},()=>({path:'webgl',namespace:'no-gpu'}));
          builder.onLoad({filter:/.*/,namespace:'no-gpu'},()=>({contents:'export class WebglAddon { constructor(){throw new Error("GPU unavailable in headless fixture")} }',loader:'js'}));
          // Panel bodies connect to the backend/PTY; retain real React shell and terminal ownership.
          builder.onResolve({ filter: /^\.\/(SessionDetailPanel|RecommendationsPanel)$/ },
            args => ((scenario.startsWith('app-review') || ['resume-session','session-title','session-menu','session-attention-override','session-attention-reason','session-capacity-inherited','session-capacity-checking','session-capped-aging','session-capped-evidence','peon-capture-inspector'].includes(scenario)) && args.path === './SessionDetailPanel') || ((scenario.startsWith('recommendation-action-') || ['app-review-inert-improvement','inspector-overlay','recommendation-status-error','recommendations-inbox','recommendation-breakdown-actions','recommendation-card-inbox','recommendation-evidence-detail','recommendation-outcome-history'].includes(scenario)) && args.path === './RecommendationsPanel') ? undefined : ({ path: args.path, namespace: 'empty-panel' }));
          builder.onLoad({ filter: /.*/, namespace: 'empty-panel' },
            () => ({ contents: 'export default function Panel(){return null}', loader: 'tsx', resolveDir: root }));

        } }],
      });
      const fixture = join(directory, 'index.html');
      writeFileSync(fixture, '<style>' + (bundle.outputFiles.find(f=>f.path.endsWith('.css'))?.text||'') + '</style><div id="root" style="height:650px;display:'+(scenario.startsWith('app-')?'block':'flex')+'"></div><script>' + bundle.outputFiles.find(f=>!f.path.endsWith('.css')).text + '</script>');
      const electron = require('electron');
      const env = { ...process.env, ORKWORKS_SHELL_FIXTURE: fixture, ORKWORKS_SHELL_SCENARIO: scenario, ORKWORKS_SHELL_PROFILE: join(directory, 'profile') };
      if (replayArtifacts) env.ORKWORKS_REPLAY_ARTIFACT_DIR = replayArtifacts;
      else delete env.ORKWORKS_REPLAY_ARTIFACT_DIR;
      delete env.ELECTRON_RUN_AS_NODE;
      const args = [fileURLToPath(import.meta.url)];
      if (process.platform === 'linux') args.unshift('--no-sandbox');
      const headlessLinux = process.platform === 'linux' && !env.DISPLAY;
      if (headlessLinux) args.unshift('-a', electron);
      const result = await runShellSubprocess(headlessLinux ? 'xvfb-run' : electron, args,
        { env, timeout: 30000, logDir: directory, windowsHide: true });
      if (replayArtifacts) {
        writeFileSync(join(replayArtifacts, 'subprocess.log'), [result.error?.stack, result.stdout, result.stderr].filter(Boolean).join('\n'));
      }
      finishReplay(output, () => assertShellSubprocess(result));
    } finally {
      rmSync(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
  });
}
