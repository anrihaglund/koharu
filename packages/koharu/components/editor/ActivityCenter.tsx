'use client'

import { useMutationState } from '@tanstack/react-query'
import { CircleAlert, Download, LoaderCircle, Square, X } from 'lucide-react'
import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'

import { modelNames } from '@/components/preferences/models'
import { call } from '@/lib/backend'
import { usePages } from '@/lib/queries'
import { useKoharuStore } from '@/lib/store'
import {
  commands,
  type Download as DownloadState,
  type Job,
  type PageFailure,
} from '@koharu/bridge/protocol'
import { Button } from '@koharu/ui/components/button'

export function ActivityCenter() {
  const { t } = useTranslation()
  const jobs = useKoharuStore((state) => state.jobs)
  const downloads = useKoharuStore((state) => state.downloads)
  const dismissDownload = useKoharuStore((state) => state.dismissDownload)
  const activities = useMutationState({
    filters: { status: 'pending' },
    select: (mutation) => ({
      id: mutation.mutationId,
      label: mutation.options.meta?.activity,
    }),
  }).filter(
    (activity): activity is { id: number; label: string } => typeof activity.label === 'string',
  )
  const visibleJobs = Object.values(jobs).filter(
    (job) => job.state === 'running' || job.state === 'failed' || job.failures.length > 0,
  )
  const runningDownloads = Object.values(downloads).filter(
    (download) => download.state === 'running',
  )
  const failedDownloads = Object.values(downloads).filter((download) => download.state === 'failed')
  const visibleDownloads = [...runningDownloads, ...failedDownloads]
  if (activities.length === 0 && visibleJobs.length === 0 && visibleDownloads.length === 0)
    return null

  return (
    <aside
      aria-label={t('activity.title')}
      className='absolute right-3 bottom-9 z-30 flex w-72 max-w-[calc(100%-1.5rem)] flex-col rounded-2xl border border-border/50 bg-popover shadow-md'
    >
      <div className='border-b px-3 py-2'>
        <span className='text-[10px] font-semibold tracking-[0.1em] uppercase'>
          {t('activity.title')}
        </span>
      </div>
      {activities.map((activity) => (
        <div
          key={activity.id}
          role='status'
          className='grid grid-cols-[1rem_minmax(0,1fr)] items-center gap-x-2.5 border-b p-3 last:border-b-0'
        >
          <LoaderCircle
            className='size-3.5 animate-spin justify-self-center text-primary motion-reduce:animate-none'
            aria-hidden='true'
          />
          <span className='truncate text-[12px] font-medium'>{t(activity.label)}</span>
        </div>
      ))}
      {runningDownloads.length > 0 && <Downloads downloads={runningDownloads} />}
      {failedDownloads.map((download) => (
        <Failure key={download.id} onDismiss={() => dismissDownload(download.id)}>
          {download.error || t('activity.downloadFailed')}
        </Failure>
      ))}
      {visibleJobs.map((job) => (
        <JobItem key={job.id} job={job} />
      ))}
    </aside>
  )
}

/** The downloads under way, as one row: how much has arrived, of how much. */
function Downloads({ downloads }: { downloads: DownloadState[] }) {
  const { t } = useTranslation()
  const completed = downloads.reduce((sum, download) => sum + download.completed, 0)
  const total = downloads.reduce((sum, download) => sum + download.total, 0)
  const known = downloads.every((download) => download.total > 0)
  // Rounded down, so it reads 100% only once every byte is here.
  const percent = known ? Math.min(100, Math.floor((completed / total) * 100)) : null

  return (
    <div className='border-b p-3 last:border-b-0'>
      <div className='grid grid-cols-[1rem_minmax(0,1fr)_2.25rem_1.5rem] items-start gap-x-2.5'>
        <Download className='mt-0.5 size-3.5 justify-self-center text-primary' />
        <span className='truncate text-[11px]'>
          {downloads.length > 1
            ? t('activity.downloadingFiles', { count: downloads.length })
            : downloads[0]!.name || t('activity.modelDownload')}
        </span>
        <span className='text-right text-[10px] tabular-nums'>
          {percent !== null ? `${percent}%` : null}
        </span>
        <span aria-hidden='true' />
        <div className='col-start-2 col-end-4'>
          <Progress value={percent} />
          <p className='mt-1 text-[10px] text-muted-foreground tabular-nums'>
            {known
              ? t('activity.downloaded', {
                  completed: megabytes(completed),
                  total: megabytes(total),
                })
              : megabytes(completed)}
          </p>
        </div>
      </div>
    </div>
  )
}

