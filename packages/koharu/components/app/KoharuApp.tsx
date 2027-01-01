'use client'

import { useEffect, useRef } from 'react'
import { useTranslation } from 'react-i18next'

import { TitleBar } from '@/components/app/TitleBar'
import { ActivityCenter } from '@/components/editor/ActivityCenter'
import { Editor } from '@/components/editor/Editor'
import { SettingsPage } from '@/components/preferences/SettingsPage'
import { StartView } from '@/components/start/StartView'
import { usePage, usePages, useProject } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import { cn } from '@koharu/ui/lib/utils'

export function KoharuApp() {
  const { t } = useTranslation()
  const project = useProject().data
  const pages = usePages().data
  const page = usePage().data
  const shownLayers = useRef<string[]>([])
  const selectedPages = useKoharuStore((state) => state.selectedPages)
  const selectPages = useKoharuStore((state) => state.selectPages)
  const selectLayers = useKoharuStore((state) => state.selectLayers)
  const projectLoaded = project !== undefined
  const settingsOpen = useKoharuStore((state) => state.settingsOpen)
  const activePage = project?.active_page
  const editorOpen = project !== undefined && project !== null && !settingsOpen

  useEffect(() => {
    if (!projectLoaded || selectedPages.length > 0) return
    selectPages(activePage ? [activePage] : [])
    selectLayers([])
  }, [activePage, projectLoaded, selectLayers, selectPages, selectedPages.length])

  // A page can leave by undo or redo as well as by the rail, and a run refuses a
  // selection that names one that is gone.
  useEffect(() => {
    if (!pages) return
    const known = new Set(pages.map((page) => page.id))
    const { selectedPages, selectPages } = useKoharuStore.getState()
    if (selectedPages.some((page) => !known.has(page))) {
      selectPages(selectedPages.filter((page) => known.has(page)))
    }
  }, [pages])

  // Only layers that were on the page are dropped: a layer just made is selected before
  // the page that holds it arrives.
  useEffect(() => {
    const present = new Set(page?.layers.map((layer) => layer.id))
    const gone = new Set(shownLayers.current.filter((layer) => !present.has(layer)))
    shownLayers.current = [...present]
    const { selectedLayers, selectLayers } = useKoharuStore.getState()
    if (selectedLayers.some((layer) => gone.has(layer))) {
      selectLayers(selectedLayers.filter((layer) => !gone.has(layer)))
    }
  }, [page])

  return (
    <div
      className={cn(
        'relative flex h-screen w-screen flex-col overflow-hidden text-foreground',
        editorOpen ? 'bg-transparent' : 'bg-[var(--surface-panel)]',
      )}
    >
      <TitleBar />
      {settingsOpen ? (
        <SettingsPage />
      ) : project === undefined ? (
        <main className='grid min-h-0 flex-1 place-items-center bg-[var(--surface-canvas)]'>
          <div className='flex items-center gap-3 text-[12px] text-muted-foreground'>
            <span className='size-2 rounded-full bg-primary' />
            {t('startup.opening')}
          </div>
        </main>
      ) : project === null ? (
        <StartView />
      ) : (
        <Editor />
      )}
      {/* On every view: the runtime downloads while the user is on any of them. */}
      <ActivityCenter />
    </div>
  )
}
