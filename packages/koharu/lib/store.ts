'use client'

import { create } from 'zustand'

import type {
  CanvasState,
  Download,
  EntityId,
  Job,
  Model,
  Frame,
  Preferences,
  ShortcutsConfig,
  Stage,
  StartupState,
  ModelResources,
} from '@koharu/bridge/protocol'
import { toast } from '@koharu/ui/components/toast'

export type CanvasTool =
  | 'select'
  | 'text'
  | 'ocr_brush'
  | 'draw'
  | 'eraser'
  | 'color_picker'
  | 'remove'
  | 'texture_brush'
  | 'clone_brush'
  | 'pan'
export const MIN_BRUSH_DIAMETER = 1
export const MAX_BRUSH_DIAMETER = 128

export function isBrushTool(tool: CanvasTool): boolean {
  return (
    tool === 'draw' ||
    tool === 'eraser' ||
    tool === 'remove' ||
    tool === 'ocr_brush' ||
    tool === 'texture_brush' ||
    tool === 'clone_brush'
  )
}

export interface CanvasBrush {
  diameter: number
  color: string
}
/** Where the Clone Brush copies from, on the page it was picked on. */
export interface CloneSource {
  page: EntityId
  at: { x: number; y: number }
  /** From a painted point to the point it copies, once a stroke has taken it. */
  offset: [number, number] | null
}
export type InspectorSection = 'copy' | 'type' | 'layers'
export type ShortcutAction = CanvasTool | 'fit' | 'toggle_text' | 'toggle_cleanup'
export type Shortcuts = Record<ShortcutAction, string>
export type ShortcutModifier = 'ctrl' | 'alt' | 'shift'
export type ModifierBinding = { modifier: ShortcutModifier; enabled: boolean }
export type GestureBinding = { enabled: boolean }

export type NormalizedShortcutsConfig = {
  keys: Record<ShortcutAction, string>
  enabled: Record<ShortcutAction, boolean>
  undo: ModifierBinding
  redo: ModifierBinding
  select_all: ModifierBinding
  brush_wheel: ModifierBinding
  pan_horizontal_wheel: ModifierBinding
  zoom_wheel: ModifierBinding
  delete_layers: GestureBinding
  cancel_gesture: GestureBinding
  space_pan: GestureBinding
}

export type GestureBindings = {
  undo: ModifierBinding
  redo: ModifierBinding
  select_all: ModifierBinding
  brush_wheel: ModifierBinding
  pan_horizontal_wheel: ModifierBinding
  zoom_wheel: ModifierBinding
  delete_layers: GestureBinding
  cancel_gesture: GestureBinding
  space_pan: GestureBinding
}

export const defaultGestures: GestureBindings = {
  undo: { modifier: 'ctrl', enabled: true },
  redo: { modifier: 'ctrl', enabled: true },
  select_all: { modifier: 'ctrl', enabled: true },
  brush_wheel: { modifier: 'shift', enabled: true },
  pan_horizontal_wheel: { modifier: 'alt', enabled: true },
  zoom_wheel: { modifier: 'ctrl', enabled: true },
  delete_layers: { enabled: true },
  cancel_gesture: { enabled: true },
  space_pan: { enabled: true },
}

export const defaultShortcutEnabled: Record<ShortcutAction, boolean> = {
  select: true,
  text: true,
  ocr_brush: true,
  draw: true,
  eraser: true,
  color_picker: true,
  remove: true,
  texture_brush: true,
  clone_brush: true,
  pan: true,
  fit: true,
  toggle_text: true,
  toggle_cleanup: true,
}

