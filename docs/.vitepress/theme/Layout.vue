<script setup lang="ts">
import { useData } from 'vitepress'
import AgentDocs from './AgentDocs.vue'
import DefaultTheme from 'vitepress/theme'
import NotFound from './NotFound.vue'
import HomeTurntable from './HomeTurntable.vue'

const { page } = useData()
</script>

<template>
  <DefaultTheme.Layout>
    <template #nav-bar-content-before>
      <AgentDocs :key="page.relativePath" />
    </template>
    <template #not-found>
      <NotFound />
    </template>
    <template #home-hero-image>
      <HomeTurntable />
    </template>
  </DefaultTheme.Layout>
</template>
