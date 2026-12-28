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
const stored = {dispatchIntegration:"active",state:"stored",revision,locallyDenied:false,grants:[grant,otherGrant]};
const peonPreview = {
  state: "preview-only",
  dispatchIntegration: "active",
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
const reviewToken = Array.from({length:32},(_,i)=>((i*11+5)&0xff));
const peonReview = {
  ...peonPreview,
  state: "review-ready",
  workspace: "/review-workspace",
  model: "qwen-reviewed",
  expectedRevision: revision,
  reviewToken,
};
const approvedGrant = {
  grantRevision: revision.map((v,i)=>i===0?99:v),
  workspace: "/review-workspace",
  purpose: "peon",
  provider: "ollama",
  model: "qwen-reviewed",
  endpoint: "http://127.0.0.1:11434",
  execution: "unknown",
  context: "peon_terminal",
  exclusions: [],
  disclosureVersion: 1,
};
const taskmasterManualLimits = {
  maxWorkflowObservations: 128,
  maxProposedRecommendations: 16,
  includesRollupSnapshots: true,
  maxRollupInputBytes: 131072,
  repositoryFilesEnabled: true,
  maxFiles: 32,
  maxSingleFileBytes: 65536,
  maxRangeBytes: 8192,
  maxRanges: 32,
  maxTotalBytes: 65536,
  maxDepth: 5,
  maxPaths: 2000,
  maxCatalogPaths: 512,
  maxCatalogBytes: 16384,
};
const taskmasterBackgroundLimits = {
  maxWorkflowObservations: 16,
  maxProposedRecommendations: 16,
  includesRollupSnapshots: true,
  maxRollupInputBytes: 131072,
  repositoryFilesEnabled: true,
  maxFiles: 32,
  maxSingleFileBytes: 8192,
  maxRangeBytes: 8192,
  maxRanges: 32,
  maxTotalBytes: 65536,
  maxDepth: 5,
  maxPaths: 2000,
  maxCatalogPaths: 0,
  maxCatalogBytes: 0,
};
const taskmasterPreview = {
  state: "preview-only",
  dispatchIntegration: "active",
  workspace: "/tm-preview-workspace",
  manual: {
    purpose: "taskmaster_manual",
    automatic: false,
    provider: "ollama",
    model: "qwen-tm",
    endpoint: "http://127.0.0.1:11435",
    execution: "unknown",
    context: "source_code",
    exclusions: ["private.md"],
    disclosureVersion: 1,
    includesSignedReferenceKnowledge: true,
    existingWorkflowApprovalGatesRetained: true,
    contextLimits: taskmasterManualLimits,
  },
  background: {
    purpose: "taskmaster_background",
    automatic: true,
    provider: "ollama",
    model: "qwen-tm",
    endpoint: "http://127.0.0.1:11435",
    execution: "unknown",
    context: "workflow",
    exclusions: ["private.md"],
    disclosureVersion: 1,
    includesSignedReferenceKnowledge: true,
    existingWorkflowApprovalGatesRetained: true,
    contextLimits: taskmasterBackgroundLimits,
  },
};
const tmToken = Array.from({length:32},(_,i)=>((i*7+13)&0xff));
const taskmasterManualReview = {
  state: "review-ready",
  dispatchIntegration: "active",
  workspace: "/tm-review-workspace",
  ...taskmasterPreview.manual,
  model: "qwen-tm-reviewed",
  expectedRevision: revision,
  reviewToken: tmToken,
};
const taskmasterBackgroundReview = {
  state: "review-ready",
  dispatchIntegration: "active",
  workspace: "/tm-review-workspace",
  ...taskmasterPreview.background,
  model: "qwen-tm-bg-reviewed",
  expectedRevision: revision,
  reviewToken: tmToken,
};
const approvedTaskmasterManualGrant = {
  grantRevision: revision.map((v,i)=>i===0?101:v),
  workspace: "/tm-review-workspace",
  purpose: "taskmaster_manual",
  provider: "ollama",
  model: "qwen-tm-reviewed",
  endpoint: "http://127.0.0.1:11435",
  execution: "unknown",
  context: "source_code",
  exclusions: ["private.md"],
  disclosureVersion: 1,
};
const approvedTaskmasterBackgroundGrant = {
  grantRevision: revision.map((v,i)=>i===0?102:v),
  workspace: "/tm-review-workspace",
  purpose: "taskmaster_background",
  provider: "ollama",
  model: "qwen-tm-bg-reviewed",
  endpoint: "http://127.0.0.1:11435",
  execution: "unknown",
  context: "workflow",
  exclusions: ["private.md"],
  disclosureVersion: 1,
};
function nodes(tree) { if(Array.isArray(tree)) return tree.flatMap(nodes); return tree && typeof tree==="object" ? [tree,...nodes(tree.props?.children)] : []; }
function text(tree) { return Array.isArray(tree)?tree.map(text).join(""):tree&&typeof tree==="object"?text(tree.props?.children):typeof tree==="string"?tree:typeof tree==="number"?String(tree):""; }
async function fixture(t, view=stored, fail=false, pending=null, previewOpts={}, reviewOpts={}, tmPreviewOpts={}, tmReviewOpts={}) {
 const prev=globalThis.window; const calls=[]; const previewCalls=[]; const reviewCalls=[]; const tmPreviewCalls=[]; const tmReviewCalls=[]; const values=[]; let index=0; let effect; let cleanup; let nextView=view;
 let previewNext = "preview" in previewOpts ? previewOpts.preview : peonPreview;
 let previewErr = previewOpts.error ?? null;
 let previewPending = previewOpts.pending ?? null;
 let reviewNext = "review" in reviewOpts ? reviewOpts.review : peonReview;
 let reviewErr = reviewOpts.error ?? null;
 let reviewPending = reviewOpts.pending ?? null;
 let tmPreviewNext = "preview" in tmPreviewOpts ? tmPreviewOpts.preview : taskmasterPreview;
 let tmPreviewErr = tmPreviewOpts.error ?? null;
 let tmPreviewPending = tmPreviewOpts.pending ?? null;
 let tmReviewNext = "review" in tmReviewOpts ? tmReviewOpts.review : null;
 let tmReviewErr = tmReviewOpts.error ?? null;
 let tmReviewPending = tmReviewOpts.pending ?? null;
 let mutateFail = fail;
 globalThis.window={orkworks:{
  getPrivacyAuthority:async()=>{if (view instanceof Error) throw view; return structuredClone(nextView);},
  mutatePrivacyAuthority:async request=>{calls.push(structuredClone(request));if(mutateFail)throw Error("conflict");if(pending)await pending;if(request.action==="approvePeon")return {...stored,revision:revision.map((v,i)=>i===0?55:v),grants:[...stored.grants,approvedGrant]};if(request.action==="approveTaskmasterManual")return {...stored,revision:revision.map((v,i)=>i===0?56:v),grants:[...stored.grants,approvedTaskmasterManualGrant]};if(request.action==="approveTaskmasterBackground")return {...stored,revision:revision.map((v,i)=>i===0?57:v),grants:[...stored.grants,approvedTaskmasterBackgroundGrant]};return {...stored,grants:request.action==="revokeGrant"?stored.grants.filter(g=>JSON.stringify(g.grantRevision)!==JSON.stringify(request.grantRevision)):[]};},
  getPeonDisclosure:async()=>{previewCalls.push(1);if(previewPending)await previewPending;if(previewErr)throw previewErr;return structuredClone(previewNext);},
  preparePeonDisclosureReview:async updates=>{reviewCalls.push(updates === "claude-code" ? "claude-code" : 1);if(reviewPending)await reviewPending;if(reviewErr)throw reviewErr;return structuredClone(reviewNext);},
  getTaskmasterDisclosure:async()=>{tmPreviewCalls.push(1);if(tmPreviewPending)await tmPreviewPending;if(tmPreviewErr)throw tmPreviewErr;return structuredClone(tmPreviewNext);},
  prepareTaskmasterDisclosureReview:async purpose=>{tmReviewCalls.push(purpose);if(tmReviewPending)await tmReviewPending;if(tmReviewErr)throw tmReviewErr;return structuredClone(tmReviewNext ?? (purpose==="taskmaster_background"?taskmasterBackgroundReview:taskmasterManualReview));},
 }};
 t.after(()=>{cleanup?.();globalThis.window=prev;});
 const hooks={...React,useState(initial){const i=index++;if(!(i in values))values[i]=initial;return [values[i],v=>{values[i]=v;}];},useRef(initial){return hooks.useState({current:initial})[0];},useEffect(fn){if(!effect)effect=fn;}};
 const mod={exports:{}};new Function("require","module","exports",compiled.outputFiles[0].text)(id=>id==="react"?hooks:require(id),mod,mod.exports);
 const render=()=>{index=0;return mod.exports.default({taskmasterHistory:tmPreviewOpts.history,sessions:previewOpts.sessions,appliedPeon:previewOpts.appliedPeon,peonRestoring:previewOpts.peonRestoring,settingsRecoveryRequired: reviewOpts.settingsRecoveryRequired ?? false});};render();cleanup=effect();await new Promise(setImmediate);
 const click=async label=>{const btn=nodes(render()).find(x=>x.type==="button"&&text(x)===label);assert.ok(btn,label);assert.equal(!!btn.props.disabled,false);btn.props.onClick();await new Promise(setImmediate);};
 return {
  render,click,calls,previewCalls,reviewCalls,tmPreviewCalls,tmReviewCalls,
  setPreview:next=>{previewNext=next;previewErr=null;previewPending=null;},
  setPreviewError:err=>{previewErr=err;previewPending=null;},
  setPreviewPending:p=>{previewPending=p;},
  setReview:next=>{reviewNext=next;reviewErr=null;reviewPending=null;},
  setReviewError:err=>{reviewErr=err;reviewPending=null;},
  setReviewPending:p=>{reviewPending=p;},
  setTmPreview:next=>{tmPreviewNext=next;tmPreviewErr=null;tmPreviewPending=null;},
  setTmPreviewError:err=>{tmPreviewErr=err;tmPreviewPending=null;},
  setTmPreviewPending:p=>{tmPreviewPending=p;},
  setTmReview:next=>{tmReviewNext=next;tmReviewErr=null;tmReviewPending=null;},
  setTmReviewError:err=>{tmReviewErr=err;tmReviewPending=null;},
  setTmReviewPending:p=>{tmReviewPending=p;},
  setMutateFail:v=>{mutateFail=v;},
  unmount:()=>cleanup?.(),
  reopen:async()=>{cleanup=effect();await new Promise(setImmediate);},
 };
}
test("stored grant management discloses scope and active live enforcement",async t=>{const f=await fixture(t);assert.match(text(f.render()),/Live model dispatch requires a matching authorization/i);assert.match(text(f.render()),/cannot recall data already sent/i);assert.match(text(f.render()),/\/example/);assert.match(text(f.render()),/Unknown/);await f.click("Revoke stored grant");assert.deepEqual(f.calls,[{action:"revokeGrant",expectedRevision:revision,grantRevision}]);assert.doesNotMatch(text(f.render()),/\/example/);assert.match(text(f.render()),/\/other/);});
test("failed revocation requires fresh inspection and never reports success",async t=>{const f=await fixture(t,stored,true);await f.click("Revoke stored grant");assert.match(text(f.render()),/not confirmed/i);assert.equal(nodes(f.render()).some(n=>n.type==="button"&&text(n)==="Revoke stored grant"),false);await f.click("Refresh stored authorizations");assert.match(text(f.render()),/\/example/);});
test("recovery explicitly submits the observed token only",async t=>{const pendingId="c73c6d32-88fa-42cc-8f02-11b0cf80acba";const f=await fixture(t,{dispatchIntegration:"active",state:"recovery-required",pendingId});await f.click("Recover with no grants");assert.deepEqual(f.calls,[{action:"recoverPending",pendingId}]);});

test("global removal submit only the observed revision or token",async t=>{const f=await fixture(t);await f.click("Revoke all stored grants across workspaces");assert.deepEqual(f.calls,[{action:"revokeAll",expectedRevision:revision}]);});
test("corrupt recovery removes every stored grant only after explicit action",async t=>{const recoveryToken=Array.from({length:32},(_,i)=>i);const f=await fixture(t,{dispatchIntegration:"active",state:"corrupt",recoveryToken});assert.equal(f.calls.length,0);assert.match(text(f.render()),/all workspaces/);await f.click("Recover with no grants");assert.deepEqual(f.calls,[{action:"recoverCorrupt",recoveryToken}]);});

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
  assert.match(rendered,/does not store an authorization/i);
  const previewFieldset=nodes(f.render()).find(x=>x.type==="fieldset"&&x.props?.["aria-labelledby"]==="peon-disclosure-preview-heading");
  assert.ok(previewFieldset);
  const previewButtons=nodes(previewFieldset).filter(x=>x.type==="button").map(x=>text(x));
  assert.deepEqual(previewButtons,["Refresh Peon preview"]);
});

