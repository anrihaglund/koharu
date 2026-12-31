'use client'

import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import {
  PreferencePage,
  PreferenceRow,
  PreferenceSection,
} from '@/components/preferences/PreferenceFields'
import { type NormalizedShortcutsConfig, type ShortcutAction } from '@/lib/store'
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
import { cn } from '@koharu/ui/lib/utils'

/** A key, and the command it moves to from `holder`. */
interface Move {
  action: ShortcutAction
  key: string
  holder: ShortcutAction
}

/** Settings → Shortcuts, in the manner of Photoshop's Keyboard Shortcuts: each command's key is a
 * button, a click on it records the next key pressed, and a key another command has moves after
 * asking. A command without a key is a disabled one. */
export function ShortcutPreferences({
  value,
  onChange,
}: {
  value: NormalizedShortcutsConfig
  onChange: (next: NormalizedShortcutsConfig) => void
}) {
  const { t } = useTranslation()
  const [recording, setRecording] = useState<ShortcutAction | null>(null)
  // Kept once asked for, so the dialog closes in place.
  const [move, setMove] = useState<Move>()
  const [asking, setAsking] = useState(false)

  const groups: [string, [ShortcutAction, string][]][] = [
    [
      t('settings.shortcuts.tools'),
      [
        ['select', t('settings.shortcuts.select')],
        ['text', t('settings.shortcuts.toolText')],
        ['ocr_brush', t('settings.shortcuts.ocrBrush')],
        ['draw', t('settings.shortcuts.draw')],
        ['texture_brush', t('settings.shortcuts.textureBrush')],
        ['clone_brush', t('settings.shortcuts.cloneBrush')],
        ['eraser', t('settings.shortcuts.eraser')],
        ['remove', t('settings.shortcuts.remove')],
        ['color_picker', t('settings.shortcuts.colorPicker')],
        ['pan', t('settings.shortcuts.panTool')],
      ],
    ],
    [
      t('settings.shortcuts.toggles'),
      [
        ['toggle_text', t('settings.shortcuts.textVisibility')],
        ['toggle_cleanup', t('settings.shortcuts.cleanupVisibility')],
      ],
    ],
  ]
  const labelOf = (action: ShortcutAction) =>
    groups.flatMap(([, rows]) => rows).find(([other]) => other === action)?.[1] ?? action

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

  return (
    <PreferencePage
      title={t('settings.shortcuts.title')}
      description={t('settings.shortcuts.description')}
    >
      {groups.map(([title, rows]) => (
        <PreferenceSection key={title} title={title}>
          {rows.map(([action, label]) => {
            const key = value.enabled[action] && value.keys[action] ? value.keys[action] : undefined
            const listening = recording === action
            return (
              <PreferenceRow key={action} title={label}>
                <div className='flex justify-end'>
                  <Button
                    type='button'
                    variant='outline'
                    aria-pressed={listening}
                    aria-label={t('settings.shortcuts.inputLabel', { action: label })}
                    className={cn(
                      'h-8 min-w-24 justify-center px-2.5 text-[12px] font-normal whitespace-nowrap',
                      (listening || key === undefined) && 'text-muted-foreground',
                      listening && 'border-ring ring-3 ring-ring/50',
                    )}
                    onClick={() => setRecording(listening ? null : action)}
                    onBlur={() => listening && setRecording(null)}
                    onKeyDown={(event) => {
                      // Tab moves on, which ends the recording.
                      if (!listening || event.key === 'Tab') return
                      // The canvas hears keys on the window, so what is recorded stops here.
                      event.preventDefault()
                      event.stopPropagation()
                      if (event.key === 'Escape') return setRecording(null)
                      if (event.key === 'Backspace' || event.key === 'Delete') {
                        setRecording(null)
                        return onChange({
                          ...value,
                          enabled: { ...value.enabled, [action]: false },
                        })
                      }
                      // A printable key alone; Space is the pan gesture's and a chord is no key.
                      if (event.key.length !== 1 || event.key === ' ') return
                      if (event.ctrlKey || event.metaKey || event.altKey) return
                      setRecording(null)
                      assign(action, event.key.toLowerCase())
                    }}
                  >
                    {listening
                      ? t('settings.shortcuts.press')
                      : key === undefined
                        ? t('settings.shortcuts.none')
                        : key.toUpperCase()}
                  </Button>
                </div>
              </PreferenceRow>
            )
          })}
        </PreferenceSection>
      ))}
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
