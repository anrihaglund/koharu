import { describe, expect, it } from 'vitest'

import { receiveDownload, useKoharuStore } from '@/lib/store'

describe('editor state', () => {
  it('retains failed downloads until they are dismissed', () => {
    useKoharuStore.setState({ downloads: {} })
    receiveDownload({
      state: 'failed',
      id: 9,
      name: 'weights.bin',
      completed: 0,
      total: 0,
      error: 'network unavailable',
    })
    expect(useKoharuStore.getState().downloads[9]).toMatchObject({
      state: 'failed',
      name: 'weights.bin',
    })

    useKoharuStore.getState().dismissDownload(9)
    expect(useKoharuStore.getState().downloads[9]).toBeUndefined()
  })

  it('counts a finished download until the others running beside it end', () => {
    useKoharuStore.setState({ downloads: {} })
    const running = (id: number) => ({
      state: 'running' as const,
      id,
      name: 'wheel.whl',
      completed: 1,
      total: 10,
      error: null,
    })
    const finished = (id: number) => ({
      state: 'finished' as const,
      id,
      name: null,
      completed: 0,
      total: 0,
      error: null,
    })
    receiveDownload(running(1))
    receiveDownload(running(2))

    receiveDownload(finished(1))
    expect(useKoharuStore.getState().downloads[1]).toMatchObject({ completed: 10, total: 10 })

    receiveDownload(finished(2))
    expect(useKoharuStore.getState().downloads).toEqual({})
  })

  it('defaults paint brush color to pure white (#FFFFFF)', () => {
    expect(useKoharuStore.getState().brush.color).toBe('#FFFFFF')
  })
})
