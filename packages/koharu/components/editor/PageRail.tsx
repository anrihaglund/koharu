'use client'

import { useQuery } from '@tanstack/react-query'
import { observeElementRect, useVirtualizer } from '@tanstack/react-virtual'
import { ArrowDown, ArrowUp, FilePlus2, FolderOpen, LoaderCircle, Trash2 } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { call } from '@/lib/backend'
import {
  pageKey,
  pagesKey,
  preparedPageKey,
  projectKey,
  queryClient,
  refresh,
  useImportPages,
  usePage,
  usePages,
} from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import { prefetchCanvasPages, showCanvasPage } from '@koharu/bridge/canvas'
import {
  commands,
  type CanvasPagePreparation,
  type Page,
  type PageImportSource,
  type PageSummary,
  type ProjectInfo,
} from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@koharu/ui/components/dialog'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@koharu/ui/components/dropdown-menu'
import { Input } from '@koharu/ui/components/input'
import { ScrollArea } from '@koharu/ui/components/scroll-area'
import { cn } from '@koharu/ui/lib/utils'

const emptyPages: PageSummary[] = []

// Height of one page row. The virtualizer lays rows out by this estimate and
// does not measure them, so `PageItem` must be exactly this tall.
const pageRowHeight = 72

// Lucide has no fanned-cards icon: three sheets spread like a hand of playing cards.
function PagesIcon({ className }: { className?: string }) {
  return (
    <svg
      viewBox='0 0 24 24'
      fill='none'
      stroke='currentColor'
      strokeWidth={2}
      strokeLinecap='round'
      strokeLinejoin='round'
      aria-hidden='true'
      className={className}
    >
      <rect x='9' y='6' width='6' height='13' rx='1.5' transform='rotate(-28 12 21)' />
      <rect x='9' y='6' width='6' height='13' rx='1.5' transform='rotate(28 12 21)' />
      <rect x='9' y='6' width='6' height='13' rx='1.5' className='fill-[var(--surface-panel)]' />
    </svg>
  )
}

interface IntentPrefetchState {
  project: string
  revision: number
  pages: Set<string>
}

