import type { CanvasTool } from '@/lib/store'

import { pressClone, pressDraw, pressEraser, pressOcr, pressRemove, pressTexture } from './brush'
import type { Press, Pressed } from './gesture'
import { pressPan } from './pan'
import { pressSelect } from './select'
import { pressText } from './text'

/** What a press does with each tool. A new tool fails the build until it is here. */
export const tools: Record<CanvasTool, (press: Press) => Pressed> = {
  select: pressSelect,
  text: pressText,
  ocr_brush: pressOcr,
  draw: pressDraw,
  eraser: pressEraser,
  color_picker: ({ physical }) => ({ effects: [{ type: 'sampleColor', at: physical }] }),
  remove: pressRemove,
  texture_brush: pressTexture,
  clone_brush: pressClone,
  pan: pressPan,
}

export type { Effect, Gesture, StrokeSave } from './gesture'
