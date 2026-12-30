import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";

export async function checkResearchReplay({ win, evaluate, wait, click }) {
  assert.ok(await evaluate('document.querySelector("[data-scenario] option[value=research]")'),
    "the isolated preview offers a one-child Codex research replay");
  await evaluate('(()=>{const s=document.querySelector("[data-scenario]");s.value="research";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
  await wait('document.querySelector("[data-replay]")');
  const paint = () => evaluate("new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))");
  const snapshot = () => evaluate('document.querySelector("[data-replay]").innerText');
  const task = () => evaluate('document.querySelector("[data-kind=task]").getAttribute("aria-label")');
  const details = () => evaluate('document.querySelector("[data-workflow-details]").innerText');
  const next = async () => {
    const index = await evaluate('document.querySelector("[data-checkpoint]").selectedIndex');
    await click("[data-next]");
    await wait(`document.querySelector("[data-checkpoint]").selectedIndex === ${index + 1}`);
  };
  const capture = async name => {
    if (process.env.ORKWORKS_WORKFLOW_CAPTURE) {
      await paint();
      writeFileSync(process.env.ORKWORKS_WORKFLOW_CAPTURE + "-" + name + ".png", (await win.webContents.capturePage()).toPNG());
    }
  };
  await win.setContentSize(1280, 940);
  await paint();
  assert.deepEqual(await evaluate('Array.from(document.querySelectorAll("[role=treeitem]"), row=>[row.dataset.kind,row.ariaLevel])'),
    [["run", "1"], ["stage", "2"], ["task", "3"]]);
  assert.equal(await evaluate('document.querySelector("[data-previous]").disabled'), true);
  assert.match(await task(), /Codex.*challenge\.txt.*Planned/);
  assert.match(await snapshot(), /Run v3.*Task v1.*0 of 1/s);
  assert.equal(await evaluate('document.querySelector("[data-terminal-command]")'), null);
  await next();
  assert.match(await snapshot(), /Run v4.*0 of 1/s);
  await next();
  assert.match(await task(), /Starting/);
  assert.match(await snapshot(), /Run v5.*1 of 1/s);
  assert.equal(await evaluate('document.querySelector("[data-terminal-command]")'), null);
  await next();
  assert.match(await task(), /Live session/);
  assert.equal(await evaluate('document.querySelector("[data-terminal-command]").disabled'), true);
  assert.match(await snapshot(), /Run v10.*Task v7/s);
  await next();
  assert.match(await snapshot(), /stale.*Run v10.*Task v7/is);
  await next();
  assert.match(await snapshot(), /Run v11.*Task v7/s);
  assert.match(await details(), /Report\s+Received.*Turn readiness\s+Waiting.*Coordination\s+Pending/s);
  await click("button[data-view=tree]");
  await next();
  assert.match(await details(), /Report\s+Received.*Turn readiness\s+Ready.*Coordination\s+Pending/s);
  await next();
  assert.match(await snapshot(), /Run v13.*Task v9.*1 of 1/s);
  assert.match(await task(), /Answer matched/);
  assert.match(await details(), /Coordination\s+Answer matched.*Quality\s+Unassessed/s);
  assert.match(await evaluate('document.querySelector("[data-kind=stage]").innerText'), /Research grant ended/);
  await next();
  assert.match(await snapshot(), /summary.*Run v14/is);
  await next();
  assert.match(await snapshot(), /research.only.*Run v15.*1 of 1/is);
  assert.match(await task(), /Live session.*Answer matched/);
  assert.equal(await evaluate('document.querySelector("button[data-view=tree]").getAttribute("aria-pressed")'), "true");
  assert.equal(await evaluate('document.querySelector("[aria-selected=true]").dataset.kind'), "task");
  await capture("research-finish");
  await next();
  assert.match(await snapshot(), /Run v16.*0 of 1/s);
  assert.match(await task(), /Remembered session.*Answer matched/);
  assert.equal(await evaluate('document.querySelector("[data-next]").disabled'), true);
  assert.doesNotMatch(await evaluate("document.body.innerText"), /Meets requirements|[a-f0-9]{32}/);
  await click("[data-previous]");
  await wait('document.querySelector("[data-replay]").innerText.includes("Run v15")');
  await evaluate('(()=>{const s=document.querySelector("[data-order]");s.value="readyFirst";s.dispatchEvent(new Event("change",{bubbles:true}))})()');
  await wait('document.querySelector("[data-replay]").innerText.includes("Run v3")');
  await evaluate('(()=>{const s=document.querySelector("[data-checkpoint]");s.selectedIndex=4;s.dispatchEvent(new Event("change",{bubbles:true}))})()');
  await wait('document.querySelector("[data-replay]").innerText.includes("Run v10")');
  assert.match(await snapshot(), /first run.*version matched.*Run v10.*Task v7/is);
  assert.match(await details(), /Report\s+Waiting.*Turn readiness\s+Waiting.*Coordination\s+Pending/s);
  await next();
  assert.match(await snapshot(), /Task v8/);
  assert.match(await details(), /Report\s+Waiting.*Turn readiness\s+Ready.*Coordination\s+Pending/s);
  await win.setContentSize(360, 930);
  await paint();
  assert.ok(await evaluate("document.documentElement.scrollWidth <= innerWidth + 1"));
  await capture("research-compact");
  await evaluate('document.documentElement.style.fontSize="200%"');
  await paint();
  assert.ok(await evaluate("document.documentElement.scrollWidth <= innerWidth + 1"), "research replay fits at 200% text zoom");
  // The page can fit while a native select clips its label or a word splits.
  assert.deepEqual(await evaluate(`(() => {
    const issues = [];
    const context = document.createElement("canvas").getContext("2d");
    for (const select of document.querySelectorAll("[data-scenario], [data-order], [data-checkpoint]")) {
      const style = getComputedStyle(select);
      context.font = style.fontSize + " " + style.fontFamily;
      const space = select.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) - 16;
      const options = select.hasAttribute("data-scenario") ? select.selectedOptions : select.options;
      for (const option of options) if (context.measureText(option.text).width > space + 1) issues.push(option.text);
    }
    for (const button of document.querySelectorAll(".research-steps button")) {
      const range = document.createRange();
      range.selectNodeContents(button);
      if (range.getClientRects().length > 1) issues.push(button.innerText);
    }
    return issues;
  })()`), [], "replay labels remain legible at 200% text zoom");
  await evaluate('document.documentElement.style.fontSize=""');
  await next();
  assert.match(await details(), /Report\s+Received.*Turn readiness\s+Ready.*Coordination\s+Pending/s);
  await next();
  assert.match(await details(), /Coordination\s+Answer matched.*Quality\s+Unassessed/s);
  await next();
  await next();
  assert.match(await snapshot(), /Run v15.*1 of 1/s);
  await next();
  assert.match(await snapshot(), /Run v16.*0 of 1/s);
  assert.match(await task(), /Remembered session.*Answer matched/);
  assert.equal(await evaluate('document.querySelector("[data-next]").disabled'), true);
}