/// A fully populated config: every optional protocol field resolved against
/// the defaults, ready for the settings UI and persistence.
export function normalizeShortcuts(config?: ShortcutsConfig): NormalizedShortcutsConfig {
  const base: NormalizedShortcutsConfig = {
    keys: { ...defaultShortcuts },
    enabled: { ...defaultShortcutEnabled },
    ...defaultGestures,
  }
  if (!config) return base
  return {
    keys: { ...base.keys, ...config.keys },
    enabled: { ...base.enabled, ...config.enabled },
    undo: { ...base.undo, ...config.undo },
    redo: { ...base.redo, ...config.redo },
    select_all: { ...base.select_all, ...config.select_all },
    brush_wheel: { ...base.brush_wheel, ...config.brush_wheel },
    pan_horizontal_wheel: { ...base.pan_horizontal_wheel, ...config.pan_horizontal_wheel },
    zoom_wheel: { ...base.zoom_wheel, ...config.zoom_wheel },
    delete_layers: { ...base.delete_layers, ...config.delete_layers },
    cancel_gesture: { ...base.cancel_gesture, ...config.cancel_gesture },
    space_pan: { ...base.space_pan, ...config.space_pan },
  }
}
export type PipelineScope = 'page' | 'selected-pages' | 'project'
export const pipelineStages: readonly Stage[] = ['detection', 'ocr', 'inpainting', 'translation']

interface KoharuStore {
  initialized: boolean
  preferences: Preferences | null
  translationModels: Model[]
  resources: ModelResources | null
  jobs: Record<string, Job>
  downloads: Record<string, Download>
  camera: { zoom: number; translation: [number, number]; fitted: boolean }
  canvasPage: EntityId | null
  canvasRevision: number | null
  canvasGeneration: number
  canvasSize: [number, number]
  fitCanvasRequest: number
  translationFocus: EntityId | null
  /** What was typed while a new text box was being made, kept for its translation field;
   * null when no box is being made. Shortcuts wait while it is not null. */
  typeahead: string | null
  layerFrames: Record<EntityId, Frame>
  selectedLayers: EntityId[]
  selectedPages: EntityId[]
  tool: CanvasTool
  brush: CanvasBrush
  inspector: InspectorSection
  processingScope: PipelineScope
  processingStages: Stage[]
  settingsOpen: boolean
  shortcuts: Shortcuts
  shortcutEnabled: Record<ShortcutAction, boolean>
  gestures: GestureBindings
  selectPages: (pages: EntityId[]) => void
  showInspector: (section: InspectorSection) => void
  setProcessingScope: (scope: PipelineScope) => void
  setProcessingStages: (stages: Stage[]) => void
  setSettingsOpen: (open: boolean) => void
  selectLayers: (layers: EntityId[]) => void
  setTool: (tool: CanvasTool) => void
  /** Whether a texture has been sampled, so the texture brush paints rather than samples. */
  textureReady: boolean
  /** Text layers waiting to be filled with the next sample. */
  textureTarget: { layers: EntityId[]; stroke: boolean } | null
  setTextureReady: (ready: boolean) => void
  /** Switches to the texture brush to sample a fill for `layers`. */
  pickTextureFor: (layers: EntityId[], stroke: boolean) => void
  setBrush: (brush: CanvasBrush) => void
  /** `null` until a click picks it; choosing the Clone Brush again starts over. */
  cloneSource: CloneSource | null
  /** Every stroke keeps the first one's offset, rather than starting from the source again. */
  cloneAligned: boolean
  setCloneSource: (source: CloneSource | null) => void
  setCloneAligned: (aligned: boolean) => void
  setShortcut: (action: ShortcutAction, key: string) => void
  setShortcutEnabled: (action: ShortcutAction, enabled: boolean) => void
  setGesture: <Name extends keyof GestureBindings>(
    name: Name,
    patch: Partial<GestureBindings[Name]>,
  ) => void
  requestCanvasFit: () => void
  requestTranslationFocus: (layer: EntityId) => void
  clearTranslationFocus: () => void
  dismissJob: (id: string) => void
  dismissDownload: (id: number) => void
}

export const defaultShortcuts: Shortcuts = {
  select: 'v',
  text: 't',
  ocr_brush: 'o',
  draw: 'b',
  eraser: 'e',
  color_picker: 'i',
  remove: 'j',
  texture_brush: 'y',
  clone_brush: 's',
  pan: 'h',
  fit: '0',
  toggle_text: 'q',
  toggle_cleanup: 'w',
}

