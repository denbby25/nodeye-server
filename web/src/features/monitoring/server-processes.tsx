import { useEffect, useRef, useState } from 'react'
import { Terminal } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Alert, AlertDescription } from '@/components/ui/alert'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Skeleton } from '@/components/ui/skeleton'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { ApiError, type LiveClient } from './api'
import { SectionHeading } from './components'
import { InventoryPagination } from './inventory-pagination'
import { bytes } from './model'

type Sort = 'name' | 'cpu' | 'memory'
type Query = { sort: Sort; page: number }
type ProcessPage = {
  page: number
  page_count: number
  name_sort_available?: boolean
  processes: {
    pid: number
    name: string
    cpu_percent: number | null
    memory_bytes: number | null
    command_line?: string | null
  }[]
}

const refreshPeriod = 1_000
const pidColumn = 'hidden @min-[38rem]/content:table-cell'
const measurement = 'tabular-nums @min-[32rem]/content:text-right'
const measurementCell =
  'grid gap-0.5 px-0 py-1 wrap-anywhere whitespace-normal @min-[32rem]/content:table-cell @min-[32rem]/content:p-2'
const compactLabel =
  'text-xs font-medium text-muted-foreground @min-[32rem]/content:hidden'
const cpu = new Intl.NumberFormat(undefined, {
  style: 'percent',
  maximumFractionDigits: 2,
})

