'use client'

import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { useColorSampling } from '@/components/controls/ColorSampling'
import { CanvasCommandBar } from '@/components/editor/CanvasCommandBar'
import { CanvasOverlay } from '@/components/editor/CanvasOverlay'
import { ToolBar } from '@/components/editor/ToolBar'
import { useCanvas } from '@/components/editor/useCanvas'
import { useStrokeSaves } from '@/components/editor/useStrokeSaves'
import { call } from '@/lib/backend'
import { expandLayerSelection, isGroupLayer, selectedText } from '@/lib/document'
import {
  controlFrame,
  draftFrame,
  drawnLayer,
  hitTestLayers,
  pagePoint,
  physicalPoint,
  selectableLayer,
  translateFrames,
} from '@/lib/geometry'
import { pressesSpace, releasePointerFocus } from '@/lib/keyboard'
import {
  pageKey,
  pagesKey,
  preparedPageKey,
  projectKey,
  queryClient,
  refresh,
  usePage,
  usePages,
} from '@/lib/queries'
import {
  isBrushTool,
  MAX_BRUSH_DIAMETER,
  MIN_BRUSH_DIAMETER,
  receiveError,
  useKoharuStore,
  type CanvasTool,
  type ShortcutModifier,
} from '@/lib/store'
import { isIdentityWarp } from '@/lib/warp'
import { prefetchCanvasPages, workspaceColor, type CanvasColor } from '@koharu/bridge/canvas'
import {
  commands,
  type BrushPoint,
  type Frame,
  type Point,
  type TextWarp,
  type TransformFrame,
} from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'

const BRUSH_DIAMETER_STEP = 4
// The shortest side, on screen, a drag needs to make a text box: less is a click.
const MIN_TEXT_BOX_DRAG = 12

const canvasCursors = {
  select: undefined,
  text: 'text',
  ocr_brush: 'none',
  draw: 'none',
  eraser: 'none',
  color_picker: 'crosshair',
  remove: 'none',
  texture_brush: 'none',
  clone_brush: 'none',
  pan: 'grab',
} as const satisfies Record<CanvasTool, string | undefined>

type Gesture =
  | { kind: 'pan'; pointer: number; start: Point; translation: [number, number] }
  | { kind: 'move'; pointer: number; start: Point; originals: TransformFrame[] }
  | { kind: 'text'; pointer: number; start: Point; frame: Frame }
  | StrokeGesture

type StrokeKind = 'paint' | 'erase' | 'inpaint' | 'clone'

interface StrokeGesture {
  kind: StrokeKind
  pointer: number
  /** The page it is drawn and saved on. */
  page: string
  /** What names its preview on the canvas. */
  stroke: number
  layer: string | null
  points: BrushPoint[]
  color?: CanvasColor
  // An inpaint-preview stroke drawn with the OCR brush: it reads, translates and cleans what it paints.
  ocr?: boolean
  /** A texture brush stroke: sampling a texture, or painting it. */
  texture?: 'sample' | 'paint'
  /** An `erase` stroke on the selected text box: the Eraser cuts it, the Brush restores it. */
  text?: 'erase' | 'restore'
  /** A `clone` stroke: from a painted point to the point it copies. */
  offset?: [number, number]
}

function isStroke(gesture: Gesture | null): gesture is StrokeGesture {
  return (
    gesture !== null && gesture.kind !== 'pan' && gesture.kind !== 'move' && gesture.kind !== 'text'
  )
}

interface CanvasView {
  zoom: number
  translation: [number, number]
}

interface StrokeUpdate {
  kind: StrokeKind
  points: BrushPoint[]
}