test("peon disclosure preview and review render CLI provider custody cleanly when endpoint is null",async t=>{
  const cliPreview={...peonPreview,provider:"codex",model:"gpt-5.4",endpoint:null};
  const cliReview={...peonReview,provider:"codex",model:"gpt-5.4",endpoint:null};
  const f=await fixture(t,stored,false,null,{preview:cliPreview},{review:cliReview});
  const rendered=text(f.render());
  assert.match(rendered,/codex \/ gpt-5\.4/);
  assert.match(rendered,/Managed by CLI tool/i);
  assert.match(rendered,/Unknown execution location/);
  await f.click("Review Peon disclosure for approval");
  const reviewFieldset=nodes(f.render()).find(x=>x.type==="fieldset"&&x.props?.["aria-labelledby"]==="peon-consent-review-heading");
  assert.ok(reviewFieldset);
  const reviewText=text(reviewFieldset);
  assert.match(reviewText,/codex \/ gpt-5\.4/);
  assert.match(reviewText,/Managed by CLI tool/i);
});

test("peon disclosure 503, 409, and transient failures remain isolated from stored grants and clear stale preview",async t=>{
  const unavailable=await fixture(t,stored,false,null,{error:Error("Peon disclosure request failed (503)")});
  assert.match(text(unavailable.render()),/No qualified Peon route preview/i);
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
  assert.doesNotMatch(text(f2.render()),/No qualified Peon route preview/i);
});

