// Run without signing credentials or repository write access.
import {readFileSync} from 'node:fs';
import {pathToFileURL} from 'node:url';
import {createMessage,readKey,readSignature,verify} from 'openpgp';
import {check,compare,limit,verifyList,extend} from './catalog.mjs';

const base = 'https://downloads.claude.ai/claude-code-releases/';
const key = await readKey({armoredKey:readFileSync(new URL('anthropic.asc',import.meta.url),'utf8')});
check(key.getFingerprint() === '31ddde24ddfab679f42d7bd2baa929ff1a7ecace');
const numeric = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

function version(text) {
  check(typeof text === 'string' && numeric.test(text));
  const parts = text.split('.').map(Number);
  check(parts.every(n=>n <= 0xffffffff));
  return parts;
}

export function versions(index, stable, latest) {
  version(stable);
  version(latest);
  const names = new Set([stable,latest,...Object.keys(index).filter(name=>numeric.test(name))]);
  return [...names].map(version).sort(compare).slice(-limit).map(v=>v.join('.'));
}

export function measurement(label, bytes) {
  const text = new TextDecoder('utf-8',{fatal:true}).decode(bytes);
  const manifest = JSON.parse(text);
  // Require the publisher's exact JSON layout to reject repeated fields.
  check(JSON.stringify(manifest,null,2) === text.trim() && manifest.version === label);
  const item = manifest.platforms['darwin-arm64'];
  check(item.binary === 'claude');
  const row = [version(label),item.checksum,item.size];
  return extend(null,[row],1).entries[0];
}

export async function authenticate(label, bytes, detached) {
  const signature = await readSignature({armoredSignature:detached.toString('ascii')});
  const result = await verify({message:await createMessage({binary:bytes}),signature,verificationKeys:key});
  check(result.signatures.length === 1);
  await result.signatures[0].verified;
  return measurement(label,bytes);
}

async function download(url, max, headers={}) {
  const response = await fetch(url,{redirect:'error',signal:AbortSignal.timeout(20000),headers});
  check(response.status === 200);
  const chunks = [];
  let size = 0;
  for await (const chunk of response.body) {
    size += chunk.length;
    check(size <= max);
    chunks.push(chunk);
  }
  return Buffer.concat(chunks);
}

async function readRelease(label) {
  version(label);
  const url = base+label+'/manifest.json';
  const [bytes,sig] = await Promise.all([download(url,65536),download(url+'.sig',8192)]);
  return authenticate(label,bytes,sig);
}

export async function discover(names, previous, read=readRelease) {
  const last = previous?.entries.at(-1)[0];
  if (last) check(compare(version(names.at(-1)),last) >= 0);
  // Recheck the tip on every refresh, including a day without releases.
  const pending = last ? [last.join('.'),...names.filter(v=>compare(version(v),last)>0)] : names;
  const rows = [];
  for (let i=0;i<pending.length;i+=4) {
    rows.push(...await Promise.all(pending.slice(i,i+4).map(read)));
  }
  // Even a full replacement window must not hide a changed signed tip.
  if (last) check(JSON.stringify(rows[0]) === JSON.stringify(previous.entries.at(-1)));
  return rows.slice(-limit);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const source = process.argv[2];
  const old = source === '-' ? null : verifyList(readFileSync(source,'utf8'));
  const index = await download('https://registry.npmjs.org/@anthropic-ai%2fclaude-code',8388608,
    {accept:'application/vnd.npm.install-v1+json'});
  const channel = async name => (await download(base+name,128)).toString().trim();
  const names = versions(JSON.parse(index).versions,await channel('stable'),await channel('latest'));
  const rows = await discover(names,old);
  extend(old,rows,Math.floor(Date.now()/1000));
  console.log(JSON.stringify(rows));
}