export function CanvasWorkspace() {
  const { t } = useTranslation()
  const surface = useRef<HTMLDivElement>(null)
  const [canvasElement, setCanvasElement] = useState<HTMLCanvasElement | null>(null)
  const gesture = useRef<Gesture | null>(null)
  const previousPageIndex = useRef<number | null>(null)
  const spaceHeld = useRef(false)
  const transformActive = useRef(false)
  const transformRevision = useRef<number | null>(null)
  const transformFinal = useRef<TransformFrame[]>([])
  const commitPending = useRef(false)
  // A released stroke is being written; one waiting for a model does not count.
  const savingStroke = useRef(false)
  const modelStrokes = useRef(0)
  const sampling = useRef(false)
  const shownPage = useRef<string | null>(null)
  const warpActive = useRef(false)
  const warpElement = useRef<string | null>(null)
  const warpFinal = useRef<TextWarp | null>(null)
  const warpHadWarp = useRef(false)
  const commandQueue = useRef<Promise<void>>(Promise.resolve())
  const [previews, setPreviews] = useState<Record<string, Frame>>({})
  const [warpPreview, setWarpPreview] = useState<TextWarp | null>(null)
  const [draft, setDraft] = useState<Frame | null>(null)
  const [hovered, setHovered] = useState<string | null>(null)
  const [cursor, setCursor] = useState<Point | null>(null)
  // The offset of the Clone Brush stroke being drawn.
  const [strokeOffset, setStrokeOffset] = useState<[number, number] | null>(null)
  const colorSampling = useColorSampling()

  const page = usePage().data
  const pages = usePages().data
  const canvasPage = useKoharuStore((state) => state.canvasPage)
  const canvasRevision = useKoharuStore((state) => state.canvasRevision)
  const canvasGeneration = useKoharuStore((state) => state.canvasGeneration)
  const canvasSize = useKoharuStore((state) => state.canvasSize)
  const fitCanvasRequest = useKoharuStore((state) => state.fitCanvasRequest)
  const layerFrames = useKoharuStore((state) => state.layerFrames)
  const tool = useKoharuStore((state) => state.tool)
  const brush = useKoharuStore((state) => state.brush)
  const selected = useKoharuStore((state) => state.selectedLayers)
  const selectLayers = useKoharuStore((state) => state.selectLayers)
  const setTool = useKoharuStore((state) => state.setTool)
  const setBrush = useKoharuStore((state) => state.setBrush)
  const cloneSource = useKoharuStore((state) => state.cloneSource)
  const cloneAligned = useKoharuStore((state) => state.cloneAligned)
  const requestCanvasFit = useKoharuStore((state) => state.requestCanvasFit)
  const requestTranslationFocus = useKoharuStore((state) => state.requestTranslationFocus)
  const canvasState = useCanvas(canvasElement, canvasRevision, canvasGeneration)
  const canvas = canvasState.canvas
  const { afterStrokes, saveStroke } = useStrokeSaves(canvas)
  const pageId = page?.id
  const pageWidth = canvasSize[0] || page?.size.width
  const pageHeight = canvasSize[1] || page?.size.height
  const activeRaster =
    selected.length === 1
      ? page?.layers.find((layer) => layer.id === selected[0] && layer.type === 'raster')
      : undefined
  const textTarget = selectedText(page, selected)
  // The Clone Brush's source, once it is picked on this page.
  const cloneFrom =
    tool === 'clone_brush' && cloneSource && cloneSource.page === page?.id ? cloneSource : null
  const pickingSource = tool === 'clone_brush' && !cloneFrom
  const cleanupLayer = page?.layers.find(
    (layer) => layer.type === 'raster' && layer.kind === 'cleanup',
  )

  const enqueue = useCallback(<Result,>(operation: () => Promise<Result>): Promise<Result> => {
    const pending = commandQueue.current.then(operation)
    commandQueue.current = pending.then(
      () => undefined,
      () => undefined,
    )
    return pending
  }, [])

  const transformUpdates = useFrameCommand((elements: TransformFrame[]) =>
    canvas?.updateTransform(elements),
  )
  const warpUpdates = useFrameCommand((mesh: TextWarp) => {
    try {
      canvas?.updateWarp(mesh)
    } catch (error) {
      receiveError(errorMessage(error))
    }
  })
  const strokeUpdates = useFrameCommand(
    ({ points }: StrokeUpdate) => canvas?.extendStroke(points),
    mergeStrokeUpdates,
  )

  const beginTransform = useCallback(
    (elements: TransformFrame[]) => {
      if (
        !canvas ||
        canvasRevision === null ||
        !elements.length ||
        transformActive.current ||
        commitPending.current ||
        savingStroke.current
      )
        return
      transformUpdates.clear()
      transformActive.current = true
      transformRevision.current = canvasRevision
      transformFinal.current = elements
      setPreviews(Object.fromEntries(elements.map(({ element, frame }) => [element, frame])))
      try {
        canvas.beginTransform(elements)
      } catch (error) {
        transformActive.current = false
        receiveError(errorMessage(error))
      }
    },
    [canvas, canvasRevision, transformUpdates],
  )

  const updateTransform = useCallback(
    (elements: TransformFrame[]) => {
      if (!transformActive.current) return
      transformFinal.current = elements
      setPreviews(Object.fromEntries(elements.map(({ element, frame }) => [element, frame])))
      transformUpdates.schedule(elements)
    },
    [transformUpdates],
  )

  const finishTransform = useCallback(() => {
    if (!transformActive.current) return
    transformUpdates.commit()
    transformActive.current = false
    const revision = transformRevision.current
    const elements = transformFinal.current
    transformRevision.current = null
    try {
      canvas?.finishTransform()
    } catch (error) {
      receiveError(errorMessage(error))
      // A pending edit would wedge every later gesture behind "another
      // canvas edit is already active", so clear it here too.
      canvas?.cancelTransform()
      setPreviews({})
      return
    }
    if (revision === null) {
      canvas?.cancelTransform()
      setPreviews({})
      return
    }
    commitPending.current = true
    void enqueue(() => call(commands.commitTransform, revision, elements))
      .then((revision) => (revision === null ? undefined : refresh(projectKey, pagesKey, pageKey)))
      .catch(() => canvas?.cancelTransform())
      .finally(() => {
        commitPending.current = false
        setPreviews({})
      })
  }, [canvas, enqueue, transformUpdates])

  // The text of one layer is bent live on the canvas while a mesh point is dragged, and saved
  // once on release, so the whole drag is a single undo step.
  const beginWarp = useCallback(
    (element: string, mesh: TextWarp) => {
      if (
        !canvas ||
        canvasRevision === null ||
        warpActive.current ||
        commitPending.current ||
        savingStroke.current
      )
        return
      warpUpdates.clear()
      warpActive.current = true
      warpElement.current = element
      warpFinal.current = mesh
      warpHadWarp.current =
        page?.layers.some(
          (layer) =>
            layer.id === element && layer.type === 'text' && Boolean(layer.typography?.warp),
        ) ?? false
      setWarpPreview(mesh)
      try {
        canvas.beginWarp(element, mesh)
      } catch (error) {
        warpActive.current = false
        setWarpPreview(null)
        receiveError(errorMessage(error))
      }
    },
    [canvas, canvasRevision, page, warpUpdates],
  )

  const updateWarp = useCallback(
    (mesh: TextWarp) => {
      if (!warpActive.current) return
      warpFinal.current = mesh
      setWarpPreview(mesh)
      warpUpdates.schedule(mesh)
    },
    [warpUpdates],
  )

  const finishWarp = useCallback(() => {
    if (!warpActive.current) return
    warpUpdates.commit()
    warpActive.current = false
    const element = warpElement.current
    const mesh = warpFinal.current
    const hadWarp = warpHadWarp.current
    warpElement.current = null
    warpFinal.current = null
    if (!element || !mesh || (isIdentityWarp(mesh) && !hadWarp)) {
      // Nothing worth saving: a flat mesh on text that was never bent.
      canvas?.cancelWarp()
      setWarpPreview(null)
      return
    }
    let changed = false
    try {
      changed = canvas?.finishWarp() ?? false
    } catch (error) {
      receiveError(errorMessage(error))
      canvas?.cancelWarp()
      setWarpPreview(null)
      return
    }
    if (!changed) {
      setWarpPreview(null)
      return
    }
    commitPending.current = true
    void enqueue(() => call(commands.setTextWarp, [element], isIdentityWarp(mesh) ? null : mesh))
      .then(() => refresh(projectKey, pagesKey, pageKey))
      .catch(() => canvas?.cancelWarp())
      .finally(() => {
        commitPending.current = false
        setWarpPreview(null)
      })
  }, [canvas, enqueue, warpUpdates])

  const cancelGesture = useCallback(() => {
    const current = gesture.current
    gesture.current = null
    if (isStroke(current)) {
      strokeUpdates.clear()
      canvas?.cancelStroke()
      setStrokeOffset(null)
    }
    if (transformActive.current) {
      transformUpdates.clear()
      transformActive.current = false
      transformRevision.current = null
      canvas?.cancelTransform()
    }
    if (warpActive.current) {
      warpUpdates.clear()
      warpActive.current = false
      warpElement.current = null
      warpFinal.current = null
      canvas?.cancelWarp()
      setWarpPreview(null)
    }
    setDraft(null)
    setPreviews({})
  }, [canvas, strokeUpdates, transformUpdates, warpUpdates])

  const fitCanvas = useCallback(() => {
    const element = surface.current
    if (!element || !pageId || pageWidth === undefined || pageHeight === undefined) return
    const bounds = element.getBoundingClientRect()
    const dpr = window.devicePixelRatio
    const next = containCamera(bounds.width * dpr, bounds.height * dpr, pageWidth, pageHeight)
    useKoharuStore.setState({ camera: { ...next, fitted: true } })
  }, [pageHeight, pageId, pageWidth])

  const report = useCallback(() => {
    const element = surface.current
    if (!element || !canvas) return
    const bounds = element.getBoundingClientRect()
    canvas.resize(bounds.width, bounds.height, window.devicePixelRatio, workspaceColor())
    if (useKoharuStore.getState().camera.fitted) fitCanvas()
  }, [canvas, fitCanvas])

  useEffect(() => {
    const element = surface.current
    if (!element) return
    report()
    const resize = new ResizeObserver(report)
    resize.observe(element)
    window.addEventListener('resize', report)
    window.visualViewport?.addEventListener('resize', report)
    return () => {
      resize.disconnect()
      window.removeEventListener('resize', report)
      window.visualViewport?.removeEventListener('resize', report)
    }
  }, [report])

  // The camera reaches the canvas from the store, not from a render: a passive effect lands a
  // frame late under continuous input and halves the presented rate.
  useEffect(() => {
    if (!canvas) return
    const apply = ({ zoom, translation }: CanvasView) => {
      try {
        canvas.setView(zoom, translation)
      } catch (error) {
        receiveError(errorMessage(error))
      }
    }
    apply(useKoharuStore.getState().camera)
    return useKoharuStore.subscribe((state, previous) => {
      if (state.camera !== previous.camera) apply(state.camera)
    })
  }, [canvas])

  useEffect(() => {
    if (
      !pageId ||
      canvasPage !== pageId ||
      canvasState.generation !== canvasGeneration ||
      canvasState.status !== 'ready' ||
      !pages?.length
    )
      return
    const index = pages.findIndex((candidate) => candidate.id === pageId)
    if (index < 0) return
    const previous = previousPageIndex.current
    previousPageIndex.current = index
    const direction = previous !== null && index < previous ? -1 : 1
    // Two pages ahead and one behind, nearest first: clicking through the rail outpaces a
    // single neighbour, and each page lands in the query cache as soon as it is ready.
    const upcoming = [
      pages[index + direction]?.id,
      pages[index + 2 * direction]?.id,
      pages[index - direction]?.id,
    ].filter((id): id is string => Boolean(id))
    if (upcoming.length > 0) {
      void prefetchCanvasPages(upcoming, (page) =>
        queryClient.setQueryData(preparedPageKey(page.page.id), page),
      ).catch(() => undefined)
    }
  }, [canvasGeneration, canvasPage, canvasState.generation, canvasState.status, pageId, pages])

  useEffect(() => {
    fitCanvas()
  }, [fitCanvas, fitCanvasRequest])

  // A brush stroke is in page coordinates, so a new frame of its page leaves it alone; the
  // other gestures are measured against the frame they started on.
  useEffect(() => cancelGesture, [cancelGesture, page?.id, tool])
  useEffect(
    () => () => {
      if (!isStroke(gesture.current)) cancelGesture()
    },
    [cancelGesture, canvasGeneration, canvasRevision],
  )

  useEffect(() => {
    if (canvasState.status === 'ready' && canvasState.generation === canvasGeneration) {
      shownPage.current = canvasPage
    }
  }, [canvasGeneration, canvasPage, canvasState.generation, canvasState.status])

  useEffect(() => {
    const editable = (target: EventTarget | null) =>
      target instanceof HTMLInputElement ||
      target instanceof HTMLTextAreaElement ||
      (target instanceof HTMLElement && target.isContentEditable)

    const down = (event: KeyboardEvent) => {
      if (event.key === 'Alt') {
        event.preventDefault()
        return
      }
      if (editable(event.target)) return
      const state = useKoharuStore.getState()
      if (state.typeahead !== null) {
        if (event.key !== 'Escape') {
          holdTypedKey(event, state.typeahead)
          return
        }
        useKoharuStore.setState({ typeahead: null, translationFocus: null })
      }
      const { gestures, shortcutEnabled } = state
      const modifierHeld = (modifier: ShortcutModifier, event: KeyboardEvent): boolean =>
        modifier === 'ctrl'
          ? event.ctrlKey || event.metaKey
          : modifier === 'alt'
            ? event.altKey
            : event.shiftKey
      if (event.code === 'Space') {
        // A button, check box or switch the keyboard focused takes Space itself.
        if (pressesSpace(event)) return
        if (gestures.space_pan.enabled) {
          spaceHeld.current = true
          event.preventDefault()
        }
        return
      }
      if (
        gestures.undo.enabled &&
        modifierHeld(gestures.undo.modifier, event) &&
        event.key.toLowerCase() === 'z' &&
        !event.shiftKey
      ) {
        event.preventDefault()
        releasePointerFocus()
        void afterStrokes(() =>
          call(commands.undo).then(() => refresh(projectKey, pagesKey, pageKey)),
        ).catch(() => undefined)
        return
      }
      if (
        gestures.redo.enabled &&
        modifierHeld(gestures.redo.modifier, event) &&
        event.shiftKey &&
        event.key.toLowerCase() === 'z'
      ) {
        event.preventDefault()
        releasePointerFocus()
        void afterStrokes(() =>
          call(commands.redo).then(() => refresh(projectKey, pagesKey, pageKey)),
        ).catch(() => undefined)
        return
      }
      if (
        gestures.select_all.enabled &&
        modifierHeld(gestures.select_all.modifier, event) &&
        event.key.toLowerCase() === 'a' &&
        page
      ) {
        event.preventDefault()
        releasePointerFocus()
        selectLayers(page.layers.filter(selectableLayer).map((layer) => layer.id))
        return
      }
      if (
        gestures.delete_layers.enabled &&
        (event.key === 'Delete' || event.key === 'Backspace') &&
        state.selectedLayers.length > 0
      ) {
        event.preventDefault()
        releasePointerFocus()
        void call(commands.deleteLayers, state.selectedLayers)
          .then(() => refresh(projectKey, pagesKey, pageKey))
          .catch(() => undefined)
        return
      }
      if (shortcutEnabled.fit && event.key.toLowerCase() === state.shortcuts.fit) {
        releasePointerFocus()
        requestCanvasFit()
        return
      }
      // The letters below are shortcuts only on their own: held with a modifier they are
      // other commands, such as Ctrl+Y for redo, which mustn't switch tools.
      if (event.key !== 'Escape' && (event.ctrlKey || event.metaKey || event.altKey)) return
      if (
        shortcutEnabled.toggle_text &&
        page &&
        event.key.toLowerCase() === state.shortcuts.toggle_text
      ) {
        releasePointerFocus()
        const textGroup = page.layers.find((layer) => isGroupLayer(layer) && layer.role === 'text')
        if (textGroup) {
          void call(commands.setVisibility, [textGroup.id], !textGroup.visibility.visible, null)
            .then(() => refresh(projectKey, pageKey))
            .catch(() => undefined)
        }
        return
      }
      if (
        shortcutEnabled.toggle_cleanup &&
        page &&
        event.key.toLowerCase() === state.shortcuts.toggle_cleanup
      ) {
        releasePointerFocus()
        const cleanup = page.layers.find(
          (layer) => layer.type === 'raster' && layer.kind === 'cleanup',
        )
        if (cleanup) {
          void call(commands.setVisibility, [cleanup.id], !cleanup.visibility.visible, null)
            .then(() => refresh(projectKey, pageKey))
            .catch(() => undefined)
        }
        return
      }
      if (gestures.cancel_gesture.enabled && event.key === 'Escape') {
        releasePointerFocus()
        cancelGesture()
        colorSampling?.cancel()
        selectLayers([])
        return
      }
      const next = (
        [
          'select',
          'text',
          'ocr_brush',
          'draw',
          'texture_brush',
          'clone_brush',
          'eraser',
          'remove',
          'color_picker',
          'pan',
        ] as const
      ).find(
        (action) => shortcutEnabled[action] && state.shortcuts[action] === event.key.toLowerCase(),
      )
      if (next) {
        releasePointerFocus()
        setTool(next)
      }
    }

    const up = (event: KeyboardEvent) => {
      if (event.key === 'Alt') event.preventDefault()
      if (event.code === 'Space') spaceHeld.current = false
    }
    const blur = () => {
      spaceHeld.current = false
      cancelGesture()
    }
    // Pressing anywhere gives up on typing into a box that is not there yet.
    const press = () => useKoharuStore.setState({ typeahead: null })

    window.addEventListener('pointerdown', press, true)
    window.addEventListener('keydown', down)
    window.addEventListener('keyup', up)
    window.addEventListener('blur', blur)
    return () => {
      window.removeEventListener('pointerdown', press, true)
      window.removeEventListener('keydown', down)
      window.removeEventListener('keyup', up)
      window.removeEventListener('blur', blur)
    }
  }, [afterStrokes, cancelGesture, colorSampling, page, requestCanvasFit, selectLayers, setTool])

  const clientPagePoint = (clientX: number, clientY: number) =>
    pagePoint(
      clientX,
      clientY,
      surface.current!.getBoundingClientRect(),
      useKoharuStore.getState().camera,
    )

  const clientPhysicalPoint = (clientX: number, clientY: number) =>
    physicalPoint(clientX, clientY, surface.current!.getBoundingClientRect())

  const framesFor = (layers: string[]): TransformFrame[] =>
    expandLayerSelection(page?.layers ?? [], layers).flatMap((id) => {
      const layer = page?.layers.find((candidate) => candidate.id === id)
      const movable = layer && selectableLayer(layer) && drawnLayer(page!.layers, layer)
      const frame = movable ? controlFrame(layer, layerFrames) : null
      return frame ? [{ element: id, frame }] : []
    })

  const moveGesture = (
    pointer: number,
    samples: ReadonlyArray<{ clientX: number; clientY: number }>,
  ) => {
    const current = gesture.current
    const sample = samples.at(-1)
    if (!page || !sample) return
    const physical = clientPhysicalPoint(sample.clientX, sample.clientY)
    setCursor(physical)
    if (!current || current.pointer !== pointer) {
      if (tool === 'select') {
        setHovered(
          hitTestLayers(page.layers, clientPagePoint(sample.clientX, sample.clientY), layerFrames)
            ?.id ?? null,
        )
      }
      return
    }

    if (current.kind === 'pan') {
      const { zoom } = useKoharuStore.getState().camera
      const bounds = surface.current!.getBoundingClientRect()
      const dpr = window.devicePixelRatio
      let translation: [number, number] = [
        current.translation[0] + physical.x - current.start.x,
        current.translation[1] + physical.y - current.start.y,
      ]
      translation = clampCameraTranslation(
        translation,
        zoom,
        pageWidth ?? page.size.width,
        pageHeight ?? page.size.height,
        bounds.width * dpr,
        bounds.height * dpr,
        dpr,
      )
      useKoharuStore.setState({ camera: { zoom, translation, fitted: false } })
      return
    }

    const points = samples.map((value) => clientPagePoint(value.clientX, value.clientY))
    const point = points.at(-1)!
    if (current.kind === 'move') {
      updateTransform(
        translateFrames(current.originals, {
          x: point.x - current.start.x,
          y: point.y - current.start.y,
        }),
      )
    } else if (current.kind === 'text') {
      current.frame = draftFrame(current.start, point)
      setDraft(current.frame)
    } else if (isStroke(current)) {
      extendStroke(current, points)
    }
  }

  // Each point takes the size the brush has now, so resizing applies within a stroke.
  const extendStroke = (stroke: StrokeGesture, samples: Point[]) => {
    const points = samples.map(brushPoint)
    stroke.points.push(...points)
    strokeUpdates.schedule({ kind: stroke.kind, points })
  }

  const finishGesture = () => {
    const current = gesture.current
    gesture.current = null
    if (!current || !page) return
    if (current.kind === 'move') {
      finishTransform()
    } else if (current.kind === 'text') {
      // A text box exists only as a dragged area; a click never creates one.
      const { zoom } = useKoharuStore.getState().camera
      const smallest = (MIN_TEXT_BOX_DRAG * window.devicePixelRatio) / zoom
      const dragged = current.frame.width >= smallest && current.frame.height >= smallest
      setDraft(null)
      if (!dragged) return
      useKoharuStore.setState({ typeahead: '' })
      void call(commands.addTextBox, current.frame)
        .then((result) => {
          selectLayers([result.layer])
          requestTranslationFocus(result.layer)
          return refresh(projectKey, pagesKey, pageKey)
        })
        .catch(() => useKoharuStore.setState({ typeahead: null }))
    } else if (isStroke(current)) {
      setStrokeOffset(null)
      strokeUpdates.commit()
      try {
        canvas?.finishStroke()
      } catch (error) {
        receiveError(errorMessage(error))
        return
      }
      saveBrushStroke(current)
    }
  }

  // Commands that write pixels take their turn with every other edit; model jobs run long,
  // so they only hold back the strokes after them.
  const saveBrushStroke = ({
    color,
    layer,
    ocr,
    offset,
    page: target,
    points,
    stroke,
    text,
    texture,
    kind,
  }: StrokeGesture) => {
    const reload = () => refresh(projectKey, pagesKey, pageKey)
    // A saved stroke selects its layer, unless something else was picked since its release.
    const selection = useKoharuStore.getState().selectedLayers
    const select = async (result: { layer: string; revision: number }) => {
      if (useKoharuStore.getState().selectedLayers === selection) selectLayers([result.layer])
      await reload()
      return result.revision
    }
    const write = (save: () => Promise<number>) =>
      saveStroke(stroke, async () => {
        savingStroke.current = true
        try {
          return await enqueue(save)
        } finally {
          savingStroke.current = false
        }
      })
    const model = (save: () => Promise<number | null>) => {
      modelStrokes.current += 1
      saveStroke(stroke, () => save().finally(() => (modelStrokes.current -= 1)))
    }

    if (kind === 'clone') {
      write(async () => {
        const { revision } = await call(commands.paintClone, target, points, offset!)
        await reload()
        return revision
      })
    } else if (kind === 'paint') {
      write(() => call(commands.commitPaint, target, layer, points, color!).then(select))
    } else if (text) {
      // The text box stays selected, so the next stroke erases it too.
      write(async () => {
        const revision = await call(commands.eraseText, target, layer!, points, text === 'restore')
        await reload()
        return revision
      })
    } else if (kind === 'erase') {
      write(() => call(commands.commitErase, target, layer!, points).then(select))
    } else if (texture === 'paint') {
      write(async () => {
        const { revision } = await call(commands.paintTexture, target, points)
        await reload()
        return revision
      })
    } else if (texture === 'sample') {
      // The purple overlay stays while the sample is taken, which may run LaMa.
      sampling.current = true
      model(async () => {
        try {
          await call(commands.sampleTexture, target, points)
        } finally {
          sampling.current = false
        }
        const { textureTarget, setTextureReady, setTool } = useKoharuStore.getState()
        setTextureReady(true)
        if (textureTarget) {
          await call(commands.fillTextWithTexture, textureTarget.layers, textureTarget.stroke)
          setTool('select')
          await refresh(projectKey, pageKey)
        }
        return null
      })
    } else if (ocr) {
      model(async () => {
        const { revision } = await call(commands.addOcrBrush, target, points)
        await reload()
        return revision
      })
    } else {
      model(() => call(commands.commitInpaint, target, points))
    }
  }

  // A brush stroke is in page coordinates, so it can start while the next frame of the shown
  // page loads; the other tools need that frame.
  const drawable =
    canvasState.status === 'ready' ||
    (isBrushTool(tool) && canvasState.status === 'switching' && shownPage.current === page?.id)

  return (
    <main className='relative flex h-full min-h-0 min-w-0 flex-col overflow-hidden bg-[var(--surface-canvas)]'>
      <CanvasCommandBar />
      <div className='relative flex min-h-0 min-w-0 flex-1'>
        <ToolBar />
        <div
          ref={surface}
          tabIndex={0}
          aria-label={t('canvas.surface')}
          aria-busy={page ? canvasState.status !== 'ready' : undefined}
          className='relative min-h-0 min-w-0 flex-1 touch-none overflow-hidden bg-[var(--surface-canvas)] outline-none'
          style={{
            cursor: drawable ? (pickingSource ? 'crosshair' : canvasCursors[tool]) : undefined,
          }}
          onContextMenu={(event) => event.preventDefault()}
          onPointerDown={(event) => {
            if (!page || !canvas || canvasRevision === null || event.button > 1) return
            const panning = event.button === 1 || tool === 'pan' || spaceHeld.current
            // Brush strokes queue up behind the ones being saved; other edits wait.
            if (
              !panning &&
              (!drawable || (!isBrushTool(tool) && (commitPending.current || savingStroke.current)))
            )
              return
            if (event.target instanceof Element && event.target.closest('[data-canvas-control]'))
              return
            event.currentTarget.focus()
            event.currentTarget.setPointerCapture(event.pointerId)
            const physical = clientPhysicalPoint(event.clientX, event.clientY)
            const point = clientPagePoint(event.clientX, event.clientY)
            setCursor(physical)

            if (panning) {
              gesture.current = {
                kind: 'pan',
                pointer: event.pointerId,
                start: physical,
                translation: useKoharuStore.getState().camera.translation,
              }
            } else if (tool === 'select') {
              const target = hitTestLayers(page.layers, point, layerFrames)
              const additive = event.shiftKey || event.ctrlKey || event.metaKey
              if (!target) {
                if (!additive) selectLayers([])
                return
              }
              const next = additive
                ? selected.includes(target.id)
                  ? selected.filter((id) => id !== target.id)
                  : [...selected, target.id]
                : selected.includes(target.id)
                  ? selected
                  : [target.id]
              selectLayers(next)
              // A hidden text box is only selected: there is nothing to drag.
              if (!next.includes(target.id) || !drawnLayer(page.layers, target)) return
              const originals = framesFor(next)
              if (!originals.length) return
              gesture.current = { kind: 'move', pointer: event.pointerId, start: point, originals }
              beginTransform(originals)
            } else if (tool === 'text') {
              const frame = draftFrame(point, point)
              gesture.current = { kind: 'text', pointer: event.pointerId, start: point, frame }
              setDraft(frame)
            } else if (tool === 'ocr_brush') {
              // One job at a time: brush strokes wait for each other, but not for a batch run.
              const running = Object.values(useKoharuStore.getState().jobs).some(
                (job) => job.state === 'running',
              )
              if (running && modelStrokes.current === 0) return
              strokeUpdates.clear()
              gesture.current = {
                kind: 'inpaint',
                pointer: event.pointerId,
                page: page.id,
                stroke: 0,
                layer: null,
                points: [brushPoint(point)],
                ocr: true,
              }
              try {
                gesture.current.stroke = canvas.beginStroke({
                  page: page.id,
                  kind: 'inpaint',
                  layer: null,
                  point: brushPoint(point),
                })
              } catch (error) {
                gesture.current = null
                receiveError(errorMessage(error))
              }
            } else if ((tool === 'draw' || tool === 'eraser') && textTarget) {
              // One selected text box takes the stroke: nothing else on the page changes.
              const mode = tool === 'draw' ? 'restore' : 'erase'
              strokeUpdates.clear()
              gesture.current = {
                kind: 'erase',
                text: mode,
                pointer: event.pointerId,
                page: page.id,
                stroke: 0,
                layer: textTarget.id,
                points: [brushPoint(point)],
              }
              try {
                gesture.current.stroke = canvas.beginStroke({
                  page: page.id,
                  kind: mode,
                  layer: textTarget.id,
                  point: brushPoint(point),
                })
              } catch (error) {
                gesture.current = null
                receiveError(errorMessage(error))
              }
            } else if (tool === 'draw') {
              if (cleanupLayer && !selected.includes(cleanupLayer.id)) {
                selectLayers([cleanupLayer.id])
              }
              strokeUpdates.clear()
              const color = hexToRgba(brush.color)
              gesture.current = {
                kind: 'paint',
                pointer: event.pointerId,
                page: page.id,
                stroke: 0,
                layer: cleanupLayer?.id ?? null,
                points: [brushPoint(point)],
                color,
              }
              try {
                gesture.current.stroke = canvas.beginStroke({
                  page: page.id,
                  kind: 'paint',
                  layer: cleanupLayer?.id ?? null,
                  point: brushPoint(point),
                  color,
                })
              } catch (error) {
                gesture.current = null
                receiveError(errorMessage(error))
              }
            } else if (tool === 'eraser') {
              const eraseTarget = cleanupLayer ?? activeRaster
              if (!eraseTarget) {
                receiveError('Select a paint or cleanup layer before using the Eraser.')
                return
              }
              if (cleanupLayer && !selected.includes(cleanupLayer.id)) {
                selectLayers([cleanupLayer.id])
              }
              strokeUpdates.clear()
              gesture.current = {
                kind: 'erase',
                pointer: event.pointerId,
                page: page.id,
                stroke: 0,
                layer: eraseTarget.id,
                points: [brushPoint(point)],
              }
              try {
                gesture.current.stroke = canvas.beginStroke({
                  page: page.id,
                  kind: 'erase',
                  layer: eraseTarget.id,
                  point: brushPoint(point),
                })
              } catch (error) {
                gesture.current = null
                receiveError(errorMessage(error))
              }
            } else if (tool === 'texture_brush') {
              strokeUpdates.clear()
              gesture.current = {
                kind: 'inpaint',
                pointer: event.pointerId,
                page: page.id,
                stroke: 0,
                layer: null,
                points: [brushPoint(point)],
                // A stroke drawn while the sample is taken paints it, unless the sample fills text.
                texture:
                  useKoharuStore.getState().textureReady ||
                  (sampling.current && !useKoharuStore.getState().textureTarget)
                    ? 'paint'
                    : 'sample',
              }
              try {
                gesture.current.stroke = canvas.beginStroke({
                  page: page.id,
                  kind: 'inpaint',
                  layer: null,
                  point: brushPoint(point),
                })
              } catch (error) {
                gesture.current = null
                receiveError(errorMessage(error))
              }
            } else if (tool === 'clone_brush') {
              const { cloneSource, cloneAligned, setCloneSource } = useKoharuStore.getState()
              if (cloneSource?.page !== page.id) {
                // The first click picks where to copy from; the strokes after it paint.
                if (
                  point.x >= 0 &&
                  point.y >= 0 &&
                  point.x <= (pageWidth ?? page.size.width) &&
                  point.y <= (pageHeight ?? page.size.height)
                ) {
                  setCloneSource({ page: page.id, at: point, offset: null })
                }
              } else {
                // Whole pixels, so the copy is never resampled.
                const offset: [number, number] = (cloneAligned && cloneSource.offset) || [
                  Math.round(cloneSource.at.x - point.x),
                  Math.round(cloneSource.at.y - point.y),
                ]
                strokeUpdates.clear()
                gesture.current = {
                  kind: 'clone',
                  pointer: event.pointerId,
                  page: page.id,
                  stroke: 0,
                  layer: null,
                  points: [brushPoint(point)],
                  offset,
                }
                try {
                  gesture.current.stroke = canvas.beginStroke({
                    page: page.id,
                    kind: 'clone',
                    layer: null,
                    point: brushPoint(point),
                    offset,
                  })
                  setCloneSource({ ...cloneSource, offset })
                  setStrokeOffset(offset)
                } catch (error) {
                  gesture.current = null
                  receiveError(errorMessage(error))
                }
              }
            } else if (tool === 'remove') {
              strokeUpdates.clear()
              gesture.current = {
                kind: 'inpaint',
                pointer: event.pointerId,
                page: page.id,
                stroke: 0,
                layer: null,
                points: [brushPoint(point)],
              }
              try {
                gesture.current.stroke = canvas.beginStroke({
                  page: page.id,
                  kind: 'inpaint',
                  layer: null,
                  point: brushPoint(point),
                })
              } catch (error) {
                gesture.current = null
                receiveError(errorMessage(error))
              }
            } else if (tool === 'color_picker') {
              void canvas
                .sampleColor(physical)
                .then((color) => {
                  const hex = rgbaToHex(color)
                  if (!colorSampling?.complete(hex)) setBrush({ ...brush, color: hex })
                })
                .catch((error: unknown) => receiveError(errorMessage(error)))
            }
            event.preventDefault()
          }}
          onPointerMove={(event) => {
            if (!page) return
            const coalesced = event.nativeEvent.getCoalescedEvents?.() ?? [event.nativeEvent]
            moveGesture(event.pointerId, coalesced.length ? coalesced : [event.nativeEvent])
          }}
          onPointerUp={(event) => {
            moveGesture(event.pointerId, [event.nativeEvent])
            finishGesture()
            if (event.currentTarget.hasPointerCapture(event.pointerId)) {
              event.currentTarget.releasePointerCapture(event.pointerId)
            }
          }}
          onPointerCancel={() => cancelGesture()}
          onPointerLeave={(event) => {
            if (!event.currentTarget.hasPointerCapture(event.pointerId)) {
              setHovered(null)
              setCursor(null)
            }
          }}
          onWheel={(event) => {
            if (!page) return
            event.preventDefault()
            const { gestures } = useKoharuStore.getState()
            const modifierPressed = (modifier: ShortcutModifier): boolean =>
              modifier === 'ctrl'
                ? event.ctrlKey || event.metaKey
                : modifier === 'alt'
                  ? event.altKey
                  : event.shiftKey
            if (
              gestures.brush_wheel.enabled &&
              modifierPressed(gestures.brush_wheel.modifier) &&
              isBrushTool(tool)
            ) {
              if (event.deltaY !== 0) {
                const currentBrush = useKoharuStore.getState().brush
                const delta = event.deltaY < 0 ? BRUSH_DIAMETER_STEP : -BRUSH_DIAMETER_STEP
                const nextDiameter = clamp(
                  currentBrush.diameter + delta,
                  MIN_BRUSH_DIAMETER,
                  MAX_BRUSH_DIAMETER,
                )
                if (nextDiameter !== currentBrush.diameter) {
                  setBrush({ ...currentBrush, diameter: nextDiameter })
                  const current = gesture.current
                  if (isStroke(current)) {
                    // Resize under the pointer now, without waiting for it to move.
                    extendStroke(current, [clientPagePoint(event.clientX, event.clientY)])
                  }
                }
              }
              return
            }
            const point = clientPhysicalPoint(event.clientX, event.clientY)
            const current = useKoharuStore.getState().camera
            let zoom = current.zoom
            let translation = current.translation
            if (gestures.zoom_wheel.enabled && modifierPressed(gestures.zoom_wheel.modifier)) {
              zoom = clamp(current.zoom * Math.exp(-event.deltaY * 0.0015), 0.02, 16)
              const pageX = (point.x - current.translation[0]) / current.zoom
              const pageY = (point.y - current.translation[1]) / current.zoom
              translation = [point.x - pageX * zoom, point.y - pageY * zoom]
            } else {
              const dpr = window.devicePixelRatio
              let deltaX = event.deltaX
              let deltaY = event.deltaY
              if (
                gestures.pan_horizontal_wheel.enabled &&
                modifierPressed(gestures.pan_horizontal_wheel.modifier) &&
                deltaX === 0
              ) {
                deltaX = deltaY
                deltaY = 0
              }
              translation = [
                current.translation[0] - deltaX * dpr,
                current.translation[1] - deltaY * dpr,
              ]
            }
            const bounds = event.currentTarget.getBoundingClientRect()
            const dpr = window.devicePixelRatio
            translation = clampCameraTranslation(
              translation,
              zoom,
              pageWidth ?? page.size.width,
              pageHeight ?? page.size.height,
              bounds.width * dpr,
              bounds.height * dpr,
              dpr,
            )
            useKoharuStore.setState({ camera: { zoom, translation, fitted: false } })
          }}
        >
          <canvas
            ref={setCanvasElement}
            data-testid='webgpu-canvas'
            aria-hidden
            className='pointer-events-none absolute inset-0 block size-full'
          />
          {page && drawable && (
            <CanvasOverlay
              page={page}
              selected={selected}
              hovered={hovered}
              frames={layerFrames}
              previews={previews}
              draft={draft}
              cursor={cursor}
              brushSize={brush.diameter}
              showBrushCursor={isBrushTool(tool) && !pickingSource}
              clone={
                cloneFrom && {
                  at: cloneFrom.at,
                  offset: strokeOffset ?? (cloneAligned ? cloneFrom.offset : null),
                }
              }
              outlineOnly={tool === 'eraser' || (tool === 'draw' && Boolean(textTarget))}
              warpPreview={warpPreview}
              onTransformStart={beginTransform}
              onTransformFrame={updateTransform}
              onTransformEnd={finishTransform}
              onWarpStart={beginWarp}
              onWarpFrame={updateWarp}
              onWarpEnd={finishWarp}
            />
          )}
          {page && canvasState.status === 'error' && (
            <div
              role='alert'
              className={
                canvasState.hasFrame
                  ? 'absolute inset-x-0 top-3 z-20 flex justify-center px-3'
                  : 'absolute inset-0 z-20 grid place-items-center bg-[var(--surface-canvas)]/90 p-6'
              }
            >
              <div
                className={
                  canvasState.hasFrame
                    ? 'flex max-w-sm flex-col items-center gap-2 rounded-md border border-border bg-popover/95 p-3 text-center shadow-sm'
                    : 'flex max-w-sm flex-col items-center gap-2 text-center'
                }
              >
                <p className='text-sm font-medium text-foreground'>{t('canvas.unavailable')}</p>
                {canvasState.error && (
                  <p className='text-xs leading-relaxed text-muted-foreground'>
                    {canvasState.error.message}
                  </p>
                )}
                <Button
                  data-canvas-control
                  size='sm'
                  variant='outline'
                  className='mt-1'
                  onClick={canvasState.retry}
                >
                  {t('errors.tryAgain')}
                </Button>
              </div>
            </div>
          )}
          {!page && (
            <div className='pointer-events-none absolute inset-0 grid place-items-center'>
              <p className='text-[12px] text-muted-foreground'>{t('canvas.empty')}</p>
            </div>
          )}
        </div>
      </div>
    </main>
  )
}

