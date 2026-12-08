'use client'

import {
  ArrowLeft,
  Cpu,
  KeyRound,
  Keyboard,
  Languages,
  Monitor,
  Moon,
  Palette,
  Sun,
  Type,
} from 'lucide-react'
import { useTheme } from 'next-themes'
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'

import { PipelinePreferences } from '@/components/preferences/PipelinePreferences'
import {
  PreferencePage,
  PreferenceRow,
  PreferenceSection,
} from '@/components/preferences/PreferenceFields'
import { ProviderPreferences } from '@/components/preferences/ProviderPreferences'
import { TranslationPreferences } from '@/components/preferences/TranslationPreferences'
import { TypesettingPreferences } from '@/components/preferences/TypesettingPreferences'
import { refreshPreferences, refreshTranslationModels, savePreferences } from '@/lib/backend'
import { supportedLanguages } from '@/lib/i18n'
import {
  hydrateShortcuts,
  normalizeShortcuts,
  receivePreferences,
  useKoharuStore,
  type NormalizedShortcutsConfig,
  type ShortcutAction,
} from '@/lib/store'
import {
  type PipelineConfig,
  type Preferences,
  type ProviderPreferences as ProviderSettings,
  type TypesettingConfig,
} from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import { Input } from '@koharu/ui/components/input'
import { ScrollArea } from '@koharu/ui/components/scroll-area'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@koharu/ui/components/select'

const tabs = [
  ['appearance', Palette],
  ['pipeline', Cpu],
  ['providers', KeyRound],
  ['translation', Languages],
  ['typesetting', Type],
  ['shortcuts', Keyboard],
] as const
type Tab = (typeof tabs)[number][0]

