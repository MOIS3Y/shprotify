<script setup lang="ts">
import { computed, ref } from 'vue'
import { useData } from 'vitepress'
import { data } from '../settings.data'

const { lang } = useData()
const query = ref('')
const ru = computed(() => lang.value === 'ru')
const matches = computed(() => data.settings.filter(({ path, env }) =>
  `${path} ${env}`.toLowerCase().includes(query.value.toLowerCase().trim()),
))
</script>

<template>
  <label for="setting" class="api-filter-label">
    {{ ru ? 'Параметр или переменная окружения' : 'Setting or environment variable' }}
  </label>
  <input id="setting" v-model="query" type="search" class="api-filter"
    placeholder="scan_interval_seconds">
  <p role="status">{{ ru ? 'Параметров' : 'Settings' }}: {{ matches.length }}</p>
  <div v-for="item in matches" :key="item.path" class="setting">
    <strong>{{ item.path }}</strong>
    <code>{{ item.env }}={{ item.value }}</code>
  </div>
</template>

<style scoped>
.setting {
  border-top: 1px solid var(--color-border);
  overflow-wrap: anywhere;
  padding: .8rem 0;
}
.setting strong { display: block; }
</style>