test("explicit two-step Peon approval reviews sidecar disclosure, cancels cleanly, and submits only expectedRevision and reviewToken",async t=>{
  const f=await fixture(t);
  assert.equal(f.reviewCalls.length,0);
  assert.equal(nodes(f.render()).some(n=>n.type==="button"&&text(n)==="Confirm Peon approval"),false);

  await f.click("Review Peon disclosure for approval");
  assert.equal(f.reviewCalls.length,1);
  assert.equal(f.calls.length,0);
  const reviewFieldset=nodes(f.render()).find(x=>x.type==="fieldset"&&x.props?.["aria-labelledby"]==="peon-consent-review-heading");
  assert.ok(reviewFieldset);
  const reviewText=text(reviewFieldset);
  assert.match(reviewText,/\/review-workspace/);
  assert.match(reviewText,/qwen-reviewed/);
  assert.match(reviewText,/http:\/\/127\.0\.0\.1:11434/);
  assert.match(reviewText,/Unknown execution location/);
  assert.match(reviewText,/does not promise secret detection/i);
  assert.match(reviewText,/authorizes Peon automatic observation for this workspace only/i);
  const fullRendered=text(f.render());
  for (const sep of [",","-",""]) assert.doesNotMatch(fullRendered,new RegExp(reviewToken.join(sep)));
  for (const node of nodes(f.render())) {
    for (const [key,val] of Object.entries(node.props ?? {})) {
      if (key==="children" || typeof val==="function") continue;
      assert.doesNotMatch(String(val),new RegExp(reviewToken.join(",")));
    }
  }

  // Cancel discards review without any sidecar mutation.
  await f.click("Cancel review");
  assert.equal(f.calls.length,0);
  assert.equal(nodes(f.render()).some(n=>n.type==="button"&&text(n)==="Confirm Peon approval"),false);

  // Confirm submits exact single-use challenge and clears active review state.
  await f.click("Review Peon disclosure for approval");
  await f.click("Confirm Peon approval");
  assert.deepEqual(f.calls,[{action:"approvePeon",expectedRevision:revision,reviewToken}]);
  assert.equal(nodes(f.render()).some(n=>n.type==="button"&&text(n)==="Confirm Peon approval"),false);
  const after=text(f.render());
  assert.match(after,/Peon authorization stored/i);
  assert.match(after,/authorized for this workspace/i);
  assert.match(after,/qwen-reviewed/);

  // Fresh empty store (revision: null) submits expectedRevision: null cleanly.
  const emptyView={dispatchIntegration:"active",state:"stored",revision:null,locallyDenied:false,grants:[]};
  const emptyFixture=await fixture(t,emptyView,false,null,{},{review:{...peonReview,expectedRevision:null}});
  await emptyFixture.click("Review Peon disclosure for approval");
  await emptyFixture.click("Confirm Peon approval");
  assert.deepEqual(emptyFixture.calls,[{action:"approvePeon",expectedRevision:null,reviewToken}]);
});

test("peon approval failures, authority refresh/mutation, and recovery/denial states fail closed and clear stale reviews",async t=>{
  // 409, 503, and transient prepare errors remain honest and isolated.
  const f=await fixture(t,stored,false,null,{},{error:Error("Peon disclosure review request failed (409)")});
  await f.click("Review Peon disclosure for approval");
  assert.match(text(f.render()),/changed|recovery/i);
  f.setReviewError(Error("Peon disclosure review request failed (503)"));
  await f.click("Review Peon disclosure for approval");
  assert.match(text(f.render()),/unavailable for the current workspace/i);
  f.setReviewError(Error("Sidecar changed"));
  await f.click("Review Peon disclosure for approval");
  assert.match(text(f.render()),/currently unavailable/i);

  // Failed approvePeon clears single-use review so stale token cannot be re-submitted.
  f.setReview(peonReview);
  await f.click("Review Peon disclosure for approval");
  assert.equal(nodes(f.render()).some(n=>n.type==="button"&&text(n)==="Confirm Peon approval"),true);
  f.setMutateFail(true);
  await f.click("Confirm Peon approval");
  assert.equal(nodes(f.render()).some(n=>n.type==="button"&&text(n)==="Confirm Peon approval"),false);
  assert.match(text(f.render()),/not confirmed/i);

  // Refreshing authority or preview clears any open review.
  f.setMutateFail(false);
  await f.click("Refresh stored authorizations");
  await f.click("Review Peon disclosure for approval");
  assert.equal(nodes(f.render()).some(n=>n.type==="button"&&text(n)==="Confirm Peon approval"),true);
  await f.click("Refresh Peon preview");
  assert.equal(nodes(f.render()).some(n=>n.type==="button"&&text(n)==="Confirm Peon approval"),false);

  // Disabled when locallyDenied, recovery-required, or corrupt.
  for (const blockedView of [
    {...stored, locallyDenied:true},
    {dispatchIntegration:"active", state:"recovery-required", pendingId:"c73c6d32-88fa-42cc-8f02-11b0cf80acba"},
    {dispatchIntegration:"active", state:"corrupt", recoveryToken:Array.from({length:32},(_,i)=>i)},
  ]) {
    const bf=await fixture(t,blockedView);
    const btn=nodes(bf.render()).find(n=>n.type==="button"&&text(n)==="Review Peon disclosure for approval");
    assert.ok(btn);
    assert.equal(btn.props.disabled,true);
  }
});