export const useKoharuStore = create<KoharuStore>()((set) => ({
  initialized: false,
  preferences: null,
  translationModels: [],
  resources: null,
  jobs: {},
  downloads: {},
  camera: { zoom: 1, translation: [0, 0], fitted: true },
  canvasPage: null,
  canvasRevision: null,
  canvasGeneration: 0,
  canvasSize: [0, 0],
  fitCanvasRequest: 0,
  translationFocus: null,
  typeahead: null,
  layerFrames: {},
  selectedLayers: [],
  selectedPages: [],
  tool: 'select',
  brush: { diameter: 48, color: '#FFFFFF' },
  inspector: 'copy',
  processingScope: 'project',
  processingStages: [...pipelineStages],
  settingsOpen: false,
  shortcuts: defaultShortcuts,
  shortcutEnabled: defaultShortcutEnabled,
  gestures: defaultGestures,
  selectPages: (selectedPages) => set({ selectedPages: [...new Set(selectedPages)] }),
  showInspector: (inspector) => set({ inspector }),
  setProcessingScope: (processingScope) => set({ processingScope }),
  setProcessingStages: (processingStages) => set({ processingStages }),
  setSettingsOpen: (settingsOpen) => set({ settingsOpen }),
  selectLayers: (selectedLayers) => set({ selectedLayers: [...new Set(selectedLayers)] }),
  setTool: (tool) =>
    set({
      tool,
      ...(tool !== 'texture_brush' && { textureTarget: null }),
      ...(tool === 'clone_brush' && { cloneSource: null }),
    }),
  textureReady: false,
  textureTarget: null,
  setTextureReady: (textureReady) => set({ textureReady }),
  pickTextureFor: (layers, stroke) =>
    set({ tool: 'texture_brush', textureReady: false, textureTarget: { layers, stroke } }),
  setBrush: (brush) => set({ brush }),
  cloneSource: null,
  cloneAligned: true,
  setCloneSource: (cloneSource) => set({ cloneSource }),
  setCloneAligned: (cloneAligned) => set({ cloneAligned }),
  setShortcut: (action, key) =>
    set((state) => ({
      shortcuts: { ...state.shortcuts, [action]: key.toLowerCase().slice(0, 1) },
    })),
  requestCanvasFit: () => set((state) => ({ fitCanvasRequest: state.fitCanvasRequest + 1 })),
  requestTranslationFocus: (translationFocus) => set({ translationFocus }),
  clearTranslationFocus: () => set({ translationFocus: null, typeahead: null }),
  setShortcutEnabled: (action, enabled) =>
    set((state) => ({ shortcutEnabled: { ...state.shortcutEnabled, [action]: enabled } })),
  setGesture: (name, patch) =>
    set((state) => ({
      gestures: { ...state.gestures, [name]: { ...state.gestures[name], ...patch } },
    })),
  dismissJob: (id) =>
    set((state) => {
      const jobs = { ...state.jobs }
      delete jobs[id]
      return { jobs }
    }),
  dismissDownload: (id) =>
    set((state) => {
      const downloads = { ...state.downloads }
      delete downloads[String(id)]
      return { downloads }
    }),
}))

export function receiveStartupState(state: StartupState): void {
  hydrateShortcuts(state.preferences.shortcuts)
  useKoharuStore.setState({
    initialized: true,
    preferences: state.preferences,
    jobs: byId(state.jobs),
    ...canvasSnapshot(state.canvas),
  })
}

export function receiveCanvas(canvas: CanvasState): void {
  useKoharuStore.setState(canvasSnapshot(canvas))
}

export function receiveJob(job: Job): void {
  useKoharuStore.setState((state) => ({ jobs: { ...state.jobs, [job.id]: job } }))
}

/**
 * A finished file stays, counted in full, until none is running: files that
 * download side by side then fill one bar that never steps back.
 */