export function SettingsPage() {
  const { t } = useTranslation()
  const open = useKoharuStore((state) => state.settingsOpen)
  const setOpen = useKoharuStore((state) => state.setSettingsOpen)
  const preferences = useKoharuStore((state) => state.preferences)
  const translationModels = useKoharuStore((state) => state.translationModels)
  const [tab, setTab] = useState<Tab>('appearance')
  const [pipeline, setPipeline] = useState<PipelineConfig | null>(preferences?.pipeline ?? null)
  const [providers, setProviders] = useState<ProviderSettings | null>(
    preferences?.providers ?? null,
  )
  const [typesetting, setTypesetting] = useState<TypesettingConfig | null>(
    preferences?.typesetting ?? null,
  )
  const [shortcuts, setShortcuts] = useState<NormalizedShortcutsConfig | null>(
    preferences?.shortcuts ? normalizeShortcuts(preferences.shortcuts) : null,
  )
  const translation = pipeline?.translation ?? null
  const lastSaved = useRef<string | null>(null)
  const lastSavedProviders = useRef<string | null>(null)
  const saveGeneration = useRef(0)
  const saveQueue = useRef<Promise<void>>(Promise.resolve())
  const lastPending = useRef<{ serialized: string; promise: Promise<Preferences> } | null>(null)
  const currentDraft = useRef<string | null>(null)
  currentDraft.current =
    pipeline && providers && typesetting && shortcuts
      ? JSON.stringify([pipeline, providers, typesetting, shortcuts])
      : null

  const saveDraft = useCallback(
    async (
      pipeline: PipelineConfig,
      providers: ProviderSettings,
      typesetting: TypesettingConfig,
      shortcuts: NormalizedShortcutsConfig,
    ) => {
      const serialized = JSON.stringify([pipeline, providers, typesetting, shortcuts])
      if (serialized === lastSaved.current) {
        const pending = lastPending.current
        if (pending?.serialized === serialized) await pending.promise
        return
      }
      lastSaved.current = serialized
      const serializedProviders = JSON.stringify(providers)
      const providersChanged = serializedProviders !== lastSavedProviders.current
      const generation = ++saveGeneration.current
      const pending = saveQueue.current
        .catch(() => undefined)
        .then(() => savePreferences(pipeline, providers, typesetting, shortcuts))
      lastPending.current = { serialized, promise: pending }
      saveQueue.current = pending.then(
        () => undefined,
        () => undefined,
      )
      let saved: Preferences
      try {
        saved = await pending
      } catch (error) {
        if (lastSaved.current === serialized) lastSaved.current = null
        throw error
      }
      if (generation !== saveGeneration.current || currentDraft.current !== serialized) return
      receivePreferences(saved)
      if (providersChanged) {
        lastSavedProviders.current = serializedProviders
        void refreshTranslationModels(true).catch(() => undefined)
      }
    },
    [],
  )

  useEffect(() => {
    if (!open) return
    void refreshPreferences().catch(() => undefined)
    void refreshTranslationModels().catch(() => undefined)
  }, [open])

  useEffect(() => {
    if (!open) return
    setPipeline(preferences?.pipeline ?? null)
    setProviders(preferences?.providers ?? null)
    setTypesetting(preferences?.typesetting ?? null)
    setShortcuts(normalizeShortcuts(preferences?.shortcuts))
    if (preferences) {
      lastSaved.current = JSON.stringify([
        preferences.pipeline,
        preferences.providers,
        preferences.typesetting,
        normalizeShortcuts(preferences.shortcuts),
      ])
      lastSavedProviders.current = JSON.stringify(preferences.providers)
    }
  }, [open, preferences])

  useEffect(() => {
    if (!open || !pipeline || !providers || !typesetting || !shortcuts) return
    const serialized = JSON.stringify([pipeline, providers, typesetting, shortcuts])
    if (serialized === lastSaved.current) return
    const timeout = window.setTimeout(() => {
      void saveDraft(pipeline, providers, typesetting, shortcuts).catch(() => undefined)
    }, 260)
    return () => window.clearTimeout(timeout)
  }, [open, pipeline, providers, saveDraft, shortcuts, typesetting])

  if (!open) return null

  const draftReady = pipeline && providers && typesetting && shortcuts

  return (
    <section className='settings-page flex min-h-0 flex-1 bg-[var(--surface-sidebar)] text-foreground'>
      <nav className='flex w-64 shrink-0 flex-col bg-[var(--surface-sidebar)] px-3 py-4'>
        <Button
          type='button'
          variant='ghost'
          className='mb-5 h-9 justify-start gap-2 rounded-lg px-2 text-[12px] text-muted-foreground hover:bg-foreground/[0.06] hover:text-foreground'
          onClick={() => {
            if (!draftReady) {
              setOpen(false)
              return
            }
            void saveDraft(pipeline, providers, typesetting, shortcuts)
              .then(() => setOpen(false))
              .catch(() => undefined)
          }}
        >
          <ArrowLeft className='size-4' /> {t('settings.backToEditor')}
        </Button>
        <p className='mb-2 px-2 text-[10px] font-semibold tracking-[0.14em] text-muted-foreground uppercase'>
          {t('settings.title')}
        </p>
        <div className='grid gap-1'>
          {tabs.map(([id, Icon]) => (
            <Button
              key={id}
              type='button'
              variant='ghost'
              size='sm'
              data-active={tab === id}
              className='h-10 w-full justify-start gap-3 rounded-lg px-3 text-left text-[12px] text-muted-foreground hover:bg-foreground/[0.06] hover:text-foreground data-[active=true]:bg-accent data-[active=true]:text-accent-foreground'
              onClick={() => setTab(id)}
            >
              <Icon className='size-4' /> {t(`settings.tabs.${id}`)}
            </Button>
          ))}
        </div>
      </nav>
      <main className='relative z-10 flex min-w-0 flex-1 flex-col overflow-hidden rounded-tl-2xl bg-[var(--surface-canvas)] shadow-[var(--shadow-content)]'>
        <header className='flex h-14 shrink-0 items-center border-b border-border/80 px-8'>
          <h1 className='text-[13px] font-semibold tracking-[-0.02em]'>{t('settings.title')}</h1>
        </header>
        <ScrollArea className='min-h-0 flex-1'>
          <div className='mx-auto w-full max-w-4xl px-10 py-10'>
            {tab === 'appearance' && <AppearancePreferences />}
            {tab === 'pipeline' &&
              (pipeline ? (
                <PipelinePreferences value={pipeline} onChange={setPipeline} />
              ) : (
                <LoadingPreferences />
              ))}
            {tab === 'providers' &&
              (providers ? (
                <ProviderPreferences value={providers} onChange={setProviders} />
              ) : (
                <LoadingPreferences />
              ))}
            {tab === 'translation' &&
              (translation ? (
                <TranslationPreferences
                  value={translation}
                  modelChoices={translationModels}
                  providers={providers?.entries ?? []}
                  languages={preferences?.languages ?? []}
                  onChange={(translation) =>
                    setPipeline((current) => (current ? { ...current, translation } : current))
                  }
                />
              ) : (
                <LoadingPreferences />
              ))}
            {tab === 'typesetting' &&
              (typesetting ? (
                <TypesettingPreferences value={typesetting} onChange={setTypesetting} />
              ) : (
                <LoadingPreferences />
              ))}
            {tab === 'shortcuts' &&
              (shortcuts ? (
                <ShortcutPreferences
                  value={shortcuts}
                  onChange={(next) => {
                    setShortcuts(next)
                    hydrateShortcuts(next)
                  }}
                />
              ) : (
                <LoadingPreferences />
              ))}
          </div>
        </ScrollArea>
      </main>
    </section>
  )
}

