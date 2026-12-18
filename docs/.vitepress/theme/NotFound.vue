<script setup lang="ts">
import { useData, withBase } from 'vitepress'
import HomeTurntable from './HomeTurntable.vue'

const { lang } = useData()
</script>

<template>
  <main class="missing">
    <div class="code" aria-hidden="true">
      <span>4</span>
      <HomeTurntable stopped />
      <span>4</span>
    </div>
    <h1>
      <span class="visually-hidden">404. </span>
      {{ lang === 'ru' ? 'Страница не найдена' : 'Page not found' }}
    </h1>
    <p v-if="lang === 'ru'">
      На этой стороне тишина. Попробуйте найти нужную статью через поиск
      или вернитесь на главную.
    </p>
    <p v-else>
      Nothing playing on this side. Try searching for the article
      or head back to the home page.
    </p>
    <a :href="withBase(lang === 'ru' ? '/ru/' : '/')">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor"
        stroke-width="2" stroke-linecap="round" stroke-linejoin="round"
        aria-hidden="true">
        <path d="M20 12H4m7-7-7 7 7 7" />
      </svg>
      {{ lang === 'ru' ? 'На главную' : 'Back to home' }}
    </a>
  </main>
</template>

<style scoped>
.missing {
  display: grid;
  justify-items: center;
  align-content: center;
  min-height: 68svh;
  padding: 3rem 1.25rem;
  text-align: center;
}

.code {
  position: relative;
  display: flex;
  align-items: center;
  gap: .11em;
  margin-bottom: 2rem;
  font-size: clamp(5rem, 26vw, 14rem);
  line-height: 1;
  font-weight: 750;
  color: var(--color-accent);
}

.code::before {
  content: "";
  position: absolute;
  inset: -35% 0;
  background: radial-gradient(closest-side, var(--vp-c-brand-soft), transparent);
}

.code span {
  position: relative;
}

/* Size the record to the numerals and leave space for the lifted arm. */
.code .turntable {
  width: .84em;
  margin-right: .07em;
}

h1 {
  font-size: clamp(1.5rem, 4vw, 2.25rem);
  letter-spacing: -.035em;
  font-weight: 680;
  line-height: 1.2;
}

p {
  margin: .875rem 0 1.625rem;
  max-width: 46ch;
  line-height: 1.65;
  text-wrap: balance;
  color: var(--color-muted-text);
}

a {
  display: inline-flex;
  align-items: center;
  gap: .5rem;
  padding: .65rem 1.1rem;
  border-radius: .55rem;
  background: var(--color-accent);
  color: var(--color-accent-text);
  font-size: .9375rem;
  font-weight: 600;
}

a:hover {
  background: var(--vp-c-brand-2);
}

a svg {
  width: 1.1rem;
}
</style>
