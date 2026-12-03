import { describe, expect, it } from 'vitest'

import { queryClient } from '@/lib/queries'

describe('queryClient', () => {
  it('runs commands while the browser reports no network', () => {
    const options = queryClient.getDefaultOptions()
    expect(options.queries?.networkMode).toBe('always')
    expect(options.mutations?.networkMode).toBe('always')
  })
})
