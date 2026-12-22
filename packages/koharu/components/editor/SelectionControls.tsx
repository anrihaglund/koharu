'use client'

import { useRef, type PointerEvent as ReactPointerEvent, type RefObject } from 'react'

import {
  cssFrame,
  pagePoint,
  resizeFrame,
  rotateFrame,
  type Camera,
  type ResizeHandle,
} from '@/lib/geometry'
import { framePosition, isIdentityWarp, moveWarpPoint, warpLines } from '@/lib/warp'
import type { EntityId, Frame, Point, TextWarp, TransformFrame } from '@koharu/bridge/protocol'

interface SelectionControlsProps {
  container: RefObject<HTMLDivElement | null>
  element: EntityId
  frame: Frame
  camera: Camera
  edgesOnly: boolean
  /** The mesh bending a text layer, drawn with a point to drag at every node. */
  warp: TextWarp | null
  onTransformStart: (elements: TransformFrame[]) => void
  onTransformFrame: (elements: TransformFrame[]) => void
  onTransformEnd: () => void
  onWarpStart: (element: EntityId, warp: TextWarp) => void
  onWarpFrame: (warp: TextWarp) => void
  onWarpEnd: () => void
}

// How far a mesh point may be dragged from the frame, in frame sizes.
const WARP_LIMIT = 3

type ControlGesture =
  | { kind: 'resize'; pointer: number; original: Frame; handle: ResizeHandle }
  | { kind: 'rotate'; pointer: number; original: Frame; start: Point }
  | {
      kind: 'warp'
      pointer: number
      original: Frame
      mesh: TextWarp
      column: number
      row: number
    }

const handles: Array<{
  handle: ResizeHandle
  left: string
  top: string
  cursor: string
}> = [
  { handle: 'nw', left: '0%', top: '0%', cursor: 'nwse-resize' },
  { handle: 'n', left: '50%', top: '0%', cursor: 'ns-resize' },
  { handle: 'ne', left: '100%', top: '0%', cursor: 'nesw-resize' },
  { handle: 'e', left: '100%', top: '50%', cursor: 'ew-resize' },
  { handle: 'se', left: '100%', top: '100%', cursor: 'nwse-resize' },
  { handle: 's', left: '50%', top: '100%', cursor: 'ns-resize' },
  { handle: 'sw', left: '0%', top: '100%', cursor: 'nesw-resize' },
  { handle: 'w', left: '0%', top: '50%', cursor: 'ew-resize' },
]

