import { useEffect, useRef, useState } from 'react'
import { monitoringPath } from '@/config/monitoring'
import {
  ArrowLeft,
  BellOff,
  CircleCheck,
  CircleHelp,
  CircleX,
  Copy,
  Pause,
  Pencil,
  Play,
  Plus,
  Search,
  Trash2,
} from 'lucide-react'
import { cn } from '@/lib/utils'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Skeleton } from '@/components/ui/skeleton'
import { ActionButton, IconButton } from '@/components/action-button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import type { LiveClient } from './api'
import { Status, Title } from './components'
import { CopyBlock } from './copy-block'
import {
  formatTime,
  percentage,
  hostUptime,
  type HeartbeatStatus,
  type Page,
  type Probe,
  type ProbeResult,
  type Selection,
  type Snapshot,
} from './model'
import { MonitorEditor } from './uptime-editor'
import { monitorTarget, monitorTypes } from './uptime-model'
import {
  MonitorEvents,
  MonitorMetrics,
  MonitorResponseChart,
} from './uptime-panels'
import { useCommand } from './use-command'

const monitorStatuses = [
  { value: 'up', label: 'Up', icon: CircleCheck, tone: 'success' },
  { value: 'down', label: 'Down', icon: CircleX, tone: 'danger' },
  { value: 'maintenance', label: 'Silenced', icon: BellOff, tone: 'warning' },
  { value: 'unknown', label: 'Unknown', icon: CircleHelp, tone: 'neutral' },
  { value: 'paused', label: 'Paused', icon: Pause, tone: 'warning' },
] as const
const heartbeatColors: Record<HeartbeatStatus, string> = {
  up: 'bg-(--monitoring-success-text)',
  down: 'bg-(--monitoring-danger-text)',
  pending: 'bg-(--monitoring-info-text)',
}
const compactHeartbeatSlots = 24
// Reserve pixel gaps and round down to keep all bars the same painted width.
const compactHeartbeatColumns = `round(down, calc((100% + 1px) / ${compactHeartbeatSlots} - 1px), 1px)`

function monitorStatus(probe: Probe) {
  return probe.enabled ? probe.status : 'paused'
}

function statusLabel(status: string) {
  return monitorStatuses.find(({ value }) => value === status)?.label ?? status
}

function summaryStatus(probe: Probe) {
  const status = monitorStatus(probe)
  switch (status) {
    case 'up':
    case 'down':
    case 'maintenance':
    case 'paused':
      return status
    default:
      return 'unknown'
  }
}

function checkStatus(result: ProbeResult): HeartbeatStatus {
  if (result.pending) return 'pending'
  return result.success ? 'up' : 'down'
}

function MonitorStatusCards({ probes }: { probes?: Probe[] }) {
  const counts = { up: 0, down: 0, maintenance: 0, unknown: 0, paused: 0 }
  for (const probe of probes ?? []) counts[summaryStatus(probe)] += 1

  return (
    <dl
      aria-label='Monitor status counts'
      className='grid min-w-0 gap-3 @min-[20rem]/uptime:grid-cols-2 @min-[35rem]/uptime:grid-cols-3 @min-[52rem]/uptime:grid-cols-5 @min-[52rem]/uptime:gap-4'
    >
      {monitorStatuses.map(({ value, label, icon: Icon, tone }) => (
        <div
          key={value}
          data-tone={tone}
          className='overview-tile monitoring-tone @container/tile grid min-w-0 grid-rows-[1fr_auto] gap-3 rounded-xl border bg-card p-3 sm:p-4'
        >
          <dt className='grid min-w-0 gap-2 text-sm font-medium wrap-anywhere @min-[7rem]/tile:grid-cols-[auto_minmax(0,1fr)] @min-[7rem]/tile:items-center'>
            <span className='overview-icon'>
              <Icon aria-hidden='true' className='size-4' />
            </span>
            <span className='min-w-0'>{label}</span>
          </dt>
          <dd className='text-3xl leading-none font-semibold tracking-tight wrap-anywhere tabular-nums'>
            {probes ? counts[value] : '—'}
          </dd>
        </div>
      ))}
    </dl>
  )
}

