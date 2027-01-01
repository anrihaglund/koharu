import { call } from '@/lib/backend'
import { selectedText } from '@/lib/document'
import { pageKey, pagesKey, projectKey, refresh } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import type { CanvasColor, CanvasStroke, CanvasStrokeKind } from '@koharu/bridge/canvas'
import { commands, type BrushPoint, type Point } from '@koharu/bridge/protocol'

import type { Effect, Gesture, Motion, Press, Pressed, StrokeSave } from './gesture'

function brushPoint({ x, y }: Point): BrushPoint {
  // Each point takes the size the brush has now, so resizing applies within a stroke.
  return { x, y, diameter: useKoharuStore.getState().brush.diameter }
}

const reload = () => refresh(projectKey, pagesKey, pageKey)

/** A saved stroke selects its layer, unless something else was picked since its release. */
function selectSavedLayer() {
  const selection = useKoharuStore.getState().selectedLayers
  return async (result: { layer: string; revision: number }) => {
    const { selectedLayers, selectLayers } = useKoharuStore.getState()
    if (selectedLayers === selection) selectLayers([result.layer])
    await reload()
    return result.revision
  }
}

/** A stroke of any brush. Each one says how it is previewed and how it is saved. */
abstract class BrushStroke implements Gesture {
  readonly stroke = true
  /** The page it is drawn and saved on. */
  protected readonly page: string
  protected readonly points: BrushPoint[]

  constructor({ page, point }: Press) {
    this.page = page.id
    this.points = [brushPoint(point)]
  }

  move({ points }: Motion): Effect[] {
    const next = points.map(brushPoint)
    this.points.push(...next)
    return [{ type: 'extendStroke', points: next }]
  }

  release(): Effect[] {
    return [{ type: 'finishStroke', save: () => this.save() }]
  }

  /** The effect that starts the preview at the first point. */
  begin(
    kind: CanvasStrokeKind,
    layer: string | null = null,
    rest?: Pick<CanvasStroke, 'color' | 'offset'>,
  ): Effect {
    const stroke = { page: this.page, kind, layer, point: this.points[0], ...rest }
    return { type: 'beginStroke', stroke }
  }

  protected abstract save(): StrokeSave
}

class PaintStroke extends BrushStroke {
  constructor(
    press: Press,
    private readonly layer: string | null,
    private readonly color: CanvasColor,
  ) {
    super(press)
  }

  protected save(): StrokeSave {
    const select = selectSavedLayer()
    return {
      lane: 'write',
      run: () =>
        call(commands.commitPaint, this.page, this.layer, this.points, this.color).then(select),
    }
  }
}

class EraseStroke extends BrushStroke {
  constructor(
    press: Press,
    private readonly layer: string,
  ) {
    super(press)
  }

  protected save(): StrokeSave {
    const select = selectSavedLayer()
    return {
      lane: 'write',
      run: () => call(commands.commitErase, this.page, this.layer, this.points).then(select),
    }
  }
}

/** On the selected text box: the Eraser cuts its text, the Brush restores it. */
class TextStroke extends BrushStroke {
  constructor(
    press: Press,
    private readonly layer: string,
    private readonly restore: boolean,
  ) {
    super(press)
  }

  protected save(): StrokeSave {
    return {
      lane: 'write',
      // The text box stays selected, so the next stroke erases it too.
      run: async () => {
        const revision = await call(
          commands.eraseText,
          this.page,
          this.layer,
          this.points,
          this.restore,
        )
        await reload()
        return revision
      },
    }
  }
}

/** Copies from a fixed distance away. */
class CloneStroke extends BrushStroke {
  constructor(
    press: Press,
    /** From a painted point to the point it copies. */
    private readonly offset: [number, number],
  ) {
    super(press)
  }

  protected save(): StrokeSave {
    return {
      lane: 'write',
      run: async () => {
        const { revision } = await call(commands.paintClone, this.page, this.points, this.offset)
        await reload()
        return revision
      },
    }
  }
}

/** Marks where the Texture Brush takes its texture from. */
class TextureSampleStroke extends BrushStroke {
  private readonly sampling: { current: boolean }

  constructor(press: Press) {
    super(press)
    this.sampling = press.sampling
  }

  protected save(): StrokeSave {
    // From the release on, so that a stroke drawn while the sample is taken paints it.
    this.sampling.current = true
    return {
      // The purple overlay stays while the sample is taken, which may run LaMa.
      lane: 'model',
      run: async () => {
        try {
          await call(commands.sampleTexture, this.page, this.points)
        } finally {
          this.sampling.current = false
        }
        const { textureTarget, setTextureReady, setTool } = useKoharuStore.getState()
        setTextureReady(true)
        if (textureTarget) {
          await call(commands.fillTextWithTexture, textureTarget.layers, textureTarget.stroke)
          setTool('select')
          await refresh(projectKey, pageKey)
        }
        return null
      },
    }
  }
}

