'use client'

import { Eraser, FileText, Search } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { FontPicker } from '@/components/controls/FontPicker'
import {
  defaultModel,
  modelNames,
  modelOptions,
  replaceStage,
  stageModel,
  type ModelName,
  type ModelStage,
} from '@/components/preferences/models'
import {
  NumberField,
  PreferencePage,
  PreferenceRow,
  PreferenceSection,
} from '@/components/preferences/PreferenceFields'
import { TranslationSection } from '@/components/preferences/TranslationSection'
import { useFonts } from '@/lib/queries'
import type {
  DetectionModel,
  Model,
  PipelineConfig,
  ProviderPreferences,
  TypesettingConfig,
} from '@koharu/bridge/protocol'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@koharu/ui/components/select'
import { Switch } from '@koharu/ui/components/switch'

const stages = [
  ['ocr', FileText],
  ['inpainting', Eraser],
] as const satisfies ReadonlyArray<readonly [ModelStage, typeof Search]>

export function PipelinePreferences({
  value,
  onChange,
  typesetting,
  onTypesettingChange,
  providers,
  onProvidersChange,
  modelChoices,
}: {
  value: PipelineConfig
  onChange: (value: PipelineConfig) => void
  typesetting: TypesettingConfig
  onTypesettingChange: (value: TypesettingConfig) => void
  providers: ProviderPreferences
  onProvidersChange: (value: ProviderPreferences) => void
  modelChoices: Model[]
}) {
  const { t } = useTranslation()
  return (
    <PreferencePage
      title={t('settings.pipeline.title')}
      description={t('settings.pipeline.description')}
    >
      <DetectorSection value={value} onChange={onChange} />

      <PreferenceSection title={t('settings.pipeline.processing')}>
        {stages.map(([stage, Icon]) => (
          <PreferenceRow
            key={stage}
            title={t(`settings.pipeline.stages.${stage}.title`)}
            description={t(`settings.pipeline.stages.${stage}.description`)}
          >
            <div className='flex items-center gap-2'>
              <Icon className='size-3.5 shrink-0 text-muted-foreground' />
              <ModelSelect stage={stage} value={value} onChange={onChange} />
            </div>
          </PreferenceRow>
        ))}
      </PreferenceSection>

      <TranslationSection
        translation={value.translation}
        onTranslationChange={(translation) => onChange({ ...value, translation })}
        providers={providers}
        onProvidersChange={onProvidersChange}
        modelChoices={modelChoices}
      />

      <TypesettingSection value={typesetting} onChange={onTypesettingChange} />
    </PreferencePage>
  )
}

function TypesettingSection({
  value,
  onChange,
}: {
  value: TypesettingConfig
  onChange: (value: TypesettingConfig) => void
}) {
  const { t } = useTranslation()
  const fonts = useFonts()
  const label = t('settings.pipeline.typesetting.defaultFont')

  return (
    <PreferenceSection title={t('settings.pipeline.typesetting.title')}>
      <PreferenceRow
        title={label}
        description={t('settings.pipeline.typesetting.defaultFontDescription')}
      >
        <FontPicker
          value={value.default_font ?? ''}
          families={fonts.data ?? []}
          disabled={fonts.isPending}
          ariaLabel={label}
          onChange={(default_font) => onChange({ ...value, default_font })}
        />
      </PreferenceRow>
    </PreferenceSection>
  )
}

function ModelSelect({
  stage,
  value,
  onChange,
}: {
  stage: ModelStage
  value: PipelineConfig
  onChange: (value: PipelineConfig) => void
}) {
  const { t } = useTranslation()
  return (
    <Select
      value={stageModel(value, stage).model}
      items={Object.fromEntries(modelOptions[stage].map((name) => [name, modelNames[name]]))}
      onValueChange={(name) => {
        if (name) onChange(replaceStage(value, stage, defaultModel(name as ModelName)))
      }}
    >
      <SelectTrigger
        aria-label={t('settings.pipeline.modelLabel', {
          stage: t(`settings.pipeline.stages.${stage}.title`),
        })}
        className='h-8 min-w-0 flex-1 text-[11px]'
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {modelOptions[stage].map((name) => (
          <SelectItem key={name} value={name}>
            {modelNames[name]}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}

/** The detector's model and its options, all of them always shown. */
function DetectorSection({
  value,
  onChange,
}: {
  value: PipelineConfig
  onChange: (value: PipelineConfig) => void
}) {
  const { t } = useTranslation()
  const model = stageModel(value, 'detection') as DetectionModel
  const change = (changes: Partial<DetectionModel>) =>
    onChange(replaceStage(value, 'detection', { ...model, ...changes }))

  return (
    <PreferenceSection
      title={t('settings.pipeline.stages.detection.title')}
      description={t('settings.pipeline.stages.detection.description')}
    >
      <PreferenceRow title={t('settings.pipeline.model')}>
        <div className='flex items-center gap-2'>
          <Search className='size-3.5 shrink-0 text-muted-foreground' />
          <ModelSelect stage='detection' value={value} onChange={onChange} />
        </div>
      </PreferenceRow>
      <PreferenceRow
        title={t('settings.pipeline.options.onomatopoeia')}
        description={t('settings.pipeline.options.onomatopoeiaDescription')}
      >
        <Switch
          aria-label={t('settings.pipeline.options.onomatopoeia')}
          checked={model.onomatopoeia ?? false}
          onCheckedChange={(onomatopoeia) => change({ onomatopoeia })}
        />
      </PreferenceRow>
      <PreferenceRow
        title={t('settings.pipeline.options.dilation')}
        description={t('settings.pipeline.options.dilationDescription')}
      >
        <div className='grid grid-cols-2 gap-2'>
          <NumberField
            label={t('settings.pipeline.options.dilationPixels')}
            value={model.dilation ?? null}
            min={0}
            max={255}
            step={1}
            onChange={(dilation) =>
              change({ dilation: dilation === null ? null : Math.round(dilation) })
            }
          />
        </div>
      </PreferenceRow>
      <PreferenceRow title={t('settings.pipeline.thresholds')} align='start'>
        <div className='grid grid-cols-2 gap-2'>
          {(['text', 'onomatopoeia'] as const).map((kind) => (
            <NumberField
              key={kind}
              label={t(`settings.pipeline.options.${kind}Threshold`)}
              value={model[`${kind}_threshold`] ?? null}
              min={0}
              max={1}
              step={0.05}
              onChange={(threshold) => change({ [`${kind}_threshold`]: threshold })}
            />
          ))}
        </div>
      </PreferenceRow>
    </PreferenceSection>
  )
}
