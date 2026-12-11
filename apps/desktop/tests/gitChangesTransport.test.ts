import test from "node:test";
import assert from "node:assert/strict";
import { readGitChanges } from "../electron/gitChanges.ts";

test("changes transport validates inputs before reaching the backend", async () => {
  const fetchImpl: typeof fetch = async () => { throw new Error("must not fetch"); };
  const signal = new AbortController().signal;
  for (const input of [
    {sessionId:"../x",kind:"bases"},
    {sessionId:"s",kind:"capture",comparison:"branch",baseRef:"main~1"},
    {sessionId:"s",kind:"capture",comparison:"uncommitted",commitOid:"a".repeat(40)},
    {sessionId:"s",kind:"capture",comparison:"branch",commitOid:"a".repeat(40)},
    {sessionId:"s",kind:"capture",comparison:"branch",baseRef:"refs/heads/main",commitOid:"HEAD~1"},
    {sessionId:"s",kind:"capture",comparison:"branch",baseRef:"refs/heads/main",commitOid:"A".repeat(40)},
    {sessionId:"s",kind:"file",snapshotId:"../../",fileId:"x"},
  ]) {
    await assert.rejects(readGitChanges("http://127.0.0.1:1", input, "token", fetchImpl, signal), /Invalid/);
  }
});
test("changes transport authenticates, encodes exact refs and commitOids, and propagates unavailable errors", async () => {
  const requests: {url:string,init?:RequestInit}[]=[];
  const signal=new AbortController().signal;
  const commitOid = "0123456789abcdef0123456789abcdef01234567";
  const result=await readGitChanges("http://127.0.0.1:1",{sessionId:"s",kind:"capture",comparison:"branch",baseRef:"refs/heads/main",commitOid},"secret",async (url,init)=>{
    requests.push({url:String(url),init});return new Response(JSON.stringify({snapshotId:"capture",files:[]}));
  },signal);
  assert.deepEqual(result,{snapshotId:"capture",files:[]});
  assert.equal(requests[0].url,`http://127.0.0.1:1/sessions/s/git-changes?comparison=branch&baseRef=refs%2Fheads%2Fmain&commitOid=${commitOid}`);
  assert.deepEqual(requests[0].init,{headers:{"x-orkworks-open-plan-token":"secret"},signal});
  await assert.rejects(readGitChanges("http://127.0.0.1:1",{sessionId:"s",kind:"bases"},"secret",async()=>new Response(JSON.stringify({error:"No repository"}),{status:422}),signal),/No repository/);
});


const receipt = "8d9ae43d-8586-4087-81de-891453d92a41";
const operationId = "e68d33e6-a352-4f4c-9690-8b3903111538";
const snapshotId = "a0000000-0000-4000-8000-000000000001";
const eligibility = {reason:"timeBudget", budgetSeconds:60, receipt};

test("ordinary typed eligibility survives partial/error responses only for current uncommitted capture", async () => {
  const signal = new AbortController().signal;
  const input = {sessionId:"s", kind:"capture", comparison:"uncommitted"};
  const response = (body: unknown, status = 200) => new Response(JSON.stringify(body), {status});
  const partial = await readGitChanges("http://127.0.0.1:1", input, "secret", async () => response({
    snapshotId, sessionId:"s", comparison:"uncommitted", partial:true, files:[], extendedEligibility:eligibility,
  }), signal, 7);
  assert.deepEqual(partial, {snapshotId,sessionId:"s",comparison:"uncommitted",partial:true,files:[],extendedEligibility:{...eligibility,backendGeneration:7}});
  const unavailable = await readGitChanges("http://127.0.0.1:1", input, "secret", async () =>
    response({error:"old error text",extendedEligibility:eligibility},422), signal, 7);
  assert.deepEqual(unavailable,{kind:"captureUnavailable",error:"old error text",extendedEligibility:{...eligibility,backendGeneration:7}});
  await assert.rejects(readGitChanges("http://127.0.0.1:1", input, "secret", async () =>
    response({error:"old backend"},422), signal, 7), /old backend/);
  await assert.rejects(readGitChanges("http://127.0.0.1:1", input, "secret", async () =>
    response({error:"non-time",extendedEligibility:{...eligibility,reason:"candidateLimit"}},422), signal, 7), /non-time/);
  const complete = await readGitChanges("http://127.0.0.1:1", input, "secret", async () =>
    response({snapshotId,partial:false,files:[],extendedEligibility:eligibility}), signal, 7);
  assert.equal("extendedEligibility" in complete,false);
});