function HeartbeatBars({
  heartbeats,
  compact = false,
}: {
  heartbeats: { status: HeartbeatStatus | null; timestamp?: string | null }[]
  compact?: boolean
}) {
  const counts = { up: 0, down: 0, pending: 0, noData: 0 }
  for (const { status } of heartbeats) {
    if (status) counts[status] += 1
    else counts.noData += 1
  }
  const slots = compact
    ? [
        ...Array.from(
          { length: compactHeartbeatSlots - heartbeats.length },
          () => null
        ),
        ...heartbeats,
      ]
    : heartbeats

  return (
    <div
      role='img'
      aria-label={`Recent checks: ${counts.up} up, ${counts.down} down, ${counts.pending} pending, ${counts.noData} no data`}
      className={cn(
        'min-w-0',
        compact
          ? 'grid h-3.5 auto-cols-fr grid-flow-col justify-between gap-px'
          : 'flex h-6 gap-0.5 sm:h-8'
      )}
      style={compact ? { gridAutoColumns: compactHeartbeatColumns } : undefined}
    >
      {slots.map((heartbeat, index) => (
        <span
          key={index}
          aria-hidden='true'
          title={
            heartbeat?.status
              ? heartbeat.timestamp
                ? `${heartbeat.timestamp} · ${heartbeat.status}`
                : heartbeat.status
              : undefined
          }
          className={cn(
            'min-w-0 rounded-full',
            !compact && 'max-w-3 flex-1',
            heartbeat?.status
              ? heartbeatColors[heartbeat.status]
              : 'bg-(--monitoring-no-data)'
          )}
        />
      ))}
    </div>
  )
}