export function PageRail() {
  const { t } = useTranslation()
  const pages = usePages().data ?? emptyPages
  const active = usePage().data?.id ?? null
  const selected = useKoharuStore((state) => state.selectedPages)
  const selectPages = useKoharuStore((state) => state.selectPages)
  const selectLayers = useKoharuStore((state) => state.selectLayers)
  const { importPages, importing } = useImportPages()
  const anchor = useRef<number | null>(null)
  const selectionRequest = useRef(0)
  const intentPrefetch = useRef<IntentPrefetchState | null>(null)
  const [dragged, setDragged] = useState<string | null>(null)
  const [movingPage, setMovingPage] = useState<string | null>(null)
  const [renaming, setRenaming] = useState<PageSummary | null>(null)
  const [renameValue, setRenameValue] = useState('')
  const visiblePages = useMemo(() => pages.map((page, index) => ({ page, index })), [pages])
  const pageList = useRef<HTMLDivElement>(null)
  const pageVirtualizer = useVirtualizer({
    count: visiblePages.length,
    getScrollElement: () => pageList.current,
    getItemKey: (index) => visiblePages[index]?.page.id ?? index,
    estimateSize: () => pageRowHeight,
    gap: 2,
    overscan: 6,
    initialRect: { width: 240, height: 600 },
    observeElementRect: (instance, callback) =>
      observeElementRect(instance, (rect) =>
        callback({ width: rect.width || 240, height: rect.height || 600 }),
      ),
  })

  useEffect(
    () => () => {
      selectionRequest.current += 1
    },
    [],
  )

  const select = (index: number, additive: boolean, range: boolean) => {
    const page = pages[index]
    if (!page) return
    let next: string[]
    if (range && anchor.current !== null) {
      const start = Math.min(anchor.current, index)
      const end = Math.max(anchor.current, index)
      const rangeIds = pages.slice(start, end + 1).map((item) => item.id)
      next = additive ? [...new Set([...selected, ...rangeIds])] : rangeIds
    } else if (additive) {
      next = selected.includes(page.id)
        ? selected.filter((id) => id !== page.id)
        : [...selected, page.id]
      anchor.current = index
    } else {
      next = [page.id]
      anchor.current = index
    }
    const previousProject = queryClient.getQueryData<ProjectInfo | null>(projectKey)
    const previousPage = queryClient.getQueryData<Page | null>(pageKey)
    const prepared = queryClient.getQueryData<CanvasPagePreparation>(preparedPageKey(page.id))
    const activated = showCanvasPage(page.id, previousProject?.revision ?? null)
    const request = ++selectionRequest.current
    const synchronize = () => {
      if (selectionRequest.current !== request) return
      if (activated && previousProject && prepared?.revision === previousProject.revision) {
        queryClient.setQueryData(projectKey, { ...previousProject, active_page: page.id })
        queryClient.setQueryData(pageKey, prepared.page)
      }
      selectPages(next)
      selectLayers([])
      void call(commands.selectPage, page.id)
        .then((selection) => {
          if (selectionRequest.current !== request) return
          queryClient.setQueryData(projectKey, selection.project)
          queryClient.setQueryData(pageKey, selection.page)
        })
        .catch(() => {
          if (selectionRequest.current !== request) return
          if (queryClient.getQueryData<ProjectInfo | null>(projectKey)?.active_page === page.id) {
            queryClient.setQueryData(projectKey, previousProject)
            queryClient.setQueryData(pageKey, previousPage)
          }
        })
    }
    if (activated) {
      requestAnimationFrame(() => window.setTimeout(synchronize, 0))
    } else {
      synchronize()
    }
  }

  const prefetchOnIntent = (page: string) => {
    const project = queryClient.getQueryData<ProjectInfo | null>(projectKey)
    if (!project || project.active_page === page) return
    let state = intentPrefetch.current
    if (!state || state.project !== project.name || state.revision !== project.revision) {
      state = { project: project.name, revision: project.revision, pages: new Set() }
      intentPrefetch.current = state
    }
    const prepared = queryClient.getQueryData<CanvasPagePreparation>(preparedPageKey(page))
    if (prepared?.revision === project.revision || state.pages.has(page)) return
    state.pages.add(page)
    void prefetchCanvasPages([page])
      .then((pages) => {
        const current = queryClient.getQueryData<ProjectInfo | null>(projectKey)
        const preparedPage = pages.find(
          (candidate) => candidate.page.id === page && candidate.revision === project.revision,
        )
        if (
          preparedPage &&
          current?.name === project.name &&
          current.revision === preparedPage.revision
        ) {
          queryClient.setQueryData(preparedPageKey(page), preparedPage)
          return
        }
        if (intentPrefetch.current === state) state.pages.delete(page)
      })
      .catch(() => {
        if (intentPrefetch.current === state) state.pages.delete(page)
      })
  }

  const deletePage = (page: string) =>
    void call(commands.deletePages, [page])
      .then(() => {
        selectPages(selected.filter((selectedPage) => selectedPage !== page))
        if (active === page) selectLayers([])
        return refresh(projectKey, pagesKey, pageKey)
      })
      .catch(() => undefined)

  const openRename = (page: PageSummary) => {
    setRenaming(page)
    setRenameValue(page.label)
  }

  const closeRename = () => {
    setRenaming(null)
    setRenameValue('')
  }

  const submitRename = () => {
    const page = renaming
    const label = renameValue.trim()
    if (!page || !label || label === page.label) {
      closeRename()
      return
    }
    void call(commands.renamePage, page.id, label)
      .then(() => refresh(projectKey, pagesKey, pageKey))
      .catch(() => undefined)
      .finally(closeRename)
  }

  const movePage = (page: PageSummary, delta: number) => {
    if (movingPage !== null) return
    const index = pages.findIndex((candidate) => candidate.id === page.id)
    const target = index + delta
    if (index < 0 || target < 0 || target >= pages.length) return
    setMovingPage(page.id)
    void call(commands.movePage, page.id, target).then(
      () => {
        setMovingPage(null)
        void refresh(projectKey, pagesKey)
      },
      () => setMovingPage(null),
    )
  }

  return (
    <>
      <aside className='flex h-full min-h-0 flex-col bg-[var(--surface-panel)]'>
        <header className='flex h-10 shrink-0 items-center gap-1.5 border-b border-border/80 px-2'>
          <PagesIcon className='size-3.5 text-primary' />
          <h2 className='text-[10px] font-semibold'>{t('navigator.pages')}</h2>
          <span className='text-[9px] text-muted-foreground tabular-nums'>{pages.length}</span>
          {/* One selected page behaves exactly like acting on the active
              page, so saying so would be noise. */}
          {selected.length > 1 && (
            <span
              role='status'
              aria-live='polite'
              className='ml-auto text-[9px] text-muted-foreground tabular-nums'
            >
              {t('navigator.selected', { count: selected.length })}
            </span>
          )}
        </header>

        {pages.length === 0 ? (
          <div className='flex min-h-0 flex-1 flex-col items-center justify-center px-4 text-center'>
            <p className='text-[11px] font-medium'>{t('navigator.emptyTitle')}</p>
            <p className='mt-1 text-[10px] leading-4 text-muted-foreground'>
              {t('navigator.emptyDescription')}
            </p>
            <div className='mt-3'>
              <PageImportMenu importing={importing} onImport={importPages} />
            </div>
          </div>
        ) : (
          <ScrollArea
            className='min-h-0 flex-1'
            viewportClassName='px-1 py-0.5'
            viewportRef={pageList}
          >
            <div className='relative w-full' style={{ height: pageVirtualizer.getTotalSize() }}>
              {pageVirtualizer.getVirtualItems().map((virtualRow) => {
                const item = visiblePages[virtualRow.index]
                if (!item) return null
                const { page, index } = item
                return (
                  <div
                    key={virtualRow.key}
                    data-index={virtualRow.index}
                    className='absolute top-0 left-0 w-full'
                    style={{ transform: `translateY(${virtualRow.start}px)` }}
                  >
                    <PageItem
                      page={page}
                      active={active === page.id}
                      selected={selected.includes(page.id)}
                      dragged={dragged === page.id}
                      onIntent={active === page.id ? undefined : () => prefetchOnIntent(page.id)}
                      onSelect={(additive, range) => select(index, additive, range)}
                      onDragStart={() => setDragged(page.id)}
                      onDragEnd={() => setDragged(null)}
                      onRename={() => openRename(page)}
                      onMove={(delta) => movePage(page, delta)}
                      canMoveUp={index > 0}
                      canMoveDown={index < pages.length - 1}
                      reordering={movingPage !== null}
                      onDrop={() => {
                        if (dragged && dragged !== page.id) {
                          void call(commands.movePage, dragged, index)
                            .then(() => refresh(projectKey, pagesKey))
                            .catch(() => undefined)
                        }
                        setDragged(null)
                      }}
                    />
                  </div>
                )
              })}
            </div>
          </ScrollArea>
        )}
      </aside>

      <Dialog
        open={renaming !== null}
        onOpenChange={(open) => {
          if (!open) closeRename()
        }}
      >
        <DialogContent className='sm:max-w-md'>
          <form
            onSubmit={(event) => {
              event.preventDefault()
              submitRename()
            }}
          >
            <DialogHeader>
              <DialogTitle>{t('navigator.editTitle')}</DialogTitle>
              <DialogDescription>{t('navigator.renameDescription')}</DialogDescription>
            </DialogHeader>
            <Input
              autoFocus
              value={renameValue}
              aria-label={t('navigator.pageName')}
              className='mt-4'
              onChange={(event) => setRenameValue(event.currentTarget.value)}
            />
            <DialogFooter className='mt-4 sm:justify-between'>
              <Button
                type='button'
                variant='ghost'
                className='text-destructive hover:bg-destructive/10 hover:text-destructive'
                onClick={() => {
                  if (renaming) deletePage(renaming.id)
                  closeRename()
                }}
              >
                <Trash2 />
                {t('navigator.delete')}
              </Button>
              <div className='flex flex-col-reverse gap-2 sm:flex-row'>
                <Button type='button' variant='ghost' onClick={closeRename}>
                  {t('common.cancel')}
                </Button>
                <Button type='submit' disabled={!renameValue.trim()}>
                  {t('navigator.rename')}
                </Button>
              </div>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </>
  )
}

