import { useId, type MouseEvent, type ReactNode } from 'react'
import { monitoringPath } from '@/config/monitoring'
import {
  Activity,
  ArrowRight,
  Bell,
  BellOff,
  Box,
  Cpu,
  MemoryStick,
  Server as ServerIcon,
  type LucideIcon,
} from 'lucide-react'
import { Card, CardContent, CardHeader } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/skeleton'
import { SectionHeading, Title } from './components'
import {
  bytes,
  memoryPercentage,
  percentage,
  serverStatus,
  type AlertEntry,
  type Page,
  type Selection,
  type Server,
  type Snapshot,
} from './model'

const formatCount = new Intl.NumberFormat()
const statusTones = ['success', 'danger', 'info', 'warning'] as const

type Breakdown = {
  label: string
  count: number | undefined
  tone: (typeof statusTones)[number]
}

export function Overview({
  snapshot,
  navigate,
}: {
  snapshot?: Snapshot
  navigate: (page: Page, selection?: Selection) => void
}) {
  const counts = snapshot?.counts

  function panelLink(page: Page, label: string) {
    function follow(event: MouseEvent<HTMLAnchorElement>) {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey)
        return
      const selectedText = getSelection()
      event.preventDefault()
      if (
        event.detail &&
        selectedText?.toString() &&
        event.currentTarget.contains(selectedText.anchorNode)
      )
        return
      navigate(page)
    }

    return (
      <a
        href={monitoringPath(`/${page}`)}
        onClick={follow}
        className='inline-flex min-h-8 max-w-full items-center gap-2 rounded-sm text-sm font-medium text-muted-foreground underline-offset-4 hover:text-foreground hover:underline'
      >
        <span className='wrap-anywhere'>{label}</span>
        <ArrowRight
          aria-hidden='true'
          className='size-4 shrink-0 rtl:rotate-180'
        />
      </a>
    )
  }

  return (
    <div className='monitoring-overview @container/overview grid min-w-0 gap-5 text-foreground'>
      <Title
        title='Overview'
        description='A snapshot of server health, uptime, and recent alerts.'
      />
      <div className='grid min-w-0 gap-4 @min-[48rem]/overview:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]'>
        <div className='grid min-w-0 content-start gap-4'>
          <Panel
            title='Server health'
            icon={ServerIcon}
            action={panelLink('servers', 'All servers')}
          >
            {snapshot?.servers ? (
              <ServerHealth servers={snapshot.servers} />
            ) : (
              <Skeleton className='h-48 w-full' />
            )}
          </Panel>
          <Panel
            title='Uptime checks'
            icon={Activity}
            action={panelLink('uptime', 'All checks')}
          >
            {counts ? (
              <UptimeHealth counts={counts} />
            ) : (
              <Skeleton className='h-24 w-full' />
            )}
          </Panel>
        </div>

        <Panel
          title='Recent alerts'
          icon={Bell}
          action={panelLink('alerts', 'All alerts')}
        >
          {snapshot ? (
            <>
              <dl className='grid grid-cols-2 gap-2 rounded-lg border bg-muted/30 p-3'>
                <AlertTotal label='Last 24 hours' count={counts?.alerts} />
                <AlertTotal label='Unread' count={snapshot.unread_alerts} />
              </dl>
              <RecentAlerts alerts={snapshot.alerts ?? []} />
            </>
          ) : (
            <Skeleton className='h-28 w-full' />
          )}
        </Panel>
      </div>
      <Panel title='Fleet resources' icon={Box}>
        {snapshot ? (
          <FleetResources
            servers={snapshot.servers}
            containers={counts?.containers}
          />
        ) : (
          <Skeleton className='h-12 w-full' />
        )}
      </Panel>
    </div>
  )
}

function Panel({
  title,
  icon,
  action,
  children,
}: {
  title: string
  icon: LucideIcon
  action?: ReactNode
  children: ReactNode
}) {
  const id = useId()
  return (
    <Card role='region' aria-labelledby={id} className='min-w-0 gap-0 py-0'>
      <CardHeader className='flex min-h-14 flex-wrap items-center justify-between gap-x-4 gap-y-1 border-b px-4 py-2 [.border-b]:pb-2'>
        <SectionHeading icon={icon} id={id}>
          {title}
        </SectionHeading>
        {action}
      </CardHeader>
      <CardContent className='@container/panel flex min-w-0 flex-1 flex-col px-4 py-4'>
        {children}
      </CardContent>
    </Card>
  )
}

