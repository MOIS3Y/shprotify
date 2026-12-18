<script setup lang="ts">
import DefaultTheme from 'vitepress/theme'
import NotFound from './NotFound.vue'
import HomeTurntable from './HomeTurntable.vue'
</script>

<template>
  <DefaultTheme.Layout>
    <template #not-found>
      <NotFound />
    </template>
    <template #home-hero-image>
      <HomeTurntable />
    </template>
  </DefaultTheme.Layout>
</template>