function PageImportMenu({
  importing,
  onImport,
}: {
  importing: boolean
  onImport: (source: PageImportSource) => void
}) {
  const { t } = useTranslation()
  const icon = importing ? (
    <LoaderCircle className='size-3.5 animate-spin' />
  ) : (
    <FilePlus2 className='size-3.5' />
  )

  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            size='sm'
            variant='outline'
            disabled={importing}
            aria-busy={importing}
            className='rounded-lg text-[10px]'
          />
        }
      >
        {icon}
        {importing ? t('navigator.importingAction') : t('navigator.importAction')}
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align='start'
        className='w-auto min-w-20 border border-border/50 p-0.5 shadow-sm ring-0'
      >
        <DropdownMenuItem
          disabled={importing}
          className='min-h-7 gap-1 px-1.5 py-0.5 text-[11px] [&_svg:not([class*="size-"])]:size-3.5'
          onClick={() => onImport('files')}
        >
          <FilePlus2 />
          {t('navigator.importFiles')}
        </DropdownMenuItem>
        <DropdownMenuItem
          disabled={importing}
          className='min-h-7 gap-1 px-1.5 py-0.5 text-[11px] [&_svg:not([class*="size-"])]:size-3.5'
          onClick={() => onImport('folder')}
        >
          <FolderOpen />
          {t('navigator.importFolder')}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