test("peon review coalesces duplicate clicks and ignores late resolution or rejection after unmount, reopen, or preview refresh",async t=>{
  // Unmount-only (without reopen) directly pins useEffect cleanup invalidation on late resolve.
  let resolveAfterUnmount;
  const pendingResolve=new Promise(resolve=>{resolveAfterUnmount=resolve;});
  const f=await fixture(t,stored,false,null,{},{pending:pendingResolve,review:{...peonReview,model:"late-unmount-model"}});
  const startBtn=nodes(f.render()).find(n=>n.type==="button"&&text(n)==="Review Peon disclosure for approval");
  assert.ok(startBtn);
  startBtn.props.onClick();
  startBtn.props.onClick();
  assert.equal(f.reviewCalls.length,1);
  f.unmount();
  resolveAfterUnmount();
  await new Promise(setImmediate);
  assert.doesNotMatch(text(f.render()),/late-unmount-model/);
  assert.equal(nodes(f.render()).some(n=>n.type==="button"&&text(n)==="Confirm Peon approval"),false);

  // Unmount-only directly pins useEffect cleanup invalidation on late reject.
  let rejectAfterUnmount;
  const pendingReject=new Promise((_resolve,reject)=>{rejectAfterUnmount=reject;});
  const f2=await fixture(t,stored,false,null,{},{pending:pendingReject});
  const startBtn2=nodes(f2.render()).find(n=>n.type==="button"&&text(n)==="Review Peon disclosure for approval");
  startBtn2.props.onClick();
  f2.unmount();
  rejectAfterUnmount(Error("Peon disclosure review request failed (503)"));
  await new Promise(setImmediate);
  assert.doesNotMatch(text(f2.render()),/unavailable for the current workspace/i);

  // In-flight invalidation via Refresh Peon preview (without unmount) ignores stale review settlement.
  let resolveAfterRefresh;
  const pendingRefresh=new Promise(resolve=>{resolveAfterRefresh=resolve;});
  const f3=await fixture(t,stored,false,null,{},{pending:pendingRefresh,review:{...peonReview,model:"stale-before-preview-refresh"}});
  const startBtn3=nodes(f3.render()).find(n=>n.type==="button"&&text(n)==="Review Peon disclosure for approval");
  startBtn3.props.onClick();
  await f3.click("Refresh Peon preview");
  resolveAfterRefresh();
  await new Promise(setImmediate);
  assert.doesNotMatch(text(f3.render()),/stale-before-preview-refresh/);
  assert.equal(nodes(f3.render()).some(n=>n.type==="button"&&text(n)==="Confirm Peon approval"),false);

  // Late settlement after unmount + reopen is also ignored.
  let resolveAfterReopen;
  const pendingReopen=new Promise(resolve=>{resolveAfterReopen=resolve;});
  const f4=await fixture(t,stored,false,null,{},{pending:pendingReopen,review:{...peonReview,model:"late-reopen-model"}});
  const startBtn4=nodes(f4.render()).find(n=>n.type==="button"&&text(n)==="Review Peon disclosure for approval");
  startBtn4.props.onClick();
  f4.unmount();
  await f4.reopen();
  resolveAfterReopen();
  await new Promise(setImmediate);
  assert.doesNotMatch(text(f4.render()),/late-reopen-model/);
  assert.equal(nodes(f4.render()).some(n=>n.type==="button"&&text(n)==="Confirm Peon approval"),false);
});

test("pending desktop settings recovery disables Peon review while stored grant removal remains available", async t => {
  const f = await fixture(t, stored, false, null, {}, {settingsRecoveryRequired:true});
  const reviewButton = nodes(f.render()).find(n => n.type === "button" && text(n) === "Review Peon disclosure for approval");
  assert.equal(reviewButton.props.disabled, true);
  assert.equal(f.reviewCalls.length, 0);
  await f.click("Revoke stored grant");
  assert.equal(f.calls[0].action, "revokeGrant");
});

test("taskmaster disclosure preview renders independent manual and background bounds without grant controls", async t => {
  const f = await fixture(t);
  const rendered = text(f.render());
  assert.match(rendered, /Current Taskmaster disclosure preview/i);
  assert.match(rendered, /\/tm-preview-workspace/);
  assert.match(rendered, /qwen-tm/);
  assert.match(rendered, /http:\/\/127\.0\.0\.1:11435/);
  assert.match(rendered, /128/);
  assert.match(rendered, /65536/);
  assert.match(rendered, /512/);
  assert.match(rendered, /8192/);
  assert.match(rendered, /private\.md/);
  const tmFieldset = nodes(f.render()).find(x => x.type === "fieldset" && x.props?.["aria-labelledby"] === "taskmaster-disclosure-preview-heading");
  assert.ok(tmFieldset);
  const tmButtons = nodes(tmFieldset).filter(x => x.type === "button").map(text);
  assert.deepEqual(tmButtons, ["Refresh Taskmaster preview"]);

  // Background disabled omits background details cleanly while keeping manual.
  f.setTmPreview({ ...taskmasterPreview, background: null });
  await f.click("Refresh Taskmaster preview");
  const afterDisable = text(nodes(f.render()).find(x => x.type === "fieldset" && x.props?.["aria-labelledby"] === "taskmaster-disclosure-preview-heading"));
  assert.match(afterDisable, /disabled/i);
  assert.match(afterDisable, /Taskmaster explicit analysis/i);
});

test("taskmaster disclosure preview surfaces 409 and 503 errors without leaking raw text", async t => {
  const f = await fixture(t, stored, false, null, {}, {}, { error: Error("Taskmaster disclosure request failed (503) secret-leak") });
  const rendered503 = text(f.render());
  assert.match(rendered503, /No qualified Taskmaster route preview/i);
  assert.doesNotMatch(rendered503, /secret-leak/);

  f.setTmPreviewError(Error("Taskmaster disclosure request failed (409) internal-body"));
  await f.click("Refresh Taskmaster preview");
  const rendered409 = text(f.render());
  assert.match(rendered409, /Taskmaster route changed/i);
  assert.doesNotMatch(rendered409, /internal-body/);
});

