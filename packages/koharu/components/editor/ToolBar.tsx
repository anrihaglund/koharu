'use client'

import {
  Brush,
  Crosshair,
  Eraser,
  Hand,
  Link,
  Minus,
  MousePointer2,
  PaintRoller,
  Pipette,
  Plus,
  ScanText,
  Sparkles,
  Type,
  Stamp,
} from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { ColorWell } from '@/components/controls/ColorWell'
import { selectedText } from '@/lib/document'
import { usePage } from '@/lib/queries'
import {
  isBrushTool,
  MAX_BRUSH_DIAMETER,
  MIN_BRUSH_DIAMETER,
  useKoharuStore,
  type CanvasTool,
} from '@/lib/store'
import { Button } from '@koharu/ui/components/button'
import {
  NumberField,
  NumberFieldDecrement,
  NumberFieldGroup,
  NumberFieldIncrement,
  NumberFieldInput,
} from '@koharu/ui/components/number-field'
import {
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from '@koharu/ui/components/popover'
import { Slider } from '@koharu/ui/components/slider'
import { Tooltip, TooltipContent, TooltipTrigger } from '@koharu/ui/components/tooltip'

const tools = [
  ['select', MousePointer2],
  ['text', Type],
  ['ocr_brush', ScanText],
  ['draw', Brush],
  ['texture_brush', PaintRoller],
  ['clone_brush', Stamp],
  ['eraser', Eraser],
  ['remove', Sparkles],
  ['color_picker', Pipette],
  ['pan', Hand],
] as const satisfies ReadonlyArray<readonly [CanvasTool, typeof MousePointer2]>

export function ToolBar() {
  const { t } = useTranslation()
  const page = usePage().data
  const active = useKoharuStore((state) => state.tool)
  const brush = useKoharuStore((state) => state.brush)
  const setTool = useKoharuStore((state) => state.setTool)
  const setBrush = useKoharuStore((state) => state.setBrush)
  const shortcuts = useKoharuStore((state) => state.shortcuts)
  const hasBrush = isBrushTool(active)
  // On a text box the Brush only restores erased text, so it has no color.
  const selected = useKoharuStore((state) => state.selectedLayers)
  const restoring = Boolean(selectedText(page, selected))
  const textureReady = useKoharuStore((state) => state.textureReady)
  const setTextureReady = useKoharuStore((state) => state.setTextureReady)
  const cloneSource = useKoharuStore((state) => state.cloneSource)
  const setCloneSource = useKoharuStore((state) => state.setCloneSource)
  const cloneAligned = useKoharuStore((state) => state.cloneAligned)
  const setCloneAligned = useKoharuStore((state) => state.setCloneAligned)

  return (
    <aside className='absolute top-3 left-3 z-20 flex w-11 flex-col rounded-2xl border border-border bg-[var(--surface-floating)] p-1 shadow-[var(--shadow-toolrail)]'>
      <div className='flex flex-col items-center py-0.5'>
        {tools.map(([tool, Icon]) => (
          <Tooltip key={tool}>
            <TooltipTrigger
              render={
                <Button
                  type='button'
                  variant='ghost'
                  size='icon'
                  disabled={!page}
                  aria-label={t(`tools.${tool}`)}
                  data-active={active === tool}
                  className='relative text-muted-foreground hover:bg-foreground/[0.06] hover:text-foreground disabled:opacity-30 data-[active=true]:bg-accent data-[active=true]:text-accent-foreground'
                  onClick={() => setTool(tool)}
                />
              }
            >
              <Icon className='size-4' />
            </TooltipTrigger>
            <TooltipContent side='right'>
              {t(`tools.${tool}`)}
              <span className='ml-2 opacity-60'>{shortcuts[tool].toUpperCase()}</span>
            </TooltipContent>
          </Tooltip>
        ))}
      </div>

      {hasBrush && (
        <div className='flex flex-col items-center gap-1 border-t border-border/80 py-1.5'>
          {active === 'draw' && !restoring && (
            <ColorWell value={brush.color} onChange={(color) => setBrush({ ...brush, color })} />
          )}
          {active === 'texture_brush' && textureReady && (
            <Button
              type='button'
              variant='ghost'
              size='icon'
              aria-label={t('tools.textureResample')}
              title={t('tools.textureResample')}
              className='text-muted-foreground hover:text-foreground'
              onClick={() => setTextureReady(false)}
            >
              <Pipette className='size-4' />
            </Button>
          )}
          <BrushSize
            value={brush.diameter}
            onChange={(diameter) => setBrush({ ...brush, diameter })}
          />
          {active === 'clone_brush' && (
            <>
              <Button
                type='button'
                variant='ghost'
                size='icon'
                aria-label={t('tools.aligned')}
                aria-pressed={cloneAligned}
                title={t('tools.aligned')}
                className='text-muted-foreground hover:text-foreground aria-pressed:bg-accent aria-pressed:text-accent-foreground'
                onClick={() => setCloneAligned(!cloneAligned)}
              >
                <Link className='size-4' />
              </Button>
              {cloneSource && cloneSource.page === page?.id && (
                <Button
                  type='button'
                  variant='ghost'
                  size='icon'
                  aria-label={t('tools.cloneResample')}
                  title={t('tools.cloneResample')}
                  className='text-muted-foreground hover:text-foreground'
                  onClick={() => setCloneSource(null)}
                >
                  <Crosshair className='size-4' />
                </Button>
              )}
            </>
          )}
        </div>
      )}
    </aside>
  )
}

function BrushSize({ value, onChange }: { value: number; onChange: (value: number) => void }) {
  const { t } = useTranslation()
  const roundedValue = Math.round(value)

  return (
    <Popover>
      <Tooltip>
        <PopoverTrigger
          render={
            <TooltipTrigger
              render={
                <Button
                  type='button'
                  variant='ghost'
                  size='icon'
                  aria-label={t('tools.brushSizePixels', { size: roundedValue })}
                  className='size-8 rounded-xl font-sans text-[11px] leading-none font-medium tracking-[-0.02em] text-muted-foreground tabular-nums hover:bg-foreground/[0.06] hover:text-foreground'
                />
              }
            >
              {roundedValue}
            </TooltipTrigger>
          }
        />
        <TooltipContent side='right'>
          {t('tools.brushSizeShort', { size: roundedValue })}
        </TooltipContent>
      </Tooltip>
      <PopoverContent
        side='right'
        align='center'
        sideOffset={8}
        className='w-48 gap-2.5 rounded-xl p-2.5'
      >
        <div className='flex items-center justify-between gap-3'>
          <PopoverTitle className='text-[11px]'>{t('tools.brushSize')}</PopoverTitle>
          <NumberField
            min={MIN_BRUSH_DIAMETER}
            max={MAX_BRUSH_DIAMETER}
            step={1}
            value={roundedValue}
            className='w-20'
            onValueChange={(next) => {
              if (next !== null) onChange(clamp(next, MIN_BRUSH_DIAMETER, MAX_BRUSH_DIAMETER))
            }}
          >
            <NumberFieldGroup className='h-7'>
              <NumberFieldDecrement aria-label={t('tools.decreaseBrushSize')}>
                <Minus />
              </NumberFieldDecrement>
              <NumberFieldInput aria-label={t('tools.brushSizeInput')} />
              <NumberFieldIncrement aria-label={t('tools.increaseBrushSize')}>
                <Plus />
              </NumberFieldIncrement>
            </NumberFieldGroup>
          </NumberField>
        </div>
        <div
          onWheel={(event) => {
            event.stopPropagation()
            const steps = Math.max(1, Math.round(Math.abs(event.deltaY) / 100))
            const store = useKoharuStore.getState()
            const delta = event.deltaY < 0 ? steps : -steps
            store.setBrush({
              ...store.brush,
              diameter: clamp(store.brush.diameter + delta, MIN_BRUSH_DIAMETER, MAX_BRUSH_DIAMETER),
            })
          }}
        >
          <Slider
            aria-label={t('tools.brushSize')}
            min={MIN_BRUSH_DIAMETER}
            max={MAX_BRUSH_DIAMETER}
            step={1}
            value={value}
            className='py-1 [&_[data-slot=slider-thumb]]:size-2.5'
            onValueChange={onChange}
          />
        </div>
      </PopoverContent>
    </Popover>
  )
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, Number.isFinite(value) ? value : min))
}
