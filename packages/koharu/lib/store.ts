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
  | 'ocr_box'
  | 'draw'
  | 'eraser'
  | 'color_picker'
  | 'remove'
  | 'pan'
export const MIN_BRUSH_DIAMETER = 1
export const MAX_BRUSH_DIAMETER = 128

export function isBrushTool(tool: CanvasTool): boolean {
  return tool === 'draw' || tool === 'eraser' || tool === 'remove'
}

export interface CanvasBrush {
  diameter: number
  color: string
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
  pan_horizontal_wheel: { modifier: 'shift', enabled: true },
  zoom_wheel: { modifier: 'ctrl', enabled: true },
  delete_layers: { enabled: true },
  cancel_gesture: { enabled: true },
  space_pan: { enabled: true },
}

export const defaultShortcutEnabled: Record<ShortcutAction, boolean> = {
  select: true,
  text: true,
  ocr_box: true,
  draw: true,
  eraser: true,
  color_picker: true,
  remove: true,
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
export const pipelineStages: readonly Stage[] = ['detection', 'ocr', 'translation', 'inpainting']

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
  recentColors: string[]
  selectPages: (pages: EntityId[]) => void
  showInspector: (section: InspectorSection) => void
  setProcessingScope: (scope: PipelineScope) => void
  setProcessingStages: (stages: Stage[]) => void
  setSettingsOpen: (open: boolean) => void
  selectLayers: (layers: EntityId[]) => void
  setTool: (tool: CanvasTool) => void
  setBrush: (brush: CanvasBrush) => void
  setShortcut: (action: ShortcutAction, key: string) => void
  setShortcutEnabled: (action: ShortcutAction, enabled: boolean) => void
  rememberRecentColor: (color: string) => void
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
  ocr_box: 'o',
  draw: 'b',
  eraser: 'e',
  color_picker: 'i',
  remove: 'j',
  pan: 'h',
  fit: '0',
  toggle_text: 'q',
  toggle_cleanup: 'w',
}

const RECENT_COLORS_STORAGE_KEY = 'koharu.recent-colors'

/// The colours the colour wells recall across sessions, newest first, read
/// once when the store is created. A store that isn't a browser (or a blocked
/// localStorage) starts empty.
const initialRecentColors = (() => {
  try {
    const stored: unknown = JSON.parse(window.localStorage.getItem(RECENT_COLORS_STORAGE_KEY) ?? '[]')
    return Array.isArray(stored)
      ? stored
          .filter((color): color is string => typeof color === 'string' && /^#[0-9A-F]{6}([0-9A-F]{2})?$/.test(color.toUpperCase()))
          .map((color) => color.toUpperCase())
          .slice(0, 8)
      : []
  } catch {
    return []
  }
})()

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
  recentColors: initialRecentColors,
  selectPages: (selectedPages) => set({ selectedPages: [...new Set(selectedPages)] }),
  showInspector: (inspector) => set({ inspector }),
  setProcessingScope: (processingScope) => set({ processingScope }),
  setProcessingStages: (processingStages) => set({ processingStages }),
  setSettingsOpen: (settingsOpen) => set({ settingsOpen }),
  selectLayers: (selectedLayers) => set({ selectedLayers: [...new Set(selectedLayers)] }),
  setTool: (tool) => set({ tool }),
  setBrush: (brush) => set({ brush }),
  setShortcut: (action, key) =>
    set((state) => ({
      shortcuts: { ...state.shortcuts, [action]: key.toLowerCase().slice(0, 1) },
    })),
  requestCanvasFit: () => set((state) => ({ fitCanvasRequest: state.fitCanvasRequest + 1 })),
  requestTranslationFocus: (translationFocus) => set({ translationFocus }),
  clearTranslationFocus: () => set({ translationFocus: null }),
  setShortcutEnabled: (action, enabled) =>
    set((state) => ({ shortcutEnabled: { ...state.shortcutEnabled, [action]: enabled } })),
  rememberRecentColor: (color) =>
    set((state) => {
      const normalized = color.toUpperCase()
      // Only a complete colour is worth recalling; a half-typed code isn't.
      if (!/^#[0-9A-F]{6}([0-9A-F]{2})?$/.test(normalized)) return state
      const recentColors = [
        normalized,
        ...state.recentColors.filter((existing) => existing !== normalized),
      ].slice(0, 8)
      if (
        recentColors.length === state.recentColors.length &&
        recentColors.every((existing, index) => existing === state.recentColors[index])
      ) {
        return state
      }
      try {
        window.localStorage.setItem(RECENT_COLORS_STORAGE_KEY, JSON.stringify(recentColors))
      } catch {
        // A full or blocked store keeps the colours for this session only.
      }
      return { recentColors }
    }),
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

export function receiveDownload(download: Download): void {
  useKoharuStore.setState((state) => {
    const downloads = { ...state.downloads }
    if (download.state === 'finished') delete downloads[String(download.id)]
    else downloads[String(download.id)] = download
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
    'ocr_box',
    'draw',
    'eraser',
    'color_picker',
    'remove',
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
