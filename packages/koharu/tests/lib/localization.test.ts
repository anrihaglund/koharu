import { describe, expect, it } from 'vitest'

import { resources } from '@/lib/i18n'
import { orderedLanguageChoices } from '@/lib/translation'

function strings(value: object, prefix = ''): Array<[string, string]> {
  return Object.entries(value).flatMap(([key, item]) => {
    const path = prefix ? `${prefix}.${key}` : key
    return typeof item === 'string' ? [[path, item]] : strings(item, path)
  })
}

function placeholders(value: string): string[] {
  return Array.from(value.matchAll(/{{\s*([^},\s]+).*?}}/g), ([, name]) => name).sort()
}

describe('editor localization', () => {
  it('preserves interpolation variables and valid text in the locale', () => {
    const english = new Map(strings(resources['en-US'].translation))

    for (const [locale, resource] of Object.entries(resources)) {
      for (const [key, value] of strings(resource.translation)) {
        expect(value.trim(), `${locale}: ${key}`).not.toBe('')
        expect(placeholders(value), `${locale}: ${key}`).toEqual(
          placeholders(english.get(key) ?? ''),
        )
        expect(value, `${locale}: ${key}`).not.toMatch(/[ÃƒÃ‚]|Ã¢(?:â‚¬|â„¢|Å“)|Ã¯Â¿Â½|ï¿½/)
      }
    }
  })

  it('distinguishes a font origin from source text', () => {
    for (const [locale, resource] of Object.entries(resources)) {
      expect(resource.translation.fontPicker.source, locale).not.toBe(
        resource.translation.inspector.source,
      )
    }
  })

  it('orders language choices by their displayed name without mutating the source', () => {
    const languages = [
      { tag: 'ja-JP', name: 'Japanese' },
      { tag: 'zh-CN', name: 'Simplified Chinese' },
      { tag: 'en-US', name: 'English' },
      { tag: 'de-DE', name: 'German' },
    ]

    expect(orderedLanguageChoices(languages).map((language) => language.name)).toEqual([
      'English',
      'German',
      'Japanese',
      'Simplified Chinese',
    ])
    expect(languages.map((language) => language.name)).toEqual([
      'Japanese',
      'Simplified Chinese',
      'English',
      'German',
    ])
  })
})