function EmptyState({
  icon: Icon,
  children,
}: {
  icon: LucideIcon
  children: string
}) {
  return (
    <div className='flex flex-1 flex-col items-center justify-center gap-2 px-2 py-6 text-center'>
      <span className='overview-icon monitoring-tone'>
        <Icon aria-hidden='true' className='size-4' />
      </span>
      <p className='text-sm text-muted-foreground'>{children}</p>
    </div>
  )
}

function ServerHealth({ servers }: { servers: Server[] }) {
  const total = servers.length
  if (!total)
    return <EmptyState icon={ServerIcon}>No servers enrolled</EmptyState>

  const counts = { Online: 0, Offline: 0, Pending: 0, Paused: 0 }
  for (const server of servers) counts[serverStatus(server)] += 1
  const statuses = (['Online', 'Offline', 'Pending', 'Paused'] as const).map(
    (label, index) => ({
      label,
      tone: statusTones[index],
      count: counts[label],
    })
  )
  let offset = 0
  const segments = statuses.flatMap(({ count, tone }) => {
    if (!count) return []
    const start = offset
    offset += count
    return `var(--monitoring-${tone}-text) ${(start / total) * 100}% ${(offset / total) * 100}%`
  })

  return (
    <div className='grid flex-1 items-center gap-4 @min-[17rem]/panel:grid-cols-[minmax(0,7.5rem)_minmax(0,1fr)] @min-[24rem]/panel:grid-cols-[minmax(0,11rem)_minmax(0,1fr)] @min-[24rem]/panel:gap-6'>
      <div className='relative isolate grid aspect-square w-full max-w-44 place-items-center justify-self-center'>
        <div
          aria-hidden='true'
          className='absolute inset-0 -z-10 rounded-full'
          style={{
            backgroundImage: `conic-gradient(var(--muted) 0%, ${segments.join(', ')})`,
          }}
        />
        <div className='absolute inset-[9%] -z-10 rounded-full bg-card' />
        <div className='grid min-w-0 text-center'>
          <strong className='text-2xl font-semibold tracking-tight tabular-nums @min-[24rem]/panel:text-3xl'>
            {percentage((counts.Online / total) * 100)}
          </strong>
          <span className='text-sm text-muted-foreground'>Online</span>
        </div>
      </div>

      <dl className='grid min-w-0 text-sm'>
        {statuses.map(({ label, count, tone }) => (
          <div
            key={label}
            className='flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-b py-2'
          >
            <dt className='flex min-w-0 items-center gap-2'>
              <StatusDot tone={tone} />
              <span className='wrap-anywhere'>{label}</span>
            </dt>
            <dd className='font-semibold tabular-nums'>
              {formatCount.format(count)}
            </dd>
          </div>
        ))}
        <div className='flex flex-wrap items-center justify-between gap-x-3 gap-y-1 pt-2.5'>
          <dt className='wrap-anywhere text-muted-foreground'>
            Enrolled servers
          </dt>
          <dd className='font-semibold tabular-nums'>
            {formatCount.format(total)}
          </dd>
        </div>
      </dl>
    </div>
  )
}

function StatusDot({ tone }: { tone: Breakdown['tone'] }) {
  return (
    <span
      aria-hidden='true'
      className='monitoring-tone size-2 shrink-0 rounded-full bg-(--tone-text)'
      data-tone={tone}
    />
  )
}

function UptimeHealth({ counts }: { counts: NonNullable<Snapshot['counts']> }) {
  if (!counts.checks)
    return <EmptyState icon={Activity}>No checks configured</EmptyState>

  const statuses: Breakdown[] = [
    { label: 'Up', count: counts.uptime, tone: 'success' },
    { label: 'Down', count: counts.checks_down, tone: 'danger' },
    { label: 'Pending', count: counts.checks_pending, tone: 'info' },
    { label: 'Paused', count: counts.checks_paused, tone: 'warning' },
  ]
  return (
    <div className='grid gap-3'>
      <p className='text-sm text-muted-foreground'>
        <strong className='text-2xl font-semibold tracking-tight text-foreground tabular-nums'>
          {formatCount.format(counts.uptime)}
        </strong>{' '}
        of {formatCount.format(counts.checks)}{' '}
        {counts.checks === 1 ? 'check' : 'checks'} up
      </p>
      <div
        aria-hidden='true'
        className='flex h-2 w-full overflow-hidden rounded-full bg-muted'
      >
        {statuses.map(({ label, count, tone }) =>
          count ? (
            <span
              key={label}
              className='monitoring-tone h-full bg-(--tone-text)'
              data-tone={tone}
              style={{ width: `${(count / counts.checks) * 100}%` }}
            />
          ) : null
        )}
      </div>
      <dl className='grid grid-cols-2 gap-2 @min-[26rem]/panel:grid-cols-4'>
        {statuses.map(({ label, count, tone }) => (
          <div
            key={label}
            className='grid min-w-0 gap-1 rounded-lg border bg-muted/30 px-2.5 py-2'
          >
            <dt className='flex min-w-0 items-center gap-1.5 text-sm'>
              <StatusDot tone={tone} />
              <span className='wrap-anywhere'>{label}</span>
            </dt>
            <dd className='font-semibold wrap-anywhere tabular-nums'>
              {count == null ? '—' : formatCount.format(count)}
            </dd>
          </div>
        ))}
      </dl>
    </div>
  )
}

