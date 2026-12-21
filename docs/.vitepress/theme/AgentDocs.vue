<script setup lang="ts">
import { computed, onUnmounted, ref } from 'vue'
import { useData, withBase } from 'vitepress'

const { page, lang, frontmatter } = useData()
const ru = computed(() => lang.value === 'ru')
const article = computed(() => {
  if (page.value.isNotFound || frontmatter.value.layout === 'home') return
  return withBase('/markdown/' + page.value.relativePath.replace(/^ru\//, ''))
})
const index = withBase('/llms.txt')
const trigger = ref<HTMLButtonElement>()
const status = ref('')
const error = ref('')
let reset: ReturnType<typeof setTimeout>
onUnmounted(() => clearTimeout(reset))

/** Position the native popover below the trigger without tracking scroll. */
function position(event: Event) {
  const panel = event.currentTarget as HTMLElement
  const x = trigger.value?.getBoundingClientRect().left ?? 0
  panel.style.setProperty('--trigger-x', x + 'px')
  status.value = error.value = ''
}

/** Only fetch the public Markdown when copying an article. */
async function copy(path: string) {
  clearTimeout(reset)
  status.value = error.value = ''
  try {
    let text = new URL(path, location.href).href
    if (path !== index) {
      const response = await fetch(path)
      text = await response.text()
      if (!response.ok || !text.startsWith('# ')) throw new Error('Missing Markdown')
    }
    await navigator.clipboard.writeText(text)
    status.value = path
    reset = setTimeout(() => { status.value = '' }, 2200)
  } catch {
    error.value = path
  }
}
</script>

<template>
  <div class="agent-docs">
    <button ref="trigger" class="trigger" type="button" popovertarget="agent-links"
      :aria-label="ru ? 'Документация для ИИ' : 'AI documentation'">
      <svg width="20" height="20" viewBox="0 0 24 24" fill="none"
        stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true">
        <rect x="4" y="7" width="16" height="14" rx="3" />
        <path d="M12 7V3H8M2 14h2m16 0h2M9 13v2m6-2v2" />
      </svg>
      <span>{{ ru ? 'Для ИИ' : 'For AI' }}</span>
      <span class="chevron" aria-hidden="true" />
    </button>
    <div id="agent-links" popover="auto" @beforetoggle="position">
      <button type="button" @click="copy(index)" aria-live="polite">
        <template v-if="status === index">{{ ru ? 'Ссылка скопирована' : 'Link copied' }}</template>
        <template v-else>{{ ru ? 'Скопировать ссылку для ИИ' : 'Copy link for AI' }}</template>
      </button>
      <button v-if="article" type="button" @click="copy(article)" aria-live="polite">
        <template v-if="status === article">{{ ru ? 'Страница скопирована' : 'Page copied' }}</template>
        <template v-else>{{ ru ? 'Скопировать страницу' : 'Copy page' }}</template>
      </button>
      <a v-for="name in ['llms.txt', 'llms-full.txt']" :key="name"
        :href="withBase('/' + name)" target="_blank" rel="noopener">
        {{ ru ? 'Открыть' : 'Open' }} {{ name }} <span aria-hidden="true">↗</span>
      </a>
      <a v-if="error" :href="error" target="_blank" rel="noopener" role="alert">
        {{ ru ? 'Открыть для ручного копирования' : 'Open to copy manually' }}
      </a>
      <p>{{ ru ? 'Статьи для ИИ на английском.' : 'AI documentation is in English.' }}</p>
    </div>
  </div>
</template>

<style scoped>
/* VitePress places the custom slot before the search control. */
:global(.VPNavBar .VPNavBarSearch) {
  order: -1;
  flex-grow: 0;
}
.trigger {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: .45rem;
  width: 40px;
  height: 40px;
  border: 1px solid transparent;
  border-radius: 8px;
  color: var(--color-text);
  font-size: 13px;
  font-weight: 550;
}
.trigger span { display: none; }
.trigger:hover, .agent-docs:has(:popover-open) .trigger {
  border-color: var(--color-accent);
}
#agent-links {
  position: fixed;
  inset: calc(var(--vp-nav-height) - 4px) .75rem auto auto;
  margin: 0;
  padding: .5rem;
  width: min(18rem, 100vw - 1.5rem);
  max-height: calc(100dvh - var(--vp-nav-height));
  background: var(--color-surface);
  color: var(--color-text);
  border: 1px solid var(--color-border);
  border-radius: .75rem;
  box-shadow: var(--vp-shadow-3);
  white-space: normal;
  font-size: .875rem;
  line-height: 1.45;
}
#agent-links :is(button, a) {
  display: flex;
  justify-content: space-between;
  padding: .55rem .65rem;
  width: 100%;
  border-radius: .4rem;
  text-align: left;
}
#agent-links :is(button, a):is(:hover, :focus-visible) {
  color: var(--color-link);
  background: var(--vp-c-brand-soft);
}
#agent-links p {
  margin: .4rem .65rem .2rem;
  padding-top: .65rem;
  border-top: 1px solid var(--color-border);
  color: var(--color-muted-text);
  font-size: .8125rem;
}
@media (min-width: 768px) {
  .agent-docs { margin: 0 auto 0 .5rem; }
  .trigger {
    background: var(--vp-c-bg-alt);
    color: var(--color-muted-text);
  }
  #agent-links {
    left: clamp(.75rem, var(--trigger-x), 100vw - 18.75rem);
    right: auto;
  }
}
@media (min-width: 1152px) {
  .trigger { width: auto; padding: 0 .85rem; }
  .trigger span { display: block; }
  .chevron {
    width: 6px;
    height: 6px;
    border: solid currentColor;
    border-width: 0 1.5px 1.5px 0;
    transform: translateY(-2px) rotate(45deg);
  }
}
</style>
