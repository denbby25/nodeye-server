import {
  lazy,
  Suspense,
  useEffect,
  useRef,
  type MouseEvent,
  type ReactNode,
} from 'react'
import { monitoringPath } from '@/config/monitoring'
import {
  Activity,
  ArrowLeft,
  ArrowDown,
  ArrowUp,
  Bot,
  Box,
  BrushCleaning,
  Clock3,
  Cpu,
  Globe,
  History,
  HardDrive,
  Package,
  PackageCheck,
  Layers,
  MemoryStick,
  Server as ServerIcon,
  Terminal,
  type LucideIcon,
} from 'lucide-react'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Skeleton } from '@/components/ui/skeleton'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { IconButton } from '@/components/action-button'
import { ServerInstallation } from './agent-installation'
import { AgentVersion } from './agent-version'
import type { LiveClient } from './api'
import { SectionHeading, Status } from './components'
import { DockerInventory } from './docker-inventory'
import {
  bytes,
  formatTime,
  hostUptime,
  serverStatus,
  type DockerUsage,
  type Page,
  type Selection,
  type Server,
  type Snapshot,
} from './model'
import { ServerContainers } from './server-containers'
import { chartRange, chartRanges, useChartHistory } from './server-history'
import { ServerProcesses } from './server-processes'
import { ServerStorage } from './server-storage'
import { AutoUpdatesForm } from './update-settings'
import type { ContainerActions } from './use-container-actions'

const chartGrid = 'grid min-w-0 gap-4 @min-[45rem]/content:grid-cols-2'
const ServerCharts = lazy(() => import('./server-charts'))
const dockerResources = [
  ['containers', 'Containers'],
  ['images', 'Images'],
  ['volumes', 'Volumes'],
  ['networks', 'Networks'],
] as const
const serverTabs = [
  ['dashboard', 'Dashboard'],
  ['processes', 'Processes'],
  ['storage', 'Storage'],
  ['docker', 'Docker'],
  ['settings', 'Settings'],
] as const
const tabListClass = 'h-auto max-w-full flex-wrap justify-start'
const tabClass =
  'h-auto min-h-9 min-w-0 flex-[0_1_auto] px-1.5 text-xs wrap-anywhere whitespace-normal @min-[26rem]/content:px-2 @min-[26rem]/content:text-sm'
const panelClass =
  'min-w-0 rounded-sm focus-visible:ring-2 focus-visible:ring-ring'

