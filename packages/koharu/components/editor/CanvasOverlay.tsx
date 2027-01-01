'use client'

import { useMemo, useRef } from 'react'

import { SelectionControls } from '@/components/editor/SelectionControls'
import { effectiveLayerVisibility, expandLayerSelection, isTextLayer } from '@/lib/document'
import { controlFrame, cssFrame, drawnLayer, selectableLayer, type Camera } from '@/lib/geometry'
import { useKoharuStore } from '@/lib/store'
import { identityWarp } from '@/lib/warp'
import type {
  EntityId,
  Frame,
  Page,
  Point,
  TextWarp,
  TransformFrame,
} from '@koharu/bridge/protocol'

interface CanvasOverlayProps {
  page: Page
  selected: EntityId[]
  /** A brush is working on the selection: it is outlined only, so strokes pass through. */
  outlineOnly?: boolean
  hovered: EntityId | null
  frames: Readonly<Record<EntityId, Frame>>
  previews: Readonly<Record<EntityId, Frame>>
  draft: Frame | null
  cursor: Point | null
  brushSize: number
  showBrushCursor: boolean
  /** The Clone Brush's source: a cross marks the page point `at`, or with an `offset`, the
   * point that far from the pointer. */
  clone?: { at: Point; offset: [number, number] | null } | null
  /** The mesh being dragged, shown before the canvas has saved it. */
  warpPreview: TextWarp | null
  onTransformStart: (elements: TransformFrame[]) => void
  onTransformFrame: (elements: TransformFrame[]) => void
  onTransformEnd: () => void
  onWarpStart: (element: EntityId, warp: TextWarp) => void
  onWarpFrame: (warp: TextWarp) => void
  onWarpEnd: () => void
}

export function CanvasOverlay({
  page,
  selected,
  outlineOnly = false,
  hovered,
  frames,
  previews,
  draft,
  cursor,
  brushSize,
  showBrushCursor,
  clone,
  warpPreview,
  onTransformStart,
  onTransformFrame,
  onTransformEnd,
  onWarpStart,
  onWarpFrame,
  onWarpEnd,
}: CanvasOverlayProps) {
  const root = useRef<HTMLDivElement>(null)
  // Subscribed here so a camera change re-renders the overlay alone, not the whole workspace.
  const camera = useKoharuStore((state) => state.camera)
  const expandedSelection = useMemo(
    () => expandLayerSelection(page.layers, selected),
    [page.layers, selected],
  )
  const selectedIds = useMemo(() => new Set(expandedSelection), [expandedSelection])
  const multipleSelected = expandedSelection.length > 1
  const layers = useMemo(
    () =>
      page.layers.flatMap((layer) => {
        // A text box is outlined even while its text is hidden, at full strength.
        const drawn = drawnLayer(page.layers, layer, frames)
        if (!drawn && !isTextLayer(layer)) return []
        const frame = previews[layer.id] ?? controlFrame(layer, frames)
        const opacity = drawn ? effectiveLayerVisibility(page.layers, layer).opacity : 1
        return frame ? [{ layer, frame, drawn, opacity }] : []
      }),
    [page.layers, previews, frames],
  )
  const selectedLayer =
    expandedSelection.length === 1
      ? page.layers.find((layer) => layer.id === expandedSelection[0])
      : undefined
  const selectedTextLayer = selectedLayer && isTextLayer(selectedLayer) ? selectedLayer : undefined
  const selectionControl = multipleSelected
    ? undefined
    : layers.find(({ layer }) => selectedIds.has(layer.id) && selectableLayer(layer))
  // Every selected text layer shows its warp grid: the saved mesh, or a flat one to start from.
  const warp =
    selectedTextLayer &&
    selectionControl?.drawn &&
    selectionControl.layer.id === selectedTextLayer.id
      ? (warpPreview ?? selectedTextLayer.typography?.warp ?? identityWarp())
      : null
  const scale = camera.zoom / window.devicePixelRatio

  return (
    <div
      ref={root}
      data-testid='canvas-overlay'
      className='pointer-events-none absolute inset-0 overflow-hidden'
      aria-hidden
    >
      {layers.map(({ layer, frame, opacity }) => {
        const position = cssFrame(frame, camera)
        const selected = selectedIds.has(layer.id) && selectableLayer(layer)
        const highlighted = !selected && hovered === layer.id
        return (
          <div
            key={layer.id}
            data-element={layer.id}
            className='absolute box-border bg-transparent'
            style={{
              left: position.left,
              top: position.top,
              width: position.width,
              height: position.height,
              transform: `rotate(${position.angle}deg)`,
              transformOrigin: '50% 50%',
              border:
                highlighted || (selected && multipleSelected)
                  ? '1px solid var(--canvas-selection)'
                  : undefined,
              opacity,
              willChange: selected ? 'left, top, width, height, transform' : undefined,
            }}
          />
        )
      })}

      {draft && <DraftOverlay frame={draft} camera={camera} />}
      {showBrushCursor && cursor && (
        <div
          className='absolute rounded-full border border-white/95 shadow-[0_0_0_1px_rgb(0_0_0/0.9),0_1px_3px_rgb(0_0_0/0.45)]'
          style={{
            left: cursor.x / window.devicePixelRatio - (brushSize * scale) / 2,
            top: cursor.y / window.devicePixelRatio - (brushSize * scale) / 2,
            width: brushSize * scale,
            height: brushSize * scale,
          }}
        />
      )}

      {clone && (
        <CloneMark
          {...(clone.offset && cursor
            ? {
                x: cursor.x / window.devicePixelRatio + clone.offset[0] * scale,
                y: cursor.y / window.devicePixelRatio + clone.offset[1] * scale,
              }
            : {
                x: camera.translation[0] / window.devicePixelRatio + clone.at.x * scale,
                y: camera.translation[1] / window.devicePixelRatio + clone.at.y * scale,
              })}
        />
      )}

      {selectionControl && (
        <SelectionControls
          container={root}
          element={selectionControl.layer.id}
          frame={selectionControl.frame}
          camera={camera}
          edgesOnly={Boolean(selectedTextLayer)}
          warp={warp}
          outlineOnly={outlineOnly || !selectionControl.drawn}
          onTransformStart={onTransformStart}
          onTransformFrame={onTransformFrame}
          onTransformEnd={onTransformEnd}
          onWarpStart={onWarpStart}
          onWarpFrame={onWarpFrame}
          onWarpEnd={onWarpEnd}
        />
      )}
    </div>
  )
}

/** A cross, white on black so that it shows on any page. */
function CloneMark({ x, y }: { x: number; y: number }) {
  return (
    <svg
      data-testid='clone-source'
      className='absolute size-[17px] -translate-x-1/2 -translate-y-1/2'
      style={{ left: x, top: y }}
      viewBox='0 0 17 17'
      fill='none'
    >
      <path d='M8.5 0v17M0 8.5h17' stroke='black' strokeWidth='3' />
      <path d='M8.5 0v17M0 8.5h17' stroke='white' />
    </svg>
  )
}

function DraftOverlay({ frame, camera }: { frame: Frame; camera: Camera }) {
  const position = cssFrame(frame, camera)
  return (
    <div
      className='absolute border border-dashed border-primary bg-primary/5'
      style={{
        left: position.left,
        top: position.top,
        width: position.width,
        height: position.height,
        transform: `rotate(${position.angle}deg)`,
      }}
    />
  )
}
