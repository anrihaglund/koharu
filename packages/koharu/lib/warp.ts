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

// Catmull-Rom weights of the four points around parameter `t` of a cell. The
// surface passes through every mesh point and ends straight: the same maths as
// the renderer, so the grid drawn here lies on the text the canvas draws.
function weights(t: number): [number, number, number, number] {
  const t2 = t * t
  const t3 = t2 * t
  return [
    0.5 * (-t3 + 2 * t2 - t),
    0.5 * (3 * t3 - 5 * t2 + 2),
    0.5 * (-3 * t3 + 4 * t2 + t),
    0.5 * (t3 - t2),
  ]
}

function control(warp: TextWarp, column: number, row: number): Vec {
  const { columns, rows } = warp
  if (column < 0) return reflect(control(warp, 0, row), control(warp, 1, row))
  if (column >= columns) {
    return reflect(control(warp, columns - 1, row), control(warp, columns - 2, row))
  }
  if (row < 0) return reflect(control(warp, column, 0), control(warp, column, 1))
  if (row >= rows) return reflect(control(warp, column, rows - 1), control(warp, column, rows - 2))
  return warp.points[row * columns + column]
}

function reflect(edge: Vec, inner: Vec): Vec {
  return [edge[0] * 2 - inner[0], edge[1] * 2 - inner[1]]
}

/** The surface point at unit coordinates (`u`, `v`), each clamped to 0..1. */
export function warpSurface(warp: TextWarp, u: number, v: number): Vec {
  const { columns, rows } = warp
  const su = Math.min(Math.max(u, 0), 1) * (columns - 1)
  const sv = Math.min(Math.max(v, 0), 1) * (rows - 1)
  const cellColumn = Math.min(Math.floor(su), columns - 2)
  const cellRow = Math.min(Math.floor(sv), rows - 2)
  const wu = weights(su - cellColumn)
  const wv = weights(sv - cellRow)
  let x = 0
  let y = 0
  for (let j = 0; j < 4; j += 1) {
    for (let i = 0; i < 4; i += 1) {
      const point = control(warp, cellColumn + i - 1, cellRow + j - 1)
      const weight = wu[i] * wv[j]
      x += point[0] * weight
      y += point[1] * weight
    }
  }
  return [x, y]
}

export interface WarpLines {
  /** One polyline per mesh row, left to right, top row first. */
  rows: Vec[][]
  /** One polyline per mesh column, top to bottom, left column first. */
  columns: Vec[][]
}

/** The mesh's rows and columns as smooth polylines, in fractions of the frame. */
export function warpLines(warp: TextWarp, samplesPerCell = 12): WarpLines {
  const rows: Vec[][] = []
  for (let row = 0; row < warp.rows; row += 1) {
    const line: Vec[] = []
    for (let step = 0; step <= (warp.columns - 1) * samplesPerCell; step += 1) {
      line.push(
        warpSurface(warp, step / ((warp.columns - 1) * samplesPerCell), row / (warp.rows - 1)),
      )
    }
    rows.push(line)
  }
  const columns: Vec[][] = []
  for (let column = 0; column < warp.columns; column += 1) {
    const line: Vec[] = []
    for (let step = 0; step <= (warp.rows - 1) * samplesPerCell; step += 1) {
      line.push(
        warpSurface(warp, column / (warp.columns - 1), step / ((warp.rows - 1) * samplesPerCell)),
      )
    }
    columns.push(line)
  }
  return { rows, columns }
}
