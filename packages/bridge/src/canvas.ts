'use client'

import {
  commands,
  type BrushPoint,
  type CanvasPagePreparation,
  type Point,
  type TextWarp,
  type TransformFrame,
} from './protocol'

export type CanvasColor = [number, number, number, number]
export type CanvasStrokeKind = 'paint' | 'erase' | 'inpaint' | 'restore' | 'clone'
export type WorkspaceColor = [number, number, number]

export interface CanvasStroke {
  /** The page it is drawn on; refused if the canvas shows another. */
  page: string
  kind: CanvasStrokeKind
  layer: string | null
  point: BrushPoint
  color?: CanvasColor
  /** For `clone`: from a painted point to the point it copies, in whole page pixels. */
  offset?: [number, number]
}

export interface Canvas {
  resize(width: number, height: number, dpr: number, background: WorkspaceColor): void
  setView(zoom: number, translation: [number, number]): void
  stageManifest(manifest: Uint8Array): { token: number; missing: string[] }
  installResource(resource: string, packet: Uint8Array): Promise<void>
  hasActiveManifest(manifest: Uint8Array): boolean
  activateFrame(token: number): boolean
  activatePage(page: string, expectedRevision: number): boolean
  cacheFrame(token: number, page: string): boolean
  clear(): void
  previewOpacity(element: string, opacity: number | null): void
  beginTransform(elements: TransformFrame[]): void
  updateTransform(elements: TransformFrame[]): void
  finishTransform(): void
  cancelTransform(): void
  /** Previews the text of `element` bent by `mesh`; the page image is untouched. */
  beginWarp(element: string, mesh: TextWarp): void
  updateWarp(mesh: TextWarp): void
  /** Ends the drag. Returns false when the mesh never changed. */
  finishWarp(): boolean
  cancelWarp(): void
  /** Starts a stroke and returns what names it to `settleStroke`. */
  beginStroke(stroke: CanvasStroke): number
  extendStroke(points: BrushPoint[]): void
  /** Releases the stroke being drawn; it stays visible until it is settled. */
  finishStroke(): void
  cancelStroke(): void
  /**
   * Ends the preview of a released stroke: once the frame shows `revision`, the one that
   * saved it, or at once for `null`.
   */
  settleStroke(stroke: number, revision: number | null): void
  sampleColor(point: Point): Promise<CanvasColor>
  dispose(): void
}

interface CanvasTransformFrame {
  element: string
  frame: {
    x: number
    y: number
    width: number
    height: number
    angleDegrees: number
  }
}

interface CanvasHandle {
  resize(width: number, height: number, dpr: number, background: Uint8Array): void
  setView(zoom: number, translationX: number, translationY: number): void
  stageManifest(manifest: Uint8Array): { token: number; missing: string[] }
  installResource(resource: string, packet: Uint8Array): Promise<void>
  activateFrame(token: number): boolean
  activatePage(page: string, expectedRevision: bigint): boolean
  cacheFrame(token: number): boolean
  clear(): void
  previewOpacity(element: string, opacity: number | null): void
  beginTransform(elements: CanvasTransformFrame[]): void
  updateTransform(sequence: number, elements: CanvasTransformFrame[]): void
  finishTransform(): unknown
  cancelTransform(): void
  beginWarp(element: string, mesh: TextWarp): void
  updateWarp(sequence: number, mesh: TextWarp): void
  finishWarp(): unknown
  cancelWarp(): void
  beginStroke(
    page: string,
    kind: CanvasStrokeKind,
    layer: string | null,
    point: BrushPoint,
    color: Uint8Array,
    offsetX: number,
    offsetY: number,
  ): number
  extendStroke(points: BrushPoint[]): void
  finishStroke(): void
  cancelStroke(): void
  settleStroke(stroke: number, revision: bigint | undefined): void
  sampleColor(x: number, y: number): Promise<Uint8Array>
  setDeviceLostCallback(callback: ((reason: string) => void) | null): void
  dispose(): void
  free(): void
}

interface CanvasModule {
  default(): Promise<unknown>
  createCanvas(element: HTMLCanvasElement): Promise<CanvasHandle>
}

let modulePromise: Promise<CanvasModule> | null = null
let activeCanvas: Canvas | null = null
let prefetchGeneration = 0
let canvasCount = 0

/**
 * What a canvas does once disposed. Effects, listeners and saves that outlive it still
 * hold it, and a call into the freed wasm handle throws.
 */