export function SelectionControls({
  container,
  element,
  frame,
  camera,
  edgesOnly,
  warp,
  onTransformStart,
  onTransformFrame,
  onTransformEnd,
  onWarpStart,
  onWarpFrame,
  onWarpEnd,
}: SelectionControlsProps) {
  const gesture = useRef<ControlGesture | null>(null)
  const position = cssFrame(frame, camera)

  const eventPoint = (event: ReactPointerEvent<HTMLDivElement>): Point | null => {
    const bounds = container.current?.getBoundingClientRect()
    return bounds ? pagePoint(event.clientX, event.clientY, bounds, camera) : null
  }

  const capture = (event: ReactPointerEvent<HTMLDivElement>) => {
    event.preventDefault()
    event.stopPropagation()
    event.currentTarget.setPointerCapture(event.pointerId)
  }

  const startResize = (handle: ResizeHandle) => (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || gesture.current) return
    capture(event)
    gesture.current = { kind: 'resize', pointer: event.pointerId, original: frame, handle }
    onTransformStart([{ element, frame }])
  }

  const startRotate = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || gesture.current) return
    const start = eventPoint(event)
    if (!start) return
    capture(event)
    gesture.current = { kind: 'rotate', pointer: event.pointerId, original: frame, start }
    onTransformStart([{ element, frame }])
  }

  const startWarp = (column: number, row: number) => (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || gesture.current || !warp) return
    capture(event)
    gesture.current = {
      kind: 'warp',
      pointer: event.pointerId,
      original: frame,
      mesh: warp,
      column,
      row,
    }
    onWarpStart(element, warp)
  }

  const update = (event: ReactPointerEvent<HTMLDivElement>) => {
    const current = gesture.current
    if (!current || current.pointer !== event.pointerId) return
    event.preventDefault()
    event.stopPropagation()
    const point = eventPoint(event)
    if (!point) return
    if (current.kind === 'warp') {
      const [x, y] = framePosition(current.original, point)
      const clamp = (value: number) => Math.min(Math.max(value, -WARP_LIMIT), WARP_LIMIT + 1)
      onWarpFrame(moveWarpPoint(current.mesh, current.column, current.row, [clamp(x), clamp(y)]))
      return
    }
    const next =
      current.kind === 'resize'
        ? resizeFrame(
            current.original,
            current.handle,
            point,
            window.devicePixelRatio / camera.zoom,
          )
        : rotateFrame(current.original, current.start, point)
    onTransformFrame([{ element, frame: next }])
  }

  const finish = (event: ReactPointerEvent<HTMLDivElement>) => {
    const current = gesture.current
    if (!current || current.pointer !== event.pointerId) return
    event.preventDefault()
    event.stopPropagation()
    gesture.current = null
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId)
    }
    if (current.kind === 'warp') onWarpEnd()
    else onTransformEnd()
  }

  const lostCapture = (event: ReactPointerEvent<HTMLDivElement>) => {
    const current = gesture.current
    if (!current || current.pointer !== event.pointerId) return
    gesture.current = null
    if (current.kind === 'warp') onWarpEnd()
    else onTransformEnd()
  }

  const pointerEvents = {
    onPointerMove: update,
    onPointerUp: finish,
    onPointerCancel: finish,
    onLostPointerCapture: lostCapture,
  }

  // Once the text is bent, the grid's outline is the box; the straight frame the resize
  // handles still act on stays visible but faint.
  const warped = warp !== null && !isIdentityWarp(warp)
  // The dots shrink with the box so they never bury the text of a small one.
  const side = Math.min(position.width, position.height)
  const dot = Math.min(Math.max(side / 12, 3), 8)
  const hit = Math.min(Math.max(side / 6, dot + 2), 16)

  return (
    <div
      data-testid='selection-controls'
      className='pointer-events-none absolute box-border border border-[var(--canvas-selection)]'
      style={{
        left: position.left,
        top: position.top,
        width: position.width,
        height: position.height,
        transform: `rotate(${position.angle}deg)`,
        transformOrigin: '50% 50%',
        ...(warped
          ? {
              borderStyle: 'dashed',
              borderColor: 'color-mix(in srgb, var(--canvas-selection) 40%, transparent)',
            }
          : undefined),
      }}
    >
      {warp && <WarpGrid warp={warp} showNet={side >= 48} />}
      {handles.map(({ handle, left, top, cursor }) => (
        <div
          key={handle}
          data-canvas-control
          data-resize-handle={handle}
          className='pointer-events-auto absolute grid size-3.5 -translate-x-1/2 -translate-y-1/2 touch-none place-items-center'
          style={{
            left,
            top,
            cursor,
            width:
              edgesOnly && (handle === 'n' || handle === 's')
                ? 'max(14px, calc(100% - 14px))'
                : undefined,
            height:
              edgesOnly && (handle === 'e' || handle === 'w')
                ? 'max(14px, calc(100% - 14px))'
                : undefined,
          }}
          onPointerDown={startResize(handle)}
          {...pointerEvents}
        >
          {!edgesOnly && (
            <span className='size-1.5 rounded-[1px] border border-primary-foreground bg-[var(--canvas-selection)] shadow-[0_0_0_1px_rgb(0_0_0/0.12)]' />
          )}
        </div>
      ))}

      {warp &&
        warp.points.map(([x, y], index) => {
          const column = index % warp.columns
          const row = Math.floor(index / warp.columns)
          return (
            <div
              key={index}
              data-canvas-control
              data-warp-point={`${column},${row}`}
              className='pointer-events-auto absolute grid -translate-x-1/2 -translate-y-1/2 cursor-move touch-none place-items-center'
              style={{ left: `${x * 100}%`, top: `${y * 100}%`, width: hit, height: hit }}
              onPointerDown={startWarp(column, row)}
              {...pointerEvents}
            >
              <span
                className='rounded-full bg-[var(--canvas-selection)] shadow-[0_0_0_1px_rgb(255_255_255/0.8)]'
                style={{ width: dot, height: dot }}
              />
            </div>
          )
        })}

      <span className='pointer-events-none absolute top-0 left-1/2 h-2 w-px -translate-x-1/2 -translate-y-full bg-[var(--canvas-selection)]' />
      <div
        data-canvas-control
        data-rotate-handle
        className='pointer-events-auto absolute top-[-16px] left-1/2 grid size-3.5 -translate-x-1/2 -translate-y-1/2 cursor-alias touch-none place-items-center'
        onPointerDown={startRotate}
        {...pointerEvents}
      >
        <span className='size-1.5 rounded-[1px] border border-primary-foreground bg-[var(--canvas-selection)] shadow-[0_0_0_1px_rgb(0_0_0/0.12)]' />
      </div>
    </div>
  )
}

// The mesh drawn over the frame: the bent box solid, and faint lines joining the points
// that pull it into shape.
function WarpGrid({ warp, showNet }: { warp: TextWarp; showNet: boolean }) {
  const { outline, net } = warpLines(warp)
  const line = (points: [number, number][], key: string, faint: boolean) => (
    <polyline
      key={key}
      points={points.map(([x, y]) => `${x},${y}`).join(' ')}
      fill='none'
      stroke='var(--canvas-selection)'
      strokeWidth={1}
      strokeDasharray={faint ? '3 3' : undefined}
      opacity={faint ? 0.4 : 1}
      vectorEffect='non-scaling-stroke'
    />
  )
  return (
    <svg
      data-testid='warp-grid'
      className='pointer-events-none absolute inset-0 size-full overflow-visible'
      viewBox='0 0 1 1'
      preserveAspectRatio='none'
    >
      {showNet && net.map((points, index) => line(points, `net-${index}`, true))}
      {outline.map((points, index) => line(points, `edge-${index}`, false))}
    </svg>
  )
}