function PageItem({
  page,
  active,
  selected,
  dragged,
  onIntent,
  onSelect,
  onDragStart,
  onDragEnd,
  onRename,
  onMove,
  canMoveUp,
  canMoveDown,
  reordering,
  onDrop,
}: {
  page: PageSummary
  active: boolean
  selected: boolean
  dragged: boolean
  onIntent?: () => void
  onSelect: (additive: boolean, range: boolean) => void
  onDragStart: () => void
  onDragEnd: () => void
  onRename: () => void
  onMove: (delta: number) => void
  canMoveUp: boolean
  canMoveDown: boolean
  reordering: boolean
  onDrop: () => void
}) {
  const { t } = useTranslation()
  // Same highlight as a selected text layer. The reorder arrows belong to it too.
  const highlighted = active || selected
  // Hover works as on a layer row: an instant `foreground/5` tint over whatever background
  // the row has (a `before:` overlay behind the content), so a highlighted page shifts too.

  return (
    <article
      draggable
      data-active={active}
      data-selected={selected}
      style={{ height: pageRowHeight }}
      className={cn(
        'group relative isolate grid cursor-default grid-cols-[48px_minmax(0,1fr)] gap-2.5 rounded-lg p-1 transition-colors duration-150 select-none before:absolute before:inset-0 before:-z-10 before:rounded-lg hover:before:bg-foreground/[0.05] motion-reduce:transition-none',
        highlighted && 'bg-accent',
        dragged && 'opacity-50',
      )}
      onPointerEnter={onIntent}
      onFocus={onIntent}
      onClick={(event) => {
        if ((event.target as HTMLElement).closest('button,[role="menuitem"]')) return
        onSelect(event.ctrlKey || event.metaKey, event.shiftKey)
      }}
      onDoubleClick={onRename}
      onDragStart={onDragStart}
      onDragEnd={onDragEnd}
      onDragOver={(event) => event.preventDefault()}
      onDrop={(event) => {
        event.preventDefault()
        onDrop()
      }}
    >
      <div className='grid h-16 w-12 place-items-center overflow-hidden rounded-lg bg-[var(--surface-well)]'>
        {page.source_asset ? (
          <PageThumbnail page={page.id} asset={page.source_asset} label={page.label} />
        ) : (
          <span className='text-[9px] text-muted-foreground'>{t('navigator.noImage')}</span>
        )}
      </div>
      <div className='min-w-0 py-0.5'>
        <span className='block truncate text-[10px] font-medium'>{page.label}</span>
        <p className='mt-1 text-[9px] leading-3.5 text-muted-foreground'>
          {t('navigator.layerCount', { count: page.layer_count })}
        </p>
        <p className='mt-1 text-[9px] text-muted-foreground tabular-nums'>
          {page.size.width} × {page.size.height}
        </p>
      </div>
      {highlighted && (
        <div className='pointer-events-none absolute top-1/2 right-1.5 z-10 flex -translate-y-1/2 rounded-md bg-background/80 p-0.5 opacity-0 shadow-sm ring-1 ring-border/40 backdrop-blur-md transition-opacity duration-150 group-hover:pointer-events-auto group-hover:opacity-100 focus-within:pointer-events-auto focus-within:opacity-100 motion-reduce:transition-none'>
          <button
            type='button'
            aria-label={t('navigator.moveUp', { page: page.label })}
            disabled={reordering || !canMoveUp}
            className='grid size-5 place-items-center rounded-sm text-muted-foreground hover:bg-foreground/[0.07] hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/25 disabled:pointer-events-none disabled:opacity-30'
            onClick={() => onMove(-1)}
          >
            <ArrowUp className='size-3' />
          </button>
          <button
            type='button'
            aria-label={t('navigator.moveDown', { page: page.label })}
            disabled={reordering || !canMoveDown}
            className='grid size-5 place-items-center rounded-sm text-muted-foreground hover:bg-foreground/[0.07] hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/25 disabled:pointer-events-none disabled:opacity-30'
            onClick={() => onMove(1)}
          >
            <ArrowDown className='size-3' />
          </button>
        </div>
      )}
    </article>
  )
}

