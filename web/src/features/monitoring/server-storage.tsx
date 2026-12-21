import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import {
  ChevronRight,
  File,
  Folder,
  FolderOpen,
  HardDrive,
  LoaderCircle,
  RefreshCw,
} from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Skeleton } from '@/components/ui/skeleton'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { IconButton } from '@/components/action-button'
import { createRequestId, type LiveClient } from './api'
import { SectionHeading, recordTableFrame } from './components'
import { bytes, memoryPercentage, percentage, type Filesystem } from './model'

const measurements = Object.entries({
  Capacity: (disk: Filesystem) => bytes(disk.capacity),
  Used: (disk: Filesystem) => bytes(disk.used),
  Available: (disk: Filesystem) => bytes(disk.available),
  Usage: (disk: Filesystem) => percentage(memoryPercentage(disk)),
})

export function ServerStorage({
  agent,
  online,
  live,
  filesystems,
}: {
  agent: string
  online: boolean
  live?: LiveClient
  filesystems?: Filesystem[]
}) {
  const [selected, setSelected] = useState<string>()
  const pointerStart = useRef<{ x: number; y: number } | null>(null)
  const disk = filesystems?.find((disk) => disk.path === selected)
  const rows = filesystems?.map((disk, index) => ({
    key: `${disk.path}-${index}`,
    path: disk.path || 'Unknown mount',
    mount: disk.path,
    metrics: measurements.map(([label, measure]) => [label, measure(disk)]),
  }))

  return (
    <section aria-labelledby='server-storage' className='grid min-w-0 gap-3'>
      <SectionHeading id='server-storage' icon={HardDrive}>
        Mounted storage
      </SectionHeading>
      <div className={recordTableFrame}>
        <Table
          aria-label='Mounted storage metrics'
          scrollLabel='Mounted storage metrics'
          className='min-w-[48rem]'
        >
          <TableHeader>
            <TableRow>
              <TableHead scope='col' className='w-[35%] whitespace-normal'>
                Mount path
              </TableHead>
              {measurements.map(([label]) => (
                <TableHead key={label} scope='col' className='text-end'>
                  {label}
                </TableHead>
              ))}
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows?.length ? (
              rows.map(({ key, path, mount, metrics }) => (
                <TableRow
                  key={key}
                  tabIndex={mount ? 0 : undefined}
                  className={
                    mount
                      ? 'cursor-pointer focus-visible:bg-muted focus-visible:outline-ring'
                      : undefined
                  }
                  onPointerDown={(event) => {
                    pointerStart.current = {
                      x: event.clientX,
                      y: event.clientY,
                    }
                  }}
                  onClick={(event) => {
                    const start = pointerStart.current
                    pointerStart.current = null
                    if (
                      !mount ||
                      getSelection()?.toString() ||
                      (start &&
                        Math.hypot(
                          event.clientX - start.x,
                          event.clientY - start.y
                        ) > 5)
                    )
                      return
                    setSelected(mount)
                  }}
                  onKeyDown={(event) => {
                    if (
                      mount &&
                      event.target === event.currentTarget &&
                      (event.key === 'Enter' || event.key === ' ')
                    ) {
                      event.preventDefault()
                      setSelected(mount)
                    }
                  }}
                >
                  <TableCell className='wrap-anywhere whitespace-normal'>
                    {path}
                  </TableCell>
                  {metrics.map(([label, value]) => (
                    <TableCell key={label} className='text-end tabular-nums'>
                      {value}
                    </TableCell>
                  ))}
                </TableRow>
              ))
            ) : (
              <TableRow>
                <TableCell
                  colSpan={measurements.length + 1}
                  className='py-8 text-center whitespace-normal text-muted-foreground'
                >
                  <span className='sticky start-2 block max-w-[calc(100cqw-1rem)]'>
                    No mounted storage reported for this server.
                  </span>
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </div>
      {disk?.path && (
        <StorageBrowser
          key={agent + disk.path}
          agent={agent}
          mount={disk.path}
          online={online}
          live={live}
        />
      )}
    </section>
  )
}

const storageRowClass =
  'grid min-w-0 grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-2 gap-y-1 p-2 text-sm @min-[18rem]/storage:grid-cols-[auto_minmax(0,1fr)_auto_auto] @min-[18rem]/storage:p-3'

type StorageEntry = { name: string; bytes: number | null; directory: boolean }
type StorageChunk = { rows: StorageEntry[]; partial: boolean }
type StorageResult = {
  directory: string
  attempt: number
  live: LiveClient
  rows: StorageEntry[]
  loading: boolean
  partial: boolean
  error?: string
}

function StorageBrowser({
  agent,
  mount,
  online,
  live,
}: {
  agent: string
  mount: string
  online: boolean
  live?: LiveClient
}) {
  const [directory, setDirectory] = useState('')
  const [attempt, setAttempt] = useState(0)
  const [result, setResult] = useState<StorageResult>()
  const available = Boolean(online && live)
  const data =
    available &&
    result?.directory === directory &&
    result.attempt === attempt &&
    result.live === live
      ? result
      : undefined
  const loading = available && (data?.loading ?? true)
  const entries = data?.rows
  const list = useRef<HTMLUListElement>(null)
  const crumbs = useRef<HTMLDivElement>(null)
  const positions = useRef(new Map<string, number>())

  useEffect(() => {
    if (!live || !online) return
    let active = true
    let pending = false
    let frame: number | undefined
    const id = createRequestId()
    const byName = new Map<string, StorageEntry>()
    const update: StorageResult = {
      directory,
      attempt,
      live,
      rows: [],
      loading: true,
      partial: false,
    }
    function publish(loading: boolean, error?: string) {
      if (frame !== undefined) cancelAnimationFrame(frame)
      frame = undefined
      update.rows = [...byName.values()].sort(
        (a, b) =>
          (b.bytes ?? -1) - (a.bytes ?? -1) ||
          (a.name < b.name ? -1 : a.name > b.name ? 1 : 0)
      )
      setResult({ ...update, loading, error })
    }
    async function read() {
      await Promise.resolve()
      if (!active || !live) return
      pending = true
      setResult({ ...update })
      try {
        await live.request(
          { op: 'read_storage', agent, mount, directory },
          id,
          60_000,
          (value) => {
            if (!active) return
            const chunk = value as StorageChunk
            update.partial ||= chunk.partial
            if (!chunk.rows.length && !chunk.partial) return
            for (const entry of chunk.rows) byName.set(entry.name, entry)
            frame ??= requestAnimationFrame(() => {
              if (active) publish(true)
            })
          }
        )
        if (active) publish(false)
      } catch (reason) {
        if (active) {
          const error =
            reason instanceof Error
              ? reason.message
              : 'Could not read this directory.'
          publish(false, error)
          notify.error(error)
          void live.cancelStorage(id).catch(() => undefined)
        }
      } finally {
        pending = false
      }
    }
    void read()
    return () => {
      active = false
      if (frame !== undefined) cancelAnimationFrame(frame)
      if (pending) void live.cancelStorage(id).catch(() => undefined)
    }
  }, [agent, mount, directory, attempt, live, online])

  useLayoutEffect(() => {
    const next = new Map<string, number>()
    const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches
    for (const node of list.current?.querySelectorAll<HTMLLIElement>(
      '[data-storage-row]'
    ) ?? []) {
      const name = node.dataset.storageRow!
      const top = node.offsetTop
      const previous = positions.current.get(name)
      if (!reduced && previous !== undefined && top !== previous) {
        const running = node.getAnimations()
        const transform = getComputedStyle(node).transform
        const offset =
          transform === 'none' ? 0 : new DOMMatrixReadOnly(transform).m42
        running.forEach((animation) => animation.cancel())
        node.animate(
          [
            { transform: `translateY(${previous - top + offset}px)` },
            { transform: 'translateY(0)' },
          ],
          { duration: 250, easing: 'ease-out' }
        )
      }
      next.set(name, top)
    }
    positions.current = next
  }, [entries])

  useLayoutEffect(() => {
    if (crumbs.current) crumbs.current.scrollLeft = crumbs.current.scrollWidth
  }, [directory])

  const parts = directory ? directory.split('/') : []
  return (
    <section
      aria-label='Storage details'
      className='@container/storage grid min-w-0 gap-3'
    >
      <div className='flex flex-wrap items-center justify-between gap-2'>
        <SectionHeading icon={HardDrive}>Storage details</SectionHeading>
        <IconButton
          label='Refresh storage'
          icon={RefreshCw}
          disabled={!available || loading}
          onClick={() => setAttempt((value) => value + 1)}
        />
      </div>
      <nav
        aria-label='Storage breadcrumb'
        aria-busy={loading}
        className='flex min-w-0 items-center gap-1 rounded-md border px-2 py-2'
      >
        <IconButton
          label='Go to root folder'
          icon={FolderOpen}
          className='size-[44px] shrink-0'
          disabled={loading || !directory || !available}
          onClick={() => setDirectory('')}
        />
        <div
          ref={crumbs}
          className='flex min-w-0 flex-1 items-center gap-1 overflow-x-auto'
        >
          {[mount, ...parts].map((part, index) => (
            <div key={index} className='flex shrink-0 items-center gap-1'>
              {index > 0 && (
                <ChevronRight
                  className='size-4 shrink-0 text-muted-foreground'
                  aria-hidden='true'
                />
              )}
              <Button
                type='button'
                variant='ghost'
                size='sm'
                disabled={loading || !available || index === parts.length}
                aria-current={index === parts.length ? 'page' : undefined}
                className='shrink-0 whitespace-nowrap'
                onClick={() => setDirectory(parts.slice(0, index).join('/'))}
              >
                {part}
              </Button>
            </div>
          ))}
        </div>
        {loading && (
          <LoaderCircle
            role='status'
            aria-label='Loading storage entries'
            className='size-4 shrink-0 text-muted-foreground motion-safe:animate-spin'
          />
        )}
      </nav>
      {!available && (
        <Alert>
          <AlertDescription>
            {online ? 'Waiting for a connection.' : 'The server is offline.'}
          </AlertDescription>
        </Alert>
      )}
      {data?.partial && (
        <Alert>
          <AlertDescription>
            Some sizes could not be measured fully.
          </AlertDescription>
        </Alert>
      )}
      {loading && !entries?.length && <Skeleton className='h-36 w-full' />}
      {data && !loading && !data.error && !entries?.length && (
        <p className='rounded-md border p-4 text-sm text-muted-foreground'>
          This directory is empty.
        </p>
      )}
      <ul
        ref={list}
        className='relative grid min-w-0 gap-2'
        aria-busy={loading}
      >
        {entries?.map((entry) => {
          const Icon = entry.directory ? Folder : File
          const content = (
            <>
              <Icon
                className='col-start-1 row-start-1 size-4 shrink-0 text-muted-foreground'
                aria-hidden='true'
              />
              <span className='col-start-2 row-start-1 min-w-0 text-start wrap-anywhere'>
                {entry.name}
              </span>
              <span className='col-start-2 row-start-2 min-w-0 justify-self-start text-muted-foreground tabular-nums @min-[18rem]/storage:col-start-3 @min-[18rem]/storage:row-start-1 @min-[18rem]/storage:justify-self-end'>
                {bytes(entry.bytes)}
              </span>
              <ChevronRight
                className={`col-start-3 row-span-2 row-start-1 size-4 shrink-0 text-muted-foreground @min-[18rem]/storage:col-start-4 @min-[18rem]/storage:row-span-1 ${entry.directory ? '' : 'invisible'}`}
                aria-hidden='true'
              />
            </>
          )
          return (
            <li
              key={entry.name}
              data-storage-row={entry.name}
              className='min-w-0 rounded-md border bg-card'
            >
              {entry.directory ? (
                <button
                  type='button'
                  disabled={!available}
                  onClick={() =>
                    setDirectory(
                      directory ? `${directory}/${entry.name}` : entry.name
                    )
                  }
                  className={`${storageRowClass} w-full rounded-md hover:bg-muted disabled:cursor-default disabled:hover:bg-transparent`}
                >
                  {content}
                </button>
              ) : (
                <div className={storageRowClass}>{content}</div>
              )}
            </li>
          )
        })}
      </ul>
      {data?.error && (
        <Alert variant='destructive'>
          <AlertDescription className='flex flex-wrap items-center justify-between gap-2'>
            {data.error}
            <Button
              type='button'
              size='sm'
              variant='outline'
              onClick={() => setAttempt((value) => value + 1)}
            >
              <RefreshCw aria-hidden='true' />
              Retry
            </Button>
          </AlertDescription>
        </Alert>
      )}
    </section>
  )
}