export function receiveDownload(download: Download): void {
  useKoharuStore.setState((state) => {
    const downloads = { ...state.downloads }
    const id = String(download.id)
    const previous = downloads[id]
    if (download.state !== 'finished') downloads[id] = download
    else if (previous) {
      downloads[id] = { ...previous, state: 'finished', completed: previous.total }
    }
    const entries = Object.entries(downloads)
    if (entries.every(([, entry]) => entry.state !== 'running')) {
      for (const [key, entry] of entries) {
        if (entry.state === 'finished') delete downloads[key]
      }
    }
    return { downloads }
  })
}

export function receivePreferences(preferences: Preferences): void {
  hydrateShortcuts(preferences.shortcuts)
  useKoharuStore.setState({ preferences })
}

/// Applies a persisted shortcuts configuration onto the live store fields the
/// keydown/wheel handlers read, so customizations take effect at startup and
/// after every preferences round-trip.
export function hydrateShortcuts(config?: ShortcutsConfig): void {
  if (!config) return
  const keys = config.keys ?? {}
  const enabled = config.enabled ?? {}
  const actions: ShortcutAction[] = [
    'select',
    'text',
    'ocr_brush',
    'draw',
    'eraser',
    'color_picker',
    'remove',
    'texture_brush',
    'clone_brush',
    'pan',
    'fit',
    'toggle_text',
    'toggle_cleanup',
  ]
  const shortcuts: Partial<Record<ShortcutAction, string>> = {}
  const shortcutEnabled: Partial<Record<ShortcutAction, boolean>> = {}
  for (const action of actions) {
    const key = keys[action]
    if (key) shortcuts[action] = key
    const isEnabled = enabled[action]
    if (typeof isEnabled === 'boolean') shortcutEnabled[action] = isEnabled
  }
  useKoharuStore.setState((state) => ({
    shortcuts: { ...state.shortcuts, ...shortcuts },
    shortcutEnabled: { ...state.shortcutEnabled, ...shortcutEnabled },
    gestures: hydrateGestures(config, state.gestures),
  }))
}

function hydrateGestures(config: ShortcutsConfig, fallback: GestureBindings): GestureBindings {
  const modifier = (
    binding: ShortcutsConfig['undo'],
    name: 'undo' | 'redo' | 'select_all' | 'brush_wheel' | 'pan_horizontal_wheel' | 'zoom_wheel',
  ): ModifierBinding => ({
    modifier: binding?.modifier ?? fallback[name].modifier,
    enabled: binding?.enabled ?? fallback[name].enabled,
  })
  const toggle = (
    binding: ShortcutsConfig['delete_layers'],
    name: 'delete_layers' | 'cancel_gesture' | 'space_pan',
  ): GestureBinding => ({
    enabled: binding?.enabled ?? fallback[name].enabled,
  })
  return {
    undo: modifier(config.undo, 'undo'),
    redo: modifier(config.redo, 'redo'),
    select_all: modifier(config.select_all, 'select_all'),
    brush_wheel: modifier(config.brush_wheel, 'brush_wheel'),
    pan_horizontal_wheel: modifier(config.pan_horizontal_wheel, 'pan_horizontal_wheel'),
    zoom_wheel: modifier(config.zoom_wheel, 'zoom_wheel'),
    delete_layers: toggle(config.delete_layers, 'delete_layers'),
    cancel_gesture: toggle(config.cancel_gesture, 'cancel_gesture'),
    space_pan: toggle(config.space_pan, 'space_pan'),
  }
}

export function receiveTranslationModels(translationModels: Model[]): void {
  useKoharuStore.setState({ translationModels })
}

export function receiveResources(resources: ModelResources): void {
  useKoharuStore.setState({ resources })
}

export function receiveError(message: string): void {
  toast.add({ type: 'error', title: 'Could not complete that action', description: message })
}

function canvasSnapshot(canvas: CanvasState) {
  return {
    canvasPage: canvas.page,
    canvasRevision: canvas.revision,
    canvasGeneration: canvas.generation,
    canvasSize: canvas.size,
    layerFrames: Object.fromEntries(
      canvas.element_frames.map(({ element, frame }) => [element, frame]),
    ),
  }
}

function byId<T extends { id: string | number }>(items: T[]): Record<string, T> {
  return Object.fromEntries(items.map((item) => [String(item.id), item]))
}