test("extended transport is exact-generation scoped with fixed authenticated method and body", async () => {
  const signal = new AbortController().signal;
  const base = "http://127.0.0.1:1";
  const calls: {url:string,init?:RequestInit}[] = [];
  const request = {sessionId:"s",kind:"extendedStart",receipt,backendGeneration:7};
  const start = await readGitChanges(base, request, "secret", async (url,init) => {
    calls.push({url:String(url),init});
    return new Response(JSON.stringify({operationId}),{status:202});
  },signal,7);
  assert.deepEqual(start,{kind:"extendedStart",operationId,backendGeneration:7});
  assert.equal(calls[0].url,BasePath(base));
  assert.equal(calls[0].init?.method,"POST");
  assert.deepEqual(calls[0].init?.headers,{"x-orkworks-open-plan-token":"secret","content-type":"application/json"});
  assert.deepEqual(JSON.parse(String(calls[0].init?.body)),{receipt});
  const status = {
    operationId,status:"complete",elapsedMs:12,startedAt:"2026-12-11T00:00:00Z",finishedAt:"2026-12-11T00:00:01Z",snapshotId,
    capture:{sessionId:"s",comparison:"uncommitted",snapshotId,partial:false,files:[]},
  };
  for (const [kind,method] of [["extendedObserve","GET"],["extendedCancel","DELETE"]] as const) {
    const view = await readGitChanges(base,{sessionId:"s",kind,operationId,backendGeneration:7},"secret",async(url,init)=>{
      calls.push({url:String(url),init});
      return new Response(JSON.stringify(status));
    },signal,7);
    assert.deepEqual(view,{kind:"extendedStatus",backendGeneration:7,...status});
    assert.equal(calls.at(-1)?.url,BasePath(base)+"/"+operationId);
    assert.equal(calls.at(-1)?.init?.method,method);
    assert.equal(calls.at(-1)?.init?.body,undefined);
  }
  const neverFetch: typeof fetch = async () => { throw new Error("must not fetch"); };
  assert.deepEqual(await readGitChanges(base,{...request,backendGeneration:8},"secret",neverFetch,signal,7),
    {kind:"extendedFailure",reason:"stale",error:"Inspection backend changed; refresh.",backendGeneration:8});
  for (const invalid of [
    {...request,receipt:"../x"},
    {...request,duration:60},
    {sessionId:"s",kind:"extendedCancel",operationId:"x",backendGeneration:7},
    {sessionId:"s",kind:"extendedObserve",operationId,backendGeneration:7,root:"C:/other"},
  ]) await assert.rejects(readGitChanges(base,invalid,"secret",neverFetch,signal,7), /Invalid|changed|stale/i);
  await assert.rejects(readGitChanges(base,{sessionId:"s",kind:"extendedObserve",operationId,backendGeneration:7},"secret",
    async()=>new Response(JSON.stringify({...status,capture:{...status.capture,sessionId:"other"}})),signal,7),/Inspection|Invalid|source/i);
});

function BasePath(base: string) { return base + "/sessions/s/git-changes/extended"; }

test("extended HTTP busy/stale responses retain typed semantics without enabling ordinary errors", async () => {
  const signal = new AbortController().signal;
  const request = {sessionId:"s",kind:"extendedStart",receipt,backendGeneration:7};
  for (const [status,reason] of [[429,"busy"],[409,"stale"],[503,"unavailable"]] as const) {
    const result = await readGitChanges("http://127.0.0.1:1",request,"secret",
      async()=>new Response(JSON.stringify({error:"inspection unavailable"}),{status}),signal,7);
    assert.deepEqual(result,{kind:"extendedFailure",reason,error:"inspection unavailable",backendGeneration:7});
  }
});
