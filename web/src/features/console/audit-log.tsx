import { useEffect, useRef, useState } from 'react'
import { RefreshCw, X } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { ActionButton } from '@/components/action-button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { ApiError, type LiveClient } from '@/features/monitoring/api'
import { ResourceTable, Title } from '@/features/monitoring/components'
import { AuditDateFilter } from './audit-date-filter'

type Filters = { search: string; module: string; from?: string; to?: string }
type Entry = {
  id: string
  created_at: string
  timestamp: string
  action: string
  actor?: string
  details?: string | null
  target?: string
  module: string
  ip_address: string | null
}
type AuditPage = {
  entries: Entry[]
  modules: string[]
  next_cursor: string | null
  local_date: string
}
const emptyFilters = { search: '', module: 'all' }

export default function AuditLog({ live }: { live?: LiveClient }) {
  const [filters, setFilters] = useState<Filters>(emptyFilters)
  const [cursors, setCursors] = useState<string[]>([])
  const [attempt, setAttempt] = useState(0)
  const [retry, setRetry] = useState(false)
  const retryButton = useRef<HTMLButtonElement>(null)
  const [result, setResult] = useState<{
    client: LiveClient
    filters: Filters
    after?: string
    attempt: number
    data?: AuditPage
    error?: Error
  }>()
  const after = cursors.at(-1)
  const active =
    result &&
    result.client === live &&
    result.filters === filters &&
    result.after === after &&
    result.attempt === attempt
      ? result
      : undefined
  const data = active?.error ? undefined : active?.data
  const metadata = result?.data
  const invalidRange = Boolean(
    filters.from && filters.to && filters.from > filters.to
  )
  const hasFilters = Boolean(
    filters.search || filters.module !== 'all' || filters.from || filters.to
  )

  useEffect(() => {
    if (!live || invalidRange) return
    let cancelled = false
    // Coalesce keystrokes and discard replies for superseded filters or cursors.
    const timer = setTimeout(() => {
      void live
        .request<AuditPage>({
          op: 'audit_log',
          filters: {
            search: filters.search.trim() || undefined,
            module: filters.module === 'all' ? undefined : filters.module,
            from: filters.from,
            to: filters.to,
            after,
          },
        })
        .then((data) => {
          if (!cancelled)
            setResult({ client: live, filters, after, attempt, data })
        })
        .catch((error: Error) => {
          if (cancelled) return
          notify.error(error)
          setResult((previous) => ({
            client: live,
            filters,
            after,
            attempt,
            error,
            data: previous?.data,
          }))
        })
    }, 200)
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }, [live, filters, after, attempt, invalidRange])

  function changeFilters(next: Filters) {
    setFilters(next)
    setCursors([])
  }

  function retryLoad() {
    setCursors([])
    setAttempt((value) => value + 1)
  }

  const dateError =
    active?.error instanceof ApiError &&
    ['invalid_audit_range', 'invalid_audit_time'].includes(active.error.code)
      ? active.error.message
      : undefined
  const tableError = invalidRange
    ? 'Date and time to must be at or after date and time from.'
    : (dateError ??
      active?.error?.message ??
      (!live ? 'Waiting for the live connection.' : undefined))

  return (
    <>
      <Title
        title='Audit log'
        description='Review sign-ins and changes made to this installation.'
      />
      <ResourceTable
        className='audit-records'
        scrollLabel='Audit log table'
        columns={['Timestamp', 'Action', 'Module', 'IP address']}
        empty={
          hasFilters
            ? 'No records match these filters.'
            : 'No audit records yet.'
        }
        filter={{ label: 'Module', all: 'All modules' }}
        error={tableError}
        errorAction={
          live &&
          active?.error &&
          !dateError && (
            <ActionButton
              ref={retryButton}
              icon={RefreshCw}
              variant='outline'
              onClick={() => setRetry(true)}
            >
              Retry
            </ActionButton>
          )
        }
        rows={data?.entries.map((entry) => ({
          key: entry.id,
          status: entry.module,
          searchable: entry.action,
          cells: [
            <time dateTime={entry.created_at}>{entry.timestamp}</time>,
            <div>
              {entry.action}
              {entry.details ? (
                <div>{entry.details}</div>
              ) : (
                entry.target &&
                entry.target !== 'installation' && <div>{entry.target}</div>
              )}
              {entry.actor && (
                <div className='text-sm text-muted-foreground'>
                  {entry.actor}
                </div>
              )}
            </div>,
            <Badge
              variant='secondary'
              className='h-auto [overflow-wrap:normal] whitespace-normal'
            >
              {entry.module}
            </Badge>,
            <span className='tabular-nums'>{entry.ip_address ?? '—'}</span>,
          ],
        }))}
        subscription={{
          search: filters.search,
          status: filters.module,
          statuses: metadata?.modules ?? [],
          onFilters: (search, module) =>
            changeFilters({ ...filters, search, module }),
          pagination: {
            page: cursors.length + 1,
            busy: false,
            hasNext: Boolean(data?.next_cursor),
            onPrevious: () => setCursors((current) => current.slice(0, -1)),
            onNext: () => {
              const next = data?.next_cursor
              if (next) setCursors((current) => [...current, next])
            },
          },
        }}
        extraFilters={
          <>
            <AuditDateFilter
              bound='from'
              value={filters.from}
              localDate={metadata?.local_date}
              onChange={(from) => changeFilters({ ...filters, from })}
            />
            <AuditDateFilter
              bound='to'
              value={filters.to}
              localDate={metadata?.local_date}
              onChange={(to) => changeFilters({ ...filters, to })}
            />
            {hasFilters && (
              <Button
                variant='ghost'
                onClick={() => changeFilters(emptyFilters)}
              >
                <X /> Clear filters
              </Button>
            )}
          </>
        }
      />
      <ConfirmDialog
        open={retry}
        onOpenChange={setRetry}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          retryButton.current?.focus()
        }}
        title='Retry loading the audit log?'
        description='Reload the first page using your current filters.'
        confirmText='Retry'
        icon={RefreshCw}
        onConfirm={() => {
          setRetry(false)
          retryLoad()
        }}
      />
    </>
  )
}