function AppearancePreferences() {
  const { theme, setTheme } = useTheme()
  const { t, i18n } = useTranslation()
  const themes = [
    ['light', Sun],
    ['dark', Moon],
    ['system', Monitor],
  ] as const

  return (
    <PreferencePage
      title={t('settings.appearance.title')}
      description={t('settings.appearance.description')}
    >
      <PreferenceSection title={t('settings.appearance.interface')}>
        <PreferenceRow
          title={t('settings.appearance.theme')}
          description={t('settings.appearance.themeDescription')}
        >
          <div className='grid grid-cols-3 rounded-xl border border-input bg-background p-0.5'>
            {themes.map(([value, Icon]) => {
              // The ghost variant's dark hover outranks any active override, so the
              // chosen theme is a default button instead.
              const active = theme === value
              return (
                <Button
                  key={value}
                  type='button'
                  variant={active ? 'default' : 'ghost'}
                  size='sm'
                  className={
                    active
                      ? 'h-9 gap-1.5 text-[10px]'
                      : 'h-9 gap-1.5 text-[10px] text-muted-foreground'
                  }
                  onClick={() => setTheme(value)}
                >
                  <Icon className='size-3.5' /> {t(`settings.appearance.themes.${value}`)}
                </Button>
              )
            })}
          </div>
        </PreferenceRow>
        <PreferenceRow title={t('settings.appearance.language')}>
          <Select
            value={i18n.language}
            items={Object.fromEntries(
              supportedLanguages.map((language) => [language, t(`languages.${language}`)]),
            )}
            onValueChange={(language) => language && i18n.changeLanguage(language)}
          >
            <SelectTrigger className='h-8 w-full text-[11px]'>
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {supportedLanguages.map((language) => (
                <SelectItem key={language} value={language}>
                  {t(`languages.${language}`)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </PreferenceRow>
      </PreferenceSection>
    </PreferencePage>
  )
}

function ShortcutPreferences({
  value,
  onChange,
}: {
  value: NormalizedShortcutsConfig
  onChange: (next: NormalizedShortcutsConfig) => void
}) {
  const { t } = useTranslation()

  const enabledSelect = (
    enabled: boolean,
    onEnabled: (enabled: boolean) => void,
    label: string,
  ) => (
    <Select
      value={enabled ? 'enabled' : 'disabled'}
      items={{
        enabled: t('settings.shortcuts.enabled'),
        disabled: t('settings.shortcuts.disabled'),
      }}
      onValueChange={(next) => onEnabled(next === 'enabled')}
    >
      <SelectTrigger
        size='sm'
        aria-label={t('settings.shortcuts.stateLabel', { action: label })}
        className='h-8 w-28 shrink-0 text-[11px]'
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value='enabled'>{t('settings.shortcuts.enabled')}</SelectItem>
        <SelectItem value='disabled'>{t('settings.shortcuts.disabled')}</SelectItem>
      </SelectContent>
    </Select>
  )

  const modifierSelect = (
    modifier: 'ctrl' | 'alt' | 'shift',
    onModifier: (modifier: 'ctrl' | 'alt' | 'shift') => void,
    label: string,
  ) => (
    <Select
      value={modifier}
      items={{ ctrl: 'Ctrl', alt: 'Alt', shift: 'Shift' }}
      onValueChange={(next) => onModifier(next as 'ctrl' | 'alt' | 'shift')}
    >
      <SelectTrigger
        size='sm'
        aria-label={t('settings.shortcuts.modifierLabel', { action: label })}
        className='h-8 w-24 shrink-0 text-[11px]'
      >
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value='ctrl'>Ctrl</SelectItem>
        <SelectItem value='alt'>Alt</SelectItem>
        <SelectItem value='shift'>Shift</SelectItem>
      </SelectContent>
    </Select>
  )

  const keyRow = (action: ShortcutAction, label: string) => (
    <ShortcutRow
      label={label}
      controls={
        <>
          <Input
            aria-label={t('settings.shortcuts.inputLabel', { action: label })}
            maxLength={1}
            value={value.keys[action]}
            className='h-8 w-14 text-center text-[12px] uppercase'
            onChange={(event) =>
              onChange({
                ...value,
                keys: { ...value.keys, [action]: event.currentTarget.value },
              })
            }
          />
          {enabledSelect(
            value.enabled[action],
            (enabled) => onChange({ ...value, enabled: { ...value.enabled, [action]: enabled } }),
            label,
          )}
        </>
      }
    />
  )

  const modifierRow = (
    name: 'undo' | 'redo' | 'select_all' | 'brush_wheel' | 'pan_horizontal_wheel' | 'zoom_wheel',
    label: string,
  ) => (
    <ShortcutRow
      label={label}
      controls={
        <>
          {modifierSelect(
            value[name].modifier,
            (modifier) => onChange({ ...value, [name]: { ...value[name], modifier } }),
            label,
          )}
          {enabledSelect(
            value[name].enabled,
            (enabled) => onChange({ ...value, [name]: { ...value[name], enabled } }),
            label,
          )}
        </>
      }
    />
  )

  const toggleRow = (name: 'delete_layers' | 'cancel_gesture' | 'space_pan', label: string) => (
    <ShortcutRow
      label={label}
      controls={enabledSelect(
        value[name].enabled,
        (enabled) => onChange({ ...value, [name]: { ...value[name], enabled } }),
        label,
      )}
    />
  )

  return (
    <PreferencePage
      title={t('settings.shortcuts.title')}
      description={t('settings.shortcuts.description')}
    >
      <PreferenceSection title={t('settings.shortcuts.tools')}>
        {(
          [
            ['select', 'settings.shortcuts.select'],
            ['text', 'settings.shortcuts.toolText'],
            ['ocr_brush', 'settings.shortcuts.ocrBrush'],
            ['draw', 'settings.shortcuts.draw'],
            ['eraser', 'settings.shortcuts.eraser'],
            ['color_picker', 'settings.shortcuts.colorPicker'],
            ['remove', 'settings.shortcuts.remove'],
            ['pan', 'settings.shortcuts.panTool'],
          ] as const
        ).map(([action, labelKey]) => keyRow(action, t(labelKey)))}
        {keyRow('fit', t('settings.shortcuts.fitWindow'))}
      </PreferenceSection>
      <PreferenceSection title={t('settings.shortcuts.visibility')}>
        {keyRow('toggle_text', t('settings.shortcuts.textVisibility'))}
        {keyRow('toggle_cleanup', t('settings.shortcuts.cleanupVisibility'))}
      </PreferenceSection>
      <PreferenceSection title={t('settings.shortcuts.editing')}>
        {modifierRow('undo', t('settings.shortcuts.undo'))}
        {modifierRow('redo', t('settings.shortcuts.redo'))}
        {modifierRow('select_all', t('settings.shortcuts.selectAll'))}
        {toggleRow('delete_layers', t('settings.shortcuts.deleteLayers'))}
        {toggleRow('cancel_gesture', t('settings.shortcuts.cancelGesture'))}
        {toggleRow('space_pan', t('settings.shortcuts.spacePan'))}
      </PreferenceSection>
      <PreferenceSection title={t('settings.shortcuts.canvasNavigation')}>
        {modifierRow('brush_wheel', t('settings.shortcuts.brushSizeWheel'))}
        {modifierRow('pan_horizontal_wheel', t('settings.shortcuts.horizontalPanWheel'))}
        {modifierRow('zoom_wheel', t('settings.shortcuts.zoomWheel'))}
      </PreferenceSection>
    </PreferencePage>
  )
}

function ShortcutRow({ label, controls }: { label: string; controls: ReactNode }) {
  return (
    <PreferenceRow title={label}>
      <div className='ml-auto flex h-8 shrink-0 items-center justify-end gap-2'>{controls}</div>
    </PreferenceRow>
  )
}

function LoadingPreferences() {
  const { t } = useTranslation()
  return <p className='py-10 text-[12px] text-muted-foreground'>{t('settings.loading')}</p>
}
