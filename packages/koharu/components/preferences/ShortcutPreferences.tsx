'use client'

import { Search, X } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import {
  PreferencePage,
  PreferenceRow,
  PreferenceSection,
} from '@/components/preferences/PreferenceFields'
import {
  normalizeShortcuts,
  type NormalizedShortcutsConfig,
  type ShortcutAction,
  type ShortcutModifier,
} from '@/lib/store'
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@koharu/ui/components/alert-dialog'
import { Button } from '@koharu/ui/components/button'
import { Input } from '@koharu/ui/components/input'
import { cn } from '@koharu/ui/lib/utils'

type ModifierName =
  | 'undo'
  | 'redo'
  | 'select_all'
  | 'brush_wheel'
  | 'pan_horizontal_wheel'
  | 'zoom_wheel'
type ToggleName = 'delete_layers' | 'cancel_gesture' | 'space_pan'

/** A row is one of three kinds, by what the person can change about it: the key itself, the
 * modifier held with a fixed key or gesture, or only whether a fixed trigger is on. */
type Row =
  | { kind: 'key'; id: string; label: string; action: ShortcutAction }
  | { kind: 'modifier'; id: string; label: string; name: ModifierName }
  | { kind: 'toggle'; id: string; label: string; name: ToggleName; trigger: string }

/** A key, and the command it moves to from `holder`. */
interface Move {
  action: ShortcutAction
  key: string
  holder: ShortcutAction
}

const modifierNames: Record<ShortcutModifier, string> = { ctrl: 'Ctrl', alt: 'Alt', shift: 'Shift' }

/** The modifier a pressed key stands for. The canvas treats Cmd as Ctrl, so the page does too. */
const modifierOf = (key: string): ShortcutModifier | null =>
  key === 'Control' || key === 'Meta'
    ? 'ctrl'
    : key === 'Alt'
      ? 'alt'
      : key === 'Shift'
        ? 'shift'
        : null

/** Settings → Shortcuts, in the manner of Photoshop's Keyboard Shortcuts: each command's key is a
 * button, a click on it records the next key pressed, and a key another command has moves after
 * asking. Only what this fork can bind is listed: single keys, the modifier of a gesture, and
 * whether a fixed trigger (Delete, Esc, Space) is on. A command without a key is a disabled one. */
