import { QueryClientProvider } from '@tanstack/react-query'
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { CanvasWorkspace } from '@/components/editor/CanvasWorkspace'
import { pageKey, pagesKey, projectKey, queryClient } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import { commands, type Layer } from '@koharu/bridge/protocol'
import { TooltipProvider } from '@koharu/ui/components/tooltip'

import { settle } from '../settle'

const canvas = vi.hoisted(() => ({
  resize: vi.fn(),
  setView: vi.fn(),
  stageManifest: vi.fn(),
  installResource: vi.fn(),
  activateFrame: vi.fn(),
  activatePage: vi.fn(),
  clear: vi.fn(),
  previewOpacity: vi.fn(),
  beginTransform: vi.fn(),
  updateTransform: vi.fn(),
  finishTransform: vi.fn(),
  cancelTransform: vi.fn(),
  beginWarp: vi.fn(),
  updateWarp: vi.fn(),
  finishWarp: vi.fn(),
  cancelWarp: vi.fn(),
  beginStroke: vi.fn(() => 7),
  extendStroke: vi.fn(),
  finishStroke: vi.fn(),
  cancelStroke: vi.fn(),
  settleStroke: vi.fn(),
  sampleColor: vi.fn(),
  dispose: vi.fn(),
}))

const canvasState = vi.hoisted(() => ({
  canvas,
  error: null as Error | null,
  generation: 1 as number | null,
  hasFrame: true,
  retry: vi.fn(),
  status: 'ready' as 'loading' | 'switching' | 'ready' | 'recovering' | 'error',
}))
const prefetchCanvasPages = vi.hoisted(() => vi.fn(async () => []))

vi.mock('@/components/editor/useCanvas', () => ({
  useCanvas: () => canvasState,
}))
vi.mock('@koharu/bridge/canvas', () => ({
  prefetchCanvasPages,
  workspaceColor: () => [245, 245, 245],
}))

const layer: Layer = {
  type: 'image',
  id: 'element',
  parent: 'page',
  geometry: {
    points: [
      { x: 10, y: 20 },
      { x: 110, y: 20 },
      { x: 110, y: 70 },
      { x: 10, y: 70 },
    ],
  },
  visibility: { visible: true, opacity: 1 },
  image: 'image',
}

const paintLayer: Layer = {
  type: 'raster',
  id: 'paint',
  parent: 'page',
  visibility: { visible: true, opacity: 1 },
  image: 'paint-image',
  name: 'Paint 1',
  kind: 'paint',
}

let nextAnimationFrame = 1
let animationFrames = new Map<number, FrameRequestCallback>()

beforeEach(() => {
  nextAnimationFrame = 1
  animationFrames = new Map()
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => {
    const frame = nextAnimationFrame++
    animationFrames.set(frame, callback)
    return frame
  })
  vi.stubGlobal('cancelAnimationFrame', (frame: number) => animationFrames.delete(frame))
  canvasState.error = null
  canvasState.generation = 1
  canvasState.hasFrame = true
  canvasState.status = 'ready'
  prefetchCanvasPages.mockClear()
})

afterEach(() => vi.unstubAllGlobals())

function installProject() {
  const page = {
    id: 'page',
    label: 'Page',
    size: { width: 1000, height: 1000 },
    layers: [layer],
  }
  queryClient.setQueryData(projectKey, {
    name: 'Book',
    revision: 1,
    active_page: 'page',
    can_undo: false,
    can_redo: false,
  })
  queryClient.setQueryData(pagesKey, [])
  queryClient.setQueryData(pageKey, page)
  useKoharuStore.setState({ selectedLayers: [], tool: 'select' })
  useKoharuStore.setState({
    canvasPage: 'page',
    canvasRevision: 1,
    canvasGeneration: 1,
    canvasSize: [1000, 1000],
  })
}

function renderWorkspace() {
  render(
    <QueryClientProvider client={queryClient}>
      <TooltipProvider>
        <CanvasWorkspace />
      </TooltipProvider>
    </QueryClientProvider>,
  )
  const surface = screen.getByLabelText('Koharu canvas')
  Object.defineProperty(surface, 'getBoundingClientRect', {
    value: () => ({ x: 10, y: 20, width: 800, height: 600 }),
  })
  return surface
}

