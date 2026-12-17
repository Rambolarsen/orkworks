import test from 'node:test';
import assert from 'node:assert/strict';
import {generateKeyPairSync} from 'node:crypto';
import {extend, signList, verifyList, releaseFrom, packageDigest, needsMeasure} from './codex-catalog.mjs';
import {execFileSync} from 'node:child_process';
import {mkdtempSync, mkdirSync, copyFileSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {measure} from './measure-codex-package.mjs';

const {privateKey, publicKey} = generateKeyPairSync('ed25519');
const now = 1800000000;
const a = [[0,177,9], '1'.repeat(64)];
const b = [[0,177,10], '2'.repeat(64)];
const initial = extend(null, [a], now);
const signed = signList(initial, privateKey);

test('signed history is ordered numerically and preserves earlier releases', () => {
  assert.deepEqual(verifyList(signed, publicKey), initial);
  assert.deepEqual(extend(initial, [b], now+1).entries, [a,b]);
  assert.throws(() => extend(initial, [[a[0], b[1]]], now+1));
  assert.throws(() => extend(initial, [b], now));
  assert.throws(() => extend(initial, [[[0,177,8], b[1]]], now+1));
  assert.throws(() => extend(initial, [[[0,177,11], 'invalid']], now+1));
});

test('rejects tampering, substitution and another signing key', () => {
  const envelope = JSON.parse(signed);
  envelope.payload = Buffer.from(JSON.stringify({...initial,entries:[b]})).toString('base64');
  assert.throws(() => verifyList(JSON.stringify(envelope),publicKey));
  assert.throws(() => verifyList(signed, generateKeyPairSync('ed25519').publicKey));
  assert.throws(() => signList({...initial,scope:'knowledge'},privateKey));
  assert.throws(() => verifyList(signed+'x',publicKey));
});

test('selects only the stable Apple silicon package and binds all five files', () => {
  const asset={name:'codex-package-aarch64-apple-darwin.tar.gz', digest:'sha256:'+a[1], size:123};
  const release={tag_name:'rust-v0.177.9',draft:false,prerelease:false,assets:[asset]};
  assert.deepEqual(releaseFrom(release).version,a[0]);
  for (const bad of [{draft:true},{prerelease:true},{tag_name:'rust-v0.177.9-rc.1'},
    {tag_name:'rust-v0.0177.9'},{assets:[]},{assets:[asset,asset]},{assets:[{...asset,digest:null}]}]) {
    assert.throws(() => releaseFrom({...release,...bad}));
  }
  const files = ['a','b','c','d','e'].map(value=>Buffer.from(value));
  for (const i of files.keys()) {
    assert.notEqual(packageDigest(files),packageDigest(files.map((v,j)=>i===j?Buffer.from('mixed'):v)));
  }
  assert.throws(()=>packageDigest(files.slice(1)));
});


test('reject altered archive before unpacking', () => {
  const asset = {name:'codex-package-aarch64-apple-darwin.tar.gz',digest:'sha256:'+a[1],size:1};
  const release = {tag_name:'rust-v0.177.9',draft:false,prerelease:false,assets:[asset]};
  assert.throws(()=>measure(release,new URL(import.meta.url)), /digest or size/);
});

test('publish to an isolated branch only after explicit bootstrap and pin validation', t => {
  const cwd = mkdtempSync(join(tmpdir(),'catalog-test-'));
  t.after(()=>rmSync(cwd,{recursive:true,force:true}));
  const run = (cmd,args,extra={})=>execFileSync(cmd,args,{
    cwd, encoding:'utf8', stdio:'pipe', env:{PATH:process.env.PATH, HOME:cwd,
      RUNNER_TEMP:cwd, GIT_CONFIG_NOSYSTEM:'1', ...extra},
  }).trim();
  const git = (...args)=>run('git',args);
  git('init','--bare','remote');
  git('init');
  git('remote','add','origin',join(cwd,'remote'));
  mkdirSync(join(cwd,'scripts'));
  mkdirSync(join(cwd,'crates/orkworksd/resources'),{recursive:true});
  for (const name of ['codex-catalog.sh','codex-catalog.mjs']) {
    copyFileSync(new URL(name,import.meta.url),join(cwd,'scripts',name));
  }
  const read = (bootstrap=false)=>run('bash',['scripts/codex-catalog.sh','read'],{BOOTSTRAP:String(bootstrap)});
  const publish = ()=>run('bash',['scripts/codex-catalog.sh','publish']);
  const sign = candidates=>run(process.execPath,['scripts/codex-catalog.mjs',
    readFileSync(join(cwd,'source'),'utf8').trim(),join(cwd,'new.json')],{
      CODEX_CATALOG_SIGNING_KEY:privateKey.export({format:'der',type:'pkcs8'}).toString('base64'),
      CANDIDATES:JSON.stringify(candidates),
    });
  const pin = join(cwd,'crates/orkworksd/resources/codex-catalog.pub');
  assert.throws(()=>read());
  read(true);
  writeFileSync(pin,'unprovisioned');
  assert.throws(()=>sign([a]));
  writeFileSync(pin,publicKey.export({format:'der',type:'spki'}).toString('base64'));
  sign([a]);
  publish();
  rmSync(join(cwd,'new.json'));
  read();
  const prev = readFileSync(join(cwd,'previous.json'),'utf8');
  assert.deepEqual(verifyList(prev,publicKey).entries,[a]);
  assert.throws(()=>sign([[a[0],b[1]]]));
  // Simulate a day-old signed list to test renewal without a wall-clock wait.
  const past = extend(null,[a],Math.floor(Date.now()/1000)-86500);
  writeFileSync(join(cwd,'previous.json'),signList(past,privateKey));
  sign([a]);
  publish();
  assert.equal(git('--git-dir=remote','rev-list','--count','codex-release-list'),'2');
  assert.deepEqual(verifyList(git('--git-dir=remote','show','codex-release-list:catalog.json'),publicKey).entries,[a]);
});

test('needsMeasure skips macOS download when latest release is known and fresh', t => {
  const assetA = {name:'codex-package-aarch64-apple-darwin.tar.gz', digest:'sha256:'+a[1], size:123};
  const assetB = {name:'codex-package-aarch64-apple-darwin.tar.gz', digest:'sha256:'+b[1], size:123};
  const relA = {tag_name:'rust-v0.177.9', draft:false, prerelease:false, assets:[assetA]};
  const relB = {tag_name:'rust-v0.177.10', draft:false, prerelease:false, assets:[assetB]};

  assert.equal(needsMeasure(null, relA, now), true);
  assert.equal(needsMeasure(initial, relA, now + 3600), false);
  assert.equal(needsMeasure(initial, relA, now + 86400), true);
  assert.equal(needsMeasure(initial, relB, now + 3600), true);

  // Verify CLI --check-needed with pinned public key.
  const cwd = mkdtempSync(join(tmpdir(),'catalog-check-'));
  t.after(()=>rmSync(cwd,{recursive:true,force:true}));
  mkdirSync(join(cwd,'scripts'));
  mkdirSync(join(cwd,'crates/orkworksd/resources'),{recursive:true});
  copyFileSync(new URL('codex-catalog.mjs',import.meta.url),join(cwd,'scripts/codex-catalog.mjs'));
  writeFileSync(
    join(cwd,'crates/orkworksd/resources/codex-catalog.pub'),
    publicKey.export({format:'der',type:'spki'}).toString('base64') + '\n',
  );
  const fresh = signList(extend(null, [a], Math.floor(Date.now()/1000) - 60), privateKey);
  const stale = signList(extend(null, [a], Math.floor(Date.now()/1000) - 86500), privateKey);
  writeFileSync(join(cwd,'fresh.json'), fresh);
  writeFileSync(join(cwd,'stale.json'), stale);
  writeFileSync(join(cwd,'relA.json'), JSON.stringify(relA));
  writeFileSync(join(cwd,'relB.json'), JSON.stringify(relB));

  const check = (prev, rel) => execFileSync(
    process.execPath,
    ['scripts/codex-catalog.mjs', '--check-needed', prev, rel],
    {cwd, encoding:'utf8', stdio:'pipe'},
  ).trim();

  assert.equal(check('-', 'relA.json'), 'true');
  assert.equal(check('fresh.json', 'relA.json'), 'false');
  assert.equal(check('stale.json', 'relA.json'), 'true');
  assert.equal(check('fresh.json', 'relB.json'), 'true');
});