/** A key pressed before the new text box can take it: text for it, never a shortcut. */
function holdTypedKey(event: KeyboardEvent, typed: string) {
  // AltGr reads as Ctrl+Alt, but types a character.
  if ((event.ctrlKey || event.metaKey || event.altKey) && !event.getModifierState('AltGraph')) {
    if (!event.altKey) event.preventDefault()
    return
  }
  event.preventDefault()
  const next =
    event.key === 'Backspace'
      ? typed.slice(0, -1)
      : event.key === 'Enter'
        ? `${typed}\n`
        : event.key.length === 1
          ? typed + event.key
          : typed
  useKoharuStore.setState({ typeahead: next })
}

function hexToRgba(hex: string): [number, number, number, number] {
  const value = hex.replace('#', '')
  return [
    Number.parseInt(value.slice(0, 2), 16),
    Number.parseInt(value.slice(2, 4), 16),
    Number.parseInt(value.slice(4, 6), 16),
    255,
  ]
}

function rgbaToHex(color: [number, number, number, number]): string {
  return `#${color
    .slice(0, 3)
    .map((channel) => channel.toString(16).padStart(2, '0'))
    .join('')}`.toUpperCase()
}

function clamp(value: number, minimum: number, maximum: number): number {
  return Math.min(maximum, Math.max(minimum, value))
}

