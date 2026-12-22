import { describe, expect, it } from 'vitest'

import {
  framePosition,
  identityWarp,
  isIdentityWarp,
  moveWarpPoint,
  warpLines,
  warpSurface,
} from '@/lib/warp'

describe('text warp mesh', () => {
  it('starts flat and reports when a point has moved', () => {
    const flat = identityWarp(4, 3)
    expect(flat.points).toHaveLength(12)
    expect(flat.points[0]).toEqual([0, 0])
    expect(flat.points[11]).toEqual([1, 1])
    expect(isIdentityWarp(flat)).toBe(true)
    expect(isIdentityWarp(moveWarpPoint(flat, 1, 1, [0.4, 0.2]))).toBe(false)
  })

  it('draws the flat mesh as the identity, inside and past the frame', () => {
    const flat = identityWarp()
    for (const [u, v] of [
      [0, 0],
      [0.31, 0.77],
      [1, 1],
    ]) {
      const [x, y] = warpSurface(flat, u, v)
      expect(x).toBeCloseTo(u)
      expect(y).toBeCloseTo(v)
    }
  })

  it('passes the surface through every mesh point', () => {
    const bent = moveWarpPoint(identityWarp(), 2, 1, [0.8, 0.1])
    for (let row = 0; row < bent.rows; row += 1) {
      for (let column = 0; column < bent.columns; column += 1) {
        const [x, y] = warpSurface(bent, column / (bent.columns - 1), row / (bent.rows - 1))
        const expected = bent.points[row * bent.columns + column]
        expect(x).toBeCloseTo(expected[0])
        expect(y).toBeCloseTo(expected[1])
      }
    }
  })

  it('traces a smooth outline through the dragged points', () => {
    const arched = moveWarpPoint(moveWarpPoint(identityWarp(), 1, 0, [1 / 3, -0.3]), 2, 0, [
      2 / 3,
      -0.3,
    ])
    const { rows, columns } = warpLines(arched)
    expect(rows).toHaveLength(4)
    expect(columns).toHaveLength(4)
    // The top edge rises above the frame between its two lifted points.
    const top = rows[0]
    expect(Math.min(...top.map(([, y]) => y))).toBeLessThan(-0.25)
    expect(top[0]).toEqual([0, 0])
    expect(top.at(-1)![0]).toBeCloseTo(1)
  })

  it('reads a page point in frame fractions, through the frame rotation', () => {
    const frame = { x: 100, y: 200, width: 100, height: 50, angle_degrees: 0 }
    expect(framePosition(frame, { x: 100, y: 200 })).toEqual([0, 0])
    expect(framePosition(frame, { x: 200, y: 250 })).toEqual([1, 1])
    // Turned a quarter turn about its centre (150, 225), the frame's top-left corner lands at (175, 175).
    const turned = { ...frame, angle_degrees: 90 }
    const [u, v] = framePosition(turned, { x: 175, y: 175 })
    expect(u).toBeCloseTo(0)
    expect(v).toBeCloseTo(0)
  })
})
