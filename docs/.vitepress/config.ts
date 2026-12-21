import { agentFiles, writeAgentFiles } from './agents'
import { defineConfig, type DefaultTheme } from 'vitepress'

const base = process.env.DOCS_BASE ?? '/'
if (!/^\/(?:[\w.-]+\/)*$/.test(base)) {
  throw new Error('DOCS_BASE must be an absolute path with a trailing slash')
}

/** Give each audience its own reading order and sidebar. */
function sections(ru: boolean) {
  const p = ru ? '/ru/' : '/'
  const item = (path: string, en: string, translated: string) => ({
    text: ru ? translated : en,
    link: p + path,
  })
  return [
    { text: ru ? 'Начало работы' : 'Getting started', items: [
      item('guide/introduction', 'About Shprotify', 'О Shprotify'),
      item('guide/quick-start', 'Quick start', 'Быстрый старт'),
      item('guide/installation', 'Choose an installation', 'Способы установки'),
      item('guide/requirements', 'System requirements', 'Системные требования'),
      item('guide/deployment', 'Docker', 'Docker'),
      item('guide/nix', 'Nix', 'Nix'),
      item('guide/source', 'Build from source', 'Сборка из исходников'),
      item('guide/faq', 'FAQ', 'Частые вопросы'),
      item('guide/roadmap', 'Roadmap', 'Планы развития'),
    ] },
    { text: ru ? 'Руководство' : 'User guide', items: [
      item('clients/apps', 'Start listening', 'Первое знакомство'),
      item('clients/listening', 'Playback and lyrics', 'Плеер и тексты'),
      item('clients/downloads', 'Download music', 'Скачивание музыки'),
      item('clients/organize', 'Collections and sharing', 'Коллекции и ссылки'),
      item('clients/explore', 'Find new music', 'Поиск новой музыки'),
      item('clients/stats', 'History and insights', 'История и статистика'),
      item('clients/profile', 'Account and language', 'Профиль и язык'),
    ] },
    { text: ru ? 'Сервер' : 'Server', items: [
      item('guide/configuration', 'Server settings', 'Настройки сервера'),
      item('guide/accounts', 'Users and access', 'Пользователи и доступ'),
      item('guide/privacy', 'Privacy and external services', 'Данные и внешние сервисы'),
      item('guide/proxy', 'HTTPS and CORS', 'HTTPS и CORS'),
      item('guide/sharing', 'Public links', 'Публичные ссылки'),
      item('guide/library', 'Library and storage', 'Музыка и хранилище'),
      item('guide/imports', 'Import music', 'Импорт музыки'),
      item('guide/metadata', 'Tags and covers', 'Теги и обложки'),
      item('guide/analysis', 'Analysis and mood mixes', 'Анализ и миксы'),
      item('guide/discovery', 'External recommendations', 'Внешние рекомендации'),
      item('guide/automation', 'Scheduled jobs', 'Автоматизация'),
      item('guide/appearance', 'Web colors', 'Цвета веб-клиента'),
      item('guide/operations', 'Backups and updates', 'Копии и обновления'),
      item('guide/troubleshooting', 'Troubleshooting', 'Решение проблем'),
    ] },
    { text: ru ? 'Разработка' : 'Developers', items: [
      item('clients/overview', 'First API requests', 'Первые запросы'),
      item('clients/authentication', 'Authentication', 'Авторизация'),
      item('clients/playback', 'Catalog and playback', 'Каталог и плеер'),
      item('clients/collections', 'Collections and history', 'Коллекции и история'),
      item('clients/discovery', 'Discovery and imports', 'Рекомендации и импорт'),
      item('clients/insights', 'Insights and localization', 'Статистика и перевод'),
      item('clients/rust', 'Rust SDK and Core', 'Rust SDK и Core'),
      item('reference/development', 'Contributing', 'Участие в проекте'),
      item('reference/translations', 'Translating the UI', 'Перевод интерфейса'),
      item('reference/ai', 'AI-assisted development', 'Разработка с ИИ'),
      item('reference/architecture', 'Architecture', 'Архитектура'),
      item('reference/documentation', 'Documentation', 'Документация'),
      item('reference/releases', 'Versioning & releases', 'Версионирование и релизы'),
    ] },
    { text: ru ? 'Справочник' : 'Reference', items: [
      item('reference/api', 'HTTP API', 'HTTP API'),
      item('reference/errors', 'Errors', 'Ошибки'),
      item('reference/settings', 'Configuration', 'Конфигурация'),
      item('reference/cli', 'Commands', 'Команды'),
      item('reference/formats', 'Audio formats', 'Форматы аудио'),
      item('reference/database', 'Database', 'База данных'),
    ] },
  ]
}

