import { draftFrame } from '@/lib/geometry'
import { useKoharuStore } from '@/lib/store'
import type { Frame, Point } from '@koharu/bridge/protocol'

import type { Effect, Gesture, Motion, Press, Pressed } from './gesture'

// The shortest side, on screen, a drag needs to make a text box: less is a click.
const MIN_TEXT_BOX_DRAG = 12

class TextBoxGesture implements Gesture {
  readonly stroke = false
  private frame: Frame

  constructor(private readonly start: Point) {
    this.frame = draftFrame(start, start)
  }

  get draft(): Effect {
    return { type: 'draftTextBox', frame: this.frame }
  }

  move({ points }: Motion): Effect[] {
    this.frame = draftFrame(this.start, points.at(-1)!)
    return [this.draft]
  }

  release(): Effect[] {
    // A text box exists only as a dragged area; a click never creates one.
    const { zoom } = useKoharuStore.getState().camera
    const smallest = (MIN_TEXT_BOX_DRAG * window.devicePixelRatio) / zoom
    const dragged = this.frame.width >= smallest && this.frame.height >= smallest
    const clear: Effect = { type: 'draftTextBox', frame: null }
    return dragged ? [clear, { type: 'addTextBox', frame: this.frame }] : [clear]
  }
}

export function pressText({ point }: Press): Pressed {
  const gesture = new TextBoxGesture(point)
  return { gesture, effects: [gesture.draft] }
}
