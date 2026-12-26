import { readdirSync } from 'node:fs'
import { createRequire } from 'node:module'
import { basename, resolve } from 'node:path'
import { defineConfig } from 'vitepress'
import { repositoryOnlyLinks } from './repository-links.mjs'

const require = createRequire(import.meta.url)

// Project root is docs/ (where .vitepress lives); srcDir is the repo root
// so the existing markdown renders in place — the repo files stay the
// single source of truth for humans and agents alike.
const repoRoot = resolve(import.meta.dirname, '../..')

function mdPages(relDir: string): { text: string; link: string }[] {
  return readdirSync(resolve(repoRoot, relDir))
    .filter((f) => f.endsWith('.md') && !['README.md', 'template.md'].includes(f))
    .sort()
    .map((f) => ({
      text: basename(f, '.md'),
      link: `/${relDir}/${basename(f, '.md')}`,
    }))
}

export default defineConfig({
  title: 'OrkWorks',
  description: 'Local-first mission control for AI coding sessions',
  base: '/orkworks/',
  appearance: 'dark',
  srcDir: '..',
  srcExclude: [
    'README.md',
    'AGENTS.md',
    'CLAUDE.md',
    'apps/**',
    'crates/**',
    'tests/fixtures/copilot-1.0.90-probe0/**',
    'skills/**',
    '.agents/**',
    '.claude/**',
    '.github/**',
    '.opencode/**',
    '.codex/**',
    '.vscode/**',
    'DESIGN-IS-*/**',
    '**/node_modules/**',
    'apm_modules/**',
    'docs/.vitepress/**',
    'docs/superpowers/plans/**',
    'docs/adr/template.md',
  ],
  // Serve docs/home.md as the site home page.
  rewrites: {
    'docs/home.md': 'index.md',
  },
  markdown: { config: repositoryOnlyLinks },
  // Dead-link checking stays ON (build fails on dead links). These entries
  // only apply to links that are already dead: links into code files, and
  // links to repo markdown deliberately excluded from the site.
  ignoreDeadLinks: [
    /^https?:\/\/localhost/,
    /\.(rs|ts|tsx|mts|mjs|js|json|ya?ml|toml|sh|lock|css|html)$/,
    /(^|\/)(AGENTS|CLAUDE|README)\.md/,
    /superpowers\/plans\//,
  ],
  // srcDir sits outside this package, so pages under specs/ etc. cannot
  // reach docs/node_modules via Node resolution during the SSR build.
  // Pin vue imports to absolute paths instead.
  vite: {
    plugins: [{
      name: 'merge-vitepress-framework-theme',
      apply: 'build',
      outputOptions(options) {
        const manualChunks = options.manualChunks
        if (typeof manualChunks !== 'function') return
        // VitePress's eager framework and theme chunks import each other.
        // Preserve its assignments and theme name for default-theme font preloading.
        return {
          ...options,
          manualChunks(id, context) {
            const chunk = manualChunks(id, context)
            return chunk === 'framework' ? 'theme' : chunk
          },
        }
      },
    }],
    resolve: {
      alias: [
        { find: /^vue$/, replacement: require.resolve('vue') },
        { find: /^vue\/server-renderer$/, replacement: require.resolve('vue/server-renderer') },
      ],
    },
  },
  themeConfig: {
    nav: [
      { text: 'Get started', link: '/docs/user/getting-started' },
      { text: 'User guide', link: '/docs/user/sessions' },
      { text: 'Developers', link: '/docs/developers' },
    ],
    socialLinks: [
      { icon: 'github', link: 'https://github.com/Rambolarsen/orkworks' },
    ],
    search: { provider: 'local' },
    sidebar: [
      {
        text: 'User Guide',
        items: [
          { text: 'Get started', link: '/docs/user/getting-started' },
          { text: 'Updates', link: '/docs/user/updates' },
          { text: 'Session storage', link: '/docs/user/session-storage' },
          { text: 'Coding tools', link: '/docs/user/coding-tools' },
          { text: 'Sessions', link: '/docs/user/sessions' },
          { text: 'Taskmaster', link: '/docs/user/taskmaster' },
          { text: 'Taskmaster knowledge', link: '/docs/user/taskmaster-knowledge' },
          { text: 'Privacy and data requests', link: '/docs/user/privacy-requests' },
        ],
      },
      {
        text: 'Specs',
        collapsed: true,
        items: [
          { text: 'OrkWorks MVP', link: '/specs/orkworks-mvp' },
          { text: 'Native harness voice support', link: '/specs/native-harness-voice-support' },
          { text: 'Release pipeline', link: '/specs/release-pipeline' },
          { text: 'Session plan review', link: '/specs/session-plan-review' },
          { text: 'Taskmaster', link: '/specs/taskmaster' },
          { text: 'Taskmaster knowledge', link: '/specs/taskmaster-knowledge' },
          { text: 'Concurrent workspaces (proposed)', link: '/specs/multi-workspace' },
        ],
      },
      {
        text: 'ADRs',
        collapsed: true,
        items: [
          { text: 'Index', link: '/docs/adr/README' },
          ...mdPages('docs/adr'),
        ],
      },
      {
        text: 'Agent docs',
        collapsed: true,
        items: [
          { text: 'Knowledge bundle', link: '/docs/agents/index' },
          { text: 'Architecture', link: '/docs/agents/architecture' },
          { text: 'Domain entities', link: '/docs/agents/domain-entities' },
          { text: 'APM', link: '/docs/agents/apm' },
        ],
      },
      {
        text: 'Design history',
        collapsed: true,
        items: mdPages('docs/superpowers/specs'),
      },
    ],
  },
})
