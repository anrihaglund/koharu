// Applies the user's custom Shortcuts-settings labels from
// ./shortcut-labels.json onto the English (en-US) Shortcuts settings page.
// Runs automatically before `dev` and `build` (see packages/koharu/package.json),
// so edits to that file ship with the next release build.
// Only en-US is overridden — the other languages keep their own translations.
// Keys missing from the file keep their current value.
import { readFileSync, writeFileSync } from 'node:fs'

const root = import.meta.dirname
const path = `${root}/packages/koharu/public/locales/en-US/translation.json`

let overrides
try {
  overrides = JSON.parse(readFileSync(`${root}/shortcut-labels.json`, 'utf8'))
} catch (error) {
  console.error(`apply-shortcut-labels: shortcut-labels.json is missing or invalid JSON: ${error}`)
  process.exit(1)
}

const labels = JSON.parse(readFileSync(path, 'utf8'))
let touched = 0
for (const [key, value] of Object.entries(overrides)) {
  if (typeof value !== 'string') continue
  if (!(key in labels.settings.shortcuts)) {
    console.warn(`apply-shortcut-labels: "${key}" is not a known settings.shortcuts key — ignored`)
    continue
  }
  if (labels.settings.shortcuts[key] !== value) {
    labels.settings.shortcuts[key] = value
    touched += 1
  }
}
writeFileSync(path, JSON.stringify(labels, null, 2).replace(/\n/g, '\r\n') + '\r\n')
console.log(`apply-shortcut-labels: ${touched === 0 ? 'no changes' : `${touched} label(s) applied`}`)