function MonitorList({
  probes,
  current,
  ready,
  select,
  toggle,
  busy,
  pendingEnabled,
}: {
  probes?: Probe[]
  current?: string
  ready: boolean
  select: (id: string) => void
  toggle: (ids: string[], enabled: boolean) => void
  busy: boolean
  pendingEnabled?: boolean
}) {
  const [search, setSearch] = useState('')
  const [status, setStatus] = useState('all')
  const [checked, setChecked] = useState<string[]>([])

  const query = search.trim().toLowerCase()
  const matches = probes?.filter(
    (probe) =>
      (status === 'all' || summaryStatus(probe) === status) &&
      `${probe.name} ${monitorTarget(probe.target)} ${monitorTypes[probe.kind]} ${probe.agent_name ?? ''}`
        .toLowerCase()
        .includes(query)
  )
  const selection = (matches ?? []).filter((probe) =>
    checked.includes(probe.id)
  )
  const pausable = selection
    .filter((probe) => probe.enabled)
    .map((probe) => probe.id)
  const resumable = selection
    .filter((probe) => !probe.enabled && probe.agent_id)
    .map((probe) => probe.id)
  return (
    <>
      <div
        role='group'
        aria-label='Monitor filters'
        className={cn(
          'min-w-0 flex-wrap items-center gap-2 @min-[46rem]/uptime:col-span-full',
          current ? 'hidden @min-[46rem]/uptime:flex' : 'flex'
        )}
      >
        <div className='relative w-full min-w-0 @min-[32rem]/uptime:w-64'>
          <Search
            aria-hidden='true'
            className='pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground'
          />
          <Input
            type='search'
            aria-label='Search monitors'
            placeholder='Search…'
            className='ps-9'
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </div>
        <div className='ms-auto flex min-w-0 flex-wrap items-center justify-end gap-2'>
          <Select value={status} onValueChange={setStatus}>
            <SelectTrigger
              aria-label='Filter monitors by status'
              className='max-w-full shrink-0'
            >
              <SelectValue>
                <span className='whitespace-nowrap capitalize'>
                  {status === 'all' ? 'Status' : statusLabel(status)}
                </span>
              </SelectValue>
            </SelectTrigger>
            <SelectContent>
              <SelectItem value='all'>All statuses</SelectItem>
              {monitorStatuses.map(({ value, label }) => (
                <SelectItem key={value} value={value}>
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {(selection.length > 0 || pendingEnabled !== undefined) && (
            <div className='flex min-w-0 flex-wrap justify-end gap-2'>
              <IconButton
                label='Pause selected'
                icon={Pause}
                variant='outline'
                loading={pendingEnabled === false}
                disabled={!ready || busy || !pausable.length}
                onClick={() => toggle(pausable, false)}
              />
              <IconButton
                label='Resume selected'
                icon={Play}
                variant='outline'
                loading={pendingEnabled === true}
                disabled={!ready || busy || !resumable.length}
                onClick={() => toggle(resumable, true)}
              />
            </div>
          )}
        </div>
      </div>
      <aside
        className={cn(
          'flex min-w-0 flex-col',
          current && 'hidden @min-[46rem]/uptime:flex'
        )}
      >
        <Card className='min-w-0 grow py-2'>
          <CardContent className='min-w-0 px-2'>
            {matches?.length ? (
              <nav
                aria-label='Uptime monitors'
                className='@container/monitor-list'
              >
                <ul className='grid min-w-0 gap-1 @min-[46rem]/uptime:max-h-[60dvh] @min-[46rem]/uptime:overflow-y-auto'>
                  {matches.map((probe) => (
                    <li
                      className='flex min-w-0 items-start gap-1 px-1'
                      key={probe.id}
                    >
                      <input
                        type='checkbox'
                        className='mt-3 size-4 shrink-0 accent-primary dark:scheme-dark'
                        aria-label={`Select ${probe.name}`}
                        checked={checked.includes(probe.id)}
                        onChange={(event) => {
                          const next = event.target.checked
                          setChecked((previous) =>
                            next
                              ? [...previous, probe.id]
                              : previous.filter((id) => id !== probe.id)
                          )
                        }}
                      />
                      <Button
                        asChild
                        variant={current === probe.id ? 'secondary' : 'ghost'}
                        className='grid h-auto min-h-10 min-w-0 flex-1 grid-cols-1 items-center gap-2 p-2 text-start whitespace-normal @min-[18rem]/monitor-list:grid-cols-[minmax(0,1fr)_45%]'
                      >
                        <a
                          href={monitoringPath(
                            `/uptime?probe=${encodeURIComponent(probe.id)}`
                          )}
                          aria-current={
                            current === probe.id ? 'page' : undefined
                          }
                          onClick={(event) => {
                            if (
                              event.button !== 0 ||
                              event.ctrlKey ||
                              event.metaKey ||
                              event.altKey ||
                              event.shiftKey
                            )
                              return
                            event.preventDefault()
                            select(probe.id)
                          }}
                        >
                          <span className='flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1'>
                            <Badge
                              variant='outline'
                              className='w-16 max-w-full tabular-nums'
                            >
                              <span className='sr-only'>24-hour uptime </span>
                              {percentage(probe.availability)}
                            </Badge>
                            <span className='min-w-0 flex-1 basis-14 wrap-anywhere'>
                              {probe.name}
                            </span>
                          </span>
                          <span className='sr-only'>
                            {statusLabel(monitorStatus(probe))}
                          </span>
                          <HeartbeatBars
                            compact
                            heartbeats={(probe.heartbeats ?? [])
                              .slice(0, compactHeartbeatSlots)
                              .reverse()
                              .map((status) => ({ status }))}
                          />
                        </a>
                      </Button>
                    </li>
                  ))}
                </ul>
              </nav>
            ) : !matches && ready ? (
              <Skeleton className='h-16' aria-label='Loading monitors' />
            ) : (
              <p className='px-1 py-2 text-sm text-muted-foreground'>
                {!matches
                  ? 'Waiting for the live connection.'
                  : probes?.length
                    ? 'No monitors match these filters.'
                    : 'No uptime monitors configured.'}
              </p>
            )}
          </CardContent>
        </Card>
      </aside>
    </>
  )
}

export function UptimePage({
  snapshot,
  selection,
  live,
  navigate,
}: {
  snapshot?: Snapshot
  selection: Selection
  live?: LiveClient
  navigate: (page: Page, selection?: Selection) => void
}) {
  const [editing, setEditing] = useState<
    'new' | { probe: Probe; cloning?: boolean }
  >()
  const [confirmation, setConfirmation] = useState<
    { action: 'remove'; probe: string } | { action: 'clear'; probe?: string }
  >()
  const [pendingToggle, setPendingToggle] = useState<{
    probe?: string
    enabled: boolean
  }>()
  const command = useCommand(live)
  const item = snapshot?.probes?.find((probe) => probe.id === selection.probe)
  const heading = useRef<HTMLHeadingElement>(null)
  const confirmationTrigger = useRef<HTMLButtonElement>(null)
  const addMonitorButton = useRef<HTMLButtonElement>(null)
  const current = item?.id
  const detailToggle =
    pendingToggle?.probe === current ? pendingToggle : undefined
  const enableItem = detailToggle?.enabled ?? !item?.enabled
  useEffect(() => {
    if (current) heading.current?.focus({ preventScroll: true })
  }, [current])
  const results = (snapshot?.history ?? []).flatMap((sample) =>
    'observed_at' in sample ? [sample] : []
  )
  const loadingDetails = snapshot?.history === undefined
  const select = (probe: string) => navigate('uptime', { probe })
  const close = () => navigate('uptime')
  async function toggleMonitors(target: string | string[], enabled: boolean) {
    const bulk = typeof target !== 'string'
    setPendingToggle({ probe: bulk ? undefined : target, enabled })
    try {
      await command.run(
        bulk
          ? { op: 'set_probes_enabled', probes: target, enabled }
          : { op: 'set_probe_enabled', probe: target, enabled },
        `${bulk ? 'Monitors' : 'Monitor'} ${enabled ? 'resumed' : 'paused'}.`
      )
    } finally {
      setPendingToggle(undefined)
    }
  }

  const response = item && !['push', 'manual', 'group'].includes(item.kind)
  const target = item?.target ? monitorTarget(item.target) : ''
  const latest = results[0]
  const earliest = results.at(-1)
  const stats = snapshot?.uptime_summary
  const events = (
    <MonitorEvents
      events={snapshot?.uptime_events}
      select={select}
      clear={(event) => {
        confirmationTrigger.current = event.currentTarget
        setConfirmation({ action: 'clear', probe: item?.id })
      }}
      canClear={!!live && !command.busy}
      selected={!!item}
    />
  )
  return (
    <>
      <Title
        title='Uptime'
        description='Monitor availability, response times, and status changes.'
        actions={
          <ActionButton
            ref={addMonitorButton}
            icon={Plus}
            className='ms-auto'
            disabled={!live || !snapshot?.probes}
            onClick={() => setEditing('new')}
          >
            Add monitor
          </ActionButton>
        }
      />
      <div className='@container/uptime min-w-0 space-y-4'>
        <MonitorStatusCards probes={snapshot?.probes} />
        <div
          className={cn(
            'grid min-w-0 items-start gap-4 @min-[46rem]/uptime:grid-cols-[minmax(14rem,33%)_minmax(0,1fr)]',
            !item &&
              snapshot?.uptime_events?.length === 0 &&
              '@min-[46rem]/uptime:items-stretch'
          )}
        >
          <MonitorList
            probes={snapshot?.probes}
            current={current}
            ready={!!live}
            select={select}
            busy={command.busy}
            pendingEnabled={
              pendingToggle?.probe ? undefined : pendingToggle?.enabled
            }
            toggle={(probes, enabled) => void toggleMonitors(probes, enabled)}
          />
          {item ? (
            <section
              aria-labelledby='uptime-monitor-name'
              className='grid min-w-0 gap-4'
            >
              <ActionButton
                icon={ArrowLeft}
                variant='outline'
                onClick={close}
                className='justify-self-start @min-[46rem]/uptime:hidden'
              >
                Back to monitors
              </ActionButton>
              <div className='grid min-w-0 gap-3'>
                <div className='flex min-w-0 flex-wrap items-center gap-2'>
                  <h2
                    id='uptime-monitor-name'
                    ref={heading}
                    tabIndex={-1}
                    className='min-w-0 flex-1 basis-20 text-2xl font-semibold wrap-anywhere focus-visible:outline-ring'
                  >
                    {item.name}
                  </h2>
                  <div className='ms-auto flex min-w-0 flex-wrap justify-end gap-1'>
                    <IconButton
                      label={enableItem ? 'Resume' : 'Pause'}
                      icon={enableItem ? Play : Pause}
                      variant='outline'
                      loading={!!detailToggle}
                      disabled={
                        !live || command.busy || (enableItem && !item.agent_id)
                      }
                      onClick={() => void toggleMonitors(item.id, enableItem)}
                    />
                    <IconButton
                      label='Edit'
                      icon={Pencil}
                      variant='outline'
                      disabled={!live || loadingDetails}
                      onClick={() => setEditing({ probe: item })}
                    />
                    <IconButton
                      label='Clone'
                      icon={Copy}
                      variant='outline'
                      disabled={!live || loadingDetails}
                      onClick={() => setEditing({ probe: item, cloning: true })}
                    />
                    <IconButton
                      label='Delete'
                      icon={Trash2}
                      variant='outline'
                      className='text-destructive hover:text-destructive'
                      disabled={!live}
                      onClick={(event) => {
                        confirmationTrigger.current = event.currentTarget
                        setConfirmation({ action: 'remove', probe: item.id })
                      }}
                    />
                  </div>
                </div>
                <div className='min-w-0'>
                  {target &&
                    (/^https?:\/\//.test(target) ? (
                      <a
                        className='text-sm wrap-anywhere underline underline-offset-4'
                        href={target}
                        target='_blank'
                        rel='noreferrer'
                      >
                        {target}
                      </a>
                    ) : (
                      <p className='text-sm wrap-anywhere'>{target}</p>
                    ))}
                  <p className='mt-1 text-sm wrap-anywhere text-muted-foreground'>
                    {[monitorTypes[item.kind], item.agent_name]
                      .filter(Boolean)
                      .join(' · ')}
                  </p>
                </div>
              </div>
              <Card className='min-w-0 gap-3 py-4'>
                <CardHeader className='px-4'>
                  <div className='flex min-w-0 flex-wrap items-center justify-between gap-2'>
                    <CardTitle>Heartbeats</CardTitle>
                    <Status>{statusLabel(monitorStatus(item))}</Status>
                  </div>
                </CardHeader>
                <CardContent className='grid min-w-0 gap-3 px-4'>
                  {results.length ? (
                    <div className='grid min-w-0 gap-2'>
                      <HeartbeatBars
                        heartbeats={
                          snapshot?.heartbeat_slots
                            ? snapshot.heartbeat_slots
                                .slice()
                                .reverse()
                                .map((slot) => ({
                                  status: slot.status,
                                  timestamp: slot.status
                                    ? formatTime(
                                        slot.observed_at,
                                        snapshot.time_zone
                                      )
                                    : null,
                                }))
                            : results
                                .slice()
                                .reverse()
                                .map((result) => ({
                                  status: checkStatus(result),
                                  timestamp: result.timestamp,
                                }))
                        }
                      />
                      <div className='flex min-w-0 flex-wrap justify-between gap-2 text-xs text-muted-foreground tabular-nums'>
                        <span>
                          {results.length > 1
                            ? elapsed(
                                earliest?.observed_at,
                                item.interval_seconds
                              )
                            : ''}
                        </span>
                        <span>
                          {elapsed(latest?.observed_at, item.interval_seconds)}
                        </span>
                      </div>
                    </div>
                  ) : loadingDetails && live ? (
                    <Skeleton className='h-6' aria-label='Loading heartbeats' />
                  ) : (
                    <p className='text-sm text-muted-foreground'>
                      No checks recorded yet.
                    </p>
                  )}
                  <dl className='flex min-w-0 flex-wrap gap-x-5 gap-y-2 text-sm'>
                    <div className='flex flex-wrap gap-x-1.5'>
                      <dt className='text-muted-foreground'>
                        Heartbeat interval
                      </dt>
                      <dd className='tabular-nums'>
                        {item.interval_seconds} seconds
                      </dd>
                    </div>
                    <div className='flex flex-wrap gap-x-1.5'>
                      <dt className='text-muted-foreground'>Last check</dt>
                      <dd>
                        <CheckTime
                          dateTime={item.last_checked_at ?? latest?.observed_at}
                          timestamp={
                            item.last_checked_timestamp ?? latest?.timestamp
                          }
                        />
                      </dd>
                    </div>
                    {item.certificate_days != null && (
                      <div className='flex flex-wrap gap-x-1.5'>
                        <dt className='text-muted-foreground'>
                          TLS certificate expires
                        </dt>
                        <dd>In {item.certificate_days} days</dd>
                      </div>
                    )}
                  </dl>
                </CardContent>
              </Card>
              <MonitorMetrics
                items={[
                  {
                    label: 'Response',
                    window: 'Current',
                    value: response ? responseTime(item.latency_ms) : '—',
                  },
                  {
                    label: 'Average response',
                    window: '24 hours',
                    value: response ? responseTime(stats?.average_ms) : '—',
                  },
                  {
                    label: 'Uptime',
                    window: '24 hours',
                    value: percentage(item.availability),
                  },
                  {
                    label: 'Uptime',
                    window: '30 days',
                    value: percentage(stats?.month),
                  },
                  {
                    label: 'Uptime',
                    window: '1 year',
                    value: percentage(stats?.year),
                  },
                ]}
              />
              {item.kind === 'push' &&
                !loadingDetails &&
                (snapshot?.push_url ? (
                  <CopyBlock title='Push URL' text={snapshot.push_url} />
                ) : (
                  <p className='text-sm text-muted-foreground'>
                    Connect the agent with an active push listener to get the
                    push URL.
                  </p>
                ))}
              {response && (
                <MonitorResponseChart
                  key={item.id}
                  probe={item.id}
                  live={live}
                  results={results}
                  timeZone={snapshot?.time_zone}
                />
              )}
              {events}
            </section>
          ) : (
            events
          )}
        </div>
      </div>
      {editing && (
        <MonitorEditor
          key={
            editing === 'new'
              ? 'new'
              : `${editing.probe.id}:${!!editing.cloning}`
          }
          probe={editing === 'new' ? undefined : editing.probe}
          cloning={editing !== 'new' && editing.cloning}
          onlineAgents={snapshot?.server_options ?? []}
          monitors={snapshot?.probes ?? []}
          live={live}
          close={() => setEditing(undefined)}
        />
      )}
      {confirmation && (
        <ConfirmDialog
          open
          onOpenChange={(open) => !open && setConfirmation(undefined)}
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            const trigger = confirmationTrigger.current
            if (trigger?.isConnected && !trigger.disabled) trigger.focus()
            else (heading.current ?? addMonitorButton.current)?.focus()
          }}
          title={
            confirmation.action === 'remove'
              ? 'Delete uptime monitor?'
              : 'Clear uptime events?'
          }
          description={
            confirmation.action === 'remove'
              ? 'Deletes this monitor and its recorded measurements.'
              : confirmation.probe
                ? 'Deletes recorded status changes for this monitor.'
                : 'Deletes the recorded status changes for every monitor.'
          }
          confirmText={
            confirmation.action === 'remove' ? 'Delete monitor' : 'Clear events'
          }
          destructive
          busy={command.busy}
          onConfirm={async () => {
            const removing = confirmation.action === 'remove'
            if (
              await command.run(
                removing
                  ? { op: 'remove_probe', probe: confirmation.probe }
                  : { op: 'clear_uptime_events', probe: confirmation.probe },
                removing ? 'Monitor removed.' : 'Events cleared.'
              )
            ) {
              setConfirmation(undefined)
              if (removing && item?.id === confirmation.probe) close()
            }
          }}
        />
      )}
    </>
  )
}

function responseTime(value?: number | null) {
  return value == null ? '—' : `${Math.round(value * 100) / 100} ms`
}

function elapsed(at: string | undefined, interval: number) {
  if (!at) return ''
  const seconds = Math.max(0, Math.floor((Date.now() - Date.parse(at)) / 1000))
  if (seconds <= interval) return 'Now'
  return `${hostUptime(seconds)} ago`
}

function CheckTime({
  dateTime,
  timestamp,
}: {
  dateTime?: string | null
  timestamp?: string | null
}) {
  return timestamp ? (
    <time className='tabular-nums' dateTime={dateTime ?? undefined}>
      {timestamp}
    </time>
  ) : (
    '—'
  )
}
