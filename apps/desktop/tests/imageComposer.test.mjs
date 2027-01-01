import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { progress, runComposerSubprocess, trackComposerExit } from './fixtures/composerSubprocess.mjs';
const longModelId = "claude-opus-5-5-preview-with-an-extended-context-window-and-fine-tuned-reasoning";
const resetHint = "resets Friday, December 4 at 8:00 AM Central European Time";

if (process.versions.electron) {
  progress("importing Electron");
  const {app, BrowserWindow} = await import('electron');
  trackComposerExit(app);
  app.disableHardwareAcceleration();
  app.setPath('userData',process.env.ORKWORKS_IMAGE_UI_DIR+'/profile');
  progress("waiting for app ready");
  app.whenReady().then(async()=>{
    progress("creating window");
    const win = new BrowserWindow({
      show: false, width: 1280, height: 900,
      webPreferences: { partition: "orkworks-composer-test" },
    });
    const evaluate = async source => { try { return await win.webContents.executeJavaScript(source); } catch(error) { throw new Error("Renderer evaluation failed: "+source, {cause:error}); } };
    win.webContents.on("console-message", event => { if (event.level === "error") console.error(event.message); });
    const wait = async source => {const deadline=Date.now()+6000;while(Date.now()<deadline){if(await evaluate(source))return;await new Promise(resolve=>setTimeout(resolve,20));}throw new Error('Timed out '+source+'\n'+await evaluate('document.body.innerText'));};
    try {
      assert.equal(win.webContents.session.isPersistent(), false, "composer fixture must use an in-memory renderer session");
      progress("loading fixture");
      await win.loadFile(process.env.ORKWORKS_IMAGE_UI_DIR+'/index.html');
      progress("waiting for renderer");
      await wait('window.fixture && document.querySelector("#nsd-harness").value==="codex"');
      assert.equal(await evaluate('document.querySelector("#nsd-harness").getAttribute("aria-label")'),'Coding tool','the inline tool selector has an accessible product name');
      assert.equal(await evaluate('document.querySelector("#nsd-model").getAttribute("aria-label")'),'Model','the inline model selector remains named');
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").getAttribute("aria-label")'),'Initial prompt','the conversational prompt remains named');
      await wait('fixture.finishInitialModels && fixture.modelLookupAnnouncement === "Checking available models…"');
      await evaluate('fixture.finishInitialModels()');
      // A ready selected tool must not wait for an unrelated availability check.
      await wait('!document.querySelector(".new-session-confirm").disabled');
      assert.equal(await evaluate('document.querySelector("#nsd-harness").selectedOptions[0].textContent'),'Codex');
      assert.equal(await evaluate('document.querySelector("#nsd-harness").disabled'),false,'a selectable alternative keeps the tool chooser active');
      assert.equal(await evaluate('!!document.querySelector("#nsd-harness + svg")'),true);
      await evaluate('document.querySelector(".new-session-confirm").click()');
      await wait('fixture.submitted.length===1');
      assert.equal(await evaluate('fixture.submitted.pop().harnessId'),'codex','ready tool launches before the unrelated probe resolves');
      await evaluate('fixture.finishDetection({ok:true,status:{toolDetected:true}})');
      await wait('Array.from(document.querySelector("#nsd-harness").options).some(option=>option.value==="other")');
      assert.equal(await evaluate('document.querySelector("#nsd-harness").value'),'codex','late detection preserves the selected tool');
      progress("evaluate: model selection");
      // The coding tool owns the catalog, including deferred and failed discovery.
      await wait('document.querySelector("#nsd-model")?.tagName==="SELECT"');
      await wait('document.querySelector("#nsd-model").options.length===4');
      assert.equal(await evaluate('document.querySelector("#nsd-model").value'),'','Unknown saved models must fall back to tool default');
      await evaluate('fixture.choose("#nsd-model","codex-fast")');
      await wait('!!document.querySelector("#nsd-effort")');
      assert.equal(await evaluate('document.querySelector("#nsd-effort").value'),'');
      await evaluate('document.querySelector(".new-session-composer-card").style.maxWidth = "220px"');
      const effortDisplay = await evaluate(`(() => {
        const select = document.querySelector("#nsd-effort");
        const bounds = select.getBoundingClientRect();
        const phrase = select.closest(".new-session-phrase");
        const sentence = select.closest(".new-session-introduction").getBoundingClientRect();
        return {
          fits: bounds.left >= sentence.left && bounds.right <= sentence.right + 1,
          overflow: getComputedStyle(select).textOverflow,
          label: select.title,
          wholePhrase: phrase.textContent.trimStart().startsWith("with") && phrase.textContent.endsWith(",")
            && phrase.getBoundingClientRect().height <= bounds.height + 2,
        };
      })()`);
      assert.deepEqual(effortDisplay, {fits: true, overflow: "ellipsis", label: "tool default effort", wholePhrase: true});
      await evaluate('document.querySelector(".new-session-composer-card").style.maxWidth = ""');
      await evaluate('fixture.choose("#nsd-effort","low")');
      assert.equal(await evaluate('document.querySelector("#nsd-effort").title'),'low effort');
      await evaluate('fixture.choose("#nsd-effort","high")');
      assert.equal(await evaluate('document.querySelector("#nsd-effort").title'),'high effort — Deep');
      await evaluate('document.querySelector(".new-session-confirm").click()');
      await wait('fixture.submitted.length===1');
      assert.equal(await evaluate('fixture.submitted[0].reasoningEffort'),'high');
      assert.equal(await evaluate('fixture.submitted.pop().model'),'codex-fast');
      await evaluate('fixture.choose("#nsd-model","codex-review")');
      assert.equal(await evaluate('!!document.querySelector("#nsd-effort")'),false);
      await evaluate('fixture.choose("#nsd-model","codex-fast")');
      await wait('!!document.querySelector("#nsd-effort")');
      assert.equal(await evaluate('document.querySelector("#nsd-effort").value'),'');
      await evaluate('fixture.choose("#nsd-harness","other")');
      await wait('fixture.finishOther && document.querySelector("#nsd-model-status")?.textContent.includes("Checking available models")');
      assert.deepEqual(await evaluate(`(() => {
        const model = document.querySelector("#nsd-model");
        return [model.selectedOptions[0].textContent, model.disabled, !!model.parentElement.querySelector("svg"),
          document.querySelector("#nsd-model-status").tagName];
      })()`), ['my default model', true, false, 'OUTPUT']);
      await evaluate('document.querySelector(".new-session-confirm").click()');
      await wait('fixture.submitted.length===1');
      assert.equal(await evaluate('fixture.submitted.pop().model'),undefined,'Pending discovery must not submit a stale default');
      await evaluate('fixture.choose("#nsd-harness","codex");fixture.finishOther({models:["other-only"]})');
      await wait('document.querySelector("#nsd-model").options.length===4');
      assert.deepEqual(await evaluate('Array.from(document.querySelector("#nsd-model").options, option=>option.value)'),['','codex-fast','codex-review','__custom__']);
      assert.equal(await evaluate('document.querySelector("#nsd-model-status").textContent'),'');
      assert.equal(await evaluate('!!document.querySelector("#nsd-model + svg")'),true);
      await evaluate('fixture.finishOther=undefined;fixture.choose("#nsd-harness","other")');
      await wait('fixture.finishOther && document.querySelector("#nsd-model-status").textContent.includes("Checking available models")');
      await evaluate('fixture.finishOther({models:[]})');
      await wait('document.querySelector("#nsd-model-status").textContent===""');
      assert.equal(await evaluate('!!document.querySelector("#nsd-model + svg")'),false);
      await evaluate('fixture.choose("#nsd-harness","codex")');
      await wait('document.querySelector("#nsd-model").options.length===4');
      await evaluate('fixture.failModels=true;fixture.choose("#nsd-harness","other")');
      await wait('document.querySelector("#nsd-model").options.length===1 && document.querySelector("#nsd-model-status").textContent===""');
      await evaluate('document.querySelector(".new-session-confirm").click()');
      await wait('fixture.submitted.length===1');
      assert.equal(await evaluate('fixture.submitted.pop().model'),undefined,'Failed discovery must use tool default');
      await evaluate('fixture.choose("#nsd-harness","generic-shell")');
      await wait('document.querySelector("#nsd-model").options.length===1');
      assert.equal(await evaluate('document.querySelector("#nsd-model-status").textContent'),'');
      await evaluate('fixture.choose("#nsd-harness","codex")');
      await wait('document.querySelector("#nsd-model").options.length===4');
      // Claude starts with family aliases; advanced choices never change the model just by expanding.
      await evaluate('fixture.choose("#nsd-harness","claude-code")');
      await wait('!document.querySelector("#nsd-model").disabled');
      await evaluate('document.querySelector(".new-session-composer-card").style.maxWidth = "320px"');
      const toolDisplay = await evaluate(`(() => {
        const select = document.querySelector("#nsd-harness");
        const bounds = select.getBoundingClientRect();
        const phrase = select.closest(".new-session-phrase");
        const sentence = select.closest(".new-session-introduction").getBoundingClientRect();
        return {
          fits: bounds.left >= sentence.left && bounds.right <= sentence.right + 1,
          overflow: getComputedStyle(select).textOverflow,
          label: select.title,
          selectedOption: select.selectedOptions[0].textContent,
          wholePhrase: phrase.textContent.startsWith("Hi,\u00a0I’m") && phrase.textContent.endsWith(",")
            && phrase.getBoundingClientRect().height <= bounds.height + 2,
        };
      })()`);
      const fullToolLabel = `Claude Code (capped · ${resetHint})`;
      assert.deepEqual(toolDisplay, {
        fits: true, overflow: "ellipsis", label: fullToolLabel, selectedOption: fullToolLabel, wholePhrase: true,
      });
      await evaluate('document.querySelector(".new-session-composer-card").style.maxWidth = ""');
      assert.deepEqual(await evaluate('Array.from(document.querySelector("#nsd-model").options, option=>option.textContent)'),
        ['my default model','fable','best','opus','sonnet','haiku','More options…','Custom model…']);
      await evaluate('fixture.choose("#nsd-model","opus")');
      await evaluate('fixture.choose("#nsd-model",Array.from(document.querySelector("#nsd-model").options).find(option=>option.textContent==="More options…").value)');
      await wait('Array.from(document.querySelector("#nsd-model").options).some(option=>option.value==="opus[1m]")');
      assert.equal(await evaluate('document.querySelector("#nsd-model").value'),'opus','expanding is presentation-only');
      await evaluate(`document.querySelector(".new-session-composer-card").style.maxWidth = "320px";
        fixture.choose("#nsd-model", ${JSON.stringify(longModelId)});`);
      const modelDisplay = await evaluate(`(() => {
        const select = document.querySelector("#nsd-model");
        const bounds = select.getBoundingClientRect();
        const phrase = select.closest(".new-session-phrase");
        const sentence = select.closest(".new-session-introduction").getBoundingClientRect();
        return {
          fits: bounds.left >= sentence.left && bounds.right <= sentence.right + 1,
          overflow: getComputedStyle(select).textOverflow,
          label: select.title,
          wholePhrase: phrase.textContent.startsWith("using") && phrase.textContent.endsWith(",")
            && phrase.getBoundingClientRect().height <= bounds.height + 2,
        };
      })()`);
      assert.deepEqual(modelDisplay, {fits: true, overflow: "ellipsis", label: longModelId, wholePhrase: true});
      await evaluate('document.querySelector(".new-session-composer-card").style.maxWidth = ""; document.querySelector(".new-session-confirm").click()');
      await wait('fixture.submitted.length===1');
      assert.equal(await evaluate('fixture.submitted.pop().model'),longModelId);
      await evaluate('fixture.hide()');
      await wait('!document.querySelector(".new-session-composer")');
      await evaluate('fixture.show()');
      await wait(`document.querySelector("#nsd-model")?.value === ${JSON.stringify(longModelId)}`);
      assert.equal(await evaluate('Array.from(document.querySelector("#nsd-model").options).some(option=>option.value==="opusplan")'),false,'a saved version remains visible without expanding all modes');
      await evaluate('document.querySelector(".new-session-confirm").click()');
      await wait('fixture.submitted.length===1');
      assert.equal(await evaluate('fixture.submitted.pop().model'),longModelId,'restored selection keeps the exact launch ID');
      await evaluate('fixture.choose("#nsd-model","__custom__")');
      await wait('!!document.querySelector("input[aria-label=\\"Custom model id\\"]")');
      await evaluate('fixture.choose("#nsd-harness","antigravity")');
      await wait('Array.from(document.querySelector("#nsd-model").options, option=>option.value).includes("gemini-pro-orchestrator-neon")');
      assert.deepEqual(
        await evaluate('Array.from(document.querySelector("#nsd-model").options, option=>[option.value, option.textContent])'),
        [
          ['', 'my default model'],
          ['gemini-pro-orchestrator-neon', 'Orchestrator (Neon)'],
          ['gemini-pro-orchestrator', 'Orchestrator (Carbon)'],
          ['gemini-helium-high', 'Gemini Helium (High)'],
          ['__custom__', 'Custom model…'],
        ],
        'Antigravity puts Orchestrator models first with human-readable display names',
      );
      assert.equal(await evaluate('document.querySelector("[data-antigravity-orchestrator-hint]")'), null);
      await evaluate('fixture.choose("#nsd-model","gemini-pro-orchestrator-neon")');
      await wait('!!document.querySelector("[data-antigravity-orchestrator-hint]")');
      assert.equal(
        await evaluate('document.querySelector("#nsd-model").title'),
        'Orchestrator (Neon) (gemini-pro-orchestrator-neon)',
      );
      await evaluate('document.querySelector(".new-session-confirm").click()');
      await wait('fixture.submitted.length===1');
      assert.equal(
        await evaluate('fixture.submitted.pop().model'),
        'gemini-pro-orchestrator-neon',
        'selecting a labeled Antigravity Orchestrator submits its exact CLI model id',
      );
      await evaluate('fixture.choose("#nsd-model","gemini-helium-high")');
      await wait('!document.querySelector("[data-antigravity-orchestrator-hint]")');
      await evaluate('fixture.choose("#nsd-harness","codex")');
      await wait('document.querySelector("#nsd-model").options.length===4');
      assert.equal(await evaluate('document.querySelector("#nsd-harness").title'),'Codex');
      // A failed fresh preflight must explain the rejection without replacing
      // the selected coding tool or losing the editable launch draft.
      await evaluate('fixture.choose("#nsd-model","codex-fast");fixture.paste(fixture.file("preflight.png"),"keep this launch draft")');
      await wait('document.querySelectorAll(".new-session-image-list li").length===1');
      const launchAlert = 'document.querySelector(".new-session-footer [role=alert]")';
      const attachmentAlert = 'document.querySelector(".new-session-images [role=alert]")';
      for (const failure of ['missing','error','throw']) {
        await evaluate(`fixture.detectionFailure=${JSON.stringify(failure)};document.querySelector(".new-session-confirm").click()`);
        await wait('document.querySelector("[role=alert]")?.textContent.includes("try again") && !document.querySelector(".new-session-confirm").disabled');
        assert.equal(await evaluate(launchAlert + '?.textContent.includes("try again")'), true, 'preflight errors appear beside Start');
        assert.equal(await evaluate('fixture.submitted.length'),0,'failed preflight never submits a creation request');
        assert.equal(await evaluate('document.querySelector("#nsd-harness").value'),'codex','failed preflight never substitutes another tool');
        assert.equal(await evaluate('document.querySelector("#nsd-model").value'),'codex-fast');
        assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'),'keep this launch draft');
        assert.equal(await evaluate('document.querySelectorAll(".new-session-image-list li").length'),1);
      }
      await evaluate('fixture.detectionFailure=null;document.querySelector(".new-session-confirm").click()');
      await wait('fixture.submitted.length===1');
      assert.equal(await evaluate('fixture.submitted[0].harnessId'),'codex');
      assert.equal(await evaluate('fixture.submitted[0].model'),'codex-fast');
      assert.equal(await evaluate('fixture.submitted[0].initialPrompt'),'keep this launch draft');
      assert.deepEqual(await evaluate('fixture.submitted.pop().initialImages.map(image=>image.name)'),['preflight.png']);
      assert.equal(await evaluate('!!document.querySelector("[role=alert]")'),false,'successful retry clears the preflight error');
      await evaluate('Array.from(document.querySelectorAll("button[aria-label]")).find(button=>button.getAttribute("aria-label")==="Remove preflight.png").click();fixture.clearPrompt()');
      // A typed custom model id reaches the launch request, not the stale pre-edit choice.
      await evaluate('fixture.choose("#nsd-model","__custom__")');
      await wait('!!document.querySelector("input[aria-label=\\"Custom model id\\"]")');
      await wait('document.activeElement?.classList.contains("new-session-custom-model")');
      const customModelId = "my-custom-model-with-a-very-long-provider-specific-version-identifier";
      await evaluate(`(() => {
        const input = document.querySelector(".new-session-custom-model");
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(input,${JSON.stringify("  " + customModelId + " ")});
        input.dispatchEvent(new Event("input",{bubbles:true}));
        document.querySelector(".new-session-composer-card").style.maxWidth = "260px";
        document.querySelector("#nsd-prompt").focus();
      })()`);
      const customModelDisplay = await evaluate(`(() => {
        const input = document.querySelector(".new-session-custom-model");
        const bounds = input.getBoundingClientRect();
        const sentence = input.closest(".new-session-introduction").getBoundingClientRect();
        const phrase = input.closest(".new-session-phrase");
        return {
          fits: bounds.left >= sentence.left && bounds.right <= sentence.right + 1,
          wholePhrase: phrase.getBoundingClientRect().right <= sentence.right + 1
            && phrase.textContent.endsWith(",") && phrase.getBoundingClientRect().height <= bounds.height + 2,
          overflow: getComputedStyle(input).textOverflow,
          label: input.title,
        };
      })()`);
      assert.deepEqual(customModelDisplay, {fits: true, wholePhrase: true, overflow: "ellipsis", label: customModelId});
      await evaluate('document.querySelector(".new-session-custom-model").focus()');
      assert.equal(await evaluate('document.activeElement.classList.contains("new-session-custom-model")'), true);
      await evaluate('document.querySelector(".new-session-composer-card").style.maxWidth = ""');
      const appearance = await evaluate('[document.documentElement.getAttribute("data-theme"), document.documentElement.getAttribute("data-palette")]');
      const outlineSelectors = ['#nsd-model', '.new-session-cancel', '.new-session-confirm'];
      const borderSelectors = ['.new-session-body', '.new-session-custom-model'];
      progress("evaluate: composer appearance");
      // Apply only the paint states explicitly in the hidden fixture window.
      win.webContents.debugger.attach('1.3');
      try {
        await win.webContents.debugger.sendCommand('DOM.enable');
        await win.webContents.debugger.sendCommand('CSS.enable');
        const {root}=await win.webContents.debugger.sendCommand('DOM.getDocument');
        for (const [selector, pseudoClass] of [
          ...outlineSelectors.map(selector => [selector, 'focus-visible']),
          [borderSelectors[0], 'focus-within'],
          [borderSelectors[1], 'focus'],
        ]) {
          const {nodeId}=await win.webContents.debugger.sendCommand('DOM.querySelector',{nodeId:root.nodeId,selector});
          assert.ok(nodeId, selector);
          await win.webContents.debugger.sendCommand('CSS.forcePseudoState',{nodeId,forcedPseudoClasses:[pseudoClass]});
        }
        const paletteComposer = await evaluate(`(() => {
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
                const outlines = ${JSON.stringify(outlineSelectors)}.map(selector => {
                  const s = style(selector);
                  return [s.outlineColor, s.outlineStyle, s.outlineWidth, s.outlineOffset];
                });
                const borders = ${JSON.stringify(borderSelectors)}.map(selector => {
                  const s = style(selector);
                  return [s.borderTopColor, s.borderTopStyle, s.borderTopWidth];
                });
                samples.push({
                  palette, mode, outlines, borders,
                  focus: token('accent-focus'),
                  colors: [
                    style('#nsd-model').backgroundColor, style('#nsd-model').color,
                    style('.new-session-body').backgroundColor,
                    style('#nsd-prompt').color,
                    style('.new-session-custom-model').color,
                    style('.new-session-confirm').backgroundColor, style('.new-session-confirm').color,
                  ],
                  expectedColors: [
                    token('accent-subtle'), token('text-primary'), token('surface-2'),
                    token('text-primary'), token('text-primary'),
                    token('accent-bg'), token('text-on-accent'),
                  ],
                  customTextOverflow: style('.new-session-custom-model').textOverflow,
                });
              }
            }
            return samples;
          } finally {
            probe.remove();
          }
        })()`);
        assert.equal(paletteComposer.length, 16);
        for (const sample of paletteComposer) {
          const context = sample.palette + ' ' + sample.mode;
          if (sample.palette === 'high-contrast' && sample.mode === 'dark') {
            assert.equal(sample.focus, 'rgb(255, 211, 61)', context + ' focus token');
          }
          for (const [index, selector] of outlineSelectors.entries()) {
            assert.deepEqual(sample.outlines[index], [sample.focus, 'solid', '2px', '3px'], context + ' ' + selector);
          }
          for (const [index, selector] of borderSelectors.entries()) {
            assert.deepEqual(sample.borders[index], [sample.focus, 'solid', '1px'], context + ' ' + selector);
          }
          assert.deepEqual(sample.colors, sample.expectedColors, context + ' composer colors');
          assert.equal(sample.customTextOverflow, 'clip', context + ' custom model editing');
        }
      } finally {
        win.webContents.debugger.detach();
        await evaluate(`(() => {
          const root = document.documentElement;
          const previous = ${JSON.stringify(appearance)};
          for (const [index, name] of ['data-theme', 'data-palette'].entries()) {
            if (previous[index] === null) root.removeAttribute(name);
            else root.setAttribute(name, previous[index]);
          }
        })()`);
      }
      const pressEnter = (selector, options = {}) => evaluate(`(() => {
        const input = document.querySelector(${JSON.stringify(selector)});
        input.focus();
        return input.dispatchEvent(new KeyboardEvent("keydown", {
          key: "Enter", bubbles: true, cancelable: true, ...${JSON.stringify(options)},
        }));
      })()`);
      const promptHint = 'document.querySelector("#nsd-prompt-hint").textContent';
      assert.match(await evaluate(promptHint), /Enter to start/);
      assert.equal(await pressEnter('input[aria-label="Custom model id"]'), true, 'Enter stays in the custom model field');
      assert.equal(await pressEnter('#nsd-prompt', {shiftKey: true}), true, 'Shift+Enter stays in the prompt');
      assert.equal(await pressEnter('#nsd-prompt', {isComposing: true}), true, 'Enter stays with active composition');
      assert.equal(await evaluate('fixture.submitted.length'), 0);
      assert.equal(await pressEnter('#nsd-prompt'), false, 'Plain Enter in the prompt starts the session');
      await wait('fixture.submitted.length===1');
      assert.equal(await evaluate('fixture.submitted[0].model'),customModelId);
      assert.equal(await evaluate('localStorage.getItem("orkworks-new-session-model-custom")'),'1');
      await evaluate('fixture.submitted.pop();localStorage.removeItem("orkworks-new-session-model-custom");fixture.choose("#nsd-model","codex-fast")');
      progress("evaluate: image drop, paste and picker");
      // Drop, paste (including mixed text), and picker all use real browser File/Blob decoding.
      const drag = (type, selector, file = true) => evaluate(`(() => {
        const data = new DataTransfer();
        if (${file}) data.items.add(fixture.file("drag.png"));
        else data.setData("text/plain", "dragged text");
        document.querySelector(${JSON.stringify(selector)}).dispatchEvent(new DragEvent(${JSON.stringify(type)}, {
          bubbles: true, cancelable: true, dataTransfer: data,
        }));
      })()`);
      const dropActive = 'document.querySelector(".new-session-composer").hasAttribute("data-image-drop-active")';
      await drag("dragenter", ".new-session-composer", false);
      assert.equal(await evaluate(dropActive), false);
      await drag("dragenter", ".new-session-composer");
      assert.equal(await evaluate(dropActive), true);
      assert.equal(await evaluate('getComputedStyle(document.querySelector(".new-session-body")).outlineStyle'), "solid");
      await drag("dragenter", "#nsd-prompt");
      await drag("dragleave", ".new-session-composer");
      assert.equal(await evaluate(dropActive), true, "moving into a child keeps the drop highlight");
      await drag("dragleave", "#nsd-prompt");
      assert.equal(await evaluate(dropActive), false);
      await drag("dragenter", ".new-session-composer");
      const attachmentUsage = 'document.querySelector("#nsd-attachment-usage")';
      assert.equal(await evaluate(attachmentUsage + '?.textContent'), "Up to 8 images · 20 MiB total");
      assert.equal(await evaluate(attachmentUsage + '.tagName'), "OUTPUT");
      assert.match(await evaluate(promptHint), /^A prompt is optional\./);
      const imageBytes = await evaluate('atob(fixture.png).length');
      await evaluate('fixture.drop([fixture.file("drop.png")])');
      await wait('document.querySelectorAll(".new-session-image-list li").length===1');
      assert.equal(await evaluate(dropActive), false, "drop clears the highlight");
      assert.equal(await evaluate(attachmentUsage + '.textContent'), `1 of 8 images · ${imageBytes} B / 20 MiB`);
      await wait('Array.from(document.querySelectorAll(".new-session-image-list img")).length===1 && Array.from(document.querySelectorAll(".new-session-image-list img")).every(image=>image.complete && image.naturalWidth>0)');
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'),'');
      assert.match(await evaluate(promptHint), /Leave the prompt blank to ask the tool to describe the images\./);
      assert.match(await evaluate(promptHint), /Enter to start/);
      assert.equal(await evaluate('fixture.submitted.length'),0,"attaching an image never starts a session");
      assert.equal(await pressEnter('#nsd-prompt'),false,"an image-only start uses the existing explicit launch action");
      await wait('fixture.submitted.length===1 && !document.querySelector(".new-session-confirm").disabled');
      assert.equal(await evaluate('fixture.submitted[0].initialPrompt'),undefined);
      assert.deepEqual(await evaluate('fixture.submitted.pop().initialImages.map(image=>image.name)'),['drop.png']);
      await evaluate('fixture.picker([fixture.file("focus-one.png"),fixture.file("focus-two.png")])');
      await wait('document.querySelectorAll(".new-session-image-list li").length===3');
      assert.equal(await evaluate(attachmentUsage + '.textContent'), `3 of 8 images · ${imageBytes * 3} B / 20 MiB`);
      for (const [filename, remaining, nextFocus] of [
        ["focus-one.png", 2, "Remove focus-two.png"],
        ["focus-two.png", 1, "Remove drop.png"],
        ["drop.png", 0, null],
      ]) {
        await evaluate(`(() => {
          const button = Array.from(document.querySelectorAll(".new-session-image-list button"))
            .find(button => button.getAttribute("aria-label") === ${JSON.stringify("Remove " + filename)});
          button.focus();
          button.click();
        })()`);
        await wait(`document.querySelectorAll(".new-session-image-list li").length===${remaining}`);
        assert.equal(await evaluate(attachmentUsage + '.textContent'), remaining
          ? `${remaining} of 8 images · ${imageBytes * remaining} B / 20 MiB`
          : "Up to 8 images · 20 MiB total");
        if (nextFocus) {
          assert.equal(await evaluate('document.activeElement.getAttribute("aria-label")'), nextFocus);
        } else {
          assert.equal(await evaluate('document.activeElement.matches(".new-session-attach")'), true);
          assert.match(await evaluate(promptHint), /^A prompt is optional\./);
        }
      }
      await evaluate('fixture.drop([fixture.file("drop.png")])');
      await wait('document.querySelectorAll(".new-session-image-list li").length===1');
      await evaluate('fixture.setPrompt("Please [replace] carefully")');
      await evaluate('document.querySelector("#nsd-prompt").setSelectionRange(7,16);fixture.paste(fixture.file("paste.png"),"inspect this")');
      await wait('document.querySelectorAll(".new-session-image-list li").length===2');
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'),'Please inspect this carefully');
      assert.deepEqual(await evaluate('(()=>{const prompt=document.querySelector("#nsd-prompt");return [prompt.selectionStart,prompt.selectionEnd,document.activeElement===prompt]})()'),[19,19,true],"mixed paste leaves the caret after the inserted text");
      // A subsequent input restoring the pre-paste text must update the controlled prompt.
      await evaluate('fixture.setPrompt("Please [replace] carefully");document.querySelector(".new-session-confirm").click()');
      await wait('fixture.submitted.length===1');
      assert.equal(await evaluate('fixture.submitted.pop().initialPrompt'),'Please [replace] carefully',"editing back to the original text reaches the launch request");
      await wait('!document.querySelector(".new-session-confirm").disabled');
      await evaluate('fixture.setPrompt("Please inspect this carefully")');
      await evaluate('fixture.picker([fixture.file("picker.png")])');
      await wait('document.querySelectorAll(".new-session-image-list li").length===3');
      await wait('Array.from(document.querySelectorAll(".new-session-image-list img")).length===3 && Array.from(document.querySelectorAll(".new-session-image-list img")).every(image=>image.complete && image.naturalWidth>0)');
      await evaluate('document.querySelector("input[type=file]").addEventListener("click",event=>{event.preventDefault();fixture.pickerClicks++});document.querySelector(".new-session-attach").focus()');
      assert.equal(await evaluate('(()=>{const button=document.querySelector(".new-session-attach");const event=new KeyboardEvent("keydown",{key:"Enter",bubbles:true,cancelable:true});button.dispatchEvent(event);if(!event.defaultPrevented)button.click();return event.defaultPrevented})()'),false);
      await wait("fixture.pickerClicks===1");
      assert.equal(await evaluate('fixture.pickerClicks'),1);
      assert.equal(await evaluate('document.querySelector("input[type=file]").value'),'');
      // Keep attachment controls focused but unavailable while a batch is preparing.
      const attach = 'document.querySelector(".new-session-attach")';
      const remove = 'document.querySelector(\'[aria-label="Remove picker.png"]\')';
      await evaluate(attach + '.focus();fixture.delayedDrop()');
      await wait('typeof fixture.finishRead==="function" && document.querySelector(".new-session-images output")?.textContent === "Preparing images…"');
      assert.equal(await evaluate(attach + '===document.activeElement'), true, "busy preparation retains attachment focus");
      assert.equal(await evaluate(attach + '.getAttribute("aria-disabled")'), "true");
      assert.equal(await evaluate(remove + '.getAttribute("aria-disabled")'), "true");
      assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'), true);
      await evaluate(attach + '.click();' + remove + '.focus();' + remove + '.click()');
      assert.equal(await evaluate('fixture.pickerClicks'),1,"busy activation cannot reopen the picker");
      assert.equal(await evaluate('document.querySelectorAll(".new-session-image-list li").length'),3,"busy activation cannot remove attachments");
      assert.equal(await evaluate(remove + '===document.activeElement'),true);
      await evaluate('fixture.finishRead()');
      await wait('document.querySelectorAll(".new-session-image-list li").length===4 && !' + attach + '.hasAttribute("aria-disabled")');
      assert.equal(await evaluate(remove + '===document.activeElement'),true,"completion does not move focus");
      assert.equal(await evaluate(remove + '.hasAttribute("aria-disabled")'),false);
      await evaluate('document.querySelector(\'[aria-label="Remove late.png"]\').click()');
      await wait('document.querySelectorAll(".new-session-image-list li").length===3');
      progress("evaluate: attachment validation and removal");
      // Invalid batches must not partially append a valid item.
      await evaluate('fixture.drop([fixture.file("valid.png"),new File(["broken"],"bad.png",{type:"image/png"})])');
      await wait('!!document.querySelector("[role=alert]")');
      assert.equal(await evaluate('document.querySelectorAll(".new-session-image-list li").length'),3);
      // Remove then reselect the same file; ensure URLs are released.
      await evaluate('document.querySelector("#nsd-prompt").focus();Array.from(document.querySelectorAll("button[aria-label]")).find(button=>button.getAttribute("aria-label")==="Remove picker.png").click()');
      await wait('document.querySelectorAll(".new-session-image-list li").length===2');
      assert.equal(await evaluate('document.activeElement.id'), "nsd-prompt");
      await evaluate('fixture.picker([fixture.file("picker.png")])');
      await wait('document.querySelectorAll(".new-session-image-list li").length===3');
      await evaluate('fixture.fail=true;document.querySelector(".new-session-confirm").click()');
      await wait(launchAlert + '?.textContent.includes("fixture creation failed")');
      assert.equal(await evaluate('document.querySelectorAll(".new-session-image-list li").length'),3);
      const longInvalidFilename = "unbroken".repeat(18) + ".png";
      await evaluate(`document.querySelector(".new-session-composer-card").style.maxWidth = "260px";
        fixture.drop([new File(["broken"],${JSON.stringify(longInvalidFilename)},{type:"image/png"})])`);
      await wait(attachmentAlert + '?.textContent.includes("PNG, JPEG, or WebP")');
      assert.ok((await evaluate(attachmentAlert + '.textContent')).includes(longInvalidFilename));
      assert.equal(await evaluate(`(() => {
        const alert = ${attachmentAlert};
        const bounds = alert.getBoundingClientRect();
        const composer = alert.closest(".new-session-body").getBoundingClientRect();
        return bounds.left >= composer.left && bounds.right <= composer.right + 1
          && alert.scrollWidth <= alert.clientWidth + 1;
      })()`), true, "long filename errors wrap inside the composer");
      await evaluate('document.querySelector(".new-session-composer-card").style.maxWidth = ""');
      assert.equal(await evaluate(launchAlert + '.textContent'), 'fixture creation failed', 'attachment errors leave the launch message visible');
      await evaluate('fixture.picker([fixture.file("extra.png")])');
      await wait('document.querySelectorAll(".new-session-image-list li").length===4 && !' + attachmentAlert);
      assert.equal(await evaluate(launchAlert + '.textContent'), 'fixture creation failed', 'a successful attachment leaves the launch message visible');
      await evaluate(`document.querySelector('[aria-label="Remove extra.png"]').click()`);
      await evaluate('fixture.fail=false;document.querySelector(".new-session-confirm").click()');
      await wait('fixture.submitted.length===1');
      assert.equal(await evaluate('!!' + launchAlert), false, 'retry clears the launch error');
      assert.deepEqual(await evaluate('fixture.submitted[0].initialImages.map(image=>image.name)'),['drop.png','paste.png','picker.png']);
      assert.equal(await evaluate('fixture.submitted[0].initialPrompt'),'Please inspect this carefully');
      assert.equal(await evaluate('fixture.submitted[0].imageWorkspacePath'),'/tmp/image-workspace');
      assert.equal(await evaluate('fixture.submitted[0].initialImages.every(image=>image.dataBase64===fixture.png)'),true);
      // Unsupported tool retains the draft and blocks Start.
      await evaluate('(()=>{const select=document.querySelector("#nsd-harness");select.value="generic-shell";select.dispatchEvent(new Event("change",{bubbles:true}))})()');
      await wait('document.querySelector(".new-session-confirm").disabled');
      assert.equal(await evaluate('document.querySelectorAll(".new-session-image-list li").length'),3);
      assert.equal(await pressEnter('#nsd-prompt'), true, 'Unsupported attachments leave native Enter enabled');
      assert.doesNotMatch(await evaluate(promptHint), /Enter to start/);
      assert.doesNotMatch(await evaluate(promptHint), /describe the images/);
      assert.equal(await evaluate('fixture.submitted.length'),1);
      const {writeFileSync} = await import('node:fs');
      writeFileSync((await import('node:path')).join((await import('node:os')).tmpdir(),'orkworks-image-composer.png'),(await win.webContents.capturePage()).toPNG());
      await evaluate('document.querySelector(".new-session-cancel").click()');
      await wait('!document.querySelector(".new-session-composer")');
      assert.ok(await evaluate('fixture.revoked>=4'));
      progress("evaluate: cancellation and remount");
      // A pending ingestion must not publish into a remounted composer/workspace.
      await evaluate('fixture.show();');
      await wait('!!document.querySelector(".new-session-composer")');
      await evaluate('fixture.delayedDrop()');
      await wait('document.querySelector(".new-session-images output")?.textContent === "Preparing images…"');
      await drag("dragenter", ".new-session-composer");
      assert.equal(await evaluate(dropActive), false, "busy ingestion does not advertise a drop target");
      await drag("dragleave", ".new-session-composer");
      assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'),true);
      assert.equal(await pressEnter('#nsd-prompt'),true,'Preparing images leaves native Enter enabled');
      assert.doesNotMatch(await evaluate(promptHint), /Enter to start/);
      assert.equal(await evaluate('fixture.paste(fixture.file("retry.png"),"keep this text")'),false,'Busy image ingestion must leave native text paste enabled');
      await wait('document.querySelector("[role=alert]")?.textContent.includes("Paste the image again")');
      await evaluate('fixture.hide();fixture.finishRead();fixture.show()');
      await wait('!!document.querySelector(".new-session-composer")');
      await new Promise(resolve=>setTimeout(resolve,200));
      assert.equal(await evaluate('document.querySelectorAll(".new-session-image-list li").length'),0);
      progress("evaluate: capability recovery");
      // Pending, failed, and unverified /session-image-context responses distinguish loading from unsupported and allow in-place retry/recheck without losing the draft.
      await evaluate('fixture.capabilityMode="hold";fixture.hide();fixture.show()');
      await wait('!!document.querySelector(".new-session-composer")');
      await evaluate('fixture.choose("#nsd-harness","codex");fixture.setPrompt("keep while checking");fixture.paste(fixture.file("pending.png"))');
      await wait('document.querySelectorAll(".new-session-image-list li").length===1');
      assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'), true, 'pending image check disables Start');
      assert.equal(await evaluate('document.querySelector(".new-session-image-status")?.textContent'), 'Checking image support…');
      assert.equal(await evaluate('document.querySelector(".new-session-images").textContent.includes("Image context is not verified")'), false, 'pending check must not claim tool is unverified');
      await evaluate('fixture.resolveCapability({version:1,supportedHarnesses:["codex"]})');
      await wait('!document.querySelector(".new-session-confirm").disabled');
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), 'keep while checking');
      assert.equal(await evaluate('document.querySelectorAll(".new-session-image-list li").length'), 1);
      // Failed capability check offers Retry image check without discarding the draft.
      await evaluate('fixture.capabilityMode="fail";fixture.hide();fixture.show()');
      await wait('!!document.querySelector(".new-session-composer")');
      await evaluate('fixture.choose("#nsd-harness","codex");fixture.setPrompt("keep across retry");fixture.paste(fixture.file("retry-cap.png"))');
      await wait('document.querySelectorAll(".new-session-image-list li").length===1');
      await wait('document.querySelector(".new-session-image-recovery button")?.textContent === "Retry image check"');
      assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'), true, 'failed image check disables Start');
      await evaluate('fixture.capabilityMode="hold";const btn=document.querySelector(".new-session-image-recovery button");btn.focus();btn.click()');
      await wait('document.querySelector(".new-session-image-recovery output")?.textContent === "Checking image support…"');
      assert.equal(await evaluate('document.activeElement === document.querySelector(".new-session-image-recovery button")'), true, 'retrying keeps focus on the retry button');
      assert.equal(await evaluate('getComputedStyle(document.querySelector(".new-session-image-recovery button")).opacity'), '0.6', 'aria-disabled retry button dims visually while retrying');
      const retryBgBeforeHover = await evaluate('getComputedStyle(document.querySelector(".new-session-image-recovery button")).backgroundColor');
      win.webContents.debugger.attach('1.3');
      try {
        await win.webContents.debugger.sendCommand('DOM.enable');
        await win.webContents.debugger.sendCommand('CSS.enable');
        const {root} = await win.webContents.debugger.sendCommand('DOM.getDocument');
        const {nodeId} = await win.webContents.debugger.sendCommand('DOM.querySelector', {nodeId: root.nodeId, selector: '.new-session-image-recovery button'});
        assert.ok(nodeId, 'retry button node exists');
        await win.webContents.debugger.sendCommand('CSS.forcePseudoState', {nodeId, forcedPseudoClasses: ['hover']});
        assert.equal(
          await evaluate('getComputedStyle(document.querySelector(".new-session-image-recovery button")).backgroundColor'),
          retryBgBeforeHover,
          'hovering an aria-disabled retry button must not shift its background color',
        );
      } finally {
        win.webContents.debugger.detach();
      }
      await evaluate('fixture.resolveCapability({version:1,supportedHarnesses:["codex"]})');
      await wait('!document.querySelector(".new-session-confirm").disabled');
      assert.equal(await evaluate('document.activeElement === document.querySelector("#nsd-prompt")'), true, 'resolving retry restores focus to the prompt');
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), 'keep across retry');
      assert.equal(await evaluate('document.querySelectorAll(".new-session-image-list li").length'), 1);
      // Unverified tool result offers Recheck so a cold CLI timeout can recover in place.
      await evaluate('fixture.capabilityMode="empty";fixture.hide();fixture.show()');
      await wait('!!document.querySelector(".new-session-composer")');
      await evaluate('fixture.choose("#nsd-harness","codex");fixture.setPrompt("keep across recheck");fixture.paste(fixture.file("recheck.png"))');
      await wait('document.querySelectorAll(".new-session-image-list li").length===1');
      await wait('document.querySelector(".new-session-image-recovery button")?.textContent === "Recheck"');
      assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'), true, 'unverified tool disables Start');
      assert.equal(await evaluate('document.querySelector(".new-session-image-recovery output")?.textContent.includes("Image context is not verified")'), true);
      await evaluate('fixture.capabilityMode="ok";document.querySelector(".new-session-image-recovery button").click()');
      await wait('!document.querySelector(".new-session-confirm").disabled');
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), 'keep across recheck');
      assert.equal(await evaluate('document.querySelectorAll(".new-session-image-list li").length'), 1);
      progress("evaluate: capped continuation");
      await evaluate(`fixture.submitted.length=0;fixture.capTrial=true;fixture.show()`);
      const switchButton = 'document.querySelector("[data-capped-continuation] button")';
      await wait('document.querySelector("[data-capped-continuation]")?.textContent.includes("Capacity unverified")');
      await wait('Array.from(document.querySelector("#nsd-harness").options).some(option=>option.value==="claude-code")');
      assert.equal(await evaluate('!!' + switchButton), false, 'no suggestion while quota data is pending');
      await evaluate('fixture.resolveRuntime(true)');
      await wait(switchButton + '?.textContent.includes("Switch to Other")');
      await evaluate('fixture.resolveRuntime(false)');
      await wait(switchButton + '?.textContent.includes("Switch to Claude Code")');
      assert.equal(await evaluate('document.querySelector("#nsd-harness").value'), 'codex');
      await wait('!!document.querySelector("#nsd-effort")');
      await evaluate('fixture.setPrompt("Reviewed context");fixture.choose("#nsd-effort","high")');
      await evaluate(switchButton + '.click()');
      await wait('document.querySelector("#nsd-harness").value==="claude-code"');
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), 'Reviewed context');
      assert.equal(await evaluate('fixture.submitted.length'), 0);
      await evaluate('document.querySelector(".new-session-cancel").click()');
      await wait('!document.querySelector(".new-session-composer")');
      assert.equal(await evaluate('fixture.submitted.length'), 0);
      await evaluate('fixture.show()');
      await wait('!!' + switchButton);
      await wait('!!document.querySelector("#nsd-effort")');
      const original = await evaluate('document.querySelector("#nsd-prompt").value');
      assert.match(original, /Waiting another microtask failed/);
      const reviewed = original + '\nReviewed ✓';
      await evaluate('fixture.setPrompt(' + JSON.stringify(reviewed) + ');fixture.choose("#nsd-effort","high")');
      await evaluate(switchButton + '.click()');
      await wait('document.querySelector("#nsd-harness").value==="claude-code" && !document.querySelector(".new-session-confirm").disabled');
      // Losing Claude after selection must leave the reviewed text available.
      await evaluate('fixture.detectionFailure="missing";document.querySelector(".new-session-confirm").click()');
      await wait('document.querySelector(".new-session-launch-error")?.textContent.includes("could not be found")');
      assert.equal(await evaluate('fixture.submitted.length'), 0);
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), reviewed);
      await evaluate('fixture.detectionFailure=null;fixture.fail=true;document.querySelector(".new-session-confirm").click()');
      await wait('document.querySelector(".new-session-launch-error")?.textContent.includes("Handover unconfirmed")');
      assert.match(await evaluate('document.querySelector(".new-session-launch-error").textContent'), /Copy your edits before leaving/);
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), reviewed);
      assert.equal(await evaluate('document.querySelector("#nsd-harness").value'), 'claude-code');
      assert.equal(await evaluate('fixture.submitted.length'), 0);
      await evaluate('fixture.fail=false;(() => { const start = document.querySelector(".new-session-confirm"); start.click(); start.click(); })()');
      await wait('fixture.submitted.length===1');
      const result = await evaluate('fixture.submitted[0]');
      assert.equal(result.harnessId, 'claude-code');
      assert.notEqual(result.model, 'codex-fast');
      assert.equal(result.reasoningEffort, undefined);
      assert.equal(result.continuationLineage.predecessorSessionId, 'source');
      assert.ok(result.initialPrompt.endsWith(reviewed));
      // Exercise the direct path through the same downstream delivery verification.
      const quick = 'Array.from(document.querySelectorAll("[data-capped-continuation] button")).find(b=>b.textContent==="Start with Claude Code")';
      await evaluate('fixture.submitted.length=0;fixture.show()');
      await wait(quick + '?.disabled===false && !!document.querySelector("#nsd-effort")');
      await evaluate('fixture.clearPrompt()');
      await wait(quick + '?.disabled===true');
      await evaluate('fixture.setPrompt(' + JSON.stringify(reviewed) + ');fixture.choose("#nsd-effort","high")');
      await wait(quick + '?.disabled===false');
      await evaluate('fixture.holdClaude=true;' + quick + '.click()');
      await wait('!!fixture.releaseClaude');
      await evaluate('fixture.resolveRuntime(true)');
      await wait('!'+quick);
      await evaluate('fixture.holdClaude=false;fixture.releaseClaude()');
      await wait('document.querySelector(".new-session-launch-error")?.textContent.includes("availability changed")');
      assert.equal(await evaluate('fixture.submitted.length'), 0);
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), reviewed);
      await evaluate('fixture.resolveRuntime(false)');
      await wait(quick + '?.disabled===false');
      await evaluate('(() => { const start = ' + quick + '; start.click(); start.click(); })()');
      await wait('fixture.submitted.length===1');
      const direct = await evaluate('fixture.submitted[0]');
      assert.equal(direct.harnessId, 'claude-code');
      assert.equal(direct.model, '');
      assert.equal(direct.reasoningEffort, undefined);
      assert.deepEqual(direct.continuationLineage, result.continuationLineage);
      assert.equal(direct.initialPrompt, result.initialPrompt);
      await evaluate('fixture.sourceMissing=true;fixture.resolveRuntime(true);fixture.show()');
      await wait('document.querySelector("#nsd-harness")?.selectedOptions[0]?.textContent==="Choose a coding tool"');
      assert.equal(await evaluate('document.querySelector(".new-session-confirm").disabled'), true);
      assert.equal(await evaluate('document.querySelector("#nsd-harness").value'), '');
      await wait(switchButton + '?.textContent.includes("Switch to Other")');
      writeFileSync(process.env.ORKWORKS_IMAGE_UI_DIR + '/submissions.json',
        JSON.stringify(await evaluate('fixture.submitted')));
      progress("evaluate: worktree transfer");
      await evaluate('fixture.transfer=true;fixture.show()');
      const primary = 'document.querySelector(".new-session-confirm")';
      const confirmJobs = 'document.querySelector(".new-session-body input[type=checkbox]")';
      await wait(primary + '?.textContent==="Stop Codex"');
      await evaluate(primary + '.click()');
      await wait('!!' + confirmJobs);
      assert.equal(await evaluate(primary + '.disabled'), true);
      assert.equal(await evaluate('fixture.transferStarts.length'), 0);
      await evaluate(confirmJobs + '.click()');
      await wait('!' + primary + '.disabled');
      await evaluate('fixture.changeOwner()');
      await wait(primary + '.disabled && !' + confirmJobs + '.checked');
      await evaluate(confirmJobs + '.click()');
      await evaluate('(() => {const b=' + primary + '; b.click(); b.click()})()');
      await wait('fixture.transferStarts.length===1');
      const transferRequest = await evaluate('fixture.transferStarts[0]');
      assert.equal(transferRequest.transfer.closedToken, "closed-2");
      assert.equal(transferRequest.transfer.root, "/linked");
      assert.equal(transferRequest.continuationLineage.predecessorSessionId, "source");
      assert.equal(transferRequest.harnessId, "claude-code");
      assert.deepEqual(await evaluate('fixture.errors'),[]);
    } catch (error) {
      console.error(error);
      progress("exiting app: 1");
      app.exit(1);
      return;
    }
    progress("composer assertions passed");
    progress("destroying window");
    win.destroy();
    progress("exiting app: 0");
    app.quit();
  }).catch(error => {
    console.error(error);
    progress("exiting app: 1");
    app.exit(1);
  });
} else {
  const {default:test}=await import('node:test');
  test('image composer: paste, drop, picker, removal, retries, and cancellation',async()=>{
    const {mkdtempSync,readFileSync,writeFileSync,rmSync}=await import('node:fs');
    const {tmpdir}=await import('node:os');const {join}=await import('node:path');
    const {createRequire}=await import('node:module');
    const {build}=await import('esbuild');const require=createRequire(import.meta.url);
    const { prepareHandover, verifyDelivery } = await import('./fixtures/handoverHarness.mjs');
    const { buildOrdinaryContinuationDraft } = await import('../src/ordinaryContinuation.ts');
    const directory=mkdtempSync(join(tmpdir(),'orkworks-image-ui-'));
    try {
      const source = prepareHandover(directory);
      const draft = buildOrdinaryContinuationDraft(source);
      const bundle=await build({stdin:{resolveDir:fileURLToPath(new URL('../',import.meta.url)),loader:'tsx',contents:`
        import React,{useState} from 'react';import{createRoot}from'react-dom/client';
        import {APPEARANCE_PALETTE_OPTIONS} from './src/theme';
        import WorktreeTransfer from './src/components/WorktreeTransfer';
        import Composer from './src/components/NewSessionDialog';import './src/styles/tokens.css';import './src/App.css';
        window.fixture={png:'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=',submitted:[],revoked:0,pickerClicks:0,errors:[]};
        const fixture=window.fixture;
        fixture.appearancePalettes=APPEARANCE_PALETTE_OPTIONS.map(option=>option.id);
        const root=document.getElementById('root');
        new MutationObserver(records=>{
          if(records.some(record=>record.target.id==='nsd-model-status' || record.target.parentElement?.id==='nsd-model-status')){
            fixture.modelLookupAnnouncement=document.querySelector('#nsd-model-status')?.textContent;
          }
        }).observe(root,{childList:true,characterData:true,subtree:true});
        localStorage.setItem('orkworks-new-session-harnessId','codex');localStorage.setItem('orkworks-new-session-model','removed-model');
        fixture.setPrompt=value=>{const prompt=document.querySelector('#nsd-prompt');Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,'value').set.call(prompt,value);prompt.dispatchEvent(new Event('input',{bubbles:true}))};
        fixture.clearPrompt=()=>fixture.setPrompt('');
        fixture.choose=(selector,value)=>{const select=document.querySelector(selector);select.value=value;select.dispatchEvent(new Event('change',{bubbles:true}))};
        window.addEventListener('error',event=>fixture.errors.push(event.message));
        const originalRevoke=URL.revokeObjectURL.bind(URL);URL.revokeObjectURL=url=>{fixture.revoked++;originalRevoke(url)};
        window.orkworks={
          getBackendUrl:async()=>'http://fixture',
          getProviderModels:async id=>{
            if(id==='codex'){
              if(!fixture.finishInitialModels) await new Promise(resolve=>fixture.finishInitialModels=resolve);
              return {models:['codex-fast','codex-review'],modelOptions:[{id:'codex-fast',reasoningEfforts:[{id:'low',description:''},{id:'high',description:'Deep'}]}]};
            }
            if(id==='claude-code') return {models:['fable','best','opus','sonnet','haiku','opusplan','opus[1m]','sonnet[1m]',${JSON.stringify(longModelId)}]};
            if(id==='antigravity') return {
              models:['gemini-helium-high','gemini-pro-orchestrator-neon','gemini-pro-orchestrator'],
              modelOptions:[
                {id:'gemini-helium-high',displayName:'Gemini Helium (High)',reasoningEfforts:[],defaultReasoningEffort:null},
                {id:'gemini-pro-orchestrator-neon',displayName:'Orchestrator (Neon)',reasoningEfforts:[],defaultReasoningEffort:null},
                {id:'gemini-pro-orchestrator',displayName:'Orchestrator (Carbon)',reasoningEfforts:[],defaultReasoningEffort:null},
              ],
            };
            if(id==='other'){
              if(fixture.failModels) throw new Error('offline');
              return new Promise(resolve=>fixture.finishOther=resolve);
            }
            return {models:[]};
          },
          getHarnessIntegrationStatus:async id=>{
            if(fixture.holdClaude && id==='claude-code') await new Promise(resolve=>fixture.releaseClaude=resolve);
            if(fixture.sourceMissing && id==='codex') return {ok:true,status:{toolDetected:false}};
            if(id==='other'&&!fixture.finishDetection) return new Promise(resolve=>fixture.finishDetection=resolve);
            if(fixture.detectionFailure==='throw') throw new Error('detection transport failed');
            if(fixture.detectionFailure==='error') return {ok:false,error:'detection unavailable'};
            return {ok:true,status:{toolDetected:fixture.detectionFailure!=='missing'}};
          },
        };
        window.fetch=async(url)=>{
          if(String(url).includes('/session-image-context')){
            if(fixture.capabilityMode==='hold'){
              const payload=await new Promise(resolve=>{fixture.resolveCapability=resolve});
              return new Response(JSON.stringify(payload));
            }
            if(fixture.capabilityMode==='fail') throw new Error('capability offline');
            if(fixture.capabilityMode==='empty') return new Response(JSON.stringify({version:1,supportedHarnesses:[]}));
          }
          return new Response(JSON.stringify({version:1,supportedHarnesses:['codex']}));
        };
        fixture.file=name=>new File([Uint8Array.from(atob(fixture.png),char=>char.charCodeAt(0))],name,{type:'image/png'});
        fixture.drop=files=>{const data=new DataTransfer();files.forEach(file=>data.items.add(file));document.querySelector('.new-session-composer').dispatchEvent(new DragEvent('drop',{bubbles:true,cancelable:true,dataTransfer:data}))};
        fixture.paste=(file,text)=>{const data=new DataTransfer();data.items.add(file);if(text)data.setData('text/plain',text);const prompt=document.querySelector('#nsd-prompt');prompt.focus();const event=new ClipboardEvent('paste',{bubbles:true,cancelable:true,clipboardData:data});prompt.dispatchEvent(event);return event.defaultPrevented};
        fixture.picker=files=>{const data=new DataTransfer();files.forEach(file=>data.items.add(file));const input=document.querySelector('input[type=file]');input.files=data.files;input.dispatchEvent(new Event('change',{bubbles:true}))};
        fixture.delayedDrop=()=>{const file=fixture.file('late.png');const read=file.arrayBuffer.bind(file);file.arrayBuffer=()=>new Promise(resolve=>{fixture.finishRead=async()=>resolve(await read())});fixture.drop([file])};
        const providerRuntime={appliedRevision:1,providers:[
          {id:'claude-code',effectiveState:'capped',runtime:{resetHint:${JSON.stringify(resetHint)}}},
        ]};
        const continuation=${JSON.stringify(draft)};
        const session=${JSON.stringify(source)};
        function TransferFixture(){
          const [token,setToken]=useState("live");
          fixture.changeOwner=()=>setToken("closed-2");
          const closed=token!=="live";
          const source={root:"/linked",branch:"work",createdAt:"then",token:"live"};
          const row={...session,id:"source",created_at:"then",branch:"work",atUsageLimit:true,capacityCheckPending:false,
            lifecycle:closed?"dead":"alive",sessionState:closed?"closed":"active",sessionActionToken:token,worktreeBinding:{root:source.root}};
          return <WorktreeTransfer seed={continuation} source={source} sessions={[row]} workspace="/repo"
            harnesses={[{id:"claude-code"}]} runtime={{providers:[]}} stop={async()=>setToken("closed-1")}
            start={async options=>fixture.transferStarts.push(options)} cancel={()=>{}}/>;
        }
        fixture.transferStarts=[];
        function App(){
          const [runtime,setRuntime]=useState(null);
          fixture.resolveRuntime=capped=>setRuntime(capped?providerRuntime:{appliedRevision:1,providers:[]});
          const[visible,setVisible]=useState(true);const[generation,setGeneration]=useState(0);fixture.hide=()=>setVisible(false);fixture.show=()=>{setGeneration(n=>n+1);setVisible(true)};if(fixture.transfer)return <TransferFixture/>;return visible?<Composer key={generation} workspacePath={fixture.capTrial ? session.cwd : '/tmp/image-workspace'} harnesses={[{id:'codex',name:'Codex',launch:{command:'codex',args:[]}},{id:'claude-code',name:'Claude Code',command:'claude',args:[]},{id:'other',name:'Other',defaultModel:'unlisted-default',launch:{command:'other',args:[]}},{id:'antigravity',name:'Antigravity CLI',launch:{command:'agy',args:['--model','{model}']}},{id:'generic-shell',name:'Shell',launch:{command:'sh',args:[]}}]} providerRuntime={fixture.capTrial ? runtime : providerRuntime}
          continuationSeed={fixture.capTrial ? continuation : null} capacitySessions={fixture.capTrial ? [session] : []}
          onCancel={()=>setVisible(false)} onConfirm={async options=>{if(fixture.fail)throw new Error('fixture creation failed');fixture.submitted.push(options)}}/>:<p>Closed</p>}
        createRoot(root).render(<App/>);
      `},bundle:true,write:false,outdir:directory,format:'iife',platform:'browser',define:{'process.env.NODE_ENV':'"development"'}});
      // Exercise the shipped CSP: an attachment row alone does not prove its thumbnail loaded.
      const appHtml=readFileSync(new URL('../index.html',import.meta.url),'utf8');
      const cspMeta=appHtml.match(/<meta\s+http-equiv="Content-Security-Policy"[^>]*>/i)?.[0];
      assert.ok(cspMeta,'Application CSP must be present in the browser fixture');
      writeFileSync(join(directory,'fixture.css'),bundle.outputFiles.find(file=>file.path.endsWith('.css')).text);
      writeFileSync(join(directory,'fixture.js'),bundle.outputFiles.find(file=>file.path.endsWith('.js')).text);
      writeFileSync(join(directory,'index.html'),'<!DOCTYPE html><html><head>'+cspMeta+'<link rel="stylesheet" href="fixture.css"></head><body><div id="root"></div><script src="fixture.js"></script></body></html>');
      const env={...process.env,ORKWORKS_IMAGE_UI_DIR:directory};delete env.ELECTRON_RUN_AS_NODE;
      const electron=require('electron');const headless=process.platform==='linux'&&!env.DISPLAY;
      const args=[fileURLToPath(import.meta.url)];if(process.platform==='linux')args.unshift('--no-sandbox');if(headless)args.unshift('-a',electron);
      await runComposerSubprocess(headless ? 'xvfb-run' : electron, args, env, directory);
      const submissions = JSON.parse(readFileSync(join(directory, 'submissions.json'), 'utf8'));
      verifyDelivery(source, draft.handoverText + '\nReviewed ✓', submissions);
    } finally {rmSync(directory,{recursive:true,force:true});}
  });
}
