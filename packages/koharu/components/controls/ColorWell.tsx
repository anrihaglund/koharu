'use client'

import { Image as ImageIcon, Minus, Pipette, Plus, SquareSlash } from 'lucide-react'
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
  /** Adds a button that paints with an image instead of this color. */
  image?: { active: boolean; label: string; onToggle: () => void }
  /** Adds a number field beside the transparent toggle (used for border width). */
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
} & (
  | {
      value: string
      allowTransparent?: false
      onChange: (color: string) => void
    }
  | {
      value: string | null
      allowTransparent: true
      onChange: (color: string | null) => void
    }
)

export function ColorWell(props: ColorWellProps) {
  const { t } = useTranslation()
  const {
    value,
    label,
    size = 'default',
    disabled = false,
    allowTransparent = false,
    image,
    width,
  } = props
  const [draft, setDraft] = useState(value ?? '#000000')
  const [transparent, setTransparent] = useState(value === null)
  const [open, setOpen] = useState(false)
  const sampling = useColorSampling()
  const accessibleLabel = label ?? t('colorPicker.brushColor')
  const { colors: recentColors, remember: rememberRecentColor } = useRecentColors()

  useEffect(() => {
    if (value === null) {
      setTransparent(true)
    } else {
      setDraft(value)
      setTransparent(false)
    }
  }, [value])

  const set = (color: string) => {
    const normalized = normalize(color)
    setDraft(normalized)
    setTransparent(false)
    // A complete colour is recalled by every well of the open project; partial
    // codes are ignored by the backend.
    rememberRecentColor(normalized)
    if (props.allowTransparent) props.onChange(normalized)
    else props.onChange(normalized)
  }

  const toggleTransparent = () => {
    if (!props.allowTransparent) return
    if (transparent) {
      setTransparent(false)
      props.onChange(normalize(draft))
    } else {
      setTransparent(true)
      props.onChange(null)
    }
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
          <ImageIcon
            aria-hidden='true'
            className={cn('text-muted-foreground', size === 'sm' ? 'size-3.5' : 'size-4')}
          />
        ) : transparent ? (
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
              <ImageIcon />
            </Button>
          )}
        </div>
        {allowTransparent && (
          <div className='mt-3 flex items-end gap-2'>
            {width && (
              <div className='grid min-w-0 flex-1 gap-0.5'>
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
                    if (next !== null && next >= width.min && next <= width.max)
                      width.onChange(next)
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
            <Button
              type='button'
              size='icon'
              variant={transparent ? 'default' : 'outline'}
              aria-label={t('colorPicker.transparent')}
              title={t('colorPicker.transparent')}
              aria-pressed={transparent}
              onClick={toggleTransparent}
            >
              <SquareSlash />
            </Button>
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
