import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs'
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseDocument } from 'yaml'

const nonempty = value => typeof value === 'string' && value.trim().length > 0
const mapping = value => value !== null && typeof value === 'object' && !Array.isArray(value)
const RESERVED_FILES = new Set(['index.md', 'log.md'])
const ROOT_INDEX_KEYS = new Set(['okf_version', 'title', 'description', 'license'])
const URI_SCHEME = /^[a-z][a-z\d+.-]*:/i

function validateRootIndex(path, metadata, report) {
  if (!metadata || metadata.okf_version !== '0.3') {
    report(path, 'root index frontmatter must declare okf_version: "0.3"')
  }
  if (!metadata) return
  for (const key of Object.keys(metadata)) {
    if (key === 'okf_version') continue
    if (ROOT_INDEX_KEYS.has(key)) {
      if (!nonempty(metadata[key])) report(path, `root index ${key} must be a non-empty string`)
    } else if (!(key.startsWith('x-') && key.length > 2)) {
      report(path, `unexpected root index frontmatter key: ${key}`)
    }
  }
}

function validateSupersededBy(root, path, metadata, files, report) {
  if (!('superseded_by' in metadata)) return
  if (metadata.status !== 'deprecated') {
    report(path, 'superseded_by is only valid when status is deprecated')
  }
  if (!nonempty(metadata.superseded_by)) {
    report(path, 'superseded_by must be a non-empty path to a replacement concept')
    return
  }
  const raw = metadata.superseded_by.trim()
  if (URI_SCHEME.test(raw) || raw.startsWith('//') || raw.endsWith('/') || /[?#\\]/.test(raw)) {
    report(path, `superseded_by must be a local bundle concept path without URI scheme, query, fragment, or trailing slash: ${raw}`)
    return
  }
  let decoded
  try { decoded = decodeURIComponent(raw) }
  catch { report(path, `invalid superseded_by path: ${raw}`); return }
  const stripped = decoded.startsWith('/') ? decoded.slice(1) : decoded
  if (!stripped || URI_SCHEME.test(decoded) || URI_SCHEME.test(stripped) ||
      decoded.startsWith('//') || decoded.endsWith('/') || /[?#\\\0]/.test(decoded)) {
    report(path, `invalid superseded_by path: ${raw}`)
    return
  }
  const target = decoded.startsWith('/')
    ? resolve(root, stripped)
    : resolve(dirname(path), decoded)
  const rel = relative(root, target)
  if (!rel || rel === '..' || rel.startsWith(`..${sep}`) || isAbsolute(rel)) {
    report(path, `superseded_by must stay inside the bundle: ${raw}`)
    return
  }
  if (target === path) {
    report(path, 'superseded_by must not point to the concept itself')
    return
  }
  if (RESERVED_FILES.has(basename(target)) || !files.has(target)) {
    report(path, `superseded_by does not resolve to a bundle concept: ${raw}`)
  }
}

// Repository authoring profile for OKF 0.3, not a general-purpose OKF consumer.
// Only tooling/dependency directories are excluded; new documentation is checked.
// These two decisions were published with the same number. Preserve both URLs.
const published0102 = new Set([
  '0102-branch-document-association.md',
  '0102-terminal-projection-input-fence.md',
])

function validateAdrIndexes(directory, files, report) {
  const records = new Set()
  const numbers = new Map()
  for (const path of files.keys()) {
    if (dirname(path) !== directory) continue
    const name = basename(path)
    if (['README.md', 'index.md', 'template.md'].includes(name)) continue
    const id = /^(\d{4})-.+\.md$/.exec(name)?.[1]
    if (!id) {
      report(path, 'expected an ADR filename like 0001-decision.md')
      continue
    }
    records.add(name)
    const previous = numbers.get(id)
    if (previous && !(published0102.has(previous) && published0102.has(name))) {
      report(directory, `duplicate ADR ${id}: ${previous} and ${name}. Renumber the incoming decision and update both indexes and references.`)
    } else {
      numbers.set(id, name)
    }
  }

  for (const index of ['README.md', 'index.md']) {
    const path = join(directory, index)
    const listed = new Set()
    // Only the leading link identifies the record. Status cells may cite other ADRs.
    const primary = /^[ \t]*[-*|][ \t]+\[([^\]\n]+)\]\((?:\.\/)?(\d{4}-[^)\s#]+\.md)(?:#[^)]*)?\)/gm
    for (const [, label, name] of (files.get(path) ?? '').matchAll(primary)) {
      const id = /^(?:ADR )?(\d{4})\b/.exec(label)?.[1]
      if (id && id !== name.slice(0, 4)) report(path, `ADR label ${id} disagrees with ${name}`)
      if (!records.has(name)) report(path, `unknown ADR: ${name}`)
      if (listed.has(name)) report(path, `duplicate ADR entry: ${name}`)
      listed.add(name)
    }
    for (const name of records) {
      if (!listed.has(name)) report(path, `missing ADR entry: ${name}`)
    }
  }
}

export function validateBundle(bundleRoot) {
  const root = resolve(bundleRoot)
  const errors = []
  const files = new Map()
  const directories = new Set()
  const report = (path, message) => errors.push(`${relative(root, path)}: ${message}`)

  function walk(directory) {
    for (const entry of readdirSync(directory, { withFileTypes: true })) {
      if (entry.name === 'node_modules' ||
          (directory === root && ['.vitepress', '.git'].includes(entry.name))) continue
      const path = join(directory, entry.name)
      if (entry.isDirectory()) walk(path)
      else if (entry.name.endsWith('.md')) {
        files.set(path, readFileSync(path, 'utf8'))
        for (let parent = directory; ; parent = dirname(parent)) {
          directories.add(parent)
          if (parent === root) break
        }
      }
    }
  }
  walk(root)
  directories.add(root)
  validateAdrIndexes(join(root, 'adr'), files, report)

  for (const [path, text] of files) {
    const name = basename(path)
    const reserved = RESERVED_FILES.has(name)
    const match = text.match(/^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/)
    let metadata
    if (match) {
      const document = parseDocument(match[1], { uniqueKeys: true })
      if (document.errors.length) {
        report(path, `invalid YAML: ${document.errors.map(e => e.message).join('; ')}`)
        continue
      }
      try { metadata = document.toJS({ maxAliasCount: 100 }) }
      catch (error) { report(path, `invalid YAML: ${error.message}`); continue }
      if (!mapping(metadata)) { report(path, 'frontmatter must be a YAML mapping'); continue }
    } else if (!reserved || text.startsWith('---')) {
      report(path, 'missing or unterminated YAML frontmatter')
      continue
    }

    const body = match ? text.slice(match[0].length) : text
    if (reserved) {
      if (name === 'index.md' && path === join(root, 'index.md')) {
        validateRootIndex(path, metadata, report)
      } else if (metadata) report(path, 'reserved file must not contain frontmatter')
      if (!/^# .+/m.test(body)) report(path, 'reserved file needs a Markdown heading')
      if (name === 'log.md') {
        for (const heading of body.matchAll(/^## (.+)$/gm)) {
          const date = heading[1]
          if (!/^\d{4}-\d{2}-\d{2}$/.test(date) || Number.isNaN(Date.parse(date)) ||
              new Date(date).toISOString().slice(0, 10) !== date) {
            report(path, `log date heading must be YYYY-MM-DD: ${date}`)
          }
        }
      }
      continue
    }

    for (const key of ['type', 'title', 'description']) {
      if (!nonempty(metadata[key])) report(path, `${key} must be a non-empty string`)
    }
    if (!Array.isArray(metadata.tags) || !metadata.tags.length || !metadata.tags.every(nonempty)) {
      report(path, 'tags must be a non-empty YAML list of non-empty strings')
    }
    if ('status' in metadata && !['draft', 'stable', 'deprecated'].includes(metadata.status)) {
      report(path, 'status must be draft, stable, or deprecated; use workflow_status for plan/approval state')
    }
    validateSupersededBy(root, path, metadata, files, report)
  }

  for (const directory of directories) {
    const indexPath = join(directory, 'index.md')
    if (!files.has(indexPath)) { report(indexPath, 'missing directory index'); continue }
    const body = files.get(indexPath).replace(/^---\r?\n[\s\S]*?\r?\n---(?:\r?\n|$)/, '')
    const listed = new Set()
    // The authoring profile uses one ordinary relative Markdown link per list
    // entry, followed by a description (which may continue on the next line).
    for (const entry of body.matchAll(/^\s*[-*] \[(?:\\.|[^\]\\])+\]\(([^)\s]+)\)([^\n]*(?:\n[ \t]+[^\n]+)*)/gm)) {
      const href = entry[1].split('#')[0]
      if (!href || /^[a-z][a-z\d+.-]*:|^\//i.test(href)) continue
      let target
      try { target = resolve(directory, decodeURIComponent(href)) }
      catch { report(indexPath, `invalid index link: ${href}`); continue }
      if (existsSync(target) && statSync(target).isDirectory()) target = join(target, 'index.md')
      if (!files.has(target)) report(indexPath, `index link does not resolve to a bundle document: ${href}`)
      listed.add(target)
      if (!entry[2].replace(/^\s*[—–-]\s*/, '').trim()) report(indexPath, `index entry needs a description: ${href}`)
    }
    for (const path of files.keys()) {
      if (dirname(path) === directory && path !== indexPath && !listed.has(path)) {
        report(path, `missing index entry in ${relative(root, indexPath)}`)
      }
    }
    for (const child of directories) {
      if (child !== directory && dirname(child) === directory && !listed.has(join(child, 'index.md'))) {
        report(indexPath, `missing index entry for ${relative(directory, child)}/`)
      }
    }
  }
  return errors
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const root = process.argv[2] || fileURLToPath(new URL('..', import.meta.url))
  const errors = validateBundle(root)
  if (errors.length) {
    console.error(`[OKF] ${errors.length} documentation error(s):\n${errors.join('\n')}`)
    process.exitCode = 1
  } else console.log('[OKF] Documentation metadata and indexes passed')
}
