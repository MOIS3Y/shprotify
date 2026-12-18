<script setup lang="ts">
import { useData, withBase } from 'vitepress'

defineProps<{ screen: 'scan' | 'insights', alt: string }>()
const { lang } = useData()
</script>

<template>
  <!-- CSS selects one resource using the site's theme before hydration. -->
  <div class="app-screen" role="img" :aria-label="alt" :style="{
    '--light-shot': `url(${withBase(`/screens/${screen}-${lang}.webp`)})`,
    '--dark-shot': `url(${withBase(`/screens/${screen}-${lang}-dark.webp`)})`,
  }" />
</template>

<style scoped>
.app-screen {
  aspect-ratio: 1220 / 724;
  background: var(--light-shot) center / cover no-repeat;
  border-radius: .875rem;
  box-shadow: inset 0 0 0 1px var(--color-border);
  margin-block: 1.5rem;
}
.dark .app-screen { background-image: var(--dark-shot); }
</style>