export function ServerProcesses({
  agent,
  live,
  online,
}: {
  agent: string
  live?: LiveClient
  online: boolean
}) {
  const [query, setQuery] = useState<Query>({
    sort: 'name',
    page: 1,
  })
  const [result, setResult] = useState<{
    query: Query
    live: LiveClient
    data?: ProcessPage
    error?: string
  }>()
  const inFlight = useRef<Promise<void> | null>(null)
  const available = Boolean(live && online)
  const pending = available && (query !== result?.query || live !== result.live)
  const data = available && result?.live === live ? result?.data : undefined
  const loading = pending && !data
  const error = pending || !available ? undefined : result?.error
  const nameSortAvailable = data?.name_sort_available !== false
  const selectedSort =
    !nameSortAvailable && query.sort === 'name' ? 'cpu' : query.sort
  const reportedSort =
    result?.query.sort === 'name' && !nameSortAvailable
      ? 'cpu'
      : result?.query.sort

  useEffect(() => {
    if (!live || !online) return
    const client = live
    let active = true
    let page = query.page
    let timer: ReturnType<typeof setTimeout>
    let reported = false

    function schedule(delay: number) {
      if (!active) return
      timer = setTimeout(() => {
        if (document.hidden) schedule(refreshPeriod)
        else void read(true)
      }, delay)
    }

    async function read(background: boolean) {
      await inFlight.current
      if (!active) return

      const started = performance.now()
      const request = client.request<ProcessPage>({
        op: 'host_processes',
        agent,
        sort: query.sort,
        page,
        refresh: background,
      })
      const settled = request.then(
        () => undefined,
        () => undefined
      )
      inFlight.current = settled
      let delay = refreshPeriod
      try {
        const data = await request
        if (!active) return
        page = data.page
        setResult({ query, live: client, data })
        reported = false
        delay = Math.max(0, refreshPeriod - (performance.now() - started))
      } catch (reason) {
        if (!active) return
        const error =
          reason instanceof Error
            ? reason.message
            : 'Unable to load host processes.'
        setResult((previous) => ({
          query,
          live: client,
          data: previous?.query === query ? previous.data : undefined,
          error,
        }))
        if (!reported) notify.error(error)
        reported = true
        if (
          reason instanceof ApiError &&
          reason.code === 'agent_upgrade_required'
        )
          return
      } finally {
        if (inFlight.current === settled) inFlight.current = null
      }
      schedule(delay)
    }

    void read(false)
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [agent, live, online, query])

  return (
    <section aria-labelledby='host-processes' className='grid min-w-0 gap-3'>
      <div className='flex min-w-0 flex-wrap items-center justify-between gap-2'>
        <SectionHeading id='host-processes' icon={Terminal}>
          Host processes
        </SectionHeading>
        <Select
          value={selectedSort}
          disabled={!available || pending}
          onValueChange={(value: Sort) => setQuery({ sort: value, page: 1 })}
        >
          <SelectTrigger aria-label='Sort processes'>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {nameSortAvailable && (
              <SelectItem value='name'>Sort by name</SelectItem>
            )}
            <SelectItem value='cpu'>Sort by CPU</SelectItem>
            <SelectItem value='memory'>Sort by RAM</SelectItem>
          </SelectContent>
        </Select>
      </div>

      {error && (
        <Alert variant='destructive'>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}

      {!available ? (
        <Alert>
          <AlertDescription>
            {online ? 'Waiting for a connection.' : 'The server is offline.'}
          </AlertDescription>
        </Alert>
      ) : !data && !loading ? null : data?.processes.length === 0 ? (
        <p className='rounded-md border p-4 text-sm text-muted-foreground'>
          No host processes found.
        </p>
      ) : (
        <>
          {loading && (
            <span role='status' className='sr-only'>
              Loading host processes
            </span>
          )}
          <div className='min-w-0 rounded-md border'>
            <Table
              aria-labelledby='host-processes'
              aria-busy={pending}
              role='table'
              className='block table-fixed @min-[32rem]/content:table'
            >
              <TableHeader
                role='rowgroup'
                className='sr-only @min-[32rem]/content:not-sr-only @min-[32rem]/content:table-header-group'
              >
                <TableRow role='row'>
                  <TableHead
                    role='columnheader'
                    aria-sort={
                      reportedSort === 'name' ? 'ascending' : undefined
                    }
                    className='w-[24%] @min-[38rem]/content:w-[20%]'
                  >
                    Process
                  </TableHead>
                  <TableHead
                    role='columnheader'
                    className={`${pidColumn} w-[10%]`}
                  >
                    PID
                  </TableHead>
                  <TableHead
                    role='columnheader'
                    aria-sort={
                      reportedSort === 'cpu' ? 'descending' : undefined
                    }
                    className={`${measurement} w-[14%] @min-[38rem]/content:w-[12%]`}
                  >
                    CPU
                  </TableHead>
                  <TableHead
                    role='columnheader'
                    aria-sort={
                      reportedSort === 'memory' ? 'descending' : undefined
                    }
                    className={`${measurement} w-[16%] @min-[38rem]/content:w-[14%]`}
                  >
                    RAM
                  </TableHead>
                  <TableHead role='columnheader'>Command line</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody
                role='rowgroup'
                className='block @min-[32rem]/content:table-row-group'
              >
                {loading
                  ? Array.from({ length: 6 }, (_, index) => (
                      <ProcessRow key={`loading-${index}`} />
                    ))
                  : data?.processes.map((process) => (
                      <ProcessRow key={process.pid} process={process} />
                    ))}
              </TableBody>
            </Table>
          </div>
          {data && (
            <InventoryPagination
              page={data.page}
              pageCount={data.page_count}
              setPage={(page) => setQuery({ sort: selectedSort, page })}
              disabled={pending}
              label='Host process pages'
            />
          )}
        </>
      )}
    </section>
  )
}

function ProcessRow({
  process,
}: {
  process?: ProcessPage['processes'][number]
}) {
  return (
    <TableRow
      role='row'
      aria-hidden={!process || undefined}
      className='grid grid-cols-[minmax(0,1fr)_minmax(0,1fr)] items-start gap-x-3 px-3 py-2 @min-[32rem]/content:table-row'
    >
      <TableCell
        role='cell'
        className='col-span-2 p-0 font-medium wrap-anywhere whitespace-normal @min-[32rem]/content:p-2'
      >
        {process ? (
          <span>{process.name || '—'}</span>
        ) : (
          <Skeleton className='h-4 w-32 max-w-full' />
        )}
        <div className='text-xs wrap-anywhere text-muted-foreground @min-[38rem]/content:hidden'>
          {process ? (
            `PID ${process.pid}`
          ) : (
            <Skeleton className='mt-1 h-3 w-12 max-w-full' />
          )}
        </div>
      </TableCell>
      <TableCell
        role='cell'
        className={`${pidColumn} wrap-anywhere whitespace-normal tabular-nums`}
      >
        {process ? process.pid : <Skeleton className='h-4 w-10 max-w-full' />}
      </TableCell>
      <TableCell role='cell' className={`${measurement} ${measurementCell}`}>
        <span aria-hidden='true' className={compactLabel}>
          CPU
        </span>
        {process ? (
          process.cpu_percent == null ? (
            '—'
          ) : (
            cpu.format(process.cpu_percent / 100)
          )
        ) : (
          <Skeleton className='h-4 w-12 max-w-full @min-[32rem]/content:ms-auto' />
        )}
      </TableCell>
      <TableCell role='cell' className={`${measurement} ${measurementCell}`}>
        <span aria-hidden='true' className={compactLabel}>
          RAM
        </span>
        {process ? (
          process.memory_bytes == null ? (
            '—'
          ) : (
            bytes(process.memory_bytes)
          )
        ) : (
          <Skeleton className='h-4 w-16 max-w-full @min-[32rem]/content:ms-auto' />
        )}
      </TableCell>
      <TableCell
        role='cell'
        className='col-span-2 px-0 py-1 align-top wrap-anywhere whitespace-pre-wrap @min-[32rem]/content:p-2'
      >
        <span aria-hidden='true' className={`block ${compactLabel}`}>
          Command line
        </span>
        {process ? (
          <span>{process.command_line || '—'}</span>
        ) : (
          <Skeleton className='h-4 w-64 max-w-full' />
        )}
      </TableCell>
    </TableRow>
  )
}
