'use client'

import { useRef, type PointerEvent as ReactPointerEvent, type RefObject } from 'react'

import {
  cssFrame,
  handlePoint,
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
  /** Draws the box without handles, which would otherwise catch a brush over the text. */
  outlineOnly?: boolean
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
  // `grab` is how far the press landed from the handle: the ring is wide, so the pointer
  // rarely starts on the edge itself, and only its travel from there resizes the box.
  | { kind: 'resize'; pointer: number; original: Frame; handle: ResizeHandle; grab: Point }
  | { kind: 'rotate'; pointer: number; original: Frame; start: Point }
  | {
      kind: 'warp'
      pointer: number
      original: Frame
      mesh: TextWarp
      column: number
      row: number
    }

// Text boxes are resized from a ring around the outside, so their warp dots, which sit on
// the corners and edges, stay draggable. The ring reaches this far out, and this far in.
const RESIZE_REACH = 20
const RESIZE_INSET = 3
// The dots and the rotate handle share one look: a white outline and no drop shadow.
const MARK = 'bg-[var(--canvas-selection)] shadow-[0_0_0_1px_rgb(255_255_255/0.8)]'

// Where the ring's part for a handle lies along one axis of the box.
function ringSpan(position: string) {
  const size = RESIZE_REACH + RESIZE_INSET
  if (position === '0%') return { start: -RESIZE_REACH, size }
  if (position === '100%') return { start: `calc(100% - ${RESIZE_INSET}px)`, size }
  return { start: RESIZE_INSET, size: `calc(100% - ${RESIZE_INSET * 2}px)` }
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
  outlineOnly = false,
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
    const start = eventPoint(event)
    if (!start) return
    capture(event)
    const edge = handlePoint(frame, handle)
    const grab = { x: start.x - edge.x, y: start.y - edge.y }
    gesture.current = { kind: 'resize', pointer: event.pointerId, original: frame, handle, grab }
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
            { x: point.x - current.grab.x, y: point.y - current.grab.y },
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
  // The rotate handle stands clear of the resize ring, and higher still when a dot near the
  // middle of the box has been dragged up toward it.
  const lifted = Math.max(
    0,
    ...(warp?.points ?? [])
      .filter(([x]) => Math.abs(x - 0.5) * position.width < 16)
      .map(([, y]) => -y * position.height),
  )
  const rotateRise = edgesOnly ? RESIZE_REACH + 12 + lifted : 16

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
      {outlineOnly ? null : (
        <>
          {warp && <WarpGrid warp={warp} showNet={side >= 48} />}
          {handles.map(({ handle, left, top, cursor }) => (
            <div
              key={handle}
              data-canvas-control
              data-resize-handle={handle}
              className={
                edgesOnly
                  ? 'pointer-events-auto absolute touch-none'
                  : 'pointer-events-auto absolute grid size-3.5 -translate-x-1/2 -translate-y-1/2 touch-none place-items-center'
              }
              style={
                edgesOnly
                  ? {
                      left: ringSpan(left).start,
                      top: ringSpan(top).start,
                      width: ringSpan(left).size,
                      height: ringSpan(top).size,
                      cursor,
                    }
                  : { left, top, cursor }
              }
              onPointerDown={startResize(handle)}
              {...pointerEvents}
            >
              {!edgesOnly && (
                <span className='size-1.5 rounded-[1px] border border-primary-foreground bg-[var(--canvas-selection)] shadow-[0_0_0_1px_rgb(0_0_0/0.12)]' />
              )}
            </div>
          ))}

          <span
            className='pointer-events-none absolute top-0 left-1/2 w-px -translate-x-1/2 -translate-y-full bg-[var(--canvas-selection)]'
            style={{ height: rotateRise - 8 }}
          />
          <div
            data-canvas-control
            data-rotate-handle
            className='pointer-events-auto absolute left-1/2 grid size-3.5 -translate-x-1/2 -translate-y-1/2 cursor-alias touch-none place-items-center'
            style={{ top: -rotateRise }}
            onPointerDown={startRotate}
            {...pointerEvents}
          >
            <span className={`size-1.5 rounded-[1px] ${MARK}`} />
          </div>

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
                  <span className={`rounded-full ${MARK}`} style={{ width: dot, height: dot }} />
                </div>
              )
            })}
        </>
      )}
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
