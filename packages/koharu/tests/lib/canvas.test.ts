import { describe, expect, it, vi } from 'vitest'

import {
  activateCanvas,
  createCanvas,
  prefetchCanvasPages,
  previewCanvasOpacity,
  showCanvasPage,
  type Canvas,
} from '@koharu/bridge/canvas'

import * as wasm from '../mocks/koharu_canvas'

const commands = vi.hoisted(() => ({
  prepareCanvasPage: vi.fn(),
  getCanvasPageManifest: vi.fn(),
  getCanvasPageResource: vi.fn(),
}))

vi.mock('@koharu/bridge/protocol', () => ({ commands }))

describe('canvas runtime', () => {
  it('ignores calls once disposed, when the wasm handle is freed', async () => {
    let freed = false
    const use = () => {
      if (freed) throw new Error('null pointer passed to rust')
    }
    const handle = {
      resize: vi.fn(use),
      settleStroke: vi.fn(use),
      cancelTransform: vi.fn(use),
      setDeviceLostCallback: vi.fn(use),
      dispose: vi.fn(use),
      free: vi.fn(() => {
        freed = true
      }),
    }
    vi.spyOn(wasm, 'default').mockResolvedValue(undefined as never)
    vi.spyOn(wasm, 'createCanvas').mockResolvedValue(handle as never)
    const canvas = await createCanvas(document.createElement('canvas'), () => {})

    canvas.dispose()
    canvas.resize(1, 1, 1, [0, 0, 0])
    canvas.settleStroke(1, null)
    canvas.cancelTransform()
    canvas.dispose()

    expect(handle.free).toHaveBeenCalledOnce()
    expect(handle.resize).not.toHaveBeenCalled()
  })

  it('routes inspector previews only to the active canvas', () => {
    const previewOpacity = vi.fn()
    const canvas = { previewOpacity } as unknown as Canvas
    const deactivate = activateCanvas(canvas)

    previewCanvasOpacity('layer', 0.5)
    deactivate()
    previewCanvasOpacity('layer', null)

    expect(previewOpacity).toHaveBeenCalledOnce()
    expect(previewOpacity).toHaveBeenCalledWith('layer', 0.5)
  })

  it('shows a cached page immediately on the active canvas', () => {
    const activatePage = vi.fn(() => true)
    const canvas = { activatePage } as unknown as Canvas
    const deactivate = activateCanvas(canvas)

    expect(showCanvasPage('page', 4)).toBe(true)
    deactivate()

    expect(activatePage).toHaveBeenCalledWith('page', 4)
  })

  it('prepares and installs adjacent page resources before caching the frame', async () => {
    const order: string[] = []
    const prepared = {
      revision: 4,
      page: { id: 'page' },
    }
    commands.prepareCanvasPage.mockResolvedValue(prepared)
    commands.getCanvasPageManifest.mockResolvedValue(new ArrayBuffer(1))
    commands.getCanvasPageResource.mockResolvedValue(new ArrayBuffer(1))
    const canvas = {
      stageManifest: vi.fn(() => ({ token: 7, missing: ['resource'] })),
      installResource: vi.fn(async () => void order.push('resource')),
      cacheFrame: vi.fn(() => {
        order.push('frame')
        return true
      }),
    } as unknown as Canvas
    const deactivate = activateCanvas(canvas)

    const result = await prefetchCanvasPages(['page'])
    deactivate()

    expect(commands.prepareCanvasPage).toHaveBeenCalledWith('page')
    expect(commands.getCanvasPageManifest).toHaveBeenCalledWith('page', 4)
    expect(commands.getCanvasPageResource).toHaveBeenCalledWith('page', 4, 'resource')
    expect(canvas.cacheFrame).toHaveBeenCalledWith(7, 'page')
    expect(order).toEqual(['resource', 'frame'])
    expect(result).toEqual([prepared])
  })

  it('does not expose page data when the frame was rejected by the cache', async () => {
    commands.prepareCanvasPage.mockResolvedValue({ revision: 4, page: { id: 'page' } })
    commands.getCanvasPageManifest.mockResolvedValue(new ArrayBuffer(1))
    const canvas = {
      stageManifest: vi.fn(() => ({ token: 7, missing: [] })),
      cacheFrame: vi.fn(() => false),
    } as unknown as Canvas
    const deactivate = activateCanvas(canvas)

    const result = await prefetchCanvasPages(['page'])
    deactivate()

    expect(result).toEqual([])
  })

  it('reports each page as soon as its frame is cached', async () => {
    const preparations = [
      { revision: 4, page: { id: 'first' } },
      { revision: 4, page: { id: 'second' } },
    ]
    commands.prepareCanvasPage.mockImplementation(async (page: string) =>
      preparations.find((candidate) => candidate.page.id === page),
    )
    commands.getCanvasPageManifest.mockResolvedValue(new ArrayBuffer(1))
    const canvas = {
      stageManifest: vi.fn(() => ({ token: 7, missing: [] })),
      cacheFrame: vi.fn(() => true),
    } as unknown as Canvas
    const deactivate = activateCanvas(canvas)
    const reported: string[] = []

    const result = await prefetchCanvasPages(['first', 'second'], (prepared) =>
      reported.push(prepared.page.id),
    )
    deactivate()

    expect(reported).toEqual(['first', 'second'])
    expect(result).toEqual(preparations)
  })
})
