import DefaultTheme from 'vitepress/theme'
import type { Theme } from 'vitepress'

import './styles/palette.css'
import './styles/base.css'
import './styles/home.css'
import './styles/reference.css'
import ApiReference from './ApiReference.vue'
import SchemaDiagrams from './SchemaDiagrams.vue'

export default {
  extends: DefaultTheme,
  enhanceApp({ app }) {
    app.component('ApiReference', ApiReference)
    app.component('SchemaDiagrams', SchemaDiagrams)
  },
} satisfies Theme
