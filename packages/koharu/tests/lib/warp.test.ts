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

  it('moves the box the way a point is dragged, never against it', () => {
    const flat = identityWarp()
    for (let row = 0; row < flat.rows; row += 1) {
      for (let column = 0; column < flat.columns; column += 1) {
        const [px, py] = flat.points[row * flat.columns + column]
        const bent = moveWarpPoint(flat, column, row, [px + 0.2, py + 0.1])
        for (let u = 0; u <= 1; u += 0.1) {
          for (let v = 0; v <= 1; v += 0.1) {
            const [x, y] = warpSurface(bent, u, v)
            expect(x - u).toBeGreaterThanOrEqual(-1e-9)
            expect(y - v).toBeGreaterThanOrEqual(-1e-9)
          }
        }
      }
    }
  })

  it('keeps the corners on their dots and arches an edge between lifted points', () => {
    const arched = moveWarpPoint(moveWarpPoint(identityWarp(), 1, 0, [1 / 3, -0.4]), 2, 0, [
      2 / 3,
      -0.4,
    ])
    const { outline, net } = warpLines(arched)
    expect(outline).toHaveLength(4)
    expect(net).toHaveLength(8)
    const top = outline[0]
    // Two lifted points pull a cubic edge up by three quarters of their lift.
    expect(Math.min(...top.map(([, y]) => y))).toBeCloseTo(-0.3)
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
