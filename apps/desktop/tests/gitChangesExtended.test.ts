import test from "node:test";
import assert from "node:assert/strict";
import {startExtendedInspection, type ExtendedInspectionUpdate} from "../src/gitChangesExtended.ts";
import type {GitChangesRequest, GitChangesResult, GitExtendedStatus} from "../src/gitChangesTypes.ts";

const receipt = "8d9ae43d-8586-4087-81de-891453d92a41";
const operationId = "e68d33e6-a352-4f4c-9690-8b3903111538";
const eligibility = {reason:"timeBudget",budgetSeconds:60,receipt,backendGeneration:7} as const;
const started = {kind:"extendedStart",operationId,backendGeneration:7} as const;
const running: GitExtendedStatus = {
  kind:"extendedStatus",operationId,backendGeneration:7,status:"running",elapsedMs:500,
  startedAt:"2026-12-11T00:00:00Z",finishedAt:null,snapshotId:null,
};
const cancelled: GitExtendedStatus = {...running,status:"cancelled",elapsedMs:800,finishedAt:"2026-12-11T00:00:01Z"};
function deferred<T>() {
  let resolve!: (value:T)=>void;
  let reject!: (error:unknown)=>void;
  const promise = new Promise<T>((ok,fail) => {resolve=ok;reject=fail;});
  return {promise,resolve,reject};
}
const flush = () => new Promise<void>(resolve => setImmediate(resolve));
function fixture() {
  const calls: {request:GitChangesRequest; response:ReturnType<typeof deferred<GitChangesResult>>}[] = [];
  const updates: ExtendedInspectionUpdate[] = [];
  const scheduled = new Set<() => void>();
  const controller = startExtendedInspection({
    sessionId:"s",eligibility,read:request=>{
      const response = deferred<GitChangesResult>();
      calls.push({request,response});
      return response.promise;
    },
    onUpdate:update=>updates.push(update),
    schedule:callback=>{scheduled.add(callback); return ()=>scheduled.delete(callback);},
  });
  const runNext = () => {
    const next = scheduled.values().next().value;
    assert.ok(next,"expected scheduled observation");
    scheduled.delete(next);
    next();
  };
  return {calls,updates,scheduled,runNext,controller};
}
test("late start after scope disposal cancels only the original generation without polling", async () => {
  const f = fixture();
  assert.deepEqual(f.calls[0].request,{sessionId:"s",kind:"extendedStart",receipt,backendGeneration:7});
  f.controller.dispose();
  f.calls[0].response.resolve(started);
  await flush();
  assert.deepEqual(f.calls[1].request,{sessionId:"s",kind:"extendedCancel",operationId,backendGeneration:7});
  f.calls[1].response.resolve(cancelled);
  await flush();
  assert.equal(f.scheduled.size,0);
  assert.deepEqual(f.updates,[{phase:"starting"}]);
});
test("one observation in flight, immediate cancel, late running response cannot overwrite cancelling", async () => {
  const f=fixture();
  f.calls[0].response.resolve(started);
  await flush();
  assert.equal(f.scheduled.size,1);
  f.runNext();
  assert.equal(f.calls[1].request.kind,"extendedObserve");
  assert.equal(f.scheduled.size,0);
  f.controller.cancel();
  assert.equal(f.calls[2].request.kind,"extendedCancel");
  f.calls[1].response.resolve(running);
  await flush();
  assert.equal(f.updates.at(-1)?.phase,"cancelling");
  assert.equal(f.scheduled.size,0);
  f.calls[2].response.resolve(cancelled);
  await flush();
  assert.deepEqual(f.updates.at(-1),{phase:"observed",view:cancelled});
  assert.equal(f.scheduled.size,0);
  f.controller.dispose();
  assert.equal(f.calls.length,3);
});
test("cancel while starting waits for exact operation ID, never auto-starts another capture",async()=>{
  const f=fixture();
  f.controller.cancel();
  assert.equal(f.updates.at(-1)?.phase,"cancelling");
  f.calls[0].response.resolve(started);
  await flush();
  assert.equal(f.calls[1].request.kind,"extendedCancel");
  assert.equal(f.scheduled.size,0);
  f.calls[1].response.resolve(cancelled);
  await flush();
  assert.deepEqual(f.updates.at(-1),{phase:"observed",view:cancelled});
});
test("only an explicit busy start permits reusing eligibility; stale and lost start do not", async()=>{
  for (const reason of ["busy","stale","unavailable"] as const) {
    const f=fixture();
    f.calls[0].response.resolve({kind:"extendedFailure",reason,error:reason,backendGeneration:7});
    await flush();
    assert.deepEqual(f.updates.at(-1),{phase:"failed",reason,error:reason,retryReceipt:reason==="busy"});
    assert.equal(f.scheduled.size,0);
  }
  const f=fixture();
  f.calls[0].response.reject(new Error("lost response"));
  await flush();
  assert.deepEqual(f.updates.at(-1),{phase:"failed",reason:"unavailable",error:"lost response",retryReceipt:false});
});

test("unverified terminal capture cannot be displayed as completed", async()=>{
  const f=fixture();
  f.calls[0].response.resolve(started);
  await flush();
  f.runNext();
  f.calls[1].response.resolve({...cancelled,status:"complete"});
  await flush();
  assert.deepEqual(f.updates.at(-1),{phase:"failed",reason:"stale",error:"Inspection source changed; refresh.",retryReceipt:false});
  assert.equal(f.calls.at(-1)?.request.kind,"extendedCancel");
  assert.equal(f.scheduled.size,0);
});
