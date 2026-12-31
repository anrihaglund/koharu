'use client'

import { Minus, PaintRoller, Pipette, Plus, SquareSlash } from 'lucide-react'
import { useEffect, useState } from 'react'
import { HexColorInput, HexColorPicker } from 'react-colorful'
import { useTranslation } from 'react-i18next'

import { useColorSampling } from '@/components/controls/ColorSampling'
import { useRecentColors } from '@/lib/queries'
import { Button } from '@koharu/ui/components/button'
import {
  NumberField,
  NumberFieldDecrement,
  NumberFieldGroup,
  NumberFieldIncrement,
  NumberFieldInput,
} from '@koharu/ui/components/number-field'
import { Popover, PopoverContent, PopoverTrigger } from '@koharu/ui/components/popover'
import { cn } from '@koharu/ui/lib/utils'

type ColorWellProps = {
  label?: string
  size?: 'default' | 'sm'
  disabled?: boolean
  /** `null` shows the "none" mark: nothing is drawn until a color is picked. */
  value: string | null
  onChange: (color: string) => void
  /** Adds a button that paints with a texture instead of this color. */
  image?: { active: boolean; label: string; onToggle: () => void }
  /** Adds a number field below the picker (used for border width). */
  width?: {
    value: number
    min: number
    max: number
    step: number
    label: string
    decreaseLabel: string
    increaseLabel: string
    onChange: (width: number) => void
  }
}

export function ColorWell(props: ColorWellProps) {
  const { t } = useTranslation()
  const { value, onChange, label, size = 'default', disabled = false, image, width } = props
  const [draft, setDraft] = useState(value ?? '#000000')
  const [open, setOpen] = useState(false)
  const sampling = useColorSampling()
  const accessibleLabel = label ?? t('colorPicker.brushColor')
  const { colors: recentColors, remember: rememberRecentColor } = useRecentColors()

  useEffect(() => {
    if (value !== null) setDraft(value)
  }, [value])

  const set = (color: string) => {
    const normalized = normalize(color)
    setDraft(normalized)
    // A complete colour is recalled by every well of the open project; partial
    // codes are ignored by the backend.
    rememberRecentColor(normalized)
    onChange(normalized)
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger
        aria-label={accessibleLabel}
        disabled={disabled}
        className={cn(
          'grid place-items-center border border-input bg-background disabled:cursor-not-allowed disabled:opacity-40',
          size === 'sm' ? 'size-6 rounded-md' : 'size-8 rounded-lg',
        )}
      >
        {image?.active ? (
          <PaintRoller
            aria-hidden='true'
            className={cn('text-muted-foreground', size === 'sm' ? 'size-3.5' : 'size-4')}
          />
        ) : value === null ? (
          <SquareSlash
            aria-hidden='true'
            className={cn('text-muted-foreground', size === 'sm' ? 'size-3.5' : 'size-4')}
          />
        ) : (
          <span
            className={cn(
              'rounded-[3px] ring-1 ring-black/15',
              size === 'sm' ? 'size-3' : 'size-4',
            )}
            style={{ backgroundColor: draft }}
          />
        )}
      </PopoverTrigger>
      <PopoverContent side='right' align='start' className='w-60 rounded-xl p-3'>
        <div>
          <HexColorPicker
            color={draft}
            onChange={(color) => setDraft(normalize(color))}
            onChangeEnd={set}
          />
        </div>
        {recentColors.length > 0 && (
          <div className='mt-3 flex flex-wrap gap-1.5'>
            {recentColors.map((color) => (
              <button
                key={color}
                type='button'
                aria-label={color}
                className={cn(
                  'size-5 rounded-md ring-1 ring-black/15 transition-shadow hover:ring-ring',
                  draft.toUpperCase() === color && 'ring-2 ring-ring',
                )}
                style={{ backgroundColor: color }}
                onClick={() => set(color)}
              />
            ))}
          </div>
        )}
        <div className='mt-3 flex gap-2'>
          {sampling && (
            <Button
              size='icon'
              variant='outline'
              aria-label={t('colorPicker.sampleCanvas')}
              onClick={() => {
                setOpen(false)
                sampling.request(set)
              }}
            >
              <Pipette />
            </Button>
          )}
          <HexColorInput
            prefixed
            color={draft}
            aria-label={t('colorPicker.hexCode')}
            className='h-8 min-w-0 flex-1 rounded-lg border border-input bg-background px-2 font-mono text-[11px] uppercase outline-none focus:border-ring'
            onChange={set}
          />
          {image && (
            <Button
              type='button'
              size='icon'
              variant={image.active ? 'default' : 'outline'}
              aria-label={image.label}
              title={image.label}
              aria-pressed={image.active}
              onClick={image.onToggle}
            >
              <PaintRoller />
            </Button>
          )}
        </div>
        {width && (
          <div className='mt-3 grid min-w-0 gap-0.5'>
            <span className='text-[8px] font-medium tracking-[0.06em] text-muted-foreground uppercase'>
              {width.label}
            </span>
            <NumberField
              name='border-width'
              className='min-w-0'
              value={width.value}
              min={width.min}
              max={width.max}
              step={width.step}
              onValueChange={(next) => {
                if (next !== null && next >= width.min && next <= width.max) width.onChange(next)
              }}
            >
              <NumberFieldGroup>
                <NumberFieldDecrement aria-label={width.decreaseLabel}>
                  <Minus />
                </NumberFieldDecrement>
                <NumberFieldInput aria-label={width.label} />
                <NumberFieldIncrement aria-label={width.increaseLabel}>
                  <Plus />
                </NumberFieldIncrement>
              </NumberFieldGroup>
            </NumberField>
          </div>
        )}
      </PopoverContent>
    </Popover>
  )
}

function normalize(value: string): string {
  const digits = value.startsWith('#') ? value.slice(1) : value
  const expanded =
    digits.length === 3 ? [...digits].map((digit) => digit.repeat(2)).join('') : digits
  return `#${expanded}`.toUpperCase()
}