test("taskmaster two-step consent review approves manual and background independently and clears failed token", async t => {
  const f = await fixture(t);
  await f.click("Review Taskmaster explicit analysis");
  assert.deepEqual(f.tmReviewCalls, ["taskmaster_manual"]);
  const manualReviewText = text(f.render());
  assert.match(manualReviewText, /qwen-tm-reviewed/);
  assert.match(manualReviewText, /\/tm-review-workspace/);
  await f.click("Confirm Taskmaster explicit analysis approval");
  assert.deepEqual(f.calls, [{ action: "approveTaskmasterManual", expectedRevision: revision, reviewToken: tmToken }]);
  const afterManual = text(f.render());
  assert.match(afterManual, /Taskmaster explicit analysis authorization stored/i);
  assert.match(afterManual, /for this workspace/i);
  assert.equal(nodes(f.render()).some(n => n.type === "button" && text(n) === "Confirm Taskmaster explicit analysis approval"), false);

  await f.click("Review Taskmaster automatic analysis");
  assert.deepEqual(f.tmReviewCalls, ["taskmaster_manual", "taskmaster_background"]);
  assert.match(text(f.render()), /qwen-tm-bg-reviewed/);
  await f.click("Confirm Taskmaster automatic analysis approval");
  assert.deepEqual(f.calls[1], { action: "approveTaskmasterBackground", expectedRevision: revision, reviewToken: tmToken });
  assert.match(text(f.render()), /Taskmaster automatic analysis authorization stored/i);

  // Failed approval clears single-use review so stale token cannot be re-submitted.
  f.setMutateFail(true);
  await f.click("Review Taskmaster explicit analysis");
  await f.click("Confirm Taskmaster explicit analysis approval");
  assert.match(text(f.render()), /Taskmaster authorization was not confirmed/i);
  assert.equal(nodes(f.render()).some(n => n.type === "button" && text(n) === "Confirm Taskmaster explicit analysis approval"), false);
});

test("pending Peon settings recovery does not disable Taskmaster review while locallyDenied disables it", async t => {
  const f = await fixture(t, stored, false, null, {}, { settingsRecoveryRequired: true });
  const manualBtn = nodes(f.render()).find(n => n.type === "button" && text(n) === "Review Taskmaster explicit analysis");
  const bgBtn = nodes(f.render()).find(n => n.type === "button" && text(n) === "Review Taskmaster automatic analysis");
  assert.ok(manualBtn && bgBtn);
  assert.equal(!!manualBtn.props.disabled, false);
  assert.equal(!!bgBtn.props.disabled, false);

  const denied = await fixture(t, { ...stored, locallyDenied: true });
  const deniedManual = nodes(denied.render()).find(n => n.type === "button" && text(n) === "Review Taskmaster explicit analysis");
  const deniedBg = nodes(denied.render()).find(n => n.type === "button" && text(n) === "Review Taskmaster automatic analysis");
  assert.equal(deniedManual.props.disabled, true);
  assert.equal(deniedBg.props.disabled, true);
});

test("taskmaster preview and review coalesce duplicate clicks, clear on refresh/cancel, and ignore late settlement after reopen", async t => {
  const f = await fixture(t);

  // Start review, then cancel cleanly.
  await f.click("Review Taskmaster explicit analysis");
  assert.equal(nodes(f.render()).some(n => n.type === "button" && text(n) === "Confirm Taskmaster explicit analysis approval"), true);
  await f.click("Cancel Taskmaster review");
  assert.equal(nodes(f.render()).some(n => n.type === "button" && text(n) === "Confirm Taskmaster explicit analysis approval"), false);

  // Active review clears when Taskmaster preview refreshes.
  await f.click("Review Taskmaster explicit analysis");
  assert.equal(nodes(f.render()).some(n => n.type === "button" && text(n) === "Confirm Taskmaster explicit analysis approval"), true);
  await f.click("Refresh Taskmaster preview");
  assert.equal(nodes(f.render()).some(n => n.type === "button" && text(n) === "Confirm Taskmaster explicit analysis approval"), false);

  // Duplicate clicks on review coalesce and late resolution after unmount/reopen is ignored.
  let finishReview;
  f.setTmReviewPending(new Promise(resolve => { finishReview = resolve; }));
  const reviewBtn = nodes(f.render()).find(n => n.type === "button" && text(n) === "Review Taskmaster explicit analysis");
  const beforeCalls = f.tmReviewCalls.length;
  reviewBtn.props.onClick();
  reviewBtn.props.onClick();
  assert.equal(f.tmReviewCalls.length, beforeCalls + 1);
  f.unmount();
  f.setTmReviewPending(null);
  await f.reopen();
  finishReview();
  await new Promise(setImmediate);
  assert.equal(nodes(f.render()).some(n => n.type === "button" && text(n) === "Confirm Taskmaster explicit analysis approval"), false);

  // Duplicate clicks on preview refresh coalesce and late preview after reopen is ignored.
  let finishPreview;
  f.setTmPreview({ ...taskmasterPreview, workspace: "/stale-tm-workspace" });
  f.setTmPreviewPending(new Promise(resolve => { finishPreview = resolve; }));
  const refreshBtn = nodes(f.render()).find(n => n.type === "button" && text(n) === "Refresh Taskmaster preview");
  const beforePreviewCalls = f.tmPreviewCalls.length;
  refreshBtn.props.onClick();
  refreshBtn.props.onClick();
  assert.equal(f.tmPreviewCalls.length, beforePreviewCalls + 1);
  f.unmount();
  f.setTmPreview({ ...taskmasterPreview, workspace: "/fresh-tm-workspace" });
  await f.reopen();
  finishPreview();
  await new Promise(setImmediate);
  assert.match(text(f.render()), /\/fresh-tm-workspace/);
  assert.doesNotMatch(text(f.render()), /\/stale-tm-workspace/);
});

