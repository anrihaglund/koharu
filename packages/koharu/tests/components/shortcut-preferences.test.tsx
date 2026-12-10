import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { useState } from 'react'
import { describe, expect, it } from 'vitest'

import { ShortcutPreferences } from '@/components/preferences/ShortcutPreferences'
import { normalizeShortcuts, type NormalizedShortcutsConfig } from '@/lib/store'

/** Holds the page's value as the settings page does and reports each change. */
function Harness({ onChange }: { onChange: (next: NormalizedShortcutsConfig) => void }) {
  const [value, setValue] = useState(normalizeShortcuts())
  return (
    <ShortcutPreferences
      value={value}
      onChange={(next) => {
        setValue(next)
        onChange(next)
      }}
    />
  )
}

/** Renders the page; `latest()` is the last value it reported. */
function renderPage() {
  let last = normalizeShortcuts()
  render(<Harness onChange={(next) => (last = next)} />)
  return () => last
}

const keyButton = (action: string) => screen.getByRole('button', { name: `${action} shortcut` })

describe('shortcut preferences', () => {
  it('records the next key pressed for a command', async () => {
    const user = userEvent.setup()
    const latest = renderPage()

    await user.click(keyButton('Brush'))
    expect(keyButton('Brush')).toHaveTextContent('Press a key…')
    await user.keyboard('x')

    expect(keyButton('Brush')).toHaveTextContent('X')
    expect(latest().keys.draw).toBe('x')
    expect(latest().enabled.draw).toBe(true)
  })

  it('asks before moving a key another command holds', async () => {
    const user = userEvent.setup()
    const latest = renderPage()

    await user.click(keyButton('Brush'))
    await user.keyboard('v')
    expect(await screen.findByText('Move V to Brush?')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Move' }))

    expect(latest().keys.draw).toBe('v')
    expect(latest().enabled.draw).toBe(true)
    expect(latest().enabled.select).toBe(false)
    expect(keyButton('Select')).toHaveTextContent('None')
  })

  it('leaves the key alone when the move is declined', async () => {
    const user = userEvent.setup()
    const latest = renderPage()

    await user.click(keyButton('Brush'))
    await user.keyboard('v')
    await user.click(await screen.findByRole('button', { name: 'Cancel' }))

    expect(latest().keys.draw).toBe('b')
    expect(latest().enabled.select).toBe(true)
  })

  it('clears a key with Backspace, cancels with Escape and resets everything', async () => {
    const user = userEvent.setup()
    const latest = renderPage()
    const reset = screen.getByRole('button', { name: 'Reset all' })
    expect(reset).toBeDisabled()

    await user.click(keyButton('Eraser'))
    await user.keyboard('{Backspace}')
    expect(latest().enabled.eraser).toBe(false)
    expect(keyButton('Eraser')).toHaveTextContent('None')

    await user.click(keyButton('Pan'))
    await user.keyboard('{Escape}')
    expect(latest().keys.pan).toBe('h')
    expect(keyButton('Pan')).toHaveTextContent('H')

    await user.click(reset)
    expect(latest()).toEqual(normalizeShortcuts())
    expect(keyButton('Eraser')).toHaveTextContent('E')
  })

  it('records a gesture modifier and toggles a fixed trigger', async () => {
    const user = userEvent.setup()
    const latest = renderPage()

    await user.click(keyButton('Undo (+ Z)'))
    expect(keyButton('Undo (+ Z)')).toHaveTextContent('Press Ctrl, Alt or Shift…')
    await user.keyboard('{Alt}')
    expect(latest().undo).toEqual({ modifier: 'alt', enabled: true })
    expect(keyButton('Undo (+ Z)')).toHaveTextContent('Alt')

    expect(keyButton('Delete')).toHaveTextContent('Delete')
    await user.click(keyButton('Delete'))
    expect(latest().delete_layers.enabled).toBe(false)
    expect(keyButton('Delete')).toHaveTextContent('None')
  })

  it('filters the rows by name or key', async () => {
    const user = userEvent.setup()
    renderPage()

    await user.type(screen.getByRole('textbox', { name: 'Search commands' }), 'eras')
    expect(keyButton('Eraser')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Brush shortcut' })).not.toBeInTheDocument()

    await user.clear(screen.getByRole('textbox', { name: 'Search commands' }))
    await user.type(screen.getByRole('textbox', { name: 'Search commands' }), 'zzzz')
    expect(screen.getByText('No command matches.')).toBeInTheDocument()
  })
})