describe('canvas interaction adapter', () => {
  it('leaves a letter held with Ctrl, Meta or Alt alone', () => {
    installProject()
    renderWorkspace()

    // Ctrl+Y is how much of Windows redoes, and Y is the texture brush.
    fireEvent.keyDown(window, { key: 'y', ctrlKey: true })
    fireEvent.keyDown(window, { key: 'b', metaKey: true })
    fireEvent.keyDown(window, { key: 'e', altKey: true })
    expect(useKoharuStore.getState().tool).toBe('select')

    fireEvent.keyDown(window, { key: 'b' })
    expect(useKoharuStore.getState().tool).toBe('draw')
  })

  it('prefetches only after the authoritative canvas page and generation are active', async () => {
    installProject()
    queryClient.setQueryData(pagesKey, [
      {
        id: 'page',
        label: 'Page',
        size: { width: 1000, height: 1000 },
        source_asset: null,
        layer_count: 1,
      },
      {
        id: 'next',
        label: 'Next',
        size: { width: 1000, height: 1000 },
        source_asset: null,
        layer_count: 1,
      },
    ])
    useKoharuStore.setState({ canvasPage: 'previous' })
    renderWorkspace()

    await Promise.resolve()
    expect(prefetchCanvasPages).not.toHaveBeenCalled()

    act(() => useKoharuStore.setState({ canvasPage: 'page' }))
    await waitFor(() =>
      expect(prefetchCanvasPages).toHaveBeenCalledWith(['next'], expect.any(Function)),
    )
  })

  it('renders an accessible browser canvas and keeps camera updates local', async () => {
    installProject()
    const surface = renderWorkspace()
    expect(screen.getByTestId('webgpu-canvas')).toBeInstanceOf(HTMLCanvasElement)

    fireEvent.wheel(surface, { clientX: 100, clientY: 100, deltaY: 4 })
    fireEvent.wheel(surface, { clientX: 100, clientY: 100, deltaY: 6 })

    await waitFor(() => expect(canvas.setView).toHaveBeenLastCalledWith(1, [0, -10]))
  })

  it('resizes the brush on shift+wheel over brush tools and pans horizontally on alt+wheel otherwise', async () => {
    installProject()
    useKoharuStore.setState({ tool: 'draw', brush: { diameter: 48, color: '#FFFFFF' } })
    const surface = renderWorkspace()
    canvas.setView.mockClear()

    fireEvent.wheel(surface, { clientX: 100, clientY: 100, deltaY: -4, shiftKey: true })
    expect(useKoharuStore.getState().brush.diameter).toBe(52)
    expect(canvas.setView).not.toHaveBeenCalled()

    act(() => {
      useKoharuStore.setState({ tool: 'select' })
    })
    fireEvent.wheel(surface, { clientX: 100, clientY: 100, deltaY: -4, altKey: true })
    await waitFor(() => expect(canvas.setView).toHaveBeenLastCalledWith(1, [4, 0]))
  })

  it('honors disabled and rebound wheel gestures', async () => {
    installProject()
    useKoharuStore.setState({ tool: 'draw', brush: { diameter: 48, color: '#FFFFFF' } })
    const surface = renderWorkspace()

    // A rebound brush-size wheel (Alt) resizes; Shift, rebound as the pan key, keeps panning.
    act(() => {
      useKoharuStore.setState({
        gestures: {
          ...useKoharuStore.getState().gestures,
          brush_wheel: { modifier: 'alt', enabled: true },
          pan_horizontal_wheel: { modifier: 'shift', enabled: true },
        },
      })
    })
    fireEvent.wheel(surface, { clientX: 100, clientY: 100, deltaY: -4, altKey: true })
    expect(useKoharuStore.getState().brush.diameter).toBe(52)

    act(() => {
      useKoharuStore.setState({ tool: 'select' })
    })
    fireEvent.wheel(surface, { clientX: 100, clientY: 100, deltaY: -4, shiftKey: true })
    await waitFor(() => expect(canvas.setView).toHaveBeenLastCalledWith(1, [4, 0]))

    // A disabled gesture falls back to plain vertical panning.
    act(() => {
      useKoharuStore.setState({
        gestures: {
          ...useKoharuStore.getState().gestures,
          pan_horizontal_wheel: { modifier: 'shift', enabled: false },
        },
      })
    })
    canvas.setView.mockClear()
    act(() => {
      useKoharuStore.setState({ camera: { zoom: 1, translation: [0, 0], fitted: false } })
    })
    fireEvent.wheel(surface, { clientX: 100, clientY: 100, deltaY: -4, shiftKey: true })
    await waitFor(() => expect(canvas.setView).toHaveBeenLastCalledWith(1, [0, 4]))
  })

  it('skips a disabled key shortcut and applies an enabled one', () => {
    installProject()
    renderWorkspace()

    act(() => {
      useKoharuStore.setState({
        shortcutEnabled: { ...useKoharuStore.getState().shortcutEnabled, draw: false },
        tool: 'select',
      })
    })
    fireEvent.keyDown(window, { key: 'b' })
    expect(useKoharuStore.getState().tool).toBe('select')

    act(() => {
      useKoharuStore.setState({
        shortcutEnabled: { ...useKoharuStore.getState().shortcutEnabled, draw: true },
      })
    })
    fireEvent.keyDown(window, { key: 'b' })
    expect(useKoharuStore.getState().tool).toBe('draw')
  })

  it('runs undo only when its gesture binding is enabled', async () => {
    installProject()
    const undo = vi.spyOn(commands, 'undo').mockResolvedValue(null)
    renderWorkspace()

    fireEvent.keyDown(window, { key: 'z', ctrlKey: true })
    await waitFor(() => expect(undo).toHaveBeenCalledOnce())

    act(() => {
      useKoharuStore.setState({
        gestures: {
          ...useKoharuStore.getState().gestures,
          undo: { modifier: 'ctrl', enabled: false },
        },
      })
    })
    fireEvent.keyDown(window, { key: 'z', ctrlKey: true })
    await settle()
    expect(undo).toHaveBeenCalledOnce()
  })

  it('preserves a manual camera when a newer canvas generation becomes ready', () => {
    installProject()
    renderWorkspace()
    const camera = { zoom: 2, translation: [-120, -80] as [number, number], fitted: false }

    act(() => useKoharuStore.setState({ camera }))
    act(() => {
      canvasState.status = 'switching'
      useKoharuStore.setState({ canvasGeneration: 2 })
    })
    act(() => {
      canvasState.status = 'ready'
      canvasState.generation = 2
      useKoharuStore.setState({ canvasRevision: 2 })
    })

    expect(useKoharuStore.getState().camera).toEqual(camera)
  })

  it('suppresses Alt browser handling while an editor input retains focus', () => {
    installProject()
    renderWorkspace()
    const input = document.createElement('input')
    document.body.append(input)
    input.focus()

    const event = new KeyboardEvent('keydown', { key: 'Alt', bubbles: true, cancelable: true })
    input.dispatchEvent(event)

    expect(event.defaultPrevented).toBe(true)
    input.remove()
  })

  it('announces WebGPU startup failures and offers recovery', () => {
    installProject()
    canvasState.status = 'error'
    canvasState.error = new Error('No compatible WebGPU adapter was found.')
    renderWorkspace()
    expect(screen.getByRole('alert')).toHaveTextContent('WebGPU canvas unavailable')
    expect(screen.getByRole('alert')).toHaveTextContent('No compatible WebGPU adapter was found.')
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }))
    expect(canvasState.retry).toHaveBeenCalledOnce()
  })

  it('previews brush input locally and sends only the durable paint commit to Rust', async () => {
    installProject()
    useKoharuStore.setState({ tool: 'draw', brush: { diameter: 48, color: '#FFFFFF' } })
    const commit = vi
      .spyOn(commands, 'commitPaint')
      .mockResolvedValue({ revision: 2, layer: 'paint' })
    const surface = renderWorkspace()
    expect(surface).toHaveStyle({ cursor: 'none' })

    fireEvent.pointerDown(surface, { button: 0, pointerId: 7, clientX: 30, clientY: 40 })
    fireEvent.pointerMove(surface, { pointerId: 7, clientX: 55, clientY: 65 })
    fireEvent.pointerUp(surface, { pointerId: 7, clientX: 58, clientY: 70 })

    await waitFor(() => expect(commit).toHaveBeenCalledOnce())
    expect(canvas.beginStroke).toHaveBeenCalledWith({
      page: 'page',
      kind: 'paint',
      layer: null,
      point: { x: 20, y: 20, diameter: 48 },
      color: [255, 255, 255, 255],
    })
    expect(canvas.extendStroke).toHaveBeenCalledWith(
      expect.arrayContaining([{ x: 45, y: 45, diameter: 48 }]),
    )
    expect(canvas.finishStroke).toHaveBeenCalledOnce()
    expect(commit).toHaveBeenCalledWith(
      'page',
      null,
      expect.arrayContaining([{ x: 45, y: 45, diameter: 48 }]),
      [255, 255, 255, 255],
    )
  })

  it('resizes the brush within a stroke, without waiting for the pointer to move', async () => {
    installProject()
    useKoharuStore.setState({ tool: 'draw', brush: { diameter: 48, color: '#FFFFFF' } })
    const commit = vi
      .spyOn(commands, 'commitPaint')
      .mockResolvedValue({ revision: 2, layer: 'paint' })
    const surface = renderWorkspace()

    fireEvent.pointerDown(surface, { button: 0, pointerId: 7, clientX: 30, clientY: 40 })
    fireEvent.wheel(surface, { clientX: 30, clientY: 40, deltaY: -4, shiftKey: true })
    act(() => animationFrames.forEach((frame) => frame(0)))
    expect(canvas.extendStroke).toHaveBeenCalledWith([{ x: 20, y: 20, diameter: 52 }])
    fireEvent.pointerUp(surface, { pointerId: 7, clientX: 55, clientY: 65 })

    await waitFor(() => expect(commit).toHaveBeenCalledOnce())
    expect(commit.mock.calls[0][2].map((point) => point.diameter)).toEqual([48, 52, 52])
  })

  const paintSetup = () => {
    installProject()
    useKoharuStore.setState({ tool: 'draw', brush: { diameter: 48, color: '#FFFFFF' } })
    const surface = renderWorkspace()
    const down = (pointerId: number) =>
      fireEvent.pointerDown(surface, { button: 0, pointerId, clientX: 30, clientY: 40 })
    const up = (pointerId: number) =>
      fireEvent.pointerUp(surface, { pointerId, clientX: 30, clientY: 40 })
    return { surface, down, up }
  }

  it.each([
    ['revision', { canvasRevision: 2 }],
    ['generation', { canvasGeneration: 2 }],
  ])('keeps a brush stroke going when the canvas %s changes', async (_name, update) => {
    const commit = vi
      .spyOn(commands, 'commitPaint')
      .mockResolvedValue({ revision: 2, layer: 'paint' })
    const { down, up } = paintSetup()

    down(8)
    act(() => {
      useKoharuStore.setState(update)
    })
    up(8)

    await waitFor(() => expect(commit).toHaveBeenCalledOnce())
    expect(canvas.cancelStroke).not.toHaveBeenCalled()
    await waitFor(() => expect(canvas.settleStroke).toHaveBeenCalledWith(7, 2))
  })

  it('cancels a brush stroke when the tool changes', () => {
    const commit = vi.spyOn(commands, 'commitPaint')
    const { down, up } = paintSetup()

    down(8)
    act(() => {
      useKoharuStore.setState({ tool: 'pan' })
    })
    up(8)

    expect(canvas.cancelStroke).toHaveBeenCalledOnce()
    expect(commit).not.toHaveBeenCalled()
  })

  it('saves strokes drawn while earlier ones are still saving, in order', async () => {
    let finishFirst = () => {}
    const commit = vi
      .spyOn(commands, 'commitPaint')
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            finishFirst = () => resolve({ revision: 2, layer: 'paint' })
          }),
      )
      .mockResolvedValue({ revision: 3, layer: 'paint' })
    const undo = vi.spyOn(commands, 'undo').mockResolvedValue(null)
    const { down, up } = paintSetup()

    down(1)
    up(1)
    await waitFor(() => expect(commit).toHaveBeenCalledOnce())
    // The next frame is loading while the second stroke is drawn.
    canvasState.status = 'switching'
    act(() => {
      useKoharuStore.setState({ canvasGeneration: 2, canvasRevision: 2 })
    })
    down(2)
    up(2)
    fireEvent.keyDown(window, { key: 'z', code: 'KeyZ', ctrlKey: true })
    expect(canvas.beginStroke).toHaveBeenCalledTimes(2)
    expect(commit).toHaveBeenCalledOnce()
    expect(undo).not.toHaveBeenCalled()

    act(() => finishFirst())
    await waitFor(() => expect(undo).toHaveBeenCalledOnce())
    expect(commit).toHaveBeenCalledTimes(2)
    expect(commit.mock.invocationCallOrder[1]).toBeLessThan(undo.mock.invocationCallOrder[0])
  })

  it('drops the preview of a stroke that could not be saved and saves the next', async () => {
    const commit = vi
      .spyOn(commands, 'commitPaint')
      .mockRejectedValueOnce(new Error('disk full'))
      .mockResolvedValue({ revision: 2, layer: 'paint' })
    const { down, up } = paintSetup()

    down(1)
    up(1)
    down(2)
    up(2)

    await waitFor(() => expect(commit).toHaveBeenCalledTimes(2))
    await waitFor(() => expect(canvas.settleStroke).toHaveBeenCalledWith(7, 2))
    expect(canvas.settleStroke).toHaveBeenCalledWith(7, null)
  })

  it('uses rendered text bounds for hit testing and semantic transforms', async () => {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: [
        {
          type: 'text',
          id: 'element',
          parent: 'page',
          geometry: layer.geometry,
          angle_degrees: 0,
          visibility: { visible: true, opacity: 1 },
          content: {
            id: 'content',
            source: { text: 'Source', language: 'en' },
            translation: { text: 'Rendered', language: null },
            role: null,
            source_region: null,
          },
          typography: null,
          layout: 'paragraph',
          automatic_region: null,
        },
      ],
    }))
    useKoharuStore.setState({
      layerFrames: {
        element: { x: 30, y: 40, width: 50, height: 20, angle_degrees: 0 },
      },
    })
    const commit = vi.spyOn(commands, 'commitTransform').mockResolvedValue(2)
    const surface = renderWorkspace()

    fireEvent.pointerDown(surface, { button: 0, pointerId: 9, clientX: 50, clientY: 60 })
    fireEvent.pointerMove(surface, { pointerId: 9, clientX: 70, clientY: 80 })
    fireEvent.pointerUp(surface, { pointerId: 9, clientX: 70, clientY: 80 })

    await waitFor(() => expect(commit).toHaveBeenCalledOnce())
    expect(useKoharuStore.getState().selectedLayers).toEqual(['element'])
    expect(canvas.beginTransform).toHaveBeenCalledWith([
      {
        element: 'element',
        frame: { x: 30, y: 40, width: 50, height: 20, angle_degrees: 0 },
      },
    ])
    expect(canvas.updateTransform).toHaveBeenCalledWith(
      expect.arrayContaining([
        expect.objectContaining({
          element: 'element',
          frame: expect.objectContaining({ x: 50, y: 60 }),
        }),
      ]),
    )
    expect(canvas.finishTransform).toHaveBeenCalledOnce()
    expect(commit).toHaveBeenCalledWith(
      1,
      expect.arrayContaining([
        expect.objectContaining({
          element: 'element',
          frame: expect.objectContaining({ x: 50, y: 60 }),
        }),
      ]),
    )
  })

  it('outlines and selects a hidden text box without offering to edit it', () => {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: [
        {
          type: 'group',
          id: 'texts',
          parent: 'page',
          visibility: { visible: false, opacity: 1 },
          name: 'Text',
          role: 'text',
        },
        {
          type: 'text',
          id: 'element',
          parent: 'texts',
          geometry: layer.geometry,
          angle_degrees: 0,
          visibility: { visible: true, opacity: 1 },
          content: {
            id: 'content',
            source: { text: 'Source', language: 'en' },
            translation: { text: 'Rendered', language: null },
            role: null,
            source_region: null,
          },
          typography: null,
          layout: 'paragraph',
          automatic_region: null,
        },
      ],
    }))
    useKoharuStore.setState({
      layerFrames: { element: { x: 30, y: 40, width: 50, height: 20, angle_degrees: 0 } },
    })
    const surface = renderWorkspace()
    const box = () => document.querySelector<HTMLElement>('[data-element="element"]')!

    fireEvent.pointerMove(surface, { pointerId: 9, clientX: 50, clientY: 60 })
    expect(box().style.border).toContain('var(--canvas-selection)')

    fireEvent.pointerDown(surface, { button: 0, pointerId: 9, clientX: 50, clientY: 60 })
    fireEvent.pointerMove(surface, { pointerId: 9, clientX: 70, clientY: 80 })
    fireEvent.pointerUp(surface, { pointerId: 9, clientX: 70, clientY: 80 })

    expect(useKoharuStore.getState().selectedLayers).toEqual(['element'])
    expect(screen.getByTestId('selection-controls')).toBeInTheDocument()
    expect(document.querySelector('[data-resize-handle]')).toBeNull()
    expect(document.querySelector('[data-warp-point]')).toBeNull()
    expect(canvas.beginTransform).not.toHaveBeenCalled()
  })

  it('bends a selected text layer live by dragging a warp point and saves it once', async () => {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: [
        {
          type: 'text',
          id: 'element',
          parent: 'page',
          geometry: layer.geometry,
          angle_degrees: 0,
          visibility: { visible: true, opacity: 1 },
          content: {
            id: 'content',
            source: { text: 'Source', language: 'en' },
            translation: { text: 'Rendered', language: null },
            role: null,
            source_region: null,
          },
          typography: null,
          layout: 'paragraph',
          automatic_region: null,
        },
      ],
    }))
    useKoharuStore.setState({
      selectedLayers: ['element'],
      layerFrames: { element: { x: 10, y: 20, width: 100, height: 50, angle_degrees: 0 } },
    })
    canvas.finishWarp.mockReturnValue(true)
    const save = vi.spyOn(commands, 'setTextWarp').mockResolvedValue(null)
    renderWorkspace()
    Object.defineProperty(screen.getByTestId('canvas-overlay'), 'getBoundingClientRect', {
      value: () => ({ x: 10, y: 20, width: 800, height: 600 }),
    })

    // Its resize handles lie outside the box, so a dot on a corner is what gets dragged there,
    // and the rotate handle stands clear of them.
    const corner = document.querySelector<HTMLElement>('[data-resize-handle="nw"]')!
    expect(corner.style).toMatchObject({ left: '-20px', top: '-20px', width: '23px' })
    const rotate = document.querySelector<HTMLElement>('[data-rotate-handle]')!
    expect(rotate.style.top).toBe('-32px')

    // A text layer shows a 4x4 grid of points beside its handles, flat until dragged.
    expect(document.querySelectorAll('[data-warp-point]')).toHaveLength(16)
    const point = document.querySelector<HTMLElement>('[data-warp-point="1,1"]')!

    // Drag the point a third of the way in from the top-left corner to half-way across, a fifth down.
    fireEvent.pointerDown(point, { button: 0, pointerId: 12, clientX: 53, clientY: 57 })
    fireEvent.pointerMove(point, { pointerId: 12, clientX: 70, clientY: 50 })
    fireEvent.pointerUp(point, { pointerId: 12, clientX: 70, clientY: 50 })

    await waitFor(() => expect(save).toHaveBeenCalledOnce())
    const start = canvas.beginWarp.mock.calls[0]
    expect(start[0]).toBe('element')
    expect(start[1]).toMatchObject({ columns: 4, rows: 4 })
    expect(canvas.beginTransform).not.toHaveBeenCalled()
    const preview = canvas.updateWarp.mock.calls.at(-1)![0]
    expect(preview.points[5][0]).toBeCloseTo(0.5)
    expect(preview.points[5][1]).toBeCloseTo(0.2)
    // The other points did not move.
    expect(preview.points[0]).toEqual([0, 0])
    expect(canvas.finishWarp).toHaveBeenCalledOnce()
    expect(save).toHaveBeenCalledWith(['element'], preview)
  })

  it('does not save a warp that was dragged and left flat on unwarped text', async () => {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: [
        {
          type: 'text',
          id: 'element',
          parent: 'page',
          geometry: layer.geometry,
          angle_degrees: 0,
          visibility: { visible: true, opacity: 1 },
          content: {
            id: 'content',
            source: { text: 'Source', language: 'en' },
            translation: { text: 'Rendered', language: null },
            role: null,
            source_region: null,
          },
          typography: null,
          layout: 'paragraph',
          automatic_region: null,
        },
      ],
    }))
    useKoharuStore.setState({
      selectedLayers: ['element'],
      layerFrames: { element: { x: 10, y: 20, width: 100, height: 50, angle_degrees: 0 } },
    })
    const save = vi.spyOn(commands, 'setTextWarp').mockResolvedValue(null)
    renderWorkspace()
    Object.defineProperty(screen.getByTestId('canvas-overlay'), 'getBoundingClientRect', {
      value: () => ({ x: 10, y: 20, width: 800, height: 600 }),
    })
    const point = document.querySelector<HTMLElement>('[data-warp-point="2,1"]')!

    // Press and release on the point's own spot: the mesh never leaves the even grid.
    fireEvent.pointerDown(point, { button: 0, pointerId: 13, clientX: 87, clientY: 57 })
    fireEvent.pointerUp(point, { pointerId: 13, clientX: 87, clientY: 57 })

    expect(canvas.cancelWarp).toHaveBeenCalledOnce()
    expect(canvas.finishWarp).not.toHaveBeenCalled()
    expect(save).not.toHaveBeenCalled()
  })

  it('samples with the texture brush first, then paints the sample', async () => {
    installProject()
    useKoharuStore.setState({ tool: 'texture_brush', textureReady: false, textureTarget: null })
    const sample = vi.spyOn(commands, 'sampleTexture').mockResolvedValue(null)
    const paint = vi
      .spyOn(commands, 'paintTexture')
      .mockResolvedValue({ revision: 2, layer: 'element' })
    const surface = renderWorkspace()
    const dab = (pointerId: number) => {
      fireEvent.pointerDown(surface, { button: 0, pointerId, clientX: 60, clientY: 70 })
      fireEvent.pointerUp(surface, { pointerId, clientX: 60, clientY: 70 })
    }

    dab(21)
    await waitFor(() => expect(useKoharuStore.getState().textureReady).toBe(true))
    expect(sample).toHaveBeenCalledOnce()
    // The overlay goes without waiting for a frame: sampling changes no pixels.
    await waitFor(() => expect(canvas.settleStroke).toHaveBeenCalledWith(7, null))
    expect(paint).not.toHaveBeenCalled()

    dab(22)
    await waitFor(() => expect(paint).toHaveBeenCalledOnce())
    expect(sample).toHaveBeenCalledOnce()
  })

  it('picks the Clone Brush source with a click, then paints from it', async () => {
    installProject()
    useKoharuStore.getState().setTool('clone_brush')
    useKoharuStore.setState({ cloneAligned: true })
    const paint = vi
      .spyOn(commands, 'paintClone')
      .mockResolvedValue({ revision: 2, layer: 'element' })
    const surface = renderWorkspace()
    act(() => useKoharuStore.setState({ camera: { zoom: 1, translation: [0, 0], fitted: false } }))
    const dab = (pointerId: number, clientX: number) => {
      fireEvent.pointerDown(surface, { button: 0, pointerId, clientX, clientY: 70 })
      fireEvent.pointerUp(surface, { pointerId, clientX, clientY: 70 })
    }
    const offsets = () => paint.mock.calls.map(([, , offset]) => offset)

    dab(31, 60)
    expect(canvas.beginStroke).not.toHaveBeenCalled()
    expect(useKoharuStore.getState().cloneSource).toEqual({
      page: 'page',
      at: { x: 50, y: 50 },
      offset: null,
    })
    expect(screen.getByTestId('clone-source')).toBeInTheDocument()

    dab(32, 160)
    expect(canvas.beginStroke).toHaveBeenCalledWith(
      expect.objectContaining({ kind: 'clone', offset: [-100, 0] }),
    )
    // Aligned, a later stroke keeps the first one's offset; off, it starts from the source.
    dab(33, 360)
    act(() => useKoharuStore.getState().setCloneAligned(false))
    dab(34, 360)
    await waitFor(() => expect(paint).toHaveBeenCalledTimes(3))
    expect(offsets()).toEqual([
      [-100, 0],
      [-100, 0],
      [-300, 0],
    ])

    fireEvent.keyDown(window, { key: 's' })
    expect(useKoharuStore.getState().cloneSource).toBeNull()
  })

  it('resizes a selected layer through Koharu selection controls', async () => {
    installProject()
    useKoharuStore.setState({ selectedLayers: ['element'] })
    const commit = vi.spyOn(commands, 'commitTransform').mockResolvedValue(2)
    renderWorkspace()
    Object.defineProperty(screen.getByTestId('canvas-overlay'), 'getBoundingClientRect', {
      value: () => ({ x: 10, y: 20, width: 800, height: 600 }),
    })
    const handle = document.querySelector<HTMLElement>('[data-resize-handle="e"]')!

    fireEvent.pointerDown(handle, { button: 0, pointerId: 10, clientX: 120, clientY: 65 })
    fireEvent.pointerMove(handle, { pointerId: 10, clientX: 140, clientY: 65 })
    fireEvent.pointerUp(handle, { pointerId: 10, clientX: 140, clientY: 65 })

    await waitFor(() => expect(commit).toHaveBeenCalledOnce())
    expect(canvas.beginTransform).toHaveBeenCalledWith([
      { element: 'element', frame: { x: 10, y: 20, width: 100, height: 50, angle_degrees: 0 } },
    ])
    expect(canvas.updateTransform).toHaveBeenCalledWith(
      expect.arrayContaining([
        {
          element: 'element',
          frame: { x: 10, y: 20, width: 120, height: 50, angle_degrees: 0 },
        },
      ]),
    )
    expect(commit).toHaveBeenCalledWith(
      1,
      expect.arrayContaining([
        {
          element: 'element',
          frame: { x: 10, y: 20, width: 120, height: 50, angle_degrees: 0 },
        },
      ]),
    )
  })

  it('targets the selected raster layer with the eraser', async () => {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: [...page.layers, paintLayer],
    }))
    useKoharuStore.setState({ tool: 'eraser', selectedLayers: ['paint'] })
    const commit = vi
      .spyOn(commands, 'commitErase')
      .mockResolvedValue({ revision: 2, layer: 'paint' })
    const surface = renderWorkspace()

    fireEvent.pointerDown(surface, { button: 0, pointerId: 11, clientX: 30, clientY: 40 })
    fireEvent.pointerUp(surface, { pointerId: 11, clientX: 30, clientY: 40 })

    await waitFor(() => expect(commit).toHaveBeenCalledOnce())
    expect(canvas.beginStroke).toHaveBeenCalledWith({
      page: 'page',
      kind: 'erase',
      layer: 'paint',
      point: { x: 20, y: 20, diameter: 48 },
    })
    expect(commit).toHaveBeenCalledWith(
      'page',
      'paint',
      expect.arrayContaining([{ x: 20, y: 20, diameter: 48 }]),
    )
  })

  it.each([
    ['eraser', 'erase', false],
    ['draw', 'restore', true],
  ] as const)('keeps the %s tool on the selected text box', async (tool, kind, restore) => {
    installProject()
    queryClient.setQueryData(pageKey, (page: { layers: Layer[] }) => ({
      ...page,
      layers: [
        {
          type: 'text',
          id: 'element',
          parent: 'page',
          geometry: layer.geometry,
          angle_degrees: 0,
          visibility: { visible: true, opacity: 1 },
          content: {
            id: 'content',
            source: { text: 'Source', language: 'en' },
            translation: { text: 'Rendered', language: null },
            role: null,
            source_region: null,
          },
          typography: null,
          layout: 'paragraph',
          automatic_region: null,
        },
        paintLayer,
      ],
    }))
    useKoharuStore.setState({
      tool,
      selectedLayers: ['element'],
      layerFrames: { element: { x: 10, y: 20, width: 100, height: 50, angle_degrees: 0 } },
    })
    const erase = vi.spyOn(commands, 'eraseText').mockResolvedValue(2)
    const raster = vi.spyOn(commands, restore ? 'commitPaint' : 'commitErase')
    const surface = renderWorkspace()
    // Only the outline is left, so no handle catches the brush.
    expect(screen.getByTestId('selection-controls')).toBeInTheDocument()
    expect(document.querySelector('[data-canvas-control]')).not.toBeInTheDocument()
    // The restoring brush paints no color, so none is offered.
    expect(screen.queryByRole('button', { name: 'Brush color' })).not.toBeInTheDocument()

    fireEvent.pointerDown(surface, { button: 0, pointerId: 31, clientX: 30, clientY: 40 })
    fireEvent.pointerUp(surface, { pointerId: 31, clientX: 30, clientY: 40 })

    await waitFor(() => expect(erase).toHaveBeenCalledOnce())
    expect(canvas.beginStroke).toHaveBeenCalledWith({
      page: 'page',
      kind,
      layer: 'element',
      point: { x: 20, y: 20, diameter: 48 },
    })
    expect(erase).toHaveBeenCalledWith(
      'page',
      'element',
      expect.arrayContaining([{ x: 20, y: 20, diameter: 48 }]),
      restore,
    )
    expect(raster).not.toHaveBeenCalled()
    expect(useKoharuStore.getState().selectedLayers).toEqual(['element'])
  })

  it('resizes by the pointer travel, not by where the handle was grabbed', async () => {
    installProject()
    useKoharuStore.setState({ selectedLayers: ['element'] })
    const commit = vi.spyOn(commands, 'commitTransform').mockResolvedValue(2)
    renderWorkspace()
    Object.defineProperty(screen.getByTestId('canvas-overlay'), 'getBoundingClientRect', {
      value: () => ({ x: 10, y: 20, width: 800, height: 600 }),
    })
    const handle = document.querySelector<HTMLElement>('[data-resize-handle="e"]')!

    // Pressed 12 pixels outside the right edge, then dragged 20 pixels further.
    fireEvent.pointerDown(handle, { button: 0, pointerId: 32, clientX: 132, clientY: 70 })
    fireEvent.pointerMove(handle, { pointerId: 32, clientX: 152, clientY: 70 })
    fireEvent.pointerUp(handle, { pointerId: 32, clientX: 152, clientY: 70 })

    await waitFor(() => expect(commit).toHaveBeenCalledOnce())
    expect(commit).toHaveBeenCalledWith(1, [
      { element: 'element', frame: { x: 10, y: 20, width: 120, height: 50, angle_degrees: 0 } },
    ])
  })

  it('maps the Remove tool to an inpainting mask gesture', async () => {
    installProject()
    useKoharuStore.setState({ tool: 'remove' })
    const commit = vi.spyOn(commands, 'commitInpaint').mockResolvedValue(2)
    const surface = renderWorkspace()

    fireEvent.pointerDown(surface, { button: 0, pointerId: 12, clientX: 30, clientY: 40 })
    fireEvent.pointerUp(surface, { pointerId: 12, clientX: 30, clientY: 40 })

    await waitFor(() => expect(commit).toHaveBeenCalledOnce())
    expect(canvas.beginStroke).toHaveBeenCalledWith({
      page: 'page',
      kind: 'inpaint',
      layer: null,
      point: { x: 20, y: 20, diameter: 48 },
    })
    expect(commit).toHaveBeenCalledWith(
      'page',
      expect.arrayContaining([{ x: 20, y: 20, diameter: 48 }]),
    )
  })

  it('creates a text box only by dragging, never by clicking', async () => {
    installProject()
    useKoharuStore.setState({ tool: 'text' })
    const box = vi
      .spyOn(commands, 'addTextBox')
      .mockResolvedValue({ revision: 3, layer: 'box-text' })
    const surface = renderWorkspace()

    // A click, a click that slid a little and a drag along one line.
    for (const [clientX, clientY] of [
      [30, 40],
      [36, 46],
      [130, 44],
    ]) {
      fireEvent.pointerDown(surface, { button: 0, pointerId: 13, clientX: 30, clientY: 40 })
      fireEvent.pointerUp(surface, { pointerId: 13, clientX, clientY })
    }
    expect(box).not.toHaveBeenCalled()

    fireEvent.pointerDown(surface, { button: 0, pointerId: 14, clientX: 40, clientY: 50 })
    fireEvent.pointerMove(surface, { pointerId: 14, clientX: 140, clientY: 110 })
    fireEvent.pointerUp(surface, { pointerId: 14, clientX: 140, clientY: 110 })
    await waitFor(() => expect(box).toHaveBeenCalledOnce())
    expect(box).toHaveBeenCalledWith({
      x: 30,
      y: 30,
      width: 100,
      height: 60,
      angle_degrees: 0,
    })
  })

  it('keeps what is typed while a new text box is made, instead of running shortcuts', async () => {
    installProject()
    useKoharuStore.setState({ tool: 'text' })
    vi.spyOn(commands, 'addTextBox').mockReturnValue(new Promise(() => {}))
    const surface = renderWorkspace()

    fireEvent.pointerDown(surface, { button: 0, pointerId: 14, clientX: 40, clientY: 50 })
    fireEvent.pointerMove(surface, { pointerId: 14, clientX: 140, clientY: 110 })
    fireEvent.pointerUp(surface, { pointerId: 14, clientX: 140, clientY: 110 })
    for (const key of ['D', 'o', 'x', 'Backspace', ' ', 'v']) {
      fireEvent.keyDown(surface, { key, code: key === ' ' ? 'Space' : '' })
    }
    expect(useKoharuStore.getState().tool).toBe('text')
    expect(useKoharuStore.getState().typeahead).toBe('Do v')

    // Escape gives up, and shortcuts work again.
    fireEvent.keyDown(surface, { key: 'Escape' })
    fireEvent.keyDown(surface, { key: 'v' })
    expect(useKoharuStore.getState().typeahead).toBeNull()
    expect(useKoharuStore.getState().tool).toBe('select')
  })

  it('previews a stroke made with the OCR brush as an inpaint stroke, then reads and cleans just that stroke', async () => {
    installProject()
    useKoharuStore.setState({ tool: 'ocr_brush', jobs: {} })
    const process = vi
      .spyOn(commands, 'addOcrBrush')
      .mockResolvedValue({ revision: 1, layer: 'layer' })
    const commit = vi.spyOn(commands, 'commitInpaint').mockResolvedValue(2)
    const surface = renderWorkspace()

    fireEvent.pointerDown(surface, { button: 0, pointerId: 30, clientX: 40, clientY: 50 })
    fireEvent.pointerMove(surface, { pointerId: 30, clientX: 140, clientY: 110 })
    fireEvent.pointerUp(surface, { pointerId: 30, clientX: 140, clientY: 110 })
    await waitFor(() => expect(process).toHaveBeenCalledOnce())
    expect(canvas.beginStroke).toHaveBeenCalledWith({
      page: 'page',
      kind: 'inpaint',
      layer: null,
      point: { x: 30, y: 30, diameter: 48 },
    })
    expect(process).toHaveBeenCalledWith(
      'page',
      expect.arrayContaining([{ x: 30, y: 30, diameter: 48 }]),
    )
    expect(commit).not.toHaveBeenCalled()
  })

  it.each([
    ['the Pan tool', 'pan', 0],
    ['the middle button, whatever the tool', 'draw', 1],
  ] as const)('drags the view with %s', async (_name, tool, button) => {
    installProject()
    useKoharuStore.setState({ tool })
    const surface = renderWorkspace()
    act(() => useKoharuStore.setState({ camera: { zoom: 1, translation: [0, 0], fitted: false } }))

    fireEvent.pointerDown(surface, { button, pointerId: 40, clientX: 100, clientY: 100 })
    fireEvent.pointerMove(surface, { pointerId: 40, clientX: 130, clientY: 120 })
    fireEvent.pointerUp(surface, { pointerId: 40, clientX: 130, clientY: 120 })

    await waitFor(() => expect(canvas.setView).toHaveBeenLastCalledWith(1, [30, 20]))
    expect(canvas.beginStroke).not.toHaveBeenCalled()
  })

  it('takes the brush color from the pixel the color picker is pressed on', async () => {
    installProject()
    useKoharuStore.setState({
      tool: 'color_picker',
      brush: { diameter: 48, color: '#FFFFFF' },
    })
    canvas.sampleColor.mockResolvedValue([255, 0, 0, 255])
    const surface = renderWorkspace()

    fireEvent.pointerDown(surface, { button: 0, pointerId: 41, clientX: 30, clientY: 40 })

    expect(canvas.sampleColor).toHaveBeenCalledWith({ x: 20, y: 20 })
    await waitFor(() => expect(useKoharuStore.getState().brush.color).toBe('#FF0000'))
  })

  it('saves nothing for a stroke the canvas refuses to start', () => {
    installProject()
    useKoharuStore.setState({ tool: 'remove' })
    canvas.beginStroke.mockImplementationOnce(() => {
      throw new Error('the canvas shows another page')
    })
    const commit = vi.spyOn(commands, 'commitInpaint')
    const surface = renderWorkspace()

    fireEvent.pointerDown(surface, { button: 0, pointerId: 42, clientX: 30, clientY: 40 })
    fireEvent.pointerUp(surface, { pointerId: 42, clientX: 30, clientY: 40 })

    expect(canvas.finishStroke).not.toHaveBeenCalled()
    expect(commit).not.toHaveBeenCalled()
  })

  it('ignores an OCR brush stroke while a job is running', () => {
    installProject()
    useKoharuStore.setState({
      tool: 'ocr_brush',
      jobs: { job: { id: 'job', state: 'running', completed: 0, total: 1 } as never },
    })
    const process = vi.spyOn(commands, 'addOcrBrush')
    const surface = renderWorkspace()

    fireEvent.pointerDown(surface, { button: 0, pointerId: 32, clientX: 40, clientY: 50 })
    fireEvent.pointerUp(surface, { pointerId: 32, clientX: 40, clientY: 50 })
    expect(process).not.toHaveBeenCalled()
  })
})
