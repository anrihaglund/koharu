import { useKoharuStore } from '@/lib/store'
import type { Point } from '@koharu/bridge/protocol'

import type { Effect, Gesture, Motion, Press, Pressed } from './gesture'

class PanGesture implements Gesture {
  readonly stroke = false

  constructor(
    private readonly start: Point,
    private readonly translation: [number, number],
  ) {}

  move({ physical }: Motion): Effect[] {
    return [
      {
        type: 'pan',
        translation: [
          this.translation[0] + physical.x - this.start.x,
          this.translation[1] + physical.y - this.start.y,
        ],
      },
    ]
  }

  release(): Effect[] {
    return []
  }
}

export function pressPan({ physical }: Press): Pressed {
  const { translation } = useKoharuStore.getState().camera
  return { gesture: new PanGesture(physical, translation), effects: [] }
}
