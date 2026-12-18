<template>
  <div class="turntable" :class="{ stopped }" aria-hidden="true">
    <div class="record">
      <svg viewBox="0 0 96 96">
        <use :href="withBase('/logo.svg#wave')" />
      </svg>
    </div>
    <svg class="tonearm" viewBox="0 0 212 212" fill="currentColor">
      <g>
        <circle cx="212" cy="28" r="15" />
        <circle cx="212" cy="28" r="11" fill="black" />
        <path d="M212 28L196 90L169 117" fill="none"
          stroke="currentColor" stroke-width="6" />
        <circle cx="212" cy="28" r="6" />
        <rect x="158" y="109" width="28" height="14" rx="2"
          transform="rotate(-45 172 116)" fill="var(--color-accent)" />
      </g>
    </svg>
  </div>
</template>

<script setup lang="ts">
import { withBase } from 'vitepress'

defineProps<{ stopped?: boolean }>()
</script>

<style scoped>
/* The player artwork is decorative here. Only the disc and arm move. */
.turntable {
  --groove: color-mix(in srgb, var(--color-accent) 32%, black);
  position: relative;
  width: min(30vw, 22rem);
  aspect-ratio: 1;
}

.record {
  position: absolute;
  inset: 2%;
  display: grid;
  place-items: center;
  border-radius: 50%;
  background:
    repeating-radial-gradient(circle 4px,
      transparent 0 52%, var(--groove) 68% 80%, transparent 100%),
    repeating-conic-gradient(from 25deg,
      black 0deg 60deg, var(--groove) 99deg, black 136deg 180deg);
  box-shadow: inset 0 0 0 1px var(--groove), 0 0 2rem #0002;
}

.record svg {
  width: 38%;
  padding: 8%;
  border-radius: 50%;
  color: var(--color-accent-text);
  fill: var(--color-accent);
  background: var(--color-accent);
  outline: 1px solid var(--groove);
  outline-offset: -4px;
}

.tonearm {
  position: relative;
  width: 100%;
  overflow: visible;
  color: light-dark(#888, var(--color-text));
  filter: drop-shadow(1px 3px 2px #0006);
}

@media (max-width: 959px) {
  .turntable { width: clamp(9rem, 44vw, 14rem); }
}

.tonearm g {
  transform-origin: 212px 28px;
}

.stopped .tonearm g {
  transform: rotate(-32deg);
}

@media (prefers-reduced-motion: no-preference) {
  .tonearm g {
    animation: lower-arm .8s ease-in-out both;
  }

  .record {
    animation: spin 12s .8s linear infinite;
  }

  .stopped .tonearm g {
    animation: lower-arm .8s ease-in-out reverse;
  }

  .stopped .record {
    animation: spin 1.8s ease-out;
  }
}

@keyframes lower-arm {
  from { transform: rotate(-32deg); }
  to { transform: rotate(0); }
}

@keyframes spin {
  to { transform: rotate(1turn); }
}
</style>
