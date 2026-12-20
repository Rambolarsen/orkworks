// This job has the signing key. Use only built-in modules and bounded data.
import {createPrivateKey, createPublicKey, sign, verify} from 'node:crypto';
import {readFileSync, writeFileSync} from 'node:fs';
import {pathToFileURL} from 'node:url';

const scope = 'orkworks.claude-code.darwin-arm64.v1';
export const limit = 128;
export const compare = (a,b) => a[0]-b[0] || a[1]-b[1] || a[2]-b[2];
export const pin = createPublicKey({
  key:Buffer.from(readFileSync(new URL('catalog.pub',import.meta.url),'utf8').trim(),'base64'),
  format:'der',type:'spki'
});

export function check(condition) {
  if (!condition) throw Error('Invalid Claude release evidence');
}

function validateRows(entries) {
  check(Array.isArray(entries) && entries.length > 0 && entries.length <= limit);
  entries.forEach((row,i) => {
    check(Array.isArray(row) && row.length === 3);
    const [version,hash,size] = row;
    check(Array.isArray(version) && version.length === 3 &&
      version.every(n => Number.isInteger(n) && n >= 0 && n <= 0xffffffff));
    check(typeof hash === 'string' && /^[0-9a-f]{64}$/.test(hash));
    check(Number.isSafeInteger(size) && size > 0 && size <= 512*1024*1024);
    if (i) check(compare(entries[i-1][0], version) < 0);
  });
}

function validate(list) {
  check(list.scope === scope && Object.keys(list).length === 3 &&
    Number.isSafeInteger(list.issuedAt) && list.issuedAt > 0);
  validateRows(list.entries);
  return list;
}

export function extend(previous, additions, issuedAt) {
  validateRows(additions);
  const entries = previous ? [...validate(previous).entries] : [];
  if (previous) check(issuedAt > previous.issuedAt);
  for (const row of additions) {
    const last = entries.at(-1);
    if (!last || compare(last[0],row[0]) < 0) entries.push(row);
    else check(compare(last[0],row[0]) === 0 && last[1] === row[1] && last[2] === row[2]);
  }
  return validate({scope,issuedAt,entries:entries.slice(-limit)});
}

export function signList(list,key) {
  check(key.asymmetricKeyType === 'ed25519');
  const data = Buffer.from(JSON.stringify(validate(list)));
  return JSON.stringify({payload:data.toString('base64'),signature:sign(null,data,key).toString('base64')});
}

export function verifyList(text,key=pin) {
  check(Buffer.byteLength(text) <= 32768 && key.asymmetricKeyType === 'ed25519');
  const envelope = JSON.parse(text);
  const data = Buffer.from(envelope.payload,'base64');
  const signature = Buffer.from(envelope.signature,'base64');
  check(text.trim() === JSON.stringify({payload:data.toString('base64'),signature:signature.toString('base64')}));
  check(verify(null,data,key,signature));
  const list = validate(JSON.parse(data));
  check(JSON.stringify(list) === data.toString());
  return list;
}

export function nextPublication(history, rows, now, key, publicKey=pin) {
  check(createPublicKey(key).equals(publicKey));
  const previous = history === null ? null : verifyList(history,publicKey);
  const next = extend(previous,rows,now);
  if (previous && next.issuedAt-previous.issuedAt < 86400 &&
      JSON.stringify(previous.entries) === JSON.stringify(next.entries)) return null;
  const text = signList(next,key);
  verifyList(text,publicKey);
  return text;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [source,destination] = process.argv.slice(2);
  const key = createPrivateKey({key:Buffer.from(process.env.CLAUDE_CATALOG_SIGNING_KEY,'base64'),
    format:'der',type:'pkcs8'});
  const history = source === '-' ? null : readFileSync(source,'utf8');
  check(process.env.CANDIDATES.length <= 32768);
  const text = nextPublication(history,JSON.parse(process.env.CANDIDATES),Math.floor(Date.now()/1000),key);
  if (text) writeFileSync(destination,text+'\n',{flag:'wx'});
}
