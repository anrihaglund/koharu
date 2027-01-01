import type { CloneSource } from '@/lib/store'
import type { CanvasStroke } from '@koharu/bridge/canvas'
import type { BrushPoint, Frame, Page, Point, TransformFrame } from '@koharu/bridge/protocol'

/** What a press is made on. */
export interface Press {
  page: Page
  /** The page's size as the canvas draws it. */
  size: { width: number; height: number }
  /** The pointer, in page pixels. */
  point: Point
  /** The pointer, in the canvas's physical pixels. */
  physical: Point
  /** A modifier that adds to the selection is held. */
  additive: boolean
  selected: string[]
  layerFrames: Readonly<Record<string, Frame>>
  /** Set while the Texture Brush takes a sample, which outlasts its stroke. */
  sampling: { current: boolean }
  /** The strokes a model is still working on. */
  modelStrokes: number
}

export interface Motion {
  /** Every sample since the last move, in page pixels. */
  points: Point[]
  /** The newest sample, in the canvas's physical pixels. */
  physical: Point
}

/** How a finished stroke reaches the project. */
export interface StrokeSave {
  /** `write` takes its turn with the other edits; `model` runs long, so only strokes wait for it. */
  lane: 'write' | 'model'
  /** Returns the revision that shows the stroke, or null to drop its preview at once. */
  run: () => Promise<number | null>
}

/** What a gesture asks for. The workspace carries it out. */
export type Effect =
  | { type: 'select'; layers: string[] }
  | { type: 'pan'; translation: [number, number] }
  | { type: 'beginTransform'; elements: TransformFrame[] }
  | { type: 'updateTransform'; elements: TransformFrame[] }
  | { type: 'finishTransform' }
  | { type: 'draftTextBox'; frame: Frame | null }
  | { type: 'addTextBox'; frame: Frame }
  | { type: 'beginStroke'; stroke: CanvasStroke }
  | { type: 'extendStroke'; points: BrushPoint[] }
  | { type: 'finishStroke'; save: () => StrokeSave }
  | { type: 'setCloneSource'; source: CloneSource }
  | { type: 'strokeOffset'; offset: [number, number] }
  | { type: 'sampleColor'; at: Point }
  | { type: 'error'; message: string }

/** A press held down. It changes nothing itself: each step answers with effects. */
export interface Gesture {
  /**
   * A brush stroke: the canvas previews it, and being in page pixels it outlives a new frame of
   * its page, where other gestures are measured against the frame they started on.
   */
  readonly stroke: boolean
  move(motion: Motion): Effect[]
  release(): Effect[]
}

/** What a press starts. A tool that only clicks answers effects alone. */
export interface Pressed {
  gesture?: Gesture
  effects: Effect[]
}
