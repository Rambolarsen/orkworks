import test from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import * as React from "react";
const require = createRequire(import.meta.url);
const compiled = await build({entryPoints:[fileURLToPath(new URL("../src/components/PrivacyAuthoritySettings.tsx",import.meta.url))],bundle:true,write:false,platform:"node",format:"cjs",packages:"external"});
const revision = Array.from({length:16},(_,i)=>i===6?64:i===8?128:i);
const grantRevision = revision.map((v,i)=>i===0?77:v);
const otherRevision = revision.map((v,i)=>i===0?88:v);
const grant = {grantRevision,workspace:"/example",purpose:"peon",provider:"ollama",model:"model",endpoint:"http://127.0.0.1:11434",execution:"unknown",context:"peon_terminal",exclusions:[],disclosureVersion:1};
const otherGrant = {...grant, grantRevision:otherRevision, workspace:"/other", purpose:"taskmaster_manual",context:"workflow"};
const stored = {dispatchIntegration:"not-integrated",state:"stored",revision,locallyDenied:false,grants:[grant,otherGrant]};
const peonPreview = {
  state: "preview-only",
  dispatchIntegration: "not-integrated",
  workspace: "/preview-workspace",
  purpose: "peon",
  provider: "ollama",
  model: "qwen-synthetic",
  endpoint: "http://127.0.0.1:11434",
  execution: "unknown",
  automatic: true,
  context: "peon_terminal",
  disclosureVersion: 1,
  terminalMayContainPrivateContent: true,
  contextLimits: {
    outputPrefixMaxScalars: 4096,
    titleInstructionPrefixMaxScalars: 4096,
    titleRecentOutputSuffixMaxScalars: 4096,
    derivedPrReferenceMaxCount: 32,
    derivedPrReferenceMaxDigits: 20,
    derivedPrReferenceSource: {
      outputAndFinalScan: "full-available-terminal-output",
      title: "full-user-instruction",
    },
    titleIncludesContextualRefinementFlag: true,
  },
};
function nodes(tree) { if(Array.isArray(tree)) return tree.flatMap(nodes); return tree && typeof tree==="object" ? [tree,...nodes(tree.props?.children)] : []; }
function text(tree) { return Array.isArray(tree)?tree.map(text).join(""):tree&&typeof tree==="object"?text(tree.props?.children):typeof tree==="string"?tree:typeof tree==="number"?String(tree):""; }
async function fixture(t, view=stored, fail=false, pending=null, previewOpts={}) {
 const prev=globalThis.window; const calls=[]; const previewCalls=[]; const values=[]; let index=0; let effect; let cleanup; let nextView=view;
 let previewNext = "preview" in previewOpts ? previewOpts.preview : peonPreview;
 let previewErr = previewOpts.error ?? null;
 let previewPending = previewOpts.pending ?? null;
 globalThis.window={orkworks:{
  getPrivacyAuthority:async()=>structuredClone(nextView),
  mutatePrivacyAuthority:async request=>{calls.push(structuredClone(request));if(fail)throw Error("conflict");if(pending)await pending;return {...stored,grants:request.action==="revokeGrant"?stored.grants.filter(g=>JSON.stringify(g.grantRevision)!==JSON.stringify(request.grantRevision)):[]};},
  getPeonDisclosure:async()=>{previewCalls.push(1);if(previewPending)await previewPending;if(previewErr)throw previewErr;return structuredClone(previewNext);},
 }};
 t.after(()=>{cleanup?.();globalThis.window=prev;});
 const hooks={...React,useState(initial){const i=index++;if(!(i in values))values[i]=initial;return [values[i],v=>{values[i]=v;}];},useRef(initial){return hooks.useState({current:initial})[0];},useEffect(fn){if(!effect)effect=fn;}};
 const mod={exports:{}};new Function("require","module","exports",compiled.outputFiles[0].text)(id=>id==="react"?hooks:require(id),mod,mod.exports);
 const render=()=>{index=0;return mod.exports.default();};render();cleanup=effect();await new Promise(setImmediate);
 const click=async label=>{const btn=nodes(render()).find(x=>x.type==="button"&&text(x)===label);assert.ok(btn,label);assert.equal(!!btn.props.disabled,false);btn.props.onClick();await new Promise(setImmediate);};
 return {
  render,click,calls,previewCalls,
  setPreview:next=>{previewNext=next;previewErr=null;previewPending=null;},
  setPreviewError:err=>{previewErr=err;previewPending=null;},
  setPreviewPending:p=>{previewPending=p;},
  unmount:()=>cleanup?.(),
  reopen:async()=>{cleanup=effect();await new Promise(setImmediate);},
 };
}
test("stored grant management discloses scope and does not claim live enforcement",async t=>{const f=await fixture(t);assert.match(text(f.render()),/not yet enforced/i);assert.match(text(f.render()),/\/example/);assert.match(text(f.render()),/Unknown/);await f.click("Revoke stored grant");assert.deepEqual(f.calls,[{action:"revokeGrant",expectedRevision:revision,grantRevision}]);assert.doesNotMatch(text(f.render()),/\/example/);assert.match(text(f.render()),/\/other/);});
test("failed revocation requires fresh inspection and never reports success",async t=>{const f=await fixture(t,stored,true);await f.click("Revoke stored grant");assert.match(text(f.render()),/not confirmed/i);assert.equal(nodes(f.render()).some(n=>n.type==="button"&&text(n)==="Revoke stored grant"),false);await f.click("Refresh stored authorizations");assert.match(text(f.render()),/\/example/);});
test("recovery explicitly submits the observed token only",async t=>{const pendingId="c73c6d32-88fa-42cc-8f02-11b0cf80acba";const f=await fixture(t,{dispatchIntegration:"not-integrated",state:"recovery-required",pendingId});await f.click("Recover with no grants");assert.deepEqual(f.calls,[{action:"recoverPending",pendingId}]);});