test("taskmaster CLI disclosure preview and review render direct read-only inspection and null endpoint truthfully", async t => {
  const cliManual = {
    purpose: "taskmaster_manual",
    automatic: false,
    provider: "codex",
    model: "gpt-5.4",
    endpoint: null,
    execution: "unknown",
    context: "source_code",
    exclusions: [],
    disclosureVersion: 2,
    includesSignedReferenceKnowledge: true,
    existingWorkflowApprovalGatesRetained: true,
    contextLimits: {
      mode: "cli_read_only",
      reasoningEffort: "medium",
      maxWorkflowObservations: 10,
      maxObservationDescriptionChars: 240,
      maxObservationEvidenceChars: 300,
      embeddedBrainPageBudgetBytes: 153600,
      maxBackgroundRunsPerDay: 0,
      backgroundCooldownMinutes: 0,
      cliDirectReadOnlyRepositoryInspection: true,
      sidecarFileCapsEnforced: false,
    },
  };
  const cliBackground = {
    ...cliManual,
    purpose: "taskmaster_background",
    automatic: true,
    contextLimits: {
      ...cliManual.contextLimits,
      maxBackgroundRunsPerDay: 4,
      backgroundCooldownMinutes: 60,
    },
  };
  const cliPreview = {
    state: "preview-only",
    dispatchIntegration: "active",
    workspace: "/tm-cli-workspace",
    manual: cliManual,
    background: cliBackground,
  };
  const cliReview = {
    state: "review-ready",
    dispatchIntegration: "active",
    workspace: "/tm-cli-workspace",
    ...cliManual,
    expectedRevision: revision,
    reviewToken: tmToken,
  };
  const f = await fixture(t, stored, false, null, {}, {}, { preview: cliPreview }, { review: cliReview });
  const rendered = text(f.render());
  assert.match(rendered, /codex \/ gpt-5\.4/);
  assert.match(rendered, /Managed by CLI tool/i);
  assert.match(rendered, /medium/);
  assert.match(rendered, /read-only direct workspace inspection/i);
  assert.match(rendered, /10 recent workflow observations/i);
  assert.match(rendered, /4 runs\/day/i);
  assert.match(rendered, /60-minute/i);

  await f.click("Review Taskmaster explicit analysis");
  const reviewFieldset = nodes(f.render()).find(x => x.type === "fieldset" && x.props?.["aria-labelledby"] === "taskmaster-consent-review-heading");
  assert.ok(reviewFieldset);
  const reviewText = text(reviewFieldset);
  assert.match(reviewText, /codex \/ gpt-5\.4/);
  assert.match(reviewText, /Managed by CLI tool/i);
  assert.match(reviewText, /read-only direct workspace inspection/i);
});

test("current permissions precede stored grants and refresh after approval", async t => {
  const f = await fixture(t, stored, false, null,
    {preview:{...peonPreview, authorization:"changed"}}, {},
    {preview:{...taskmasterPreview, manualAuthorization:"authorized", backgroundAuthorization:"missing"}});
  const page = text(f.render());
  assert.match(page, /Review changed setup/);
  assert.match(page, /Approval needed/);
  assert.ok(page.indexOf("Review changed setup") < page.indexOf("/example"));
  assert.ok(nodes(f.render()).some(n => n.type === "details" && text(n).includes("/example") && !n.props.open));
  await f.click("Review Peon disclosure for approval");
  f.setPreview({...peonPreview, authorization:"authorized"});
  await f.click("Confirm Peon approval");
  assert.doesNotMatch(text(f.render()), /Review changed setup/);
  assert.equal(f.previewCalls.length, 2);
});

test("permission notice ignores stale focus and unmounted workspace checks", async t => {
  const bundle = await build({
    entryPoints: [fileURLToPath(new URL("../src/components/ProviderPermissionNotice.tsx", import.meta.url))],
    bundle: true, write: false, platform: "node", format: "cjs", packages: "external",
  });
  const previous = globalThis.window;
  t.after(() => { globalThis.window = previous; });
  const pending = [];
  const tm = [];
  const recorded = [];
  const listeners = new EventTarget();
  globalThis.window = Object.assign(listeners, {orkworks: {
    getPeonDisclosure: () => new Promise(resolve => pending.push(resolve)),
    getTaskmasterDisclosure: () => new Promise(resolve => tm.push(resolve)),
  }});
  const updates = [];
  let cleanup;
  const hooks = {
    ...React,
    useState: () => [null, value => updates.push(value)],
    useEffect: fn => { cleanup = fn(); },
  };
  const mod = {exports:{}};
  new Function("require", "module", "exports", bundle.outputFiles[0].text)(
    id => id === "react" ? hooks : require(id), mod, mod.exports);
  mod.exports.default({onReview() {}, taskmasterHistory:{record:value => recorded.push(value)}});
  listeners.dispatchEvent(new Event("focus"));
  tm[1](taskmasterPreview);
  await new Promise(setImmediate);
  assert.deepEqual(recorded, [taskmasterPreview], "Taskmaster history does not wait for Peon");
  tm[0](null);
  pending[1]({...peonPreview, authorization:"changed"});
  await new Promise(setImmediate);
  pending[0]({...peonPreview, authorization:"authorized"});
  await new Promise(setImmediate);
  listeners.dispatchEvent(new Event("focus"));
  cleanup();
  tm[2](null);
  pending[2]({...peonPreview, authorization:"authorized"});
  listeners.dispatchEvent(new Event("focus"));
  await new Promise(setImmediate);
  assert.equal(pending.length, 3);
  assert.deepEqual(recorded, [taskmasterPreview]);
  assert.deepEqual(updates, ["Provider approval needed for Peon."]);
});

test("failed authority read still settles both independent previews", async t => {
  const f = await fixture(t, Error("inspection failed"));
  assert.doesNotMatch(text(f.render()), /Checking…/);
  assert.match(text(f.render()), /Cannot verify permission/);
  assert.equal(f.previewCalls.length, 1);
  assert.equal(f.tmPreviewCalls.length, 1);
  await f.click("Refresh Peon preview");
  await f.click("Refresh Taskmaster preview");
});

test("Codex updates start unchecked and approval uses only the refreshed token",async t=>{
  const base={...peonReview,provider:"codex",endpoint:null};
  const f=await fixture(t,stored,false,null,{}, {review:{...base,canTrustCodexUpdates:true}});
  await f.click("Review Peon disclosure for approval");
  const option=()=>nodes(f.render()).find(x=>x.type==="input"&&x.props.type==="checkbox");
  assert.equal(option().props.checked,false);
  const nextToken=[...reviewToken].reverse();
  f.setReview({...base,disclosureVersion:2,verifiedCodexVersion:"0.179.0",reviewToken:nextToken});
  option().props.onChange({currentTarget:{checked:true}});
  await new Promise(setImmediate);
  assert.equal(option().props.checked,true);
  assert.match(text(f.render()),/Verified OpenAI Codex 0.179.0/);
  assert.match(text(f.render()),/before downgrading/);
  await f.click("Confirm Peon approval");
  assert.deepEqual(f.calls,[{action:"approvePeon",expectedRevision:revision,reviewToken:nextToken}]);
});

