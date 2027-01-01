'use client'

import { QueryClientProvider } from '@tanstack/react-query'
import { Channel } from '@tauri-apps/api/core'
import { useEffect, useRef, type ReactNode } from 'react'
import { I18nextProvider } from 'react-i18next'

import { StartupView } from '@/components/app/StartupView'
import ClientOnly from '@/components/ClientOnly'
import { refreshTranslationModels } from '@/lib/backend'
import i18n from '@/lib/i18n'
import { pageKey, pagesKey, projectKey, queryClient, refresh } from '@/lib/queries'
import {
  receiveCanvas,
  receiveDownload,
  receiveStartupState,
  receiveJob,
  receiveResources,
  useKoharuStore,
} from '@/lib/store'
import {
  commands,
  type CanvasState,
  type Download,
  type Job,
  type ModelResources,
  type ProjectInfo,
} from '@koharu/bridge/protocol'
import { Toaster } from '@koharu/ui/components/toast'
import { TooltipProvider } from '@koharu/ui/components/tooltip'

export function Providers({ children }: { children: ReactNode }) {
  const runtime = useRef({ active: false, bound: false })

  useEffect(() => {
    const lifecycle = runtime.current
    lifecycle.active = true
    if (!lifecycle.bound) {
      lifecycle.bound = true
      const completed = new Map<string, number>()
      const channel = <T,>(receive: (value: T) => void) =>
        new Channel<T>((value) => {
          if (lifecycle.active) receive(value)
        })

      void refreshTranslationModels().catch(() => undefined)

      void commands
        .subscribe(
          channel<CanvasState>(receiveCanvas),
          channel<Job>((job) => {
            const previous = completed.get(job.id) ?? 0
            completed.set(job.id, job.completed)
            receiveJob(job)
            if (job.completed > previous || job.state !== 'running') {
              void refresh(projectKey, pagesKey, pageKey).catch(() => undefined)
            }
          }),
          channel<Download>(receiveDownload),
          channel<ModelResources>(receiveResources),
          channel<ProjectInfo | null>((project) => {
            const previous = queryClient.getQueryData<ProjectInfo | null>(projectKey)
            queryClient.setQueryData(projectKey, project)
            if (previous?.name !== project?.name) {
              const store = useKoharuStore.getState()
              store.selectPages(project?.active_page ? [project.active_page] : [])
              store.selectLayers([])
              // What is listed of finished work is about the project that was left.
              useKoharuStore.setState({ jobs: {} })
            }
            if (project) {
              void refresh(pagesKey, pageKey).catch(() => undefined)
            } else {
              queryClient.setQueryData(pagesKey, [])
              queryClient.setQueryData(pageKey, null)
            }
          }),
        )
        .then((state) => {
          if (lifecycle.active) receiveStartupState(state)
        })
        .catch(() => undefined)
    }

    return () => {
      lifecycle.active = false
    }
  }, [])

  useEffect(() => {
    // Prevent the host webview from applying browser zoom; keep Ctrl+wheel for app handlers.
    const preventViewportScaling = (event: WheelEvent) => {
      if (event.ctrlKey) event.preventDefault()
    }

    window.addEventListener('wheel', preventViewportScaling, { capture: true, passive: false })
    return () => window.removeEventListener('wheel', preventViewportScaling, { capture: true })
  }, [])

  useEffect(() => {
    // The webview keeps a browser's reload, find and caret-browsing keys. A reload in
    // particular loses the channels a running job reports to. Its close keys are Chrome's
    // own: a page cannot refuse them, and they close the window as its X button does.
    const refuseBrowserKeys = (event: KeyboardEvent) => {
      const chord =
        (event.ctrlKey || event.metaKey) && ['r', 'f', 'g'].includes(event.key.toLowerCase())
      if (chord || ['F3', 'F5', 'F7'].includes(event.key)) event.preventDefault()
    }

    window.addEventListener('keydown', refuseBrowserKeys, { capture: true })
    return () => window.removeEventListener('keydown', refuseBrowserKeys, { capture: true })
  }, [])

  useEffect(() => {
    // The webview opens a file or link dropped on it in a window of its own. Nothing here
    // takes either, so the drop is refused; a link may still be dropped into a text field.
    const refuseDrop = (event: DragEvent) => {
      const types = event.dataTransfer?.types ?? []
      const field = event.target instanceof Element && event.target.closest('input, textarea')
      if (!types.includes('Files') && (field || !types.includes('text/uri-list'))) return
      event.preventDefault()
      if (event.dataTransfer) event.dataTransfer.dropEffect = 'none'
    }

    window.addEventListener('dragover', refuseDrop)
    window.addEventListener('drop', refuseDrop)
    return () => {
      window.removeEventListener('dragover', refuseDrop)
      window.removeEventListener('drop', refuseDrop)
    }
  }, [])

  return (
    <QueryClientProvider client={queryClient}>
      <I18nextProvider i18n={i18n}>
        <TooltipProvider delay={0}>
          <ClientOnly>
            <StartupBoundary>{children}</StartupBoundary>
            <Toaster />
          </ClientOnly>
        </TooltipProvider>
      </I18nextProvider>
    </QueryClientProvider>
  )
}

function StartupBoundary({ children }: { children: ReactNode }) {
  const initialized = useKoharuStore((state) => state.initialized)
  return initialized ? children : <StartupView />
}

export default Providers
