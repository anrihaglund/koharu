import { describe, expect, it, vi } from 'vitest'

import { pressesSpace } from '@/lib/keyboard'

describe('pressesSpace', () => {
  it('belongs to a control the keyboard focused, not to one a click focused', () => {
    const keyboard = document.createElement('button')
    const click = document.createElement('button')
    document.body.append(keyboard, click)
    // jsdom has no `:focus-visible`, so state which control the keyboard reached.
    vi.spyOn(keyboard, 'matches').mockReturnValue(true)
    vi.spyOn(click, 'matches').mockReturnValue(false)

    keyboard.focus()
    expect(pressesSpace({ target: keyboard })).toBe(true)
    expect(pressesSpace({ target: click })).toBe(false)

    click.focus()
    expect(pressesSpace({ target: keyboard })).toBe(false)
    expect(pressesSpace({ target: click })).toBe(false)
    keyboard.remove()
    click.remove()
  })
})