class TexturePaintStroke extends BrushStroke {
  protected save(): StrokeSave {
    return {
      lane: 'write',
      run: async () => {
        const { revision } = await call(commands.paintTexture, this.page, this.points)
        await reload()
        return revision
      },
    }
  }
}

/** Reads, translates and cleans what it paints. */
class OcrStroke extends BrushStroke {
  protected save(): StrokeSave {
    return {
      lane: 'model',
      run: async () => {
        const { revision } = await call(commands.addOcrBrush, this.page, this.points)
        await reload()
        return revision
      },
    }
  }
}

class RemoveStroke extends BrushStroke {
  protected save(): StrokeSave {
    return {
      lane: 'model',
      run: () => call(commands.commitInpaint, this.page, this.points),
    }
  }
}

function cleanupLayer({ page }: Press) {
  return page.layers.find((layer) => layer.type === 'raster' && layer.kind === 'cleanup')
}

/** Selects `layer` if it is not, so that a stroke on it shows which layer it changes. */
function selectTarget({ selected }: Press, layer: string | undefined): Effect[] {
  return layer && !selected.includes(layer) ? [{ type: 'select', layers: [layer] }] : []
}

function pressTextStroke(press: Press, layer: string, restore: boolean): Pressed {
  // One selected text box takes the stroke: nothing else on the page changes. An empty
  // one has no pixels to cut or bring back.
  if (!press.layerFrames[layer]) return { effects: [] }
  const gesture = new TextStroke(press, layer, restore)
  return { gesture, effects: [gesture.begin(restore ? 'restore' : 'erase', layer)] }
}

export function pressDraw(press: Press): Pressed {
  const text = selectedText(press.page, press.selected)
  if (text) return pressTextStroke(press, text.id, true)

  const layer = cleanupLayer(press)?.id
  const hex = useKoharuStore.getState().brush.color.replace('#', '')
  const color: CanvasColor = [
    Number.parseInt(hex.slice(0, 2), 16),
    Number.parseInt(hex.slice(2, 4), 16),
    Number.parseInt(hex.slice(4, 6), 16),
    255,
  ]
  const gesture = new PaintStroke(press, layer ?? null, color)
  return {
    gesture,
    effects: [...selectTarget(press, layer), gesture.begin('paint', layer ?? null, { color })],
  }
}

export function pressEraser(press: Press): Pressed {
  const text = selectedText(press.page, press.selected)
  if (text) return pressTextStroke(press, text.id, false)

  const cleanup = cleanupLayer(press)?.id
  const raster =
    press.selected.length === 1
      ? press.page.layers.find((layer) => layer.id === press.selected[0] && layer.type === 'raster')
      : undefined
  const layer = cleanup ?? raster?.id
  if (!layer) {
    const message = 'Select a paint or cleanup layer before using the Eraser.'
    return { effects: [{ type: 'error', message }] }
  }
  const gesture = new EraseStroke(press, layer)
  return {
    gesture,
    effects: [...selectTarget(press, cleanup), gesture.begin('erase', layer)],
  }
}

export function pressClone(press: Press): Pressed {
  const { cloneSource, cloneAligned } = useKoharuStore.getState()
  const { page, point, size } = press
  if (cloneSource?.page !== page.id) {
    // The first click picks where to copy from; the strokes after it paint.
    const onPage = point.x >= 0 && point.y >= 0 && point.x <= size.width && point.y <= size.height
    return {
      effects: onPage
        ? [{ type: 'setCloneSource', source: { page: page.id, at: point, offset: null } }]
        : [],
    }
  }
  // Whole pixels, so the copy is never resampled.
  const offset: [number, number] = (cloneAligned && cloneSource.offset) || [
    Math.round(cloneSource.at.x - point.x),
    Math.round(cloneSource.at.y - point.y),
  ]
  const gesture = new CloneStroke(press, offset)
  return {
    gesture,
    effects: [
      gesture.begin('clone', null, { offset }),
      { type: 'setCloneSource', source: { ...cloneSource, offset } },
      { type: 'strokeOffset', offset },
    ],
  }
}

export function pressTexture(press: Press): Pressed {
  const { textureReady, textureTarget } = useKoharuStore.getState()
  // A stroke drawn while the sample is taken paints it, unless the sample fills text.
  const paints = textureReady || (press.sampling.current && !textureTarget)
  const gesture = paints ? new TexturePaintStroke(press) : new TextureSampleStroke(press)
  return { gesture, effects: [gesture.begin('inpaint')] }
}

export function pressOcr(press: Press): Pressed {
  // One job at a time: brush strokes wait for each other, but not for a batch run.
  const running = Object.values(useKoharuStore.getState().jobs).some(
    (job) => job.state === 'running',
  )
  if (running && press.modelStrokes === 0) return { effects: [] }
  const gesture = new OcrStroke(press)
  return { gesture, effects: [gesture.begin('inpaint')] }
}

export function pressRemove(press: Press): Pressed {
  const gesture = new RemoveStroke(press)
  return { gesture, effects: [gesture.begin('inpaint')] }
}
