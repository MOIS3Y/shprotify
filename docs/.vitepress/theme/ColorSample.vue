<script setup lang="ts">
import { computed, ref } from 'vue'
import { useData } from 'vitepress'
import { data } from '../settings.data'

const { lang } = useData()
const ru = computed(() => lang.value === 'ru')
const mode = ref('dark')
const colors = computed(() => data.palettes[mode.value])
const formats = ['TOML', 'Compose', 'Shell'] as const
const format = ref<typeof formats[number]>('TOML')
const snippet = computed(() => {
  const entries = Object.entries(colors.value)
  if (format.value === 'TOML') {
    return [
      `[web.palette.${mode.value}]`,
      ...entries.map(([key, color]) => `${key} = "${color}"`),
    ].join('\n')
  }
  const prefix = `SHPROTIFY_WEB__PALETTE__${mode.value.toUpperCase()}__`
  return entries.map(([key, color]) => {
    const name = prefix + key.toUpperCase()
    return format.value === 'Compose'
      ? `${name}: '${color}'`
      : `export ${name}='${color}'`
  }).join('\n')
})
</script>

<template>
  <div class="picker">
    <button v-for="(label, name) in { light: 'Latte', dark: 'Mocha' }"
      :key="name" :aria-pressed="mode === name" @click="mode = name">
      {{ label }}
    </button>
  </div>
  <div class="sample" :style="{ background: colors.background, color: colors.text }">
    <div class="track" :style="{ background: colors.surface, borderColor: colors.border }">
      <span class="disc" :style="{ color: colors.accent }">◉</span>
      <div><strong>Midnight Echo</strong>
        <div :style="{ color: colors.muted_text }">Moon Lantern</div>
      </div>
      <span class="play" :style="{ background: colors.action, color: colors.action_text }">
        ▶ {{ ru ? 'Слушать' : 'Play' }}
      </span>
    </div>
    <div class="swatches">
      <span v-for="key in ['accent', 'link', 'success', 'warning', 'danger']"
        :key="key" :style="{ color: colors[key] }">{{ key }}</span>
    </div>
  </div>
  <details class="custom-block details">
    <summary>{{ ru ? 'Показать палитру' : 'Show palette' }} · {{ mode }}</summary>
    <div v-for="(hex, key) in colors" :key="key" class="swatch">
      <span :style="{ background: hex }"></span>{{ key }} <code>{{ hex }}</code>
    </div>
    <div class="picker">
      <button v-for="name in formats" :key="name"
        :aria-pressed="format === name" @click="format = name">
        {{ name }}
      </button>
    </div>
    <textarea readonly spellcheck="false" :value="snippet"
      :aria-label="`web.palette.${mode} · ${format}`" @focus="($event.target as HTMLTextAreaElement).select()" />
  </details>
</template>

<style scoped>
.picker, .track, .swatches, .swatch {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: .75rem;
}
.picker button, .play {
  border-radius: .5rem;
  padding: .3rem .9rem;
  font-weight: 600;
}
.picker button { border: 1px solid var(--color-border); }
.picker [aria-pressed=true] {
  color: var(--color-accent);
  border-color: currentColor;
}
.sample, .track {
  padding: 1rem;
  margin-block: 1rem;
  border-radius: .85rem;
}
.track { border: 1px solid; margin-top: 0; }
.disc { font-size: 2rem; }
.play, code { margin-inline-start: auto; }
.swatches, .swatch { font: .85rem/1.8 var(--vp-font-family-mono); }
.swatch span { width: 1rem; height: 1rem; border-radius: 50%; }
textarea {
  width: 100%;
  height: 10rem;
  padding: .7rem;
  margin-top: 1rem;
  font: .85rem/1.5 var(--vp-font-family-mono);
  background: var(--color-surface);
}
</style>
