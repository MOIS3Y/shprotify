import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

interface Setting {
  path: string
  env: string
  value: string
}

export declare const data: {
  settings: Setting[]
  palettes: Record<string, Record<string, string>>
}

const file = fileURLToPath(new URL('../../examples/shprotify.toml', import.meta.url))

/** Use documented examples, including optional tables, never operator files. */
export default {
  watch: [file],
  load() {
    const source = readFileSync(file, 'utf8')
    const settings: Setting[] = []
    const palettes: Record<string, Record<string, string>> = {}
    for (const [, env, value] of source.matchAll(/^# Env: (SHPROTIFY_\w+)=(.+)$/gm)) {
      const path = env.slice('SHPROTIFY_'.length).toLowerCase().replaceAll('__', '.')
      settings.push({ path, env, value })
    }
    for (const mode of ['light', 'dark']) {
      const section = source.split(`# [web.palette.${mode}]`)[1].split('# ---')[0]
      palettes[mode] = Object.fromEntries(Array.from(
        section.matchAll(/^# (\w+) = "(#\w{6})"/gm),
        ([, name, hex]) => [name, hex],
      ))
      if (!palettes[mode].accent) throw new Error(`Missing ${mode} palette`)
    }
    return { settings, palettes }
  },
}
