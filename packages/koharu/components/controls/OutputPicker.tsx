'use client'

import { ChevronLeft } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@koharu/ui/components/button'
import { Textarea } from '@koharu/ui/components/textarea'

export type OutputDraft = {
  instructions: string
}

export function OutputPicker({
  instructions,
  disabled = false,
  saving = false,
  onBack,
  onChange,
}: {
  instructions: string | null
  disabled?: boolean
  saving?: boolean
  onBack: () => void
  onChange: (draft: OutputDraft) => void
}) {
  const { t } = useTranslation()
  const [draft, setDraft] = useState<OutputDraft>({ instructions: instructions ?? '' })
  const changed = draft.instructions !== (instructions ?? '')
  const saveTimer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const latest = useRef({ changed, disabled, draft, onChange, saving })
  const submitted = useRef<OutputDraft | null>(null)
  latest.current = { changed, disabled, draft, onChange, saving }

  const submit = useCallback(
    (next: OutputDraft) => {
      submitted.current = next
      onChange(next)
    },
    [onChange],
  )

  useEffect(() => {
    if (!changed || saving || disabled) return
    saveTimer.current = setTimeout(() => submit(draft), 350)
    return () => {
      clearTimeout(saveTimer.current)
      saveTimer.current = undefined
    }
  }, [changed, disabled, draft, saving, submit])

  useEffect(
    () => () => {
      clearTimeout(saveTimer.current)
      const current = latest.current
      if (
        current.changed &&
        !current.saving &&
        !current.disabled &&
        !sameDraft(submitted.current, current.draft)
      ) {
        current.onChange(current.draft)
      }
    },
    [],
  )

  const back = () => {
    clearTimeout(saveTimer.current)
    saveTimer.current = undefined
    if (changed && !saving && !disabled && !sameDraft(submitted.current, draft)) {
      submit(draft)
    }
    onBack()
  }

  return (
    <div className='min-w-0 overflow-hidden'>
      <div className='mb-1 flex h-7 items-center border-b border-border/60 px-0.5 pb-1'>
        <Button
          type='button'
          variant='ghost'
          size='icon-xs'
          aria-label={t('common.back')}
          className='rounded-md text-muted-foreground hover:bg-primary/10 hover:text-foreground'
          disabled={saving}
          onClick={back}
        >
          <ChevronLeft className='size-3.5' />
        </Button>
        <span className='ml-1 text-[11px] font-medium'>{t('outputPicker.title')}</span>
      </div>

      <div className='grid gap-2 p-1'>
        <label className='grid gap-1 text-[9px] text-muted-foreground'>
          {t('model.instructions')}
          <Textarea
            value={draft.instructions}
            disabled={disabled}
            aria-label={t('outputPicker.instructions')}
            placeholder={t('outputPicker.instructionsPlaceholder')}
            className='max-h-20 min-h-20 resize-none overflow-y-auto text-[11px] leading-4'
            onChange={(event) => {
              const instructions = event.currentTarget.value
              setDraft((current) => ({ ...current, instructions }))
            }}
          />
        </label>
      </div>
    </div>
  )
}

function sameDraft(left: OutputDraft | null, right: OutputDraft): boolean {
  return left?.instructions === right.instructions
}