test("permission rows show matched Codex policy independently of historical grants", async t => {
  const peon = {...peonPreview, provider:"codex", endpoint:null, authorization:"authorized", codexPolicy:"verified"};
  const tm = {...taskmasterPreview, manual:{...taskmasterPreview.manual,provider:"codex"},
    background:{...taskmasterPreview.background,provider:"codex"}, manualAuthorization:"authorized",
    manualCodexPolicy:"exact", backgroundAuthorization:"authorized", backgroundCodexPolicy:"verified"};
  const old = {...grant,workspace:peon.workspace,model:peon.model,provider:"codex",endpoint:null};
  const f = await fixture(t, {...stored, grants:[old]}, false, null, {preview:peon}, {}, {preview:tm});
  const rows = () => nodes(f.render()).filter(n=>n.props.className==="permission-line").map(n=>text(n));
  assert.match(rows()[0], /Verified Codex updates enabled/);
  assert.ok(nodes(f.render()).some(n => n.type === "button" && text(n) === "Review disclosure"));
  assert.match(rows()[1], /Current Codex path only/);
  assert.match(rows()[2], /Verified Codex updates enabled/);
  for (const authorization of ["authorized","unavailable","changed"]) {
    f.setPreview({...peon,authorization,codexPolicy:undefined});
    await f.click("Refresh Peon preview");
    assert.doesNotMatch(rows()[0], /updates enabled|path only/);
  }
});

const livePeon = (schedulerState, fields = {}) => ({
  lifecycle: "alive", sessionState: "active", memoryState: "live",
  peonDiagnostics: { schedulerState, lastSuccessfulInferenceAt: null, ...fields },
});

test("Peon health separates current permission from last success and mixed attempt outcomes", async t => {
  const last = "2026-12-19T09:10:00Z";
  const opts = {
    preview: {...peonPreview, authorization:"authorized"},
    sessions: [
      livePeon("completed", {lastSuccessfulInferenceAt:"2026-12-19T09:00:00Z"}),
      livePeon("failed", {lastSuccessfulInferenceAt:last, lastAttemptAt:"2026-12-19T10:00:00Z",
        reason:"provider_exhausted", errorSummary:"timed out PRIVATE_DETAIL"}),
      livePeon("blocked", {reason:"privacy_changed_route_or_scope"}),
      livePeon("in_flight"),
      {...livePeon("failed", {lastSuccessfulInferenceAt:"2026-12-20T09:00:00Z"}),sessionState:"archived"},
      {...livePeon("failed"),lifecycle:"dead"},
      {...livePeon("failed"),sessionState:"closed"},
    ],
  };
  const f = await fixture(t, stored, false, null, opts);
  const page = text(f.render());
  const health = () => nodes(f.render()).find(n => n.type === "details" && n.props.className === "peon-health");
  assert.equal(health().props.open, true);
  assert.match(text(nodes(health()).find(n => n.type === "summary")), /4 active sessions.*1 failed.*1 blocked/);
  assert.match(page, /Last successful inference/);
  assert.equal(nodes(f.render()).find(n=>n.type==="time").props.dateTime,last);
  assert.match(page, /1 failed/);
  assert.match(page, /1 blocked/);
  assert.match(page, /1 in progress/);
  assert.match(page, /timed out/i);
  assert.match(page, /changed/i);
  assert.doesNotMatch(page, /PRIVATE_DETAIL/);
  opts.sessions = [livePeon("completed", {lastSuccessfulInferenceAt:last})];
  assert.equal(health().props.open, false);
  assert.match(text(nodes(health()).find(n => n.type === "summary")), /1 active session.*Last success/);
  assert.doesNotMatch(text(f.render()), /timed out|1 failed|1 blocked|1 in progress/i);
  assert.equal(f.previewCalls.length,1);
  assert.deepEqual(f.calls,[]);
});

test("Peon health never infers success from authorization or an attempt", async t => {
  const opts = {preview:{...peonPreview, authorization:"authorized"}, sessions:null};
  const f = await fixture(t,stored,false,null,opts);
  assert.ok(nodes(f.render()).some(n => n.type === "p" && text(n) === "Session activity unavailable."));
  opts.sessions = [];
  assert.match(text(f.render()), /No active sessions/);
  opts.sessions = [livePeon("idle",{lastSuccessfulInferenceAt:"invalid",lastAttemptAt:"2026-12-19T09:10:00Z"})];
  assert.match(text(f.render()), /No successful inference recorded/);
  assert.equal(nodes(f.render()).some(n=>n.type==="time"),false);
  opts.sessions = [livePeon("failed",{reason:"PRIVATE_REASON",errorSummary:"PRIVATE_ERROR"})];
  assert.match(text(f.render()), /Session details/i);
  assert.doesNotMatch(text(f.render()), /PRIVATE_/);
});

test("Peon health keeps the applied provider visible when a preview fails", async t => {
  const opts = {error:Error("503"), appliedPeon:{provider:"codex",model:"applied-model"},
    sessions:[livePeon("idle"),{...livePeon("failed"),memoryState:"remembered"}]};
  const f = await fixture(t,stored,false,null,opts);
  const page = text(f.render());
  assert.match(page, /codex \/ applied-model/);
  assert.match(page, /Cannot verify permission/);
  assert.match(page, /Peon health · 1 active session/);
  assert.match(page, /No successful inference recorded/);
  assert.doesNotMatch(page, /1 failed/);
});

test("Taskmaster preview retry sits beside the error and only reads that preview", async t => {
  const f = await fixture(t,stored,false,null,{}, {}, {error:Error("timeout PRIVATE")});
  const panel = () => nodes(f.render()).find(n=>n.props["aria-labelledby"]==="taskmaster-consent-review-heading");
  assert.match(text(panel()),/Retry Taskmaster check/);
  assert.doesNotMatch(text(panel()),/PRIVATE/);
  f.setTmPreview({...taskmasterPreview, manualAuthorization:"authorized"});
  await f.click("Retry Taskmaster check");
  assert.match(text(panel()),/Authorized/);
  assert.doesNotMatch(text(panel()),/Retry Taskmaster check/);
  assert.equal(f.tmPreviewCalls.length,2);
  assert.equal(f.previewCalls.length,1);
  assert.deepEqual(f.calls,[]);
});

