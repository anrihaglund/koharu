'use client'

import { ChevronDown, Eraser } from 'lucide-react'
import { useEffect, useId, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { ModelPicker } from '@/components/controls/ModelPicker'
import {
  PreferenceRow,
  PreferenceSection,
  TextField,
} from '@/components/preferences/PreferenceFields'
import { modelKey } from '@/lib/translation'
import type {
  CredentialInput,
  Model,
  ProviderConfig,
  ProviderPreference,
  ProviderPreferences as ProviderSettings,
  TranslationConfig as TranslationSettings,
} from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Input } from '@koharu/ui/components/input'
import { Popover, PopoverContent, PopoverTrigger } from '@koharu/ui/components/popover'
import { Switch } from '@koharu/ui/components/switch'
import { Textarea } from '@koharu/ui/components/textarea'

type ConfigWithSetting<T, Key extends PropertyKey> = T extends { settings: infer Settings }
  ? Key extends keyof Settings
    ? [Settings[Key]] extends [never]
      ? never
      : T
    : never
  : never

type BaseUrlConfig = ConfigWithSetting<ProviderConfig, 'base_url'>

/** The translation server, model and options, shown on the pipeline page. */
export function TranslationSection({
  translation,
  onTranslationChange,
  providers,
  onProvidersChange,
  modelChoices,
}: {
  translation: TranslationSettings
  onTranslationChange: (value: TranslationSettings) => void
  providers: ProviderSettings
  onProvidersChange: (value: ProviderSettings) => void
  modelChoices: Model[]
}) {
  const { t } = useTranslation()
  const [modelOpen, setModelOpen] = useState(false)
  const entry = providers.entries[0]
  const selected =
    modelChoices.find((candidate) => modelKey(candidate) === modelKey(translation.model)) ?? null
  // The picked model stays offered while the server doesn't list it.
  const picked = translation.model.model
  const current: Model | null =
    selected ??
    (picked
      ? {
          provider: translation.model.provider,
          model: picked,
          name: picked,
          vision: translation.model.vision ?? false,
          reasoning: translation.model.reasoning ?? false,
        }
      : null)
  const choices = current && !selected ? [current, ...modelChoices] : modelChoices
  const update = (changes: Partial<TranslationSettings['generation']>) =>
    onTranslationChange({ ...translation, generation: { ...translation.generation, ...changes } })

  return (
    <PreferenceSection
      title={t('settings.translation.title')}
      description={t('settings.translation.description')}
    >
      {entry && (
        <PreferenceRow
          title={t('settings.translation.server')}
          description={t('settings.translation.serverDescription')}
          align='start'
        >
          <div className='grid gap-2'>
            {hasBaseUrl(entry.config) && (
              <TextField
                label={t('model.baseUrl')}
                type='url'
                value={entry.config.settings.base_url ?? ''}
                onChange={(base_url) => {
                  // Half a URL would only fail to save.
                  if (base_url && !URL.canParse(base_url)) return
                  onProvidersChange(
                    replaceEntry(providers, {
                      ...entry,
                      config: withBaseUrl(entry.config, base_url),
                    }),
                  )
                }}
              />
            )}
            <CredentialField
              label={entry.name}
              value={entry.credential}
              onChange={(credential) =>
                onProvidersChange(replaceEntry(providers, { ...entry, credential }))
              }
            />
          </div>
        </PreferenceRow>
      )}
      <PreferenceRow
        title={t('settings.translation.translationModel')}
        description={t('settings.translation.translationModelDescription')}
      >
        <Popover open={modelOpen} onOpenChange={setModelOpen}>
          <PopoverTrigger
            type='button'
            aria-label={t('settings.translation.translationModel')}
            className='flex min-h-9 w-full min-w-0 items-center justify-between gap-2 rounded-lg border border-input bg-transparent px-2.5 py-1 text-[11px] transition-colors outline-none hover:bg-foreground/[0.03] focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50'
          >
            <span className='min-w-0 flex-1 text-left wrap-anywhere'>
              {current?.name ?? t('modelPicker.choose')}
            </span>
            <ChevronDown className='size-3.5 shrink-0 text-muted-foreground' />
          </PopoverTrigger>
          <PopoverContent
            align='start'
            sideOffset={4}
            className='w-(--anchor-width) min-w-64 gap-0 overflow-hidden rounded-xl border border-border/50 p-1 shadow-sm ring-0'
          >
            <ModelPicker
              value={translation.model}
              models={choices}
              providers={providers.entries}
              onBack={() => setModelOpen(false)}
              onSelect={(model) => {
                onTranslationChange({ ...translation, model })
                setModelOpen(false)
              }}
            />
          </PopoverContent>
        </Popover>
      </PreferenceRow>
      <PreferenceRow
        title={t('model.instructions')}
        description={t('settings.translation.instructionsDescription')}
        align='start'
      >
        <Textarea
          aria-label={t('settings.translation.instructionsLabel')}
          value={translation.instructions ?? ''}
          className='field-sizing-fixed min-h-24 resize-y overflow-y-auto text-[12px] leading-5'
          placeholder={t('settings.translation.instructionsPlaceholder')}
          onChange={(event) =>
            onTranslationChange({ ...translation, instructions: event.currentTarget.value || null })
          }
        />
      </PreferenceRow>
      <PreferenceRow
        title={t('settings.translation.reasoning')}
        description={t('settings.translation.reasoningDescription')}
      >
        <div className='flex h-8 items-center justify-end'>
          <Switch
            aria-label={t('settings.translation.enableReasoning')}
            checked={translation.generation.reasoning ?? false}
            onCheckedChange={(reasoning) => update({ reasoning })}
          />
        </div>
      </PreferenceRow>
      <PreferenceRow
        title={t('settings.translation.vision')}
        description={t('settings.translation.visionDescription')}
      >
        <div className='flex h-8 items-center justify-end'>
          <Switch
            aria-label={t('settings.translation.vision')}
            checked={translation.generation.vision ?? false}
            onCheckedChange={(vision) => update({ vision })}
          />
        </div>
      </PreferenceRow>
    </PreferenceSection>
  )
}