function containCamera(
  viewportWidth: number,
  viewportHeight: number,
  pageWidth: number,
  pageHeight: number,
): CanvasView {
  if (viewportWidth <= 0 || viewportHeight <= 0 || pageWidth <= 0 || pageHeight <= 0) {
    return { zoom: 1, translation: [0, 0] }
  }
  const zoom = Math.max(
    Number.EPSILON,
    Math.min(viewportWidth / pageWidth, viewportHeight / pageHeight),
  )
  return {
    zoom,
    translation: [
      (viewportWidth - pageWidth * zoom) * 0.5,
      (viewportHeight - pageHeight * zoom) * 0.5,
    ],
  }
}

function errorMessage(error: unknown): string {
  if (error instanceof Error) return error.message
  return typeof error === 'string' ? error : 'The WebGPU canvas returned an unknown error.'
}

function clampCameraTranslation(
  translation: [number, number],
  zoom: number,
  pageWidth: number,
  pageHeight: number,
  viewportWidth: number,
  viewportHeight: number,
  dpr: number,
): [number, number] {
  const minOverlap = 100 * dpr
  const minX = minOverlap - pageWidth * zoom
  const minY = minOverlap - pageHeight * zoom
  const maxX = viewportWidth - minOverlap
  const maxY = viewportHeight - minOverlap

  const x =
    minX <= maxX ? clamp(translation[0], minX, maxX) : (viewportWidth - pageWidth * zoom) * 0.5
  const y =
    minY <= maxY ? clamp(translation[1], minY, maxY) : (viewportHeight - pageHeight * zoom) * 0.5
  return [x, y]
}

