// Run on a disposable macOS runner with no signing or publishing credentials.
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {packageDigest, releaseFrom} from './codex-catalog.mjs';

const layout = [
  ['bin/codex','codex'],
  ['bin/codex-exec-server','codex-exec-server'],
  ['bin/codex-code-mode-host','codex-code-mode-host'],
  ['codex-path/rg','com.openai.codex.rg'],
  ['codex-package.json',null],
];

export function measure(release, archive) {
  const {hash, size, version} = releaseFrom(release);
  const bytes = readFileSync(archive);
  if (bytes.length !== size || createHash('sha256').update(bytes).digest('hex') !== hash) {
    throw Error('Archive digest or size mismatch');
  }
  const root = mkdtempSync(join(tmpdir(),'codex-catalog-'));
  try {
    // Never extract archive-controlled paths, modes or links to disk.
    const files = layout.map(([name,product]) => {
      const file = execFileSync('/usr/bin/tar',['-xzOf','-',name],{
        input:bytes, maxBuffer:product ? 320*1024*1024 : 16384, timeout:60000,
      });
      if (product) {
        const path = join(root,product);
        writeFileSync(path,file,{mode:0o500,flag:'wx'});
        const rule = 'anchor apple generic and identifier "' + product +
          '" and certificate leaf[subject.OU] = "2DC432GLL2"' +
          ' and certificate leaf[field.1.2.840.113635.100.6.1.13] exists' +
          ' and certificate 1[field.1.2.840.113635.100.6.2.6] exists';
        execFileSync('/usr/bin/codesign',['--verify','--strict','--all-architectures','-R='+rule,path],{timeout:15000});
      }
      return file;
    });
    const manifest = JSON.parse(files.at(-1));
    if (manifest.layoutVersion !== 1 || manifest.variant !== 'codex' ||
        manifest.version !== version.join('.') || manifest.target !== 'aarch64-apple-darwin' ||
        manifest.entrypoint !== 'bin/codex' || manifest.execServer !== 'bin/codex-exec-server' ||
        manifest.pathDir !== 'codex-path' || manifest.resourcesDir !== 'codex-resources') {
      throw Error('Unsupported Codex package layout');
    }
    return [version, packageDigest(files)];
  } finally {
    rmSync(root,{recursive:true,force:true});
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const release = JSON.parse(readFileSync(process.argv[2],'utf8'));
  const info = releaseFrom(release);
  const root = mkdtempSync(join(tmpdir(),'codex-download-'));
  try {
    const archive = join(root,'release.tar.gz');
    execFileSync('/usr/bin/curl',['--disable','--location','--fail','--silent','--show-error',
      '--proto','=https','--max-time','180','--max-filesize',String(info.size),'--output',archive,info.url],
      {timeout:190000});
    console.log(JSON.stringify([measure(release,archive)]));
  } finally {
    rmSync(root,{recursive:true,force:true});
  }
}