function JobItem({ job }: { job: Job }) {
  const { t } = useTranslation()
  const dismiss = useKoharuStore((state) => state.dismissJob)
  // The pipeline reports which page it is on; the rail has already loaded the
  // labels, so this resolves from cache rather than fetching.
  const pages = usePages(job.page !== null || job.failures.length > 0).data
  // Numbered by position in the rail, so the row says where in the run this
  // is as well as which file: a scan filename alone rarely tells you.
  const labelPage = (id: string) => {
    const index = pages?.findIndex((page) => page.id === id) ?? -1
    const page = pages?.[index]
    return page ? t('activity.pageLabel', { number: index + 1, label: page.label }) : undefined
  }
  if (job.state !== 'running') {
    return (
      <Failure onDismiss={() => dismiss(job.id)}>
        <div className='grid max-h-48 gap-2 overflow-y-auto'>
          {job.state === 'failed' && <p>{job.error || t('activity.processingFailed')}</p>}
          {groupFailures(job.failures).map(([key, failures]) => (
            <div key={key}>
              <p className='font-medium'>
                {t('activity.pagesFailed', {
                  stage: t(`phase.${failures[0]!.stage}`),
                  count: failures.length,
                })}
              </p>
              <p>{failures[0]!.error}</p>
              <ul className='mt-0.5 text-muted-foreground'>
                {failures.map((failure) => (
                  <li key={failure.page}>{labelPage(failure.page)}</li>
                ))}
              </ul>
            </div>
          ))}
        </div>
      </Failure>
    )
  }
  const pageLabel = job.page ? labelPage(job.page) : undefined
  const percent = progress(job.completed, job.total)
  return (
    <div className='border-b p-3 last:border-b-0'>
      <div className='grid grid-cols-[1rem_minmax(0,1fr)_2.25rem_1.5rem] items-start gap-x-2.5'>
        <span className='mt-1.5 size-1.5 justify-self-center rounded-full bg-primary' />
        <div className='min-w-0'>
          <span className='block truncate text-[12px] font-medium capitalize'>
            {job.stage
              ? t(`phase.${job.stage}`, { defaultValue: job.stage })
              : t('activity.processing')}
          </span>
        </div>
        <span className='pt-0.5 text-right text-[10px] tabular-nums'>
          {percent !== null ? `${percent}%` : null}
        </span>
        <Button
          size='icon-xs'
          variant='ghost'
          className='-mt-1'
          aria-label={t('activity.stop')}
          onClick={() => void call(commands.stopJob, job.id).catch(() => undefined)}
        >
          <Square className='size-2.5 fill-current' />
        </Button>
        {pageLabel ? (
          <p className='col-start-2 col-end-4 mt-0.5 truncate text-[10px] text-muted-foreground'>
            {pageLabel}
          </p>
        ) : null}
        {job.model ? (
          <p className='col-start-2 col-end-4 truncate text-[10px] text-muted-foreground'>
            {(modelNames as Record<string, string>)[job.model] ?? job.model}
          </p>
        ) : null}
        <div className='col-start-2 col-end-4'>
          <Progress value={percent} />
        </div>
      </div>
    </div>
  )
}

/** Pages that failed the same way, together: one unreachable server fails them all. */
function groupFailures(failures: PageFailure[]): [string, PageFailure[]][] {
  const groups = new Map<string, PageFailure[]>()
  for (const failure of failures) {
    const key = `${failure.stage}\n${failure.error}`
    const group = groups.get(key)
    if (group) group.push(failure)
    else groups.set(key, [failure])
  }
  return [...groups]
}

function Failure({ children, onDismiss }: { children: ReactNode; onDismiss: () => void }) {
  const { t } = useTranslation()
  return (
    <div className='grid grid-cols-[1rem_minmax(0,1fr)_2.25rem_1.5rem] items-start gap-x-2.5 border-b p-3 text-[11px] last:border-b-0'>
      <CircleAlert className='mt-0.5 size-3.5 justify-self-center text-destructive' />
      <div className='col-start-2 col-end-4 min-w-0 wrap-anywhere text-destructive'>{children}</div>
      <Button
        size='icon-xs'
        variant='ghost'
        className='-mt-1'
        aria-label={t('activity.dismiss')}
        onClick={onDismiss}
      >
        <X />
      </Button>
    </div>
  )
}

function Progress({ value }: { value: number | null }) {
  return (
    <div
      role='progressbar'
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value ?? undefined}
      className='mt-2 h-1 overflow-hidden rounded-full bg-muted'
    >
      <div
        className={`h-full rounded-full bg-primary ${value === null ? 'w-1/2' : ''}`}
        style={value === null ? undefined : { width: `${value}%` }}
      />
    </div>
  )
}

function progress(completed: number, total: number): number | null {
  return total > 0 ? Math.min(100, Math.round((completed / total) * 100)) : null
}

function megabytes(bytes: number): string {
  return `${(bytes / 1e6).toFixed(1)} MB`
}
