import { lazy, Suspense } from 'react'
import {
  Activity,
  Box,
  HardDrive,
  HeartPulse,
  History,
  Package,
  PackageCheck,
  Thermometer,
} from 'lucide-react'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Skeleton } from '@/components/ui/skeleton'
import type { LiveClient } from './api'
import { SectionHeading } from './components'
import {
  bytes,
  formatTime,
  type DockerUsage,
  type Selection,
  type Server,
  type Snapshot,
} from './model'
import type { ChartView } from './server-charts'
import { chartRange, chartRanges, useChartHistory } from './server-history'

const chartGrid = 'grid min-w-0 gap-4 @min-[45rem]/content:grid-cols-2'
const ServerCharts = lazy(() => import('./server-charts'))

export function ServerDashboard({
  item,
  snapshot,
  live,
  selection,
  onRangeChange,
  view = 'host',
}: {
  item: Server
  snapshot?: Snapshot
  live?: LiveClient
  selection: Selection
  onRangeChange: (range: string) => void
  view?: ChartView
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
      {view === 'docker' && (
        <DockerStats
          summary={snapshot?.docker_summary}
          timeZone={snapshot?.time_zone}
        />
      )}
      <section
        aria-labelledby='server-resources'
        className='grid min-w-0 gap-3'
      >
        <div className='flex min-w-0 flex-wrap items-center justify-between gap-2'>
          {view === 'temperatures' ? (
            <SectionHeading id='server-resources' icon={Thermometer}>
              Temperatures
            </SectionHeading>
          ) : (
            <SectionHeading id='server-resources' icon={Activity}>
              Resource usage
            </SectionHeading>
          )}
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
            <Select value={range} onValueChange={onRangeChange}>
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
              view={view}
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
      label: 'Unhealthy',
      value: summary?.unhealthy,
      icon: HeartPulse,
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
      className='grid min-w-0 gap-3 @min-[25rem]/content:grid-cols-2 @min-[55rem]/content:grid-cols-5'
    >
      {stats.map(({ label, value, hint, icon: Icon }) => (
        <Card key={label} className='min-w-0 gap-2 py-4'>
          <CardHeader className='px-3 @min-[25rem]/content:px-4'>
            <CardTitle className='flex min-w-0 items-start gap-2 text-sm font-medium'>
              <Icon
                aria-hidden='true'
                className='mt-0.5 size-4 shrink-0 text-muted-foreground'
              />
              <span className='min-w-0 wrap-anywhere'>{label}</span>
            </CardTitle>
          </CardHeader>
          <CardContent className='grid gap-1 px-3 @min-[25rem]/content:px-4'>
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
