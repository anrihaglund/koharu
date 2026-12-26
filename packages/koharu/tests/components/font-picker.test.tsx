import { QueryClientProvider } from '@tanstack/react-query'
import { fireEvent, render as testingRender, screen } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'

import { FontPicker } from '@/components/controls/FontPicker'
import { fontsKey, queryClient } from '@/lib/queries'
import type { FontFamily } from '@koharu/bridge/protocol'

import { settle } from '../settle'

function family(name: string, postscript: string): FontFamily {
  return {
    name,
    metadata: {
      primary_script: 'latn',
      scripts: ['latn'],
      languages: ['en'],
      category: null,
      classifications: [],
      use_cases: [],
    },
    sources: ['system'],
    faces: [{ postscript_name: postscript, weight: 400, weight_range: null, style: 'normal' }],
  }
}

const families = [
  family('Alpha Sans', 'AlphaSans-Regular'),
  family('Beta Serif', 'BetaSerif-Regular'),
  family('Gamma Mono', 'GammaMono-Regular'),
]

function renderFontPicker(props: {
  favourites?: string[]
  onToggleFavourite?: (family: string) => void
  onChange?: (family: string) => void
}) {
  return testingRender(
    <QueryClientProvider client={queryClient}>
      <FontPicker
        value='Alpha Sans'
        families={families}
        ariaLabel='Font'
        onChange={vi.fn()}
        {...props}
      />
    </QueryClientProvider>,
  )
}

describe('font picker favourites', () => {
  it('pins starred families to the top of the list and search results', async () => {
    queryClient.setQueryData(fontsKey, families)
    renderFontPicker({ favourites: ['Gamma Mono'], onToggleFavourite: vi.fn() })

    fireEvent.click(screen.getByTestId('type-font-picker'))
    await settle()

    const options = screen.getAllByRole('option')
    expect(options[0]).toHaveAttribute('aria-label', 'Gamma Mono, System')

    fireEvent.change(screen.getByRole('textbox', { name: 'Search fonts' }), {
      target: { value: 'a' },
    })
    await settle()
    const matches = screen.getAllByRole('option')
    expect(matches[0]).toHaveAttribute('aria-label', 'Gamma Mono, System')
  })

  it('toggles a favourite from the star without selecting the font', async () => {
    queryClient.setQueryData(fontsKey, families)
    const onToggleFavourite = vi.fn()
    const onChange = vi.fn()
    renderFontPicker({ onToggleFavourite, onChange })

    fireEvent.click(screen.getByTestId('type-font-picker'))
    await settle()

    fireEvent.click(screen.getByRole('button', { name: 'Add Alpha Sans to favourites' }))
    expect(onToggleFavourite).toHaveBeenCalledWith('Alpha Sans')
    expect(onChange).not.toHaveBeenCalled()
  })
})