function CredentialField({
  label,
  value,
  onChange,
}: {
  label: string
  value: CredentialInput
  onChange: (value: CredentialInput) => void
}) {
  const { t } = useTranslation()
  const inputId = useId()
  const [draftValue, setDraftValue] = useState(value.value ?? '')
  useEffect(() => {
    if (value.value !== null) setDraftValue(value.value)
    else if (!value.configured || value.clear) setDraftValue('')
  }, [value.clear, value.configured, value.value])
  const configured = !value.clear && (value.configured || Boolean(draftValue))
  return (
    <div className='grid gap-1'>
      <label htmlFor={inputId} className='text-[10px] text-muted-foreground'>
        {t('settings.translation.credential')}
      </label>
      <div className='flex gap-2'>
        <Input
          id={inputId}
          aria-label={t('settings.translation.credentialLabel', { provider: label })}
          type='text'
          autoComplete='off'
          autoCapitalize='none'
          spellCheck={false}
          value={draftValue}
          placeholder={
            configured
              ? t('settings.translation.configured')
              : t('settings.translation.notConfigured')
          }
          className='h-8 min-w-0 flex-1 text-[12px] [-webkit-text-security:disc] [&::placeholder]:[-webkit-text-security:none]'
          onChange={(event) => {
            const draft = event.currentTarget.value
            setDraftValue(draft)
            onChange({ ...value, value: draft || null, clear: false })
          }}
        />
        {configured && (
          <Button
            type='button'
            variant='outline'
            size='icon'
            aria-label={t('settings.translation.clearCredential', { provider: label })}
            onClick={() => {
              setDraftValue('')
              onChange({ configured: false, value: null, clear: true })
            }}
          >
            <Eraser />
          </Button>
        )}
      </div>
    </div>
  )
}

function hasBaseUrl(config: ProviderConfig): config is BaseUrlConfig {
  return 'base_url' in config.settings
}

function withBaseUrl(config: ProviderConfig, base_url: string): ProviderConfig {
  if (!hasBaseUrl(config)) return config
  return {
    ...config,
    settings: { ...config.settings, base_url: base_url || null },
  } as ProviderConfig
}

function replaceEntry(
  preferences: ProviderSettings,
  replacement: ProviderPreference,
): ProviderSettings {
  return {
    entries: preferences.entries.map((entry) =>
      entry.config.provider === replacement.config.provider ? replacement : entry,
    ),
  }
}