function navigation(ru: boolean) {
  const groups = sections(ru)
  // Keep old article URLs while grouping pages by reader task.
  const sidebar: DefaultTheme.Sidebar = {}
  const nav = groups.map(group => {
    for (const page of group.items) sidebar[page.link] = [group]
    const links = group.items.map(page => page.link).join('|')
    return {
      text: group.text,
      link: group.items[0].link,
      activeMatch: `^(${links})(?:\\.|$)`,
    }
  })
  return { nav, sidebar }
}

export default defineConfig({
  base,
  title: 'Shprotify',
  description: 'An open-source music streaming service you can host on your own server.',
  lang: 'en',
  cleanUrls: false,
  appearance: 'dark',
  ignoreDeadLinks: false,
  buildEnd({ outDir, pages }) {
    writeAgentFiles(outDir, pages, agentFiles(sections(false)))
  },
  vite: {
    plugins: [{
      name: 'shprotify:agent-docs',
      apply: 'serve',
      configureServer(server) {
        // Serve the same exports during local edits without shadowing Vite modules.
        server.middlewares.use((req, res, next) => {
          const path = req.url?.split('?')[0] ?? ''
          if (!path.startsWith(base)) return next()
          const name = path.slice(base.length)
          if (!/^(llms(-full)?\.txt|markdown\/.+\.md)$/.test(name)) return next()
          const site = server.resolvedUrls?.local[0]
          const text = agentFiles(sections(false), site).get(name)
          if (!text) return next()
          res.setHeader('Content-Type', 'text/plain; charset=utf-8')
          res.end(text)
        })
      },
    }, {
      name: 'shprotify:local-search-hmr',
      apply: 'serve',
      enforce: 'pre',
      resolveId(id) {
        // VitePress 1.6 resolves the bare import but accepts HMR by URL.
        // Point that URL at the same virtual module for Vite 6.
        if (id === '/@localSearchIndex') return id
      },
    }],
  },
  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: base + 'logo.svg' }],
    ['meta', { name: 'theme-color', content: '#0c0c0d' }],
  ],
  locales: {
    root: {
      label: 'English', lang: 'en',
      themeConfig: {
        ...navigation(false),
        outline: { level: [2, 3], label: 'On this page' },
        footer: { message: 'Shprotify documentation', copyright: 'GPL-3.0-only' },
      },
    },
    ru: {
      label: 'Русский', lang: 'ru',
      description: 'Музыкальный сервис с открытым исходным кодом для вашего сервера.',
      themeConfig: {
        ...navigation(true),
        outline: { level: [2, 3], label: 'На этой странице' },
        docFooter: { prev: 'Назад', next: 'Далее' },
        sidebarMenuLabel: 'Навигация',
        returnToTopLabel: 'Наверх',
        skipToContentLabel: 'К содержимому',
        langMenuLabel: 'Язык',
        darkModeSwitchLabel: 'Тема',
        lightModeSwitchTitle: 'Светлая тема',
        darkModeSwitchTitle: 'Тёмная тема',
        editLink: {
          pattern: 'https://github.com/MOIS3Y/shprotify/edit/main/docs/:path',
          text: 'Изменить на GitHub',
        },
        footer: { message: 'Документация Shprotify', copyright: 'GPL-3.0-only' },
      },
    },
  },
  themeConfig: {
    logo: '/logo.svg',
    siteTitle: 'Shprotify',
    socialLinks: [{ icon: 'github', link: 'https://github.com/MOIS3Y/shprotify' }],
    editLink: {
      pattern: 'https://github.com/MOIS3Y/shprotify/edit/main/docs/:path',
      text: 'Edit on GitHub',
    },
    search: {
      provider: 'local',
      options: {
        locales: {
          ru: {
            translations: {
              button: { buttonText: 'Поиск', buttonAriaLabel: 'Поиск по документации' },
              modal: {
                noResultsText: 'Ничего не найдено',
                resetButtonTitle: 'Сбросить поиск',
                displayDetails: 'Показать подробности',
                footer: { selectText: 'выбрать', navigateText: 'переместиться', closeText: 'закрыть' },
              },
            },
          },
        },
      },
    },
  },
  markdown: { lineNumbers: false },
})