test("global removal submit only the observed revision or token",async t=>{const f=await fixture(t);await f.click("Revoke all stored grants across workspaces");assert.deepEqual(f.calls,[{action:"revokeAll",expectedRevision:revision}]);});
test("corrupt recovery removes every stored grant only after explicit action",async t=>{const recoveryToken=Array.from({length:32},(_,i)=>i);const f=await fixture(t,{dispatchIntegration:"not-integrated",state:"corrupt",recoveryToken});assert.equal(f.calls.length,0);assert.match(text(f.render()),/all workspaces/);await f.click("Recover with no grants");assert.deepEqual(f.calls,[{action:"recoverCorrupt",recoveryToken}]);});

test("duplicate clicks and late completion after reopen do not overwrite the fresh inspection",async t=>{let finish;const pending=new Promise(resolve=>{finish=resolve;});const f=await fixture(t,stored,false,pending);const button=nodes(f.render()).find(n=>n.type==="button"&&text(n)==="Revoke stored grant");button.props.onClick();button.props.onClick();assert.equal(f.calls.length,1);f.unmount();await f.reopen();assert.match(text(f.render()),/\/example/);finish();await new Promise(setImmediate);assert.match(text(f.render()),/\/example/);assert.doesNotMatch(text(f.render()),/Stored authority updated/);});


test("peon disclosure preview renders sidecar-derived limits and unknown execution without grant controls",async t=>{
  const f=await fixture(t);
  const rendered=text(f.render());
  assert.match(rendered,/Current Peon disclosure preview/i);
  assert.match(rendered,/Preview only/i);
  assert.match(rendered,/\/preview-workspace/);
  assert.match(rendered,/qwen-synthetic/);
  assert.match(rendered,/http:\/\/127\.0\.0\.1:11434/);
  assert.match(rendered,/Unknown execution location/);
  assert.match(rendered,/4096 Unicode scalars/);
  assert.match(rendered,/32 distinct positive/);
  assert.match(rendered,/20 digits/);
  assert.match(rendered,/private content/i);
  assert.match(rendered,/does not promise secret detection/i);
  assert.match(rendered,/not integrated/i);
  const previewFieldset=nodes(f.render()).find(x=>x.type==="fieldset"&&x.props?.["aria-labelledby"]==="peon-disclosure-preview-heading");
  assert.ok(previewFieldset);
  const previewButtons=nodes(previewFieldset).filter(x=>x.type==="button").map(x=>text(x));
  assert.deepEqual(previewButtons,["Refresh Peon preview"]);
});

test("peon disclosure 503, 409, and transient failures remain isolated from stored grants and clear stale preview",async t=>{
  const unavailable=await fixture(t,stored,false,null,{error:Error("Peon disclosure request failed (503)")});
  assert.match(text(unavailable.render()),/No qualified Peon Ollama route preview/i);
  assert.match(text(unavailable.render()),/\/example/);
  await unavailable.click("Revoke stored grant");
  assert.equal(unavailable.calls.length,1);

  const conflict=await fixture(t,stored,false,null,{error:Error("Peon disclosure request failed (409)")});
  assert.match(text(conflict.render()),/route changed/i);
  conflict.setPreview({...peonPreview,model:"recovered-model"});
  await conflict.click("Refresh Peon preview");
  assert.match(text(conflict.render()),/recovered-model/);

  // Transient error clears the previously displayed preview without blaming Ollama route setup
  conflict.setPreviewError(Error("Sidecar changed; refresh stored provider authority"));
  await conflict.click("Refresh Peon preview");
  assert.doesNotMatch(text(conflict.render()),/recovered-model/);
  assert.match(text(conflict.render()),/currently unavailable/i);
});

test("late peon disclosure preview resolution or rejection after reopen is ignored and duplicate refresh clicks coalesce",async t=>{
  let resolveStale;
  const stalePending=new Promise(resolve=>{resolveStale=resolve;});
  const f=await fixture(t,stored,false,null,{preview:{...peonPreview,workspace:"/stale-ws",model:"stale-model"},pending:stalePending});
  assert.equal(f.previewCalls.length,1);
  const refreshBtn=nodes(f.render()).find(x=>x.type==="button"&&/Peon preview/i.test(text(x)));
  assert.ok(refreshBtn);
  refreshBtn.props.onClick();
  assert.equal(f.previewCalls.length,1);
  f.unmount();
  f.setPreview({...peonPreview,workspace:"/fresh-ws",model:"fresh-model"});
  await f.reopen();
  assert.match(text(f.render()),/fresh-model/);
  resolveStale();
  await new Promise(setImmediate);
  assert.match(text(f.render()),/fresh-model/);
  assert.doesNotMatch(text(f.render()),/stale-model/);

  let rejectStale;
  const staleReject=new Promise((_resolve,reject)=>{rejectStale=reject;});
  const f2=await fixture(t,stored,false,null,{pending:staleReject});
  f2.unmount();
  f2.setPreview({...peonPreview,model:"fresh-after-reject"});
  await f2.reopen();
  assert.match(text(f2.render()),/fresh-after-reject/);
  rejectStale(Error("Peon disclosure request failed (503)"));
  await new Promise(setImmediate);
  assert.match(text(f2.render()),/fresh-after-reject/);
  assert.doesNotMatch(text(f2.render()),/No qualified Peon Ollama route preview/i);
});