function PageThumbnail({ page, asset, label }: { page: string; asset: string; label: string }) {
  const { t } = useTranslation()
  const [source, setSource] = useState<string | null>(null)
  const [settled, setSettled] = useState(false)

  useEffect(() => {
    setSettled(false)
    const timeout = window.setTimeout(() => setSettled(true), 100)
    return () => window.clearTimeout(timeout)
  }, [asset])

  const thumbnail = useQuery({
    queryKey: ['thumbnail', asset],
    queryFn: async () => new Uint8Array(await call(commands.getThumbnail, page)),
    enabled: settled,
    staleTime: Number.POSITIVE_INFINITY,
    notifyOnChangeProps: ['data'],
  }).data

  useEffect(() => {
    if (!thumbnail) return
    const url = URL.createObjectURL(new Blob([thumbnail.buffer], { type: 'image/webp' }))
    setSource(url)
    return () => {
      URL.revokeObjectURL(url)
    }
  }, [thumbnail])

  return (
    <div className='grid size-full place-items-center'>
      {source ? (
        // eslint-disable-next-line @next/next/no-img-element
        <img src={source} alt={label} draggable={false} className='size-full object-contain' />
      ) : (
        <span className='text-[9px] text-muted-foreground'>{t('common.loading')}</span>
      )}
    </div>
  )
}
