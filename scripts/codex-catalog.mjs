// Signing and verification are deliberately independent of the macOS archive reader.
import { createHash, createPrivateKey, createPublicKey, sign, verify } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const scope = 'orkworks.codex.darwin-arm64.v1';
const digest = /^[0-9a-f]{64}$/;
const limit = 128;
function requireValid(condition) {
  if (!condition) throw Error('Invalid Codex catalog evidence');
}

function compare(a, b) {
  return a[0]-b[0] || a[1]-b[1] || a[2]-b[2];
}

function entry(row) {
  requireValid(Array.isArray(row) && row.length === 2);
  const [version, hash] = row;
  requireValid(Array.isArray(version) && version.length === 3 &&
    version.every(n => Number.isInteger(n) && n >= 0 && n <= 0xffffffff));
  requireValid(typeof hash === 'string' && digest.test(hash));
}

function validate(list) {
  requireValid(list.scope === scope && Object.keys(list).length === 3 &&
    Number.isSafeInteger(list.issuedAt) && list.issuedAt > 0 &&
    Array.isArray(list.entries) && list.entries.length > 0 && list.entries.length <= limit);
  list.entries.forEach((item, i) => {
    entry(item);
    if (i) requireValid(compare(list.entries[i-1][0], item[0]) < 0);
  });
  return list;
}

export function extend(previous, additions, issuedAt) {
  if (previous) {
    validate(previous);
    requireValid(issuedAt > previous.issuedAt);
  }
  const entries = [...(previous?.entries ?? [])];
  for (const item of additions) {
    entry(item);
    const known = entries.find(row => compare(row[0],item[0]) === 0);
    if (known) requireValid(known[1] === item[1]);
    else {
      if (entries.length) requireValid(compare(entries.at(-1)[0],item[0]) < 0);
      entries.push(item);
    }
  }
  return validate({scope,issuedAt,entries:entries.slice(-limit)});
}

export function signList(list, key) {
  requireValid(key.asymmetricKeyType === 'ed25519');
  const bytes = Buffer.from(JSON.stringify(validate(list)));
  return JSON.stringify({payload:bytes.toString('base64'),signature:sign(null,bytes,key).toString('base64')});
}

export function verifyList(text, key) {
  requireValid(text.length <= 32768 && key.asymmetricKeyType === 'ed25519');
  const envelope = JSON.parse(text);
  const bytes = Buffer.from(envelope.payload,'base64');
  const signature = Buffer.from(envelope.signature,'base64');
  requireValid(text.trim() === JSON.stringify({payload:bytes.toString('base64'),signature:signature.toString('base64')}));
  requireValid(verify(null,bytes,key,signature));
  const parsed = validate(JSON.parse(bytes));
  requireValid(JSON.stringify(parsed) === bytes.toString());
  return parsed;
}

export function releaseFrom(release) {
  const match = /^rust-v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.exec(release.tag_name);
  requireValid(match && release.draft === false && release.prerelease === false);
  const name = 'codex-package-aarch64-apple-darwin.tar.gz';
  const assets = release.assets.filter(a=>a.name===name);
  requireValid(assets.length === 1);
  const {size,digest:sum} = assets[0];
  requireValid(Number.isSafeInteger(size) && size > 0 && size <= 384*1024*1024 &&
    typeof sum === 'string' && sum.startsWith('sha256:'));
  const version = match.slice(1).map(Number);
  entry([version,sum.slice(7)]);
  return {version,size,hash:sum.slice(7),url:'https://github.com/openai/codex/releases/download/'+release.tag_name+'/'+name};
}

export function packageDigest(files) {
  requireValid(files.length === 5);
  const hash = createHash('sha256');
  for (const bytes of files) hash.update(createHash('sha256').update(bytes).digest());
  return hash.digest('hex');
}

export function needsMeasure(previous, release, nowSeconds) {
  if (!previous) return true;
  validate(previous);
  const {version} = releaseFrom(release);
  const known = previous.entries.some(row => compare(row[0], version) === 0);
  if (!known) return true;
  return nowSeconds - previous.issuedAt >= 86400;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  if (args[0] === '--check-needed') {
    const [previous, releaseFile] = args.slice(1);
    const pin = readFileSync(new URL('../crates/orkworksd/resources/codex-catalog.pub',import.meta.url),'utf8').trim();
    const pub = createPublicKey({key: Buffer.from(pin, 'base64'), type:'spki', format:'der'});
    const old = previous === '-' ? null : verifyList(readFileSync(previous,'utf8'),pub);
    const release = JSON.parse(readFileSync(releaseFile,'utf8'));
    const needed = needsMeasure(old, release, Math.floor(Date.now()/1000));
    process.stdout.write(needed ? 'true\n' : 'false\n');
  } else {
    const [previous, output] = args;
    const key = createPrivateKey({key: Buffer.from(process.env.CODEX_CATALOG_SIGNING_KEY, 'base64'),type:'pkcs8',format:'der'});
    const pub = createPublicKey(key);
    const pin = readFileSync(new URL('../crates/orkworksd/resources/codex-catalog.pub',import.meta.url),'utf8').trim();
    requireValid(pub.export({format:'der',type:'spki'}).toString('base64') === pin);
    const old = previous === '-' ? null : verifyList(readFileSync(previous,'utf8'),pub);
    const additions = JSON.parse(process.env.CANDIDATES);
    requireValid(Array.isArray(additions) && additions.length > 0 && additions.length <= 8);
    const next = extend(old, additions, Math.floor(Date.now()/1000));
    // Renew well before the seven-day expiry, without hourly empty commits.
    const unchanged = old && JSON.stringify(old.entries) === JSON.stringify(next.entries);
    if (!unchanged || next.issuedAt-old.issuedAt >= 86400) {
      writeFileSync(output,signList(next,key)+'\n',{flag:'wx'});
    }
  }
}