function AlertTotal({ label, count }: { label: string; count?: number }) {
  return (
    <div className='flex min-w-0 flex-col gap-0.5'>
      <dt className='text-xs wrap-anywhere text-muted-foreground'>{label}</dt>
      <dd className='text-xl font-semibold tracking-tight wrap-anywhere tabular-nums'>
        {count == null ? '—' : formatCount.format(count)}
      </dd>
    </div>
  )
}

function RecentAlerts({ alerts }: { alerts: AlertEntry[] }) {
  if (!alerts.length)
    return <EmptyState icon={BellOff}>No alerts yet</EmptyState>

  return (
    <ul className='mt-1 divide-y'>
      {alerts.map((alert) => (
        <li key={alert.id} className='min-w-0 space-y-1 py-2.5 last:pb-0'>
          <p className='text-sm font-medium wrap-anywhere'>{alert.message}</p>
          <p className='text-xs wrap-anywhere text-muted-foreground'>
            {alert.source === 'UPTIME' ? 'Uptime' : 'Server'} ·{' '}
            <time dateTime={alert.created_at}>{alert.timestamp}</time>
          </p>
        </li>
      ))}
    </ul>
  )
}

function FleetResources({
  servers,
  containers,
}: {
  servers?: Server[]
  containers?: number
}) {
  let cpuTotal = 0
  let cpuReporting = 0
  let memoryReporting = 0
  const memory = { used: 0, capacity: 0 }
  for (const server of servers ?? []) {
    if (serverStatus(server) !== 'Online') continue
    if (server.cpu != null) {
      cpuTotal += server.cpu
      cpuReporting += 1
    }
    if (server.memory?.capacity) {
      memory.used += server.memory.used
      memory.capacity += server.memory.capacity
      memoryReporting += 1
    }
  }

  const resources = [
    {
      label: 'Average CPU usage',
      icon: Cpu,
      value: percentage(cpuReporting ? cpuTotal / cpuReporting : null),
      reporting: cpuReporting,
    },
    {
      label: 'Memory used',
      icon: MemoryStick,
      value: percentage(memoryPercentage(memory)),
      detail: memoryReporting
        ? `${bytes(memory.used, 'binary')} of ${bytes(memory.capacity, 'binary')}`
        : undefined,
      reporting: memoryReporting,
    },
    {
      label: 'Last reported containers',
      icon: Box,
      value: containers == null ? '—' : formatCount.format(containers),
    },
  ]
  return (
    <dl className='grid divide-y @min-[45rem]/panel:grid-cols-3 @min-[45rem]/panel:divide-x @min-[45rem]/panel:divide-y-0'>
      {resources.map(({ label, icon: Icon, value, detail, reporting }) => (
        <div
          key={label}
          className='flex min-w-0 flex-wrap items-start justify-between gap-x-4 gap-y-1 py-2.5 first:pt-0 last:pb-0 @min-[45rem]/panel:px-4 @min-[45rem]/panel:py-0 @min-[45rem]/panel:first:ps-0 @min-[45rem]/panel:last:pe-0'
        >
          <dt className='flex min-w-0 items-start gap-2 text-sm'>
            <Icon
              aria-hidden='true'
              className='mt-0.5 size-4 shrink-0 text-muted-foreground'
            />
            <span className='min-w-0 wrap-anywhere'>
              <span className='block font-medium'>{label}</span>
              {reporting ? (
                <span className='block text-xs text-muted-foreground'>
                  {formatCount.format(reporting)}{' '}
                  {reporting === 1 ? 'server' : 'servers'} reporting
                </span>
              ) : null}
            </span>
          </dt>
          <dd className='ms-auto min-w-0 text-end wrap-anywhere tabular-nums'>
            <span className='text-sm font-semibold'>{value}</span>
            {detail && (
              <span className='block text-xs text-muted-foreground'>
                {detail}
              </span>
            )}
          </dd>
        </div>
      ))}
    </dl>
  )
}
