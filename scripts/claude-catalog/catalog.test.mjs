import test from 'node:test';
import assert from 'node:assert/strict';
import {generateKeyPairSync} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {authenticate, measurement, versions, discover} from './discover.mjs';
import {extend, signList, verifyList, pin, nextPublication} from './catalog.mjs';

const fixture = name => readFileSync(new URL('./fixtures/manifest.' + name, import.meta.url));
const bytes = fixture('json'), signature = fixture('sig');
const row = [[2,1,352], '366bea1a9845844a54b928f99fb746a1c1924c3eaceac684b9f601e7a65d5148',332306800];
const sample = n => [[2,1,n], 'a'.repeat(64), 10];
const keys = generateKeyPairSync('ed25519');
const list = extend(null,[row],100);

test('Anthropic fixture requires original signed bytes and matching release', async () => {
  assert.deepEqual(await authenticate('2.1.352',bytes,signature),row);
  await assert.rejects(authenticate('2.1.351',bytes,signature));
  await assert.rejects(authenticate('2.1.352',Buffer.concat([bytes,Buffer.from(' ')]),signature));
  await assert.rejects(authenticate('2.1.352',bytes,signature.subarray(0,400)));
});

test('ambiguous and malformed platform measurements fail closed', () => {
  const text = bytes.toString();
  for (const bad of [
    text.replace('"version":','"version": "2.1.352", "version":'),
    text.replace('darwin-arm64','linux-any'),text.replace('"claude"','"other"'),
    text.replace(row[1],'bad'),text.replace('332306800','0'),
    text.replace('332306800','9999999999')
  ]) assert.throws(()=>measurement('2.1.352',Buffer.from(bad)));
});

test('discovery is numeric and bounded and misses cannot silently replace history', async () => {
  const index = Object.fromEntries(Array.from({length:140},(_,n)=>['2.1.'+n,{}]));
  index['3.0.0-beta']={};
  const selected=versions(index,'2.1.140','2.1.141');
  assert.equal(selected.length,128);
  assert.equal(selected[0],'2.1.14');
  assert.equal(selected.at(-1),'2.1.141');
  for(const bad of ['02.1.1','2.1.1/../','2.1.1-beta','2.1.4294967296'])
    assert.throws(()=>versions(index,bad,'2.1.141'));
  const seen=[];
  const rows=await discover(['2.1.351','2.1.352'],null,async v=>{
    seen.push(v);return sample(Number(v.split('.')[2]));
  });
  assert.deepEqual(rows,[sample(351),sample(352)]);
  await assert.rejects(discover(['2.1.352'],null,async()=>{throw Error('offline')}));
});

test('signatures bind the Claude scope and pinned key and reject tampering', () => {
  const text=signList(list,keys.privateKey);
  assert.deepEqual(verifyList(text,keys.publicKey),list);
  assert.throws(()=>verifyList(text,pin));
  assert.throws(()=>verifyList(text.replace('"payload":"','"payload":"A'),keys.publicKey));
  const {payload,signature} = JSON.parse(text);
  const duplicate = `{"payload":"","payload":"${payload}","signature":"${signature}"}`;
  assert.throws(()=>verifyList(duplicate,keys.publicKey));
  assert.throws(()=>signList({...list,scope:'orkworks.codex.darwin-arm64.v1'},keys.privateKey));
  assert.throws(()=>nextPublication(null,[row],100,keys.privateKey,pin));
});

test('retain 128 releases and reject rollback, reissue and malformed input', () => {
  const old=extend(null,Array.from({length:128},(_,n)=>sample(n)),1);
  const next=extend(old,[sample(128)],2);
  assert.equal(next.entries.length,128);
  assert.deepEqual(next.entries[0],sample(1));
  for(const input of [[],[sample(0)],[sample(127)], [sample(129),sample(129)],
    [sample(130),sample(129)],[[row[0],row[1],0]],[[row[0],'invalid',20]]])
    assert.throws(()=>extend(next,input,3));
  assert.throws(()=>extend(next,[sample(128)],2));
  assert.throws(()=>extend(list,[sample(352)],101));
  assert.throws(()=>extend(list,[[row[0],row[1],row[2]+1]],101));
});

test('renew only daily unless the release set changes', () => {
  const publish=(old,entries,now)=>nextPublication(old,entries,now,keys.privateKey,keys.publicKey);
  const first=publish(null,[row],100);
  assert.equal(publish(first,[row],101),null);
  assert.equal(verifyList(publish(first,[row],86500),keys.publicKey).issuedAt,86500);
  assert.equal(verifyList(publish(first,[sample(353)],101),keys.publicKey).entries.length,2);
  assert.throws(()=>publish('',[row],102));
});
test('refresh authenticates the published tip and fences rollback across long gaps',async()=>{
  const seen=[];
  const names=Array.from({length:128},(_,n)=>'2.1.'+(400+n));
  const read=async v=>{seen.push(v);return sample(+v.split('.')[2]);};
  await assert.rejects(discover(names,list,read));
  assert.equal(seen[0],'2.1.352');
  await assert.rejects(discover(['2.1.351'],list,read));
  assert.deepEqual(await discover(['2.1.351','2.1.352'],list,async()=>row),[row]);
});
