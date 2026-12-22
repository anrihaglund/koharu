import type { Frame, Point, TextWarp } from '@koharu/bridge/protocol'

/** Points along each axis of a new warp grid. */
export const WARP_COLUMNS = 4
export const WARP_ROWS = 4

const EVEN_TOLERANCE = 1e-4

type Vec = [number, number]

/** The flat mesh: every point on the even grid over the frame's unit square. */
export function identityWarp(columns = WARP_COLUMNS, rows = WARP_ROWS): TextWarp {
  const points: Vec[] = []
  for (let row = 0; row < rows; row += 1) {
    for (let column = 0; column < columns; column += 1) {
      points.push([column / (columns - 1), row / (rows - 1)])
    }
  }
  return { columns, rows, points }
}

/** Whether the mesh changes nothing. */
export function isIdentityWarp(warp: TextWarp): boolean {
  const flat = identityWarp(warp.columns, warp.rows)
  return (
    flat.points.length === warp.points.length &&
    flat.points.every(
      (point, index) =>
        Math.abs(point[0] - warp.points[index][0]) < EVEN_TOLERANCE &&
        Math.abs(point[1] - warp.points[index][1]) < EVEN_TOLERANCE,
    )
  )
}

/** The mesh with one point moved to `to` (fractions of the frame). */
export function moveWarpPoint(warp: TextWarp, column: number, row: number, to: Vec): TextWarp {
  const index = row * warp.columns + column
  return { ...warp, points: warp.points.map((point, at) => (at === index ? to : point)) }
}

/**
 * Where a page point sits in the frame, as fractions of its width and height
 * before the frame's rotation: (0, 0) is the top-left corner, (1, 1) the
 * bottom-right.
 */
export function framePosition(frame: Frame, point: Point): Vec {
  const angle = (frame.angle_degrees * Math.PI) / 180
  const dx = point.x - (frame.x + frame.width * 0.5)
  const dy = point.y - (frame.y + frame.height * 0.5)
  const x = dx * Math.cos(angle) + dy * Math.sin(angle)
  const y = -dx * Math.sin(angle) + dy * Math.cos(angle)
  return [x / frame.width + 0.5, y / frame.height + 0.5]
}

// Bezier weights of `count` control points at parameter `t`. The same maths as the
// renderer: every weight is non-negative, so nothing moves against a dragged point.
function weights(count: number, t: number): number[] {
  const result = [1]
  for (let degree = 1; degree < count; degree += 1) {
    result.push(0)
    for (let index = degree; index >= 0; index -= 1) {
      result[index] = result[index] * (1 - t) + (index > 0 ? result[index - 1] * t : 0)
    }
  }
  return result
}

/** The surface point at unit coordinates (`u`, `v`), each clamped to 0..1. */
export function warpSurface(warp: TextWarp, u: number, v: number): Vec {
  const across = weights(warp.columns, Math.min(Math.max(u, 0), 1))
  const down = weights(warp.rows, Math.min(Math.max(v, 0), 1))
  let x = 0
  let y = 0
  warp.points.forEach((point, index) => {
    const weight = across[index % warp.columns] * down[Math.floor(index / warp.columns)]
    x += point[0] * weight
    y += point[1] * weight
  })
  return [x, y]
}

export interface WarpLines {
  /** The bent box: its top, bottom, left and right edges as smooth polylines. */
  outline: Vec[][]
  /** The straight lines joining neighbouring mesh points, row by row then column by column. */
  net: Vec[][]
}

/** What to draw for a mesh, in fractions of the frame. */
export function warpLines(warp: TextWarp, samples = 32): WarpLines {
  const edge = (at: (t: number) => Vec) =>
    Array.from({ length: samples + 1 }, (_, step) => at(step / samples))
  const outline = [
    edge((t) => warpSurface(warp, t, 0)),
    edge((t) => warpSurface(warp, t, 1)),
    edge((t) => warpSurface(warp, 0, t)),
    edge((t) => warpSurface(warp, 1, t)),
  ]
  const rows = Array.from({ length: warp.rows }, (_, row) =>
    warp.points.slice(row * warp.columns, (row + 1) * warp.columns),
  )
  const columns = Array.from({ length: warp.columns }, (_, column) =>
    rows.map((points) => points[column]),
  )
  return { outline, net: [...rows, ...columns] }
}
