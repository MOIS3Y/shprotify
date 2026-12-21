import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import api from './api.data'
import settings from './settings.data'

type Section = { text: string; items: { text: string; link: string }[] }

const root = fileURLToPath(new URL('../', import.meta.url))
const read = (file: string) => readFileSync(resolve(root, file), 'utf8').trimEnd()
const fence = (lang: string, text: string) => ['```' + lang, text, '```'].join('\n')

/** Render interactive references from the same public data as the Vue pages. */
function references() {
  const { settings: options, palettes } = settings.load()
  return {
    SettingsIndex: options.map(({ path, env, value }) =>
      `- \`${path}\`: \`${env}=${value}\``).join('\n'),
    ColorSample: Object.entries(palettes).map(([mode, colors]) =>
      fence('toml', [`[web.palette.${mode}]`, ...Object.entries(colors)
        .map(([key, color]) => `${key} = "${color}"`)].join('\n'))).join('\n\n'),
    ApiReference: api.load().map(group => [
      '## ' + group.name, '',
      ...group.operations.map(op =>
        `- \`${op.method} ${op.path}\` (${op.permission}) ${op.summary}`),
    ].join('\n')).join('\n\n'),
  }
}

/** Expand shared examples before stripping the site-only Markdown syntax. */
function examples() {
  const source = read('.vitepress/config-examples.md')
    .replace('<!--@include: @/public/examples/shprotify.toml-->',
      () => read('public/examples/shprotify.toml'))
  const regions = /<!-- #region ([\w-]+) -->\n([\s\S]*?)\n<!-- #endregion \1 -->/g
  return new Map(Array.from(source.matchAll(regions), m => [m[1], m[2]]))
}

/** Convert the directives used by this site to standalone Markdown. */
function articleRenderer(site: string) {
  const blocks = examples()
  const widgets = references()
  return (file: string, url: string) => read(file)
    .replace(/<script setup>[\s\S]*?<\/script>/g, '')
    .replace(/<!--@include: @\/\.vitepress\/config-examples\.md#([\w-]+)-->/g,
      (_, id) => {
        const block = blocks.get(id)
        if (!block) throw new Error(`${file}: missing example ${id}`)
        return block
      })
    .replace(/^<<< (.+)\{(\w+)\}$/gm, (_, src, lang) =>
      fence(lang, read(join(dirname(file), src))))
    .replace(/^::: (warning|details) (.+)$/gm, (_, type, label) =>
      `**${type === 'warning' ? 'Warning: ' : ''}${label}**\n`)
    .replace(/^:::(?: code-group)?(?:\n|$)/gm, '')
    .replace(/^```(\w+) \[(.+)\]$/gm, '**$2**\n\n```$1')
    .replace(/^<\/?div(?: class="paths")?>$/gm, '')
    .replace(/<a href="([^"]+)"[^>]*>([^<]+)<\/a>/g, '[$2]($1)')
    .replace(/<a :href="withBase\('([^']+)'\)" download>([^<]+)<\/a>/g, '[$2]($1)')
    .replace(/<AppScreen screen="(\w+)" alt="([^"]+)" \/>/g,
      '![$2](/screens/$1-en.webp)')
    .replace('<SchemaDiagrams />', '')
    .replace(/<(SettingsIndex|ApiReference|ColorSample) \/>/g,
      (_, name: keyof typeof widgets) => widgets[name])
    .replace(/\]\(\/(?!\/)/g, '](' + site)
    .replace(/\]\((\.\.?\/[^)]+\.md(?:#[^)]*)?|#[^)]+)\)/g,
      (_, href) => '](' + new URL(href, url).href + ')')
    .replace(/^(#+ .+) \{#[^}]+\}$/gm, '$1')
    .trim()
}

/** Export English pages only. The sidebar supplies both order and URLs. */
export function agentFiles(groups: Section[], site = 'https://mois3y.github.io/shprotify/') {
  const files = new Map<string, string>()
  const render = articleRenderer(site)
  const index = [
    '# Shprotify', '',
    '> Self-hosted music streaming with a browser player and an HTTP API.', '',
    "Use these English guides to answer in the user's language.",
    'Check the installation method and version before suggesting commands.', '',
  ]
  const articles: string[] = []
  for (const group of groups) {
    index.push('## ' + group.text, '')
    for (const item of group.items) {
      const file = item.link.slice(1) + '.md'
      const path = 'markdown/' + file
      const url = site + path
      const text = render(file, url)
      if (!text.startsWith('# ') || /^(?:<<<|:::|<!--@include|<[A-Z])/m.test(text)) {
        throw new Error(`Unresolved Markdown in ${file}`)
      }
      files.set(path, text + '\n')
      articles.push(text)
      index.push(`- [${item.text}](${url})`)
    }
    index.push('')
  }
  index.push('## Optional', '',
    `- [All guides in one file](${site}llms-full.txt)`,
    `- [OpenAPI schema](${site}openapi.json)`,
    `- [Database schema](${site}database.dbml)`, '')
  files.set('llms.txt', index.join('\n'))
  files.set('llms-full.txt', articles.join('\n\n---\n\n') + '\n')
  return files
}

/** Keep generated files in the static build, outside the article sources. */
export function writeAgentFiles(out: string, pages: string[], files: Map<string, string>) {
  for (const page of pages) {
    if (page === 'index.md' || page.startsWith('ru/')) continue
    if (!files.has('markdown/' + page)) throw new Error('Article missing from sidebar: ' + page)
  }
  for (const [path, content] of files) {
    const target = join(out, path)
    mkdirSync(dirname(target), { recursive: true })
    writeFileSync(target, content)
  }
}