test("Claude updates start unchecked and approval uses only the refreshed token",async t=>{
  const base={...peonReview,provider:"claude-code",endpoint:null};
  const f=await fixture(t,stored,false,null,{}, {review:{...base,canTrustClaudeUpdates:true}});
  await f.click("Review Peon disclosure for approval");
  const option=()=>nodes(f.render()).find(x=>x.type==="input"&&x.props.type==="checkbox");
  assert.equal(option().props.checked,false);
  const nextToken=[...reviewToken].reverse();
  f.setReview({...base,disclosureVersion:2,verifiedClaudeVersion:"2.1.352",reviewToken:nextToken});
  option().props.onChange({currentTarget:{checked:true}});
  await new Promise(setImmediate);
  assert.equal(option().props.checked,true);
  assert.equal(f.reviewCalls.at(-1),"claude-code");
  assert.match(text(f.render()),/Verified Anthropic Claude Code 2.1.352/);
  assert.match(text(f.render()),/before downgrading/);
  await f.click("Confirm Peon approval");
  assert.deepEqual(f.calls,[{action:"approvePeon",expectedRevision:revision,reviewToken:nextToken}]);
});

test("a pending Taskmaster read shows only historical labels until fresh results arrive", async t => {
  const { createTaskmasterHistory } = await import("../src/privacyAuthority.ts");
  const history = createTaskmasterHistory(taskmasterPreview.workspace);
  const old = {...taskmasterPreview, manualAuthorization:"authorized", backgroundAuthorization:"missing"};
  history.record({...old, workspace:"/other"});
  assert.equal(history.last, null);
  history.record(old);
  let finish;
  const pending = new Promise(resolve => { finish = resolve; });
  const f = await fixture(t, stored, false, null, {}, {}, {
    history, pending, preview:{...old, manualAuthorization:"changed"},
  });
  assert.equal(f.tmPreviewCalls.length, 1);
  const loading = text(f.render());
  assert.match(loading, /Last checked/);
  assert.match(loading, /Previously authorized/);
  assert.match(loading, /Previously needed approval/);
  assert.doesNotMatch(loading, /Checking…|Verified Codex updates enabled|qwen-tm/);
  assert.ok(!nodes(f.render()).some(n => n.props?.["data-state"] === "authorized"));
  finish();
  await new Promise(setImmediate);
  assert.doesNotMatch(text(f.render()), /Previously|Last checked/);
  assert.match(text(f.render()), /Review changed setup/);
  f.setTmPreviewError(Error("unavailable"));
  await f.click("Refresh Taskmaster preview");
  assert.equal(history.last, null);
  assert.match(text(f.render()), /Retry Taskmaster check/);
});

test("revoking grants clears Taskmaster history even if a preview is pending", async t => {
  const { createTaskmasterHistory } = await import("../src/privacyAuthority.ts");
  const history = createTaskmasterHistory(taskmasterPreview.workspace);
  history.record({...taskmasterPreview, manualAuthorization:"authorized"});
  const f = await fixture(t, stored, false, null, {}, {}, { history, pending:new Promise(() => {}) });
  assert.match(text(f.render()), /Previously authorized/);
  await f.click("Revoke all stored grants across workspaces");
  assert.equal(history.last, null);
  assert.doesNotMatch(text(f.render()), /Previously authorized/);
});

test("a manual preview cannot restore old history during revocation", async t => {
  const { createTaskmasterHistory } = await import("../src/privacyAuthority.ts");
  const history = createTaskmasterHistory(taskmasterPreview.workspace);
  let finish;
  const mutation = new Promise(resolve => { finish = resolve; });
  const f = await fixture(t, stored, false, mutation, {}, {}, {
    history, preview: {...taskmasterPreview, manualAuthorization:"authorized"},
  });
  const refresh = () => nodes(f.render()).find(n => n.type === "button" && text(n) === "Refresh Taskmaster preview");
  const oldClick = refresh().props.onClick;
  assert.equal(history.last.manual, "authorized");
  await f.click("Revoke all stored grants across workspaces");
  oldClick();
  await new Promise(setImmediate);
  assert.equal(history.last, null);
  assert.equal(refresh().props.disabled, true);
  assert.equal(f.tmPreviewCalls.length, 1);
  f.setTmPreview({...taskmasterPreview, manualAuthorization:"missing"});
  finish();
  await new Promise(setImmediate);
  assert.equal(history.last.manual, "missing");
});

test("a previous Claude verification failure gives way to fresh Taskmaster update policies", async t => {
  const { createTaskmasterHistory } = await import("../src/privacyAuthority.ts");
  const history = createTaskmasterHistory(taskmasterPreview.workspace);
  const preview = {
    ...taskmasterPreview,
    manual: {...taskmasterPreview.manual, provider:"claude-code", endpoint:null},
    background: {...taskmasterPreview.background, provider:"claude-code", endpoint:null},
    manualAuthorization:"authorized", backgroundAuthorization:"authorized",
    manualClaudePolicy:"verified", backgroundClaudePolicy:"exact",
  };
  history.record({...preview, manualAuthorization:"verification_failed"});
  let finish;
  const pending = new Promise(resolve => { finish = resolve; });
  const f = await fixture(t, stored, false, null, {}, {}, { history, pending, preview });
  assert.match(text(f.render()), /Claude Code verification previously failed/);
  assert.doesNotMatch(text(f.render()), /Verified Claude Code updates enabled/);
  finish();
  await new Promise(setImmediate);
  const refreshed = text(f.render());
  assert.doesNotMatch(refreshed, /previously failed/);
  assert.match(refreshed, /Verified Claude Code updates enabled/);
  assert.match(refreshed, /Current Claude Code path only/);
});

test("Peon distinguishes restoration and missing configuration from inference failures", async t => {
  const opts = { peonRestoring:true, error:Error("503"), sessions:[
    livePeon("failed", {reason:"provider_not_applied",errorSummary:"PRIVATE_DETAIL"}),
  ]};
  const f = await fixture(t, stored, false, null, opts);
  const card = () => text(nodes(f.render()).find(n => n.props["aria-labelledby"] === "peon-consent-review-heading"));
  assert.match(card(), /Restoring Peon configuration/);
  assert.doesNotMatch(card(), /failed|Cannot verify|No provider|PRIVATE_DETAIL/i);

  opts.peonRestoring = false;
  opts.appliedPeon = {provider:null, model:null};
  assert.match(card(), /No provider applied/);
  assert.match(card(), /Apply/);
  assert.doesNotMatch(card(), /failed|Cannot verify|No qualified|PRIVATE_DETAIL/i);

  opts.appliedPeon = {provider:"codex",model:"model"};
  opts.sessions.push(livePeon("failed", {reason:"provider_exhausted"}));
  opts.sessions.push(livePeon("blocked", {reason:"privacy_awaiting_acknowledgement"}));
  assert.match(card(), /1 failed.*1 blocked/);
  assert.match(card(), /provider request failed/i);
  assert.match(card(), /workspace approval/i);
  assert.doesNotMatch(card(), /No provider applied|Restoring Peon|PRIVATE_DETAIL/i);
});
