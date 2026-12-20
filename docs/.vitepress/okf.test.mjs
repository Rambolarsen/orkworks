import assert from 'node:assert/strict'
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { test } from 'node:test'
import { validateBundle } from './okf.mjs'

const concept = `---
type: Reference
title: Test concept
description: Describes the test concept.
tags: [test]
---
# Test concept
`
const index = `---
okf_version: "0.3"
---
# Knowledge

- [Concept](concept.md) — Describes the test concept.
`

function fixture(t, files = {}) {
  const root = mkdtempSync(join(tmpdir(), 'orkworks-okf-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  for (const [name, text] of Object.entries({ 'index.md': index, 'concept.md': concept, ...files })) {
    mkdirSync(join(root, name, '..'), { recursive: true })
    writeFileSync(join(root, name), text)
  }
  return root
}

test('accepts valid YAML extensions and indexes with relative directory links', t => {
  const root = fixture(t, {
    'index.md': index + '- [Nested](nested/) — More knowledge.\n',
    'concept.md': concept.replace('tags: [test]', 'tags: [test]\nlayout: page\ncustom: {owner: team}'),
    'nested/index.md': '# Nested\n\n- [Other](other.md) — Another concept.\n',
    'nested/other.md': concept,
    'node_modules/bad.md': 'Ignored dependency',
    '.vitepress/cache/bad.md': 'Ignored build cache',
  })
  assert.deepEqual(validateBundle(root), [])
})

for (const [name, content, expected] of [
  ['missing frontmatter', '# No metadata', /frontmatter/],
  ['unterminated frontmatter', '---\ntype: Reference', /frontmatter/],
  ['invalid YAML', concept.replace('type: Reference', 'type: [broken'), /YAML/],
  ['duplicate keys', concept.replace('type: Reference', 'type: Reference\ntype: Plan'), /YAML/],
  ['non-mapping YAML', '---\n- Reference\n---\n# Body', /mapping/],
  ['missing type', concept.replace('type: Reference\n', ''), /type/],
  ['numeric type', concept.replace('type: Reference', 'type: 12'), /type/],
  ['empty title', concept.replace('title: Test concept', 'title: " "'), /title/],
  ['missing description', concept.replace('description: Describes the test concept.\n', ''), /description/],
  ['non-list tags', concept.replace('tags: [test]', 'tags: test'), /tags/],
  ['empty tag', concept.replace('tags: [test]', 'tags: [""]'), /tags/],
  ['unknown lifecycle status', concept.replace('tags: [test]', 'tags: [test]\nstatus: accepted'), /status/],
]) {
  test(`rejects ${name} with the concept path`, t => {
    const errors = validateBundle(fixture(t, { 'concept.md': content }))
    assert.ok(errors.some(e => e.includes('concept.md') && expected.test(e)), errors.join('\n'))
  })
}

test('checks new files recursively and reports missing index entries', t => {
  const errors = validateBundle(fixture(t, { 'new.md': concept, 'nested/new.md': '# Missing metadata' }))
  assert.ok(errors.some(e => e.includes('new.md') && /index entry/.test(e)))
  assert.ok(errors.some(e => e.startsWith(`${join('nested', 'new.md')}: `) && /frontmatter/.test(e)))
  assert.ok(errors.some(e => e.startsWith(`${join('nested', 'index.md')}: `) && /missing/.test(e)))
})

test('rejects invalid root versions, v0.2 bundles, unexpected root keys, and concept metadata in reserved indexes', t => {
  const errors = validateBundle(fixture(t, {
    'index.md': index.replace('"0.3"', '"0.2"') + '- [Nested](nested/) — More.\n',
    'nested/index.md': concept,
  }))
  assert.ok(errors.some(e => e.startsWith('index.md:') && /okf_version/.test(e)))
  assert.ok(errors.some(e => e.startsWith(`${join('nested', 'index.md')}: `) && /frontmatter/.test(e)))

  const badRoot = validateBundle(fixture(t, {
    'index.md': '---\nokf_version: "0.3"\ntitle: " "\ntype: Reference\nx-: empty\n---\n# Knowledge\n\n- [Concept](concept.md) — Describes the test concept.\n',
  }))
  assert.ok(badRoot.some(e => e.startsWith('index.md:') && /title/.test(e)))
  assert.ok(badRoot.some(e => e.startsWith('index.md:') && /type/.test(e)))
  assert.ok(badRoot.some(e => e.startsWith('index.md:') && /x-/.test(e)))

  const missingRootFrontmatter = validateBundle(fixture(t, {
    'index.md': '# Knowledge\n\n- [Concept](concept.md) — Describes the test concept.\n',
  }))
  assert.ok(missingRootFrontmatter.some(e => e.startsWith('index.md:') && /okf_version/.test(e)))
})

test('accepts OKF 0.3 bundle metadata and x- extension keys in root index', t => {
  const root = fixture(t, {
    'index.md': '---\nokf_version: "0.3"\ntitle: Test Bundle\ndescription: Bundle description.\nlicense: MIT\nx-orkworks-profile: repo\n---\n# Knowledge\n\n- [Concept](concept.md) — Describes the test concept.\n',
  })
  assert.deepEqual(validateBundle(root), [])
})

test('validates OKF 0.3 superseded_by lifecycle paths', t => {
  const validRelative = fixture(t, {
    'index.md': index + '- [Nested](nested/) — Nested concepts.\n',
    'concept.md': concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: nested/replacement.md'),
    'nested/index.md': '# Nested\n\n- [Replacement](replacement.md) — Current concept.\n',
    'nested/replacement.md': concept,
  })
  assert.deepEqual(validateBundle(validRelative), [])

  const validRooted = fixture(t, {
    'index.md': index + '- [Nested](nested/) — Nested concepts.\n',
    'nested/index.md': '# Nested\n\n- [Old](old.md) — Deprecated concept.\n',
    'nested/old.md': concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: /concept.md'),
  })
  assert.deepEqual(validateBundle(validRooted), [])

  for (const [label, content, expected] of [
    ['non-deprecated concept', concept.replace('tags: [test]', 'tags: [test]\nstatus: stable\nsuperseded_by: nested/replacement.md'), /deprecated/],
    ['omitted status', concept.replace('tags: [test]', 'tags: [test]\nsuperseded_by: nested/replacement.md'), /deprecated/],
    ['missing target', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: missing.md'), /superseded_by/],
    ['self target', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: concept.md'), /superseded_by/],
    ['reserved index target', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: /index.md'), /superseded_by/],
    ['reserved log target', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: /log.md'), /superseded_by/],
    ['directory target', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: nested'), /superseded_by/],
    ['trailing slash target', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: nested/replacement.md/'), /superseded_by/],
    ['encoded trailing slash target', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: nested/replacement.md%2F'), /superseded_by/],
    ['bundle escape', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: ../outside.md'), /superseded_by/],
    ['encoded root escape', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: /%2Fetc/passwd'), /superseded_by/],
    ['rooted drive prefix', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: /C:concept.md'), /superseded_by/],
    ['encoded drive prefix', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: C%3Aconcept.md'), /superseded_by/],
    ['fragment target', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: nested/replacement.md#section'), /superseded_by/],
    ['query target', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: nested/replacement.md?v=1'), /superseded_by/],
    ['backslash target', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: "nested\\\\replacement.md"'), /superseded_by/],
    ['non-string target', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: 42'), /superseded_by/],
    ['external URI', concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated\nsuperseded_by: https://example.com/new.md'), /superseded_by/],
  ]) {
    const errors = validateBundle(fixture(t, {
      'index.md': index + '- [Nested](nested/) — Nested concepts.\n- [Log](log.md) — Updates.\n',
      'concept.md': content,
      'nested/index.md': '# Nested\n\n- [Replacement](replacement.md) — Current concept.\n',
      'nested/replacement.md': concept,
      'log.md': '# Log\n',
    }))
    assert.ok(errors.some(e => e.includes('concept.md') && expected.test(e)), `${label}: ${errors.join('\n')}`)
  }
})

test('rejects broken index links and entries without descriptions', t => {
  const errors = validateBundle(fixture(t, {
    'index.md': index.replace(' — Describes the test concept.', '') + '- [Gone](gone.md) — Missing.\n',
  }))
  assert.ok(errors.some(e => /description/.test(e)))
  assert.ok(errors.some(e => /gone.md/.test(e)))
})

test('checks log date headings and allows optional lifecycle metadata', t => {
  const root = fixture(t, {
    'concept.md': concept.replace('tags: [test]', 'tags: [test]\nstatus: deprecated'),
    'index.md': index + '- [History](log.md) — Update history.\n',
    'log.md': '# Updates\n\n## 2026-10-10\n- Created the bundle.\n',
  })
  assert.deepEqual(validateBundle(root), [])
  writeFileSync(join(root, 'log.md'), '# Updates\n\n## Yesterday\n- Updated.\n')
  assert.ok(validateBundle(root).some(e => /log.md/.test(e) && /date/.test(e)))
})

test('CLI fails for malformed docs and succeeds after correction', t => {
  const root = fixture(t, { 'concept.md': '# Missing metadata' })
  const cli = fileURLToPath(new URL('./okf.mjs', import.meta.url))
  const fail = spawnSync(process.execPath, [cli, root], { encoding: 'utf8' })
  assert.equal(fail.status, 1)
  assert.match(fail.stderr, /concept.md/)
  writeFileSync(join(root, 'concept.md'), concept)
  const pass = spawnSync(process.execPath, [cli, root], { encoding: 'utf8' })
  assert.equal(pass.status, 0, pass.stderr)
})

test('recognizes escaped brackets in index labels', t => {
  assert.deepEqual(validateBundle(fixture(t, {
    'index.md': index.replace('[Concept]', String.raw`[Concept \[example\]]`),
  })), [])
})

test('does not exclude nested authored directories named like root tooling', t => {
  const errors = validateBundle(fixture(t, { 'nested/.vitepress/guide.md': '# Missing metadata' }))
  assert.ok(errors.some(e => e.startsWith(`${join('nested', '.vitepress', 'guide.md')}: `) && /frontmatter/.test(e)))
})

function adrBundle(t, ...records) {
  const links = records.map(name => `- [${name.slice(0, 4)}](${name}.md) — Decision.\n`).join('')
  return fixture(t, {
    'index.md': index + '- [Decisions](adr/) — Architecture.\n',
    'adr/index.md': '# Decisions\n\n- [Guide](README.md) — Index.\n' + links,
    'adr/README.md': concept + links,
    ...Object.fromEntries(records.map(name => [`adr/${name}.md`, concept])),
  })
}

test('independent ADR additions collide only when combined and pass after renumbering', t => {
  const a = '0155-first'
  const b = '0155-second'
  for (const name of [a, b]) assert.deepEqual(validateBundle(adrBundle(t, name)), [])
  const collision = validateBundle(adrBundle(t, a, b)).join('\n')
  assert.match(collision, /duplicate ADR 0155/)
  assert.match(collision, /0155-first/)
  assert.match(collision, /0155-second/)
  assert.deepEqual(validateBundle(adrBundle(t, a, '0156-second')), [])
})

test('only the two published 0102 paths may share their identifier', t => {
  const pair = ['0102-branch-document-association', '0102-terminal-projection-input-fence']
  assert.deepEqual(validateBundle(adrBundle(t, ...pair)), [])
  assert.match(validateBundle(adrBundle(t, ...pair, '0102-third')).join('\n'), /duplicate ADR 0102/)
  assert.match(validateBundle(adrBundle(t, pair[0], '0102-other')).join('\n'), /duplicate ADR 0102/)
})

test('ADR indexes must agree with primary links, ignoring secondary status references', t => {
  const root = adrBundle(t, '0001-first', '0002-second')
  const table = '| [0001](./0001-first.md) | First | superseded by [0002](0002-second.md) |\n'
  writeFileSync(join(root, 'adr/README.md'), concept + table + '- [ADR 0002](0002-second.md) — Second.\n')
  assert.deepEqual(validateBundle(root), [])
  writeFileSync(join(root, 'adr/README.md'), concept + table + '- [0002](0003-gone.md) — Stale.\n')
  const errors = validateBundle(root).join('\n')
  assert.match(errors, /missing.*0002-second/)
  assert.match(errors, /0003-gone/)
  assert.match(errors, /label.*0002.*0003/)
})

for (const file of ['README.md', 'index.md']) {
  test(`duplicate primary ADR entries in ${file} fail`, t => {
    const root = adrBundle(t, '0001-first')
    writeFileSync(join(root, 'adr', file), concept + '- [First](0001-first.md) — Decision.\n'.repeat(2))
    assert.match(validateBundle(root).join('\n'), /duplicate.*0001-first/)
  })
}
