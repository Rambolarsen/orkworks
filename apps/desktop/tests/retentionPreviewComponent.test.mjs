import test from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import * as React from "react";
const require = createRequire(import.meta.url);
const compiled = await build({ stdin: { contents: 'export { default } from "./src/components/BrainRetentionPreview";', resolveDir: fileURLToPath(new URL("../", import.meta.url)) }, bundle: true, write: false, platform: "node", format: "cjs", packages: "external" });
function nodes(tree) {
  if (Array.isArray(tree)) return tree.flatMap(nodes);
  if (!tree || typeof tree !== "object") return [];
  return [tree, ...nodes(tree.props?.children)];
}
function text(tree) {
  if (Array.isArray(tree)) return tree.map(text).join(" ");
  if (tree && typeof tree === "object") return text(tree.props?.children);
  return tree == null || typeof tree === "boolean" ? "" : String(tree);
}
function fixture(t) {
  const previous = globalThis.window;
  const requests = []; const saves = [];
  globalThis.window = { orkworks: { previewBrainRetention: (workspace, days) => new Promise(resolve => requests.push({workspace, days, resolve})), saveRetention: (...args) => { saves.push(args); } } };
  t.after(() => { globalThis.window = previous; });
  // Model React's keyed component lifecycle: old closures keep their own
  // hook storage; cleanup runs before a different workspace mounts.
  const mount = workspace => ({workspace, values: [], cleanup: null, active: true});
  let mounted = mount("/repo"); let index = 0; let abandonedWrites = 0;
  const hooks = {...React,
    useState(initial) {
      const owner = mounted; const i = index++;
      if (!(i in owner.values)) owner.values[i] = initial;
      return [owner.values[i], next => {
        if (!owner.active) abandonedWrites++;
        owner.values[i] = typeof next === "function" ? next(owner.values[i]) : next;
      }];
    },
    useRef(initial) { return hooks.useState({current: initial})[0]; },
    useEffect(effect) { if (!mounted.cleanup) mounted.cleanup = effect(); },
  };
  const module={exports:{}};
  new Function("require","module","exports",compiled.outputFiles[0].text)(id=>id==="react"?hooks:require(id),module,module.exports);
  const render=()=>{index=0;return module.exports.default({workspacePath:mounted.workspace});};
  const select = workspace => { mounted.cleanup?.(); mounted.active = false; mounted = mount(workspace); };
  const input=()=>nodes(render()).find(n=>n.props?.id==="brain-retention-preview-days");
  const action=()=>nodes(render()).find(n=>n.type?.name==="Button" && text(n.props.children)==="Preview");
  const reply = (days,outcome="available")=>({ days,outcome,reason:outcome==="unavailable"?"capture_unavailable":null,counts:outcome==="available"?{eligible:0,protected:0,tooYoung:0}:null,rows:[],danglingReferences:outcome==="available"?0:null,recoverability:"unverified",diagnostics:"unavailable",legacyReports:"unavailable"});
  return {requests,saves,render,input,action,reply,select,abandonedWrites:()=>abandonedWrites};
}
test("preview is explicit, transient and distinguishes available vs unavailable",async t=>{
  const f=fixture(t);assert.equal(f.input().props.value,"30");assert.equal(f.requests.length,0);assert.equal(f.input().props.onBlur,undefined);
  f.input().props.onChange({target:{value:"40"}});assert.equal(f.saves.length,0);assert.equal(f.requests.length,0);
  const pending=f.action().props.onClick();assert.deepEqual(f.requests.map(r=>[r.workspace,r.days]),[["/repo",40]]);f.requests[0].resolve(f.reply(40));await pending;
  assert.match(text(f.render()),/0\s+eligible/);assert.match(text(f.render()),/unverified/i);
  const second=f.action().props.onClick();f.requests[1].resolve(f.reply(40,"unavailable"));await second;
  assert.doesNotMatch(text(f.render()),/0\s+eligible/);assert.match(text(f.render()),/unavailable/i);assert.equal(f.saves.length,0);
});
test("threshold changes invalidate an in-flight preview",async t=>{
  const f=fixture(t);const first=f.action().props.onClick();f.input().props.onChange({target:{value:"0"}});f.requests[0].resolve(f.reply(30));await first;
  assert.doesNotMatch(text(f.render()),/0\s+eligible/);const next=f.action().props.onClick();f.requests[1].resolve(f.reply(0,"off"));await next;assert.match(text(f.render()),/Preview threshold is off/);assert.equal(f.saves.length,0);
});

test("a keyed workspace switch abandons a pending result without updating the old mount", async t => {
  const f = fixture(t);
  const pending = f.action().props.onClick();
  f.select("/different");
  assert.equal(f.input().props.value, "30");
  f.requests[0].resolve(f.reply(30));
  await pending;
  assert.equal(f.abandonedWrites(), 0);
  assert.doesNotMatch(text(f.render()), /0\s+eligible/);
  const next = f.action().props.onClick();
  assert.equal(f.requests[1].workspace, "/different");
  f.requests[1].resolve(f.reply(30));
  await next;
  assert.match(text(f.render()), /0\s+eligible/);
});