const disposedCanvas: Canvas = {
  resize: () => {},
  setView: () => {},
  stageManifest: () => ({ token: 0, missing: [] }),
  installResource: () => Promise.resolve(),
  hasActiveManifest: () => false,
  activateFrame: () => false,
  activatePage: () => false,
  cacheFrame: () => false,
  clear: () => {},
  previewOpacity: () => {},
  beginTransform: () => {},
  updateTransform: () => {},
  finishTransform: () => {},
  cancelTransform: () => {},
  beginWarp: () => {},
  updateWarp: () => {},
  finishWarp: () => false,
  cancelWarp: () => {},
  beginStroke: () => 0,
  extendStroke: () => {},
  finishStroke: () => {},
  cancelStroke: () => {},
  settleStroke: () => {},
  sampleColor: () => Promise.reject(new Error('The canvas is closed.')),
  dispose: () => {},
}

export async function createCanvas(
  element: HTMLCanvasElement,
  onDeviceLost: (reason: string) => void,
): Promise<Canvas> {
  // `canvas:` lines reach koharu.log: a creation that never finishes shows as a
  // "creating" line without a "created" one.
  const id = ++canvasCount
  console.info(`canvas: creating #${id}`)
  const module = await loadCanvasModule()
  const canvas = await module.createCanvas(element)
  console.info(`canvas: created #${id}`)
  let transformSequence = 0
  let warpSequence = 0
  let stagedManifest: { token: number; bytes: Uint8Array } | null = null
  let activeManifest: Uint8Array | null = null
  const cachedManifests = new Map<string, Uint8Array>()
  canvas.setDeviceLostCallback((reason) => {
    console.warn(`canvas: device lost #${id}: ${reason}`)
    onDeviceLost(reason)
  })

  const adapter: Canvas = {
    resize: (width, height, dpr, background) =>
      canvas.resize(width, height, dpr, new Uint8Array([...background, 255])),
    setView: (zoom, translation) => canvas.setView(zoom, translation[0], translation[1]),
    stageManifest: (manifest) => {
      const staged = canvas.stageManifest(manifest)
      stagedManifest = { token: staged.token, bytes: manifest.slice() }
      return staged
    },
    installResource: (resource, packet) => canvas.installResource(resource, packet),
    hasActiveManifest: (manifest) =>
      activeManifest !== null && equalBytes(activeManifest, manifest),
    activateFrame: (token) => {
      const activated = canvas.activateFrame(token)
      if (activated && stagedManifest?.token === token) {
        activeManifest = stagedManifest.bytes
        stagedManifest = null
      }
      return activated
    },
    activatePage: (page, expectedRevision) => {
      const activated = canvas.activatePage(page, BigInt(expectedRevision))
      if (activated) activeManifest = cachedManifests.get(page) ?? null
      return activated
    },
    cacheFrame: (token, page) => {
      const cached = canvas.cacheFrame(token)
      if (stagedManifest?.token === token) {
        if (cached) cachedManifests.set(page, stagedManifest.bytes)
        stagedManifest = null
      }
      return cached
    },
    clear: () => {
      canvas.clear()
      stagedManifest = null
      activeManifest = null
      cachedManifests.clear()
    },
    previewOpacity: (element, opacity) => canvas.previewOpacity(element, opacity),
    beginTransform: (elements) => {
      transformSequence = 0
      canvas.beginTransform(canvasTransformFrames(elements))
    },
    updateTransform: (elements) =>
      canvas.updateTransform(++transformSequence, canvasTransformFrames(elements)),
    finishTransform: () => void canvas.finishTransform(),
    cancelTransform: () => canvas.cancelTransform(),
    beginWarp: (element, mesh) => {
      warpSequence = 0
      canvas.beginWarp(element, mesh)
    },
    updateWarp: (mesh) => canvas.updateWarp(++warpSequence, mesh),
    finishWarp: () => canvas.finishWarp() != null,
    cancelWarp: () => canvas.cancelWarp(),
    beginStroke: (stroke) =>
      canvas.beginStroke(
        stroke.page,
        stroke.kind,
        stroke.layer,
        stroke.point,
        new Uint8Array(stroke.color ?? [0, 0, 0, 0]),
        stroke.offset?.[0] ?? 0,
        stroke.offset?.[1] ?? 0,
      ),
    extendStroke: (points) => canvas.extendStroke(points),
    finishStroke: () => canvas.finishStroke(),
    cancelStroke: () => canvas.cancelStroke(),
    settleStroke: (stroke, revision) =>
      canvas.settleStroke(stroke, revision === null ? undefined : BigInt(revision)),
    sampleColor: async (point) => {
      const color = await canvas.sampleColor(point.x, point.y)
      if (color.length !== 4) throw new Error('The WebGPU canvas returned an invalid color.')
      return [color[0], color[1], color[2], color[3]]
    },
    dispose: () => {
      console.info(`canvas: disposing #${id}`)
      Object.assign(adapter, disposedCanvas)
      try {
        canvas.setDeviceLostCallback(null)
      } finally {
        try {
          canvas.dispose()
        } finally {
          canvas.free()
        }
      }
    },
  }
  return adapter
}