export function ShortcutPreferences({
  value,
  onChange,
}: {
  value: NormalizedShortcutsConfig
  onChange: (next: NormalizedShortcutsConfig) => void
}) {
  const { t } = useTranslation()
  const [query, setQuery] = useState('')
  const [recording, setRecording] = useState<string | null>(null)
  // Kept once asked for, so the dialog closes in place.
  const [move, setMove] = useState<Move>()
  const [asking, setAsking] = useState(false)

  const keyRow = (action: ShortcutAction, labelKey: string): Row => ({
    kind: 'key',
    id: `key:${action}`,
    label: t(`settings.shortcuts.${labelKey}`),
    action,
  })
  const modifierRow = (name: ModifierName, labelKey: string): Row => ({
    kind: 'modifier',
    id: `modifier:${name}`,
    label: t(`settings.shortcuts.${labelKey}`),
    name,
  })
  const toggleRow = (name: ToggleName, labelKey: string, trigger: string): Row => ({
    kind: 'toggle',
    id: `toggle:${name}`,
    label: t(`settings.shortcuts.${labelKey}`),
    name,
    trigger,
  })

  const groups: [string, Row[]][] = [
    [
      t('settings.shortcuts.tools'),
      [
        keyRow('select', 'select'),
        keyRow('text', 'toolText'),
        keyRow('ocr_brush', 'ocrBrush'),
        keyRow('draw', 'draw'),
        keyRow('eraser', 'eraser'),
        keyRow('color_picker', 'colorPicker'),
        keyRow('remove', 'remove'),
        keyRow('pan', 'panTool'),
        keyRow('fit', 'fitWindow'),
      ],
    ],
    [
      t('settings.shortcuts.visibility'),
      [keyRow('toggle_text', 'textVisibility'), keyRow('toggle_cleanup', 'cleanupVisibility')],
    ],
    [
      t('settings.shortcuts.editing'),
      [
        modifierRow('undo', 'undo'),
        modifierRow('redo', 'redo'),
        modifierRow('select_all', 'selectAll'),
        toggleRow('delete_layers', 'deleteLayers', 'Delete'),
        toggleRow('cancel_gesture', 'cancelGesture', 'Esc'),
        toggleRow('space_pan', 'spacePan', 'Space'),
      ],
    ],
    [
      t('settings.shortcuts.canvasNavigation'),
      [
        modifierRow('brush_wheel', 'brushSizeWheel'),
        modifierRow('pan_horizontal_wheel', 'horizontalPanWheel'),
        modifierRow('zoom_wheel', 'zoomWheel'),
      ],
    ],
  ]

  const none = t('settings.shortcuts.none')
  /** What a row's button shows; `undefined` when the command has no key. */
  const shown = (row: Row): string | undefined => {
    if (row.kind === 'key') {
      return value.enabled[row.action] && value.keys[row.action]
        ? value.keys[row.action].toUpperCase()
        : undefined
    }
    if (row.kind === 'modifier') {
      const binding = value[row.name]
      return binding.enabled ? modifierNames[binding.modifier] : undefined
    }
    return value[row.name].enabled ? row.trigger : undefined
  }

  const labelOf = (action: ShortcutAction) =>
    groups.flatMap(([, rows]) => rows).find((row) => row.id === `key:${action}`)?.label ?? action

  const assign = (action: ShortcutAction, key: string) => {
    const holder = (Object.keys(value.keys) as ShortcutAction[]).find(
      (other) => other !== action && value.enabled[other] && value.keys[other] === key,
    )
    if (holder === undefined) {
      onChange({
        ...value,
        keys: { ...value.keys, [action]: key },
        enabled: { ...value.enabled, [action]: true },
      })
      return
    }
    setMove({ action, key, holder })
    setAsking(true)
  }

  const clear = (row: Row) => {
    if (row.kind === 'key') {
      onChange({ ...value, enabled: { ...value.enabled, [row.action]: false } })
    } else if (row.kind === 'modifier') {
      onChange({ ...value, [row.name]: { ...value[row.name], enabled: false } })
    }
  }

  const record = (row: Row, event: KeyboardEvent) => {
    if (event.key === 'Escape') return setRecording(null)
    if (event.key === 'Backspace' || event.key === 'Delete') {
      setRecording(null)
      return clear(row)
    }
    if (row.kind === 'key') {
      // A printable key alone; Space is the pan gesture's and a chord is not a single key.
      if (event.key.length !== 1 || event.key === ' ') return
      if (event.ctrlKey || event.metaKey || event.altKey) return
      setRecording(null)
      assign(row.action, event.key.toLowerCase())
    } else if (row.kind === 'modifier') {
      const modifier = modifierOf(event.key)
      if (modifier === null) return
      setRecording(null)
      onChange({ ...value, [row.name]: { modifier, enabled: true } })
    }
  }

  const search = query.trim().toLocaleLowerCase()
  const visible = groups
    .map(
      ([title, rows]) =>
        [
          title,
          rows.filter((row) =>
            [row.label, shown(row) ?? none].some((text) =>
              text.toLocaleLowerCase().includes(search),
            ),
          ),
        ] as const,
    )
    .filter(([, rows]) => rows.length > 0)

  const defaults = JSON.stringify(normalizeShortcuts())

  return (
    <PreferencePage
      title={t('settings.shortcuts.title')}
      description={t('settings.shortcuts.description')}
    >
      <div className='flex items-center gap-2'>
        <div className='relative w-64'>
          <Search
            aria-hidden
            className='pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground'
          />
          <Input
            type='text'
            value={query}
            placeholder={t('settings.shortcuts.search')}
            aria-label={t('settings.shortcuts.search')}
            className='h-8 pr-8 pl-8 text-[12px]'
            onChange={(event) => setQuery(event.currentTarget.value)}
          />
          {query !== '' && (
            <button
              type='button'
              aria-label={t('common.clearSearch')}
              className='absolute top-1/2 right-1.5 grid size-5 -translate-y-1/2 place-items-center rounded-sm text-muted-foreground hover:text-foreground'
              onClick={() => setQuery('')}
            >
              <X className='size-3.5' />
            </button>
          )}
        </div>
        <Button
          type='button'
          variant='outline'
          size='sm'
          className='ml-auto text-muted-foreground'
          disabled={JSON.stringify(value) === defaults}
          onClick={() => {
            setRecording(null)
            onChange(normalizeShortcuts())
          }}
        >
          {t('settings.shortcuts.resetAll')}
        </Button>
      </div>
      {visible.map(([title, rows]) => (
        <PreferenceSection key={title} title={title}>
          {rows.map((row) => {
            const text = shown(row)
            const listening = recording === row.id
            return (
              <PreferenceRow key={row.id} title={row.label}>
                <Button
                  type='button'
                  variant='outline'
                  aria-pressed={listening}
                  aria-label={t('settings.shortcuts.inputLabel', { action: row.label })}
                  className={cn(
                    'ml-auto h-8 min-w-32 justify-start px-3 text-[12px] font-normal',
                    (listening || text === undefined) && 'text-muted-foreground',
                    listening && 'border-ring ring-3 ring-ring/50',
                  )}
                  onClick={() => {
                    if (row.kind === 'toggle') {
                      onChange({
                        ...value,
                        [row.name]: { ...value[row.name], enabled: !value[row.name].enabled },
                      })
                      return
                    }
                    setRecording(listening ? null : row.id)
                  }}
                  onBlur={() => listening && setRecording(null)}
                  onKeyDown={(event) => {
                    // Tab moves on, which ends the recording.
                    if (!listening || event.key === 'Tab') return
                    // The canvas hears keys on the window, so what is recorded stops here.
                    event.preventDefault()
                    event.stopPropagation()
                    record(row, event.nativeEvent)
                  }}
                >
                  {listening
                    ? t(
                        row.kind === 'modifier'
                          ? 'settings.shortcuts.pressModifier'
                          : 'settings.shortcuts.press',
                      )
                    : (text ?? none)}
                </Button>
              </PreferenceRow>
            )
          })}
        </PreferenceSection>
      ))}
      {visible.length === 0 && (
        <p className='text-[12px] text-muted-foreground'>{t('settings.shortcuts.noMatch')}</p>
      )}
      <AlertDialog open={asking} onOpenChange={setAsking}>
        {move && (
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>
                {t('settings.shortcuts.moveTitle', {
                  key: move.key.toUpperCase(),
                  command: labelOf(move.action),
                })}
              </AlertDialogTitle>
              <AlertDialogDescription>
                {t('settings.shortcuts.moveDescription', {
                  key: move.key.toUpperCase(),
                  holder: labelOf(move.holder),
                })}
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
              <AlertDialogAction
                onClick={() => {
                  setAsking(false)
                  onChange({
                    ...value,
                    keys: { ...value.keys, [move.action]: move.key },
                    enabled: { ...value.enabled, [move.action]: true, [move.holder]: false },
                  })
                }}
              >
                {t('settings.shortcuts.move')}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        )}
      </AlertDialog>
    </PreferencePage>
  )
}