export function ServerDetailPage({
  item,
  snapshot,
  selection,
  navigate,
  live,
  containerActions,
  actions,
  onPrune,
}: {
  item?: Server
  snapshot?: Snapshot
  selection: Selection
  navigate: (page: Page, selection?: Selection) => void
  live?: LiveClient
  containerActions: ContainerActions
  actions?: ReactNode
  onPrune: (trigger: HTMLButtonElement) => void
}) {
  const heading = useRef<HTMLHeadingElement>(null)
  useEffect(() => {
    heading.current?.focus({ preventScroll: true })
  }, [])

  function follow(event: MouseEvent<HTMLAnchorElement>, page: Page) {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    event.preventDefault()
    navigate(page)
  }

  const selectedResource = dockerResources.find(
    ([value]) => value === selection.tab
  )?.[0]
  const resource = selectedResource ?? 'containers'
  const tab = selectedResource
    ? 'docker'
    : selection.tab === 'installation'
      ? 'settings'
      : (serverTabs.find(([value]) => value === selection.tab)?.[0] ??
        'dashboard')
  const metrics = snapshot?.detail?.metrics
  const traffic = snapshot?.grpc_traffic
  const swap = metrics?.swap
  const address = metrics?.addresses?.[0]?.address ?? item?.ip_address
  const hostFacts: { label: string; value: ReactNode; icon: LucideIcon }[] = [
    { label: 'Hostname', value: item?.host?.name, icon: ServerIcon },
    { label: 'Operating system', value: item?.host?.os, icon: Terminal },
    { label: 'Logical CPUs', value: item?.host?.cpus, icon: Cpu },
    {
      label: 'Installed memory',
      value: metrics?.memory && bytes(metrics.memory.capacity),
      icon: MemoryStick,
    },
    { label: 'Docker version', value: item?.host?.engine, icon: Box },
    {
      label: 'Agent',
      value: (
        <AgentVersion
          version={item?.agent_version}
          serverVersion={snapshot?.version}
        />
      ),
      icon: Bot,
    },
    {
      label: 'Uptime',
      value: hostUptime(metrics?.uptime_seconds),
      icon: Clock3,
    },
    {
      label: 'IP address',
      value: address,
      icon: Globe,
    },
    {
      label: 'Swap used',
      value:
        swap &&
        (swap.capacity
          ? `${bytes(swap.used)} of ${bytes(swap.capacity)}`
          : 'No swap configured'),
      icon: Layers,
    },
  ]
  if (traffic) {
    hostFacts.push(
      {
        label: 'Traffic received',
        value: bytes(traffic.received_bytes),
        icon: ArrowDown,
      },
      { label: 'Traffic sent', value: bytes(traffic.sent_bytes), icon: ArrowUp }
    )
  }
  return (
    <div className='grid min-w-0 gap-6'>
      <header className='grid min-w-0 gap-3'>
        <Button asChild variant='ghost' size='sm' className='-ms-2 w-fit'>
          <a
            href={monitoringPath('/servers')}
            onClick={(event) => follow(event, 'servers')}
          >
            <ArrowLeft aria-hidden='true' />
            All servers
          </a>
        </Button>
        <div className='flex min-w-0 flex-wrap items-start justify-between gap-3'>
          <div className='grid min-w-0 flex-[1_1_16rem] gap-2'>
            <div className='flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2'>
              <h1
                ref={heading}
                tabIndex={-1}
                className='min-w-0 text-2xl font-bold tracking-tight wrap-anywhere outline-none'
              >
                {item?.name ?? 'Server details'}
              </h1>
              {item && <Status>{serverStatus(item)}</Status>}
            </div>
          </div>
          {item && (
            <div className='ms-auto flex max-w-full min-w-0 flex-wrap justify-end gap-2'>
              {actions}
            </div>
          )}
        </div>
      </header>

      {!item &&
        (snapshot ? (
          <Alert>
            <AlertDescription>
              This server is no longer available.
            </AlertDescription>
          </Alert>
        ) : (
          <Skeleton
            className='h-44 w-full'
            aria-label='Loading server details'
          />
        ))}
      {item && (
        <Tabs
          value={tab}
          onValueChange={(value) =>
            navigate('servers', {
              ...selection,
              tab:
                value === 'docker'
                  ? 'containers'
                  : value === 'dashboard'
                    ? undefined
                    : value,
            })
          }
          activationMode='manual'
          className='min-w-0 gap-4'
        >
          <TabsList aria-label='Server details' className={tabListClass}>
            {serverTabs.map(([value, label]) => (
              <TabsTrigger key={value} value={value} className={tabClass}>
                {label}
              </TabsTrigger>
            ))}
          </TabsList>
          <TabsContent value='dashboard' className={panelClass}>
            {tab === 'dashboard' && (
              <div className='grid min-w-0 gap-6'>
                <Card
                  className='overview-tile monitoring-tone gap-4 py-4'
                  data-tone='info'
                >
                  <CardHeader className='px-4'>
                    <CardTitle className='flex flex-wrap items-center gap-2'>
                      <ServerIcon
                        className='size-4 text-(--monitoring-info-text)'
                        aria-hidden='true'
                      />
                      <h2>Host information</h2>
                    </CardTitle>
                  </CardHeader>
                  <CardContent className='grid min-w-0 gap-4 px-4'>
                    <dl className='grid min-w-0 gap-x-4 gap-y-4 @min-[20rem]/content:grid-cols-2 @min-[55rem]/content:grid-cols-4'>
                      {hostFacts.map(({ label, value, icon: Icon }) => (
                        <div
                          key={label}
                          className='flex min-w-0 items-start gap-2.5'
                        >
                          <span
                            className='overview-icon monitoring-tone'
                            data-tone='info'
                          >
                            <Icon className='size-4' aria-hidden='true' />
                          </span>
                          <div className='grid min-w-0 gap-0.5'>
                            <dt className='text-xs text-muted-foreground'>
                              {label}
                            </dt>
                            <dd className='text-sm font-medium wrap-anywhere'>
                              {value ?? '—'}
                            </dd>
                          </div>
                        </div>
                      ))}
                    </dl>
                  </CardContent>
                </Card>
                <ServerDashboard
                  item={item}
                  snapshot={snapshot}
                  live={live}
                  selection={selection}
                  navigate={navigate}
                />
              </div>
            )}
          </TabsContent>
          <TabsContent value='processes' className={panelClass}>
            {tab === 'processes' && (
              <ServerProcesses
                agent={item.id}
                online={item.online}
                live={live}
              />
            )}
          </TabsContent>
          <TabsContent value='storage' className={panelClass}>
            <ServerStorage filesystems={metrics?.filesystems} />
          </TabsContent>
          <TabsContent value='docker' className={panelClass}>
            {tab === 'docker' && (
              <div className='grid min-w-0 gap-3'>
                <div className='flex min-w-0 flex-wrap items-center justify-between gap-2'>
                  <div className='flex min-w-0 items-center gap-2'>
                    <Select
                      value={resource}
                      onValueChange={(value) =>
                        navigate('servers', { ...selection, tab: value })
                      }
                    >
                      <SelectTrigger
                        aria-label='Docker resource'
                        className='w-44 min-w-0'
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {dockerResources.map(([value, label]) => (
                          <SelectItem key={value} value={value}>
                            {label}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                    <IconButton
                      icon={BrushCleaning}
                      label='Prune Docker'
                      aria-haspopup='dialog'
                      variant='outline'
                      className='shrink-0'
                      onClick={(event) => onPrune(event.currentTarget)}
                    />
                  </div>
                  {resource === 'containers' && (
                    <span className='text-sm text-muted-foreground'>
                      {item.containers.toLocaleString()} reported
                    </span>
                  )}
                </div>
                {resource === 'containers' ? (
                  <ServerContainers
                    snapshot={snapshot}
                    serverOnline={item.online}
                    controls={containerActions}
                    openLogs={(container) =>
                      navigate('servers', {
                        agent: container.agent,
                        container: container.id,
                      })
                    }
                  />
                ) : (
                  <DockerInventory
                    key={resource}
                    kind={resource}
                    agent={item.id}
                    live={live}
                    revision={snapshot?.docker_inventory_revision}
                    fresh={
                      Boolean(live) &&
                      item.online &&
                      snapshot?.chart?.docker_available === true
                    }
                  />
                )}
              </div>
            )}
          </TabsContent>
          <TabsContent value='settings' className={panelClass}>
            <div className='grid min-w-0 gap-4'>
              <Card>
                <CardHeader>
                  <CardTitle>
                    <h2>Container updates</h2>
                  </CardTitle>
                </CardHeader>
                <CardContent className='min-w-0'>
                  {snapshot?.auto_updates ? (
                    <AutoUpdatesForm
                      key={item.id + JSON.stringify(snapshot.auto_updates)}
                      agent={item.id}
                      settings={snapshot.auto_updates}
                      containers={snapshot.containers ?? []}
                      timeZone={snapshot.time_zone}
                      live={live}
                    />
                  ) : (
                    <Skeleton
                      className='h-24'
                      aria-label='Loading container update settings'
                    />
                  )}
                </CardContent>
              </Card>
              <Card>
                <CardContent className='min-w-0'>
                  <ServerInstallation
                    key={item.id}
                    agent={item.id}
                    origin={snapshot?.origin}
                    live={live}
                  />
                </CardContent>
              </Card>
            </div>
          </TabsContent>
        </Tabs>
      )}
    </div>
  )
}

function ServerDashboard({
  item,
  snapshot,
  live,
  selection,
  navigate,
}: {
  item: Server
  snapshot?: Snapshot
  live?: LiveClient
  selection: Selection
  navigate: (page: Page, selection?: Selection) => void
}) {
  const range = chartRange(selection.range)
  const { frames, window, gap, error, loading } = useChartHistory(
    live,
    item.id,
    range,
    snapshot?.live_frames ?? []
  )
  const filesystems = snapshot?.detail?.metrics?.filesystems
  const storage = filesystems?.length
    ? filesystems.reduce(
        (total, disk) => ({
          capacity: total.capacity + disk.capacity,
          used: total.used + disk.used,
          available: total.available + disk.available,
        }),
        { capacity: 0, used: 0, available: 0 }
      )
    : item.storage
  return (
    <div className='grid min-w-0 gap-6'>
      <DockerStats
        summary={snapshot?.docker_summary}
        timeZone={snapshot?.time_zone}
      />
      <section
        aria-labelledby='server-resources'
        className='grid min-w-0 gap-3'
      >
        <div className='flex min-w-0 flex-wrap items-center justify-between gap-2'>
          <SectionHeading id='server-resources' icon={Activity}>
            Resource usage
          </SectionHeading>
          <div className='flex min-w-0 flex-wrap items-center gap-3'>
            {range === 'live' && (
              <span className='flex items-center gap-2 text-xs text-muted-foreground'>
                <span
                  aria-hidden='true'
                  className={`size-2 rounded-full ${item.online && live ? 'bg-(--monitoring-success-text)' : 'bg-muted-foreground'}`}
                />
                {item.online && live
                  ? 'Updating live'
                  : 'Waiting for connection'}
              </span>
            )}
            <Select
              value={range}
              onValueChange={(value) =>
                navigate('servers', {
                  ...selection,
                  range: value === 'live' ? undefined : value,
                })
              }
            >
              <SelectTrigger
                aria-label='Chart range'
                className='w-36 max-w-full'
              >
                <History aria-hidden='true' />
                <SelectValue />
              </SelectTrigger>
              <SelectContent align='end'>
                {Object.entries(chartRanges).map(([value, label]) => (
                  <SelectItem key={value} value={value}>
                    {label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        </div>
        {error && (
          <Alert>
            <AlertDescription>{error}</AlertDescription>
          </Alert>
        )}
        {!item.online && snapshot?.detail?.observed_at && (
          <p className='text-sm text-muted-foreground'>
            Last measurement{' '}
            {formatTime(snapshot.detail.observed_at, snapshot.time_zone)}
          </p>
        )}
        {loading ? (
          <div className={chartGrid}>
            <Skeleton className='h-64' aria-label='Loading chart history' />
            <Skeleton className='hidden h-64 @min-[45rem]/content:block' />
          </div>
        ) : (
          <Suspense
            fallback={<Skeleton className='h-64' aria-label='Loading charts' />}
          >
            <ServerCharts
              timeZone={snapshot?.time_zone}
              frames={frames}
              window={window}
              gap={gap}
              range={range}
              containers={snapshot?.containers ?? []}
              storage={storage}
            />
          </Suspense>
        )}
      </section>
    </div>
  )
}

function DockerStats({
  summary,
  timeZone,
}: {
  summary?: Snapshot['docker_summary']
  timeZone?: string
}) {
  const reclaimable = (usage?: DockerUsage | null) => {
    if (usage?.reclaimable_bytes == null) return
    const minimum = bytes(usage.reclaimable_bytes)
    const maximum = bytes(
      usage.reclaimable_max_bytes ?? usage.reclaimable_bytes
    )
    const amount = minimum === maximum ? minimum : `${minimum}–${maximum}`
    return `${amount} reclaimable`
  }
  const checkedAt = summary?.updates_checked_at
  const hasContainerCounts = summary?.running != null && summary.total != null
  const stats = [
    {
      label: 'Unused images',
      value: summary?.images?.unused,
      hint: reclaimable(summary?.images),
      icon: Package,
    },
    {
      label: 'Unused volumes',
      value: summary?.volumes?.unused,
      hint: reclaimable(summary?.volumes),
      icon: HardDrive,
    },
    {
      label: 'Containers',
      value: hasContainerCounts
        ? `${summary.running} / ${summary.total}`
        : undefined,
      hint: hasContainerCounts ? 'Running / total' : undefined,
      icon: Box,
    },
    {
      label: 'Image updates',
      value: summary?.updates,
      hint: checkedAt ? (
        <>
          Last checked{' '}
          <time dateTime={checkedAt}>{formatTime(checkedAt, timeZone)}</time>
        </>
      ) : (
        summary && 'No checks yet'
      ),
      icon: PackageCheck,
    },
  ]
  return (
    <section
      aria-label='Docker statistics'
      className='grid min-w-0 gap-3 @min-[25rem]/content:grid-cols-2 @min-[55rem]/content:grid-cols-4'
    >
      {stats.map(({ label, value, hint, icon: Icon }) => (
        <Card key={label} className='min-w-0 gap-2 py-4'>
          <CardHeader className='px-4'>
            <CardTitle className='flex min-w-0 items-start gap-2 text-sm font-medium'>
              <Icon
                aria-hidden='true'
                className='mt-0.5 size-4 shrink-0 text-muted-foreground'
              />
              <span className='min-w-0 wrap-anywhere'>{label}</span>
            </CardTitle>
          </CardHeader>
          <CardContent className='grid gap-1 px-4'>
            <p className='text-2xl font-semibold tracking-tight tabular-nums'>
              {value ?? '—'}
            </p>
            {hint && (
              <p className='text-sm wrap-anywhere text-muted-foreground'>
                {hint}
              </p>
            )}
          </CardContent>
        </Card>
      ))}
    </section>
  )
}