function loadCanvasModule(): Promise<CanvasModule> {
  // @ts-ignore -- wasm-pack output is created by bridge build tasks and absent in clean checkouts.
  modulePromise ??= import('./wasm/koharu_canvas.js')
    .then(async (module) => {
      const canvas = module as CanvasModule
      await canvas.default()
      return canvas
    })
    .catch((error: unknown) => {
      modulePromise = null
      throw error
    })
  return modulePromise
}

export async function fetchCanvasManifest(generation: number): Promise<Uint8Array> {
  return canvasBytesView(await commands.getCanvasManifest(generation))
}

export async function fetchCanvasResource(
  generation: number,
  resource: string,
): Promise<Uint8Array> {
  return canvasBytesView(await commands.getCanvasResource(generation, resource))
}

// Specta exposes CanvasBytes as number[], while its IpcResponse sends an ArrayBuffer at runtime.
function canvasBytesView(bytes: number[] | ArrayBuffer): Uint8Array {
  return new Uint8Array(bytes)
}

function equalBytes(left: Uint8Array, right: Uint8Array): boolean {
  return (
    left.byteLength === right.byteLength && left.every((value, index) => value === right[index])
  )
}

export function activateCanvas(canvas: Canvas): () => void {
  prefetchGeneration++
  activeCanvas = canvas
  return () => {
    if (activeCanvas === canvas) {
      prefetchGeneration++
      activeCanvas = null
    }
  }
}

export function previewCanvasOpacity(element: string, opacity: number | null): void {
  activeCanvas?.previewOpacity(element, opacity)
}

export function showCanvasPage(page: string, expectedRevision: number | null): boolean {
  prefetchGeneration++
  return expectedRevision === null
    ? false
    : (activeCanvas?.activatePage(page, expectedRevision) ?? false)
}

export function cancelCanvasPrefetch(): void {
  prefetchGeneration++
}

export async function prefetchCanvasPages(
  pages: string[],
  onPrepared?: (prepared: CanvasPagePreparation) => void,
) {
  const canvas = activeCanvas
  if (!canvas || pages.length === 0) return []
  const preparedPages: CanvasPagePreparation[] = []
  const generation = ++prefetchGeneration
  const current = () => activeCanvas === canvas && prefetchGeneration === generation
  for (const page of pages) {
    const prepared = await commands.prepareCanvasPage(page)
    if (!current() || prepared === null) return preparedPages
    const revision = prepared.revision
    const manifest = canvasBytesView(await commands.getCanvasPageManifest(page, revision))
    if (!current()) return preparedPages
    const staged = canvas.stageManifest(manifest)
    for (let offset = 0; offset < staged.missing.length; offset += 4) {
      const resources = staged.missing.slice(offset, offset + 4)
      const packets = await Promise.all(
        resources.map(
          async (resource) =>
            [
              resource,
              canvasBytesView(await commands.getCanvasPageResource(page, revision, resource)),
            ] as const,
        ),
      )
      if (!current()) return preparedPages
      await Promise.all(
        packets.map(([resource, packet]) => canvas.installResource(resource, packet)),
      )
    }
    if (!current()) return preparedPages
    if (canvas.cacheFrame(staged.token, page)) {
      preparedPages.push(prepared)
      onPrepared?.(prepared)
    }
  }
  return preparedPages
}

export function workspaceColor(): WorkspaceColor {
  const raw = window
    .getComputedStyle(document.documentElement)
    .getPropertyValue('--workspace-background-rgb')
  const values = raw.trim().split(/\s+/).map(Number)
  if (values.length !== 3 || values.some((value) => !Number.isFinite(value))) {
    return [183, 180, 174]
  }
  return values.map((value) => Math.min(255, Math.max(0, Math.round(value)))) as WorkspaceColor
}

function canvasTransformFrames(elements: TransformFrame[]): CanvasTransformFrame[] {
  return elements.map(({ element, frame }) => ({
    element,
    frame: {
      x: frame.x,
      y: frame.y,
      width: frame.width,
      height: frame.height,
      angleDegrees: frame.angle_degrees,
    },
  }))
}
