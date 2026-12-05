import { describe, expect, it, vi } from 'vitest'

import { pressesSpace, releasePointerFocus } from '@/lib/keyboard'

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

describe('releasePointerFocus', () => {
  it('drops the focus a click left on a control but keeps keyboard focus and typing', () => {
    const click = document.createElement('button')
    const keyboard = document.createElement('button')
    const field = document.createElement('textarea')
    document.body.append(click, keyboard, field)
    vi.spyOn(click, 'matches').mockReturnValue(false)
    vi.spyOn(keyboard, 'matches').mockReturnValue(true)

    click.focus()
    releasePointerFocus()
    expect(document.activeElement).toBe(document.body)

    // `keyboardFocused` is set by the `focusin` listener, which reads `:focus-visible`.
    keyboard.focus()
    releasePointerFocus()
    expect(document.activeElement).toBe(keyboard)

    field.focus()
    releasePointerFocus()
    expect(document.activeElement).toBe(field)
    click.remove()
    keyboard.remove()
    field.remove()
  })
})
