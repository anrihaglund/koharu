import { expandLayerSelection } from '@/lib/document'
import {
  controlFrame,
  drawnLayer,
  hitTestLayers,
  selectableLayer,
  translateFrames,
} from '@/lib/geometry'
import type { Point, TransformFrame } from '@koharu/bridge/protocol'

import type { Effect, Gesture, Motion, Press, Pressed } from './gesture'

/** Drags the selected layers. The handles around a selection are their own controls. */
class MoveGesture implements Gesture {
  readonly stroke = false

  constructor(
    private readonly start: Point,
    private readonly originals: TransformFrame[],
  ) {}

  move({ points }: Motion): Effect[] {
    const point = points.at(-1)!
    const elements = translateFrames(this.originals, {
      x: point.x - this.start.x,
      y: point.y - this.start.y,
    })
    return [{ type: 'updateTransform', elements }]
  }

  release(): Effect[] {
    return [{ type: 'finishTransform' }]
  }
}

export function pressSelect({ page, point, additive, selected, layerFrames }: Press): Pressed {
  const target = hitTestLayers(page.layers, point, layerFrames)
  if (!target) return { effects: additive ? [] : [{ type: 'select', layers: [] }] }

  const next = additive
    ? selected.includes(target.id)
      ? selected.filter((id) => id !== target.id)
      : [...selected, target.id]
    : selected.includes(target.id)
      ? selected
      : [target.id]
  const effects: Effect[] = [{ type: 'select', layers: next }]
  // A hidden or empty text box is only selected: there is nothing to drag.
  if (!next.includes(target.id) || !drawnLayer(page.layers, target, layerFrames)) return { effects }

  const originals = expandLayerSelection(page.layers, next).flatMap((id) => {
    const layer = page.layers.find((candidate) => candidate.id === id)
    const movable = layer && selectableLayer(layer) && drawnLayer(page.layers, layer, layerFrames)
    const frame = movable ? controlFrame(layer, layerFrames) : null
    return frame ? [{ element: id, frame }] : []
  })
  if (!originals.length) return { effects }

  effects.push({ type: 'beginTransform', elements: originals })
  return { gesture: new MoveGesture(point, originals), effects }
}