function brushPoint({ x, y }: Point): BrushPoint {
  return { x, y, diameter: useKoharuStore.getState().brush.diameter }
}

function mergeStrokeUpdates(current: StrokeUpdate, next: StrokeUpdate): StrokeUpdate {
  if (current.kind !== next.kind) return next
  current.points.push(...next.points)
  return current
}

function useFrameCommand<Value>(
  execute: (value: Value) => void | Promise<unknown>,
  merge?: (current: Value, next: Value) => Value,
): FrameCommand<Value> {
  const executeRef = useRef(execute)
  executeRef.current = execute
  const command = useRef<FrameCommand<Value> | null>(null)
  command.current ??= new FrameCommand((value) => executeRef.current(value), merge)

  useEffect(() => () => command.current?.clear(), [])
  return command.current
}

class FrameCommand<Value> {
  private pending: Value | undefined
  private frame: number | null = null

  constructor(
    private readonly execute: (value: Value) => void | Promise<unknown>,
    private readonly merge: (current: Value, next: Value) => Value = (_current, next) => next,
  ) {}

  schedule(value: Value): void {
    this.pending = this.pending === undefined ? value : this.merge(this.pending, value)
    if (this.frame !== null) return
    this.frame = requestAnimationFrame(() => {
      this.frame = null
      this.executePending()
    })
  }

  commit(): void {
    if (this.frame !== null) {
      cancelAnimationFrame(this.frame)
      this.frame = null
    }
    this.executePending()
  }

  clear(): void {
    if (this.frame !== null) cancelAnimationFrame(this.frame)
    this.frame = null
    this.pending = undefined
  }

  private executePending(): void {
    const value = this.pending
    if (value === undefined) return
    this.pending = undefined
    try {
      void Promise.resolve(this.execute(value)).catch((error: unknown) =>
        receiveError(errorMessage(error)),
      )
    } catch (error) {
      receiveError(errorMessage(error))
    }
  }
}
