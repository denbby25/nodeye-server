import { memo, useMemo, useState, type ReactNode } from 'react'
import {
  Activity,
  Cpu,
  HardDrive,
  MemoryStick,
  Network,
  Thermometer,
  type LucideIcon,
} from 'lucide-react'
import {
  Area,
  AreaChart,
  CartesianGrid,
  Line,
  LineChart,
  Pie,
  PieChart,
  ResponsiveContainer,
  Tooltip,
  type TooltipContentProps,
  XAxis,
  YAxis,
} from 'recharts'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Popover, PopoverAnchor, PopoverContent } from '@/components/ui/popover'
import {
  bytes,
  clockFormat,
  decimalByteRate,
  formatLoadValue,
  percentage,
  type Container,
  type Filesystem,
} from './model'
import type { ChartFrame, ChartRange } from './server-history'

type Point = { time: number; [key: string]: number | null }
type Series = { key: string; name: string; color: string }
type Format = (value: number) => string
export type ChartView = 'host' | 'docker' | 'temperatures'

const temperatureNumber = new Intl.NumberFormat(undefined, {
  maximumFractionDigits: 1,
})
const celsius: Format = (value) => `${temperatureNumber.format(value)} °C`

const axisText = { fill: 'var(--muted-foreground)', fontSize: 11 }
const blue = 'var(--monitoring-cpu)'
const teal = 'var(--monitoring-memory)'
const violet = 'var(--monitoring-chart-violet)'
const amber = 'var(--monitoring-usage-amber)'
const palette = [
  blue,
  teal,
  violet,
  amber,
  'var(--monitoring-success-text)',
  'var(--monitoring-chart-rose)',
]

const grid = 'grid min-w-0 gap-4 @min-[45rem]/content:grid-cols-2'

export default memo(
  function ServerCharts({
    timeZone,
    frames,
    window,
    gap,
    range,
    containers,
    storage,
    view,
  }: {
    timeZone?: string
    frames: ChartFrame[]
    window?: [number, number]
    gap: number
    range: ChartRange
    containers: Container[]
    storage?: Filesystem | null
    view: ChartView
  }) {
    const times = useMemo(
      () => ({
        axis: clockFormat(
          timeZone,
          range === 'live'
            ? { hour: 'numeric', minute: '2-digit', second: '2-digit' }
            : range === '7d' || range === '30d'
              ? { month: 'short', day: 'numeric' }
              : { hour: 'numeric', minute: '2-digit' }
        ),
        full: clockFormat(timeZone, {
          dateStyle: 'medium',
          timeStyle: 'medium',
        }),
      }),
      [range, timeZone]
    )
    const base = { window, gap, times }
    if (view === 'temperatures') {
      const sensors = new Map<string, string>()
      const readings = frames.map((frame) => {
        const values = new Map<string, number>()
        for (const { id, name, celsius } of frame.temperatures ?? []) {
          sensors.set(id, name)
          values.set(id, celsius)
        }
        return { time: Date.parse(frame.time), values }
      })
      if (!sensors.size) {
        return (
          <Card className='py-4'>
            <CardContent className='px-4 text-sm text-muted-foreground'>
              No temperature readings in this range.
            </CardContent>
          </Card>
        )
      }
      return (
        <div className={grid}>
          {[...sensors]
            .sort(
              ([leftId, left], [rightId, right]) =>
                left.localeCompare(right) || leftId.localeCompare(rightId)
            )
            .map(([id, name]) => (
              <Chart
                key={id}
                {...base}
                title={name}
                data={readings.map(({ time, values }) => ({
                  time,
                  value: values.get(id) ?? null,
                }))}
                series={[{ key: 'value', name, color: blue }]}
                format={celsius}
                temperature
                lines
              />
            ))}
        </div>
      )
    }
    if (view === 'docker') {
      const names = new Map(
        containers.map((container) => [container.id, container.name])
      )
      const cpu = dockerSeries(frames, names, 2)
      const ram = dockerSeries(frames, names, 3)
      const network = dockerSeries(frames, names, 4)
      const disk = dockerSeries(frames, names, 6)
      return (
        <div className='grid min-w-0 gap-4'>
          <div className={grid}>
            <Chart
              {...base}
              {...cpu}
              stacked
              title='Docker CPU usage'
              description='Per container · 100% equals total host CPU capacity'
              icon={Cpu}
              format={percentage}
            />
            <Chart
              {...base}
              {...ram}
              stacked
              title='Docker memory usage'
              description='Working set by container'
              icon={MemoryStick}
              format={bytes}
            />
          </div>
          <Chart
            {...base}
            {...network}
            title='Docker network I/O'
            description='Receive and transmit rates combined per container'
            icon={Network}
            format={decimalByteRate}
          />
          <Chart
            {...base}
            {...disk}
            title='Docker disk I/O'
            description='Read and write rates combined per container'
            icon={HardDrive}
            format={decimalByteRate}
            lines
          />
        </div>
      )
    }

    const host = frames.map((frame) => {
      return {
        time: Date.parse(frame.time),
        cpu: frame.cpu,
        memory: frame.memory?.used ?? null,
        receive: frame.bandwidth.receive_rate,
        transmit: frame.bandwidth.transmit_rate,
        one: frame.load?.one_minute ?? null,
        five: frame.load?.five_minutes ?? null,
        fifteen: frame.load?.fifteen_minutes ?? null,
        diskRead: frame.disk_io?.read_rate ?? null,
        diskWrite: frame.disk_io?.write_rate ?? null,
        hottest: frame.temperatures?.length
          ? Math.max(...frame.temperatures.map(({ celsius }) => celsius))
          : null,
      }
    })
    const newestFirst = frames.slice().reverse()
    const memory = newestFirst.find((frame) => frame.memory != null)?.memory

    return (
      <div className='grid min-w-0 gap-4'>
        <div className={grid}>
          <Chart
            {...base}
            title='CPU usage'
            description='Host CPU utilization'
            icon={Cpu}
            data={host}
            series={[{ key: 'cpu', name: 'Host CPU', color: blue }]}
            format={percentage}
          />
          <Chart
            {...base}
            title='Memory usage'
            description={
              memory
                ? `${bytes(memory.capacity)} installed`
                : 'Host memory used'
            }
            icon={MemoryStick}
            data={host}
            series={[{ key: 'memory', name: 'Used memory', color: teal }]}
            format={bytes}
            capacity={memory?.capacity}
          />
        </div>
        <div className={grid}>
          <StorageChart storage={storage} />
          <Chart
            {...base}
            title='Load average'
            description='Host scheduler load over time'
            icon={Activity}
            data={host}
            lines
            legend
            series={[
              { key: 'one', name: '1 min', color: violet },
              { key: 'five', name: '5 min', color: blue },
              { key: 'fifteen', name: '15 min', color: amber },
            ]}
            format={formatLoadValue}
          />
        </div>
        <section aria-label='Network' className='min-w-0'>
          <Chart
            {...base}
            title='Bandwidth'
            description='Combined host interface traffic'
            icon={Network}
            data={host}
            series={[
              { key: 'receive', name: 'Receive', color: teal },
              { key: 'transmit', name: 'Transmit', color: violet },
            ]}
            format={decimalByteRate}
          />
        </section>
        <div className={grid}>
          <Chart
            {...base}
            title='Root disk I/O'
            icon={HardDrive}
            data={host}
            series={[
              { key: 'diskRead', name: 'Read', color: blue },
              { key: 'diskWrite', name: 'Write', color: violet },
            ]}
            format={decimalByteRate}
            lines
            legend
          />
          <Chart
            {...base}
            title='Hottest sensor'
            icon={Thermometer}
            data={host}
            series={[{ key: 'hottest', name: 'Hottest sensor', color: blue }]}
            format={celsius}
            temperature
            lines
          />
        </div>
      </div>
    )
  },
  (previous, next) =>
    previous.view === next.view &&
    previous.timeZone === next.timeZone &&
    previous.frames === next.frames &&
    previous.window?.[0] === next.window?.[0] &&
    previous.window?.[1] === next.window?.[1] &&
    previous.range === next.range &&
    previous.gap === next.gap &&
    previous.storage?.capacity === next.storage?.capacity &&
    previous.storage?.used === next.storage?.used &&
    previous.storage?.available === next.storage?.available &&
    previous.containers.length === next.containers.length &&
    previous.containers.every(
      (container, index) =>
        container.id === next.containers[index].id &&
        container.name === next.containers[index].name
    )
)

function StorageChart({ storage }: { storage?: Filesystem | null }) {
  const capacity = storage?.capacity ?? 0
  const used = Math.min(storage?.used ?? 0, capacity)
  const available = Math.min(storage?.available ?? 0, capacity - used)
  const reserved = capacity - used - available
  const slices = [
    { name: 'Used', value: used, fill: blue },
    { name: 'Available', value: available, fill: teal },
    ...(reserved ? [{ name: 'Reserved', value: reserved, fill: violet }] : []),
  ]

  return (
    <Card className='monitoring-trend min-w-0 gap-4 py-4'>
      <CardHeader className='px-4'>
        <div className='flex min-w-0 items-center gap-3'>
          <span className='overview-icon monitoring-tone' data-tone='info'>
            <HardDrive className='size-4' aria-hidden='true' />
          </span>
          <div className='min-w-0'>
            <CardTitle>
              <h3 className='text-sm leading-normal'>Storage</h3>
            </CardTitle>
            <p className='text-xs wrap-anywhere text-muted-foreground'>
              Latest usage across mounted filesystems
            </p>
          </div>
        </div>
      </CardHeader>
      <CardContent className='min-w-0 px-4'>
        {capacity > 0 ? (
          <div className='flex min-w-0 flex-wrap items-center justify-center gap-4'>
            <div aria-hidden='true' className='h-40 w-40 max-w-full'>
              <ResponsiveContainer width='100%' height='100%' minWidth={0}>
                <PieChart accessibilityLayer={false}>
                  <Pie
                    data={slices.filter(({ value }) => value > 0)}
                    dataKey='value'
                    nameKey='name'
                    outerRadius='88%'
                    stroke='var(--card)'
                    isAnimationActive={false}
                  />
                </PieChart>
              </ResponsiveContainer>
            </div>
            <div className='grid min-w-0 flex-[1_1_9rem] gap-2'>
              <p className='text-sm font-semibold tabular-nums'>
                {percentage((used / capacity) * 100)} used
              </p>
              <dl className='grid min-w-0 gap-1 text-xs tabular-nums'>
                {slices.map(({ name, value, fill }) => (
                  <div
                    key={name}
                    className='flex flex-wrap items-center justify-between gap-x-3'
                  >
                    <dt className='flex items-center gap-1.5 text-muted-foreground'>
                      <span
                        aria-hidden='true'
                        className='size-2 shrink-0 rounded-full'
                        style={{ backgroundColor: fill }}
                      />
                      {name}
                    </dt>
                    <dd className='wrap-anywhere'>{bytes(value)}</dd>
                  </div>
                ))}
                <div className='flex flex-wrap justify-between gap-x-3 border-t pt-1'>
                  <dt className='text-muted-foreground'>Total capacity</dt>
                  <dd className='wrap-anywhere'>{bytes(capacity)}</dd>
                </div>
              </dl>
            </div>
          </div>
        ) : (
          <p className='grid h-48 place-items-center rounded-md border border-dashed bg-muted/30 px-3 text-center text-sm text-muted-foreground'>
            No mounted storage reported for this server.
          </p>
        )}
      </CardContent>
    </Card>
  )
}

function dockerSeries(
  frames: ChartFrame[],
  names: Map<string, string>,
  metric: 2 | 3 | 4 | 6
) {
  const totals = new Map<string, { total: number; name: string }>()
  const data = frames.map((frame) => {
    const point: Point = { time: Date.parse(frame.time) }
    for (const row of frame.containers) {
      const [id, name] = row
      const first = row[metric]
      const second = row[metric === 6 ? 7 : 5]
      const value =
        metric === 2 || metric === 3
          ? first
          : first == null && second == null
            ? null
            : (first ?? 0) + (second ?? 0)
      if (value == null) continue
      point[id] = value
      const entry = totals.get(id) ?? {
        total: 0,
        name: names.get(id) || name || id.slice(0, 12),
      }
      entry.total += value
      totals.set(id, entry)
    }
    return point
  })
  const series = [...totals]
    .sort(
      ([leftId, left], [rightId, right]) =>
        right.total - left.total ||
        left.name.localeCompare(right.name) ||
        leftId.localeCompare(rightId)
    )
    .map(([key, value], index) => ({
      key,
      name: value.name,
      color: palette[index] ?? `oklch(0.63 0.15 ${(index * 137.508) % 360})`,
    }))
  return { data, series }
}

function Chart({
  title,
  description,
  icon: Icon,
  data,
  series,
  format,
  times,
  gap,
  window,
  capacity,
  stacked,
  lines,
  legend,
  temperature,
}: {
  title: string
  description?: string
  icon?: LucideIcon
  data: Point[]
  series: Series[]
  format: Format
  times: { axis: Intl.DateTimeFormat; full: Intl.DateTimeFormat }
  gap: number
  window?: [number, number]
  capacity?: number
  stacked?: boolean
  lines?: boolean
  legend?: boolean
  temperature?: boolean
}) {
  const points: Point[] = []
  const counts = new Map<string, number>()
  const temperatureKey = temperature ? series[0]?.key : undefined
  let latestTemperature: number | null = null
  for (const point of data) {
    if (!Number.isFinite(point.time)) continue
    const previous = points.at(-1)
    if (previous && point.time - previous.time > gap)
      points.push({ time: previous.time + gap / 2 })
    points.push(point)
    if (temperatureKey) {
      latestTemperature = point[temperatureKey] ?? latestTemperature
    }
    for (const key of Object.keys(point)) {
      if (point[key] != null) counts.set(key, (counts.get(key) ?? 0) + 1)
    }
  }
  const Plot = lines ? LineChart : AreaChart
  const visible = series.filter(({ key }) => counts.has(key))
  return (
    <Card className='monitoring-trend min-w-0 gap-4 py-4'>
      <CardHeader className='px-4'>
        <div className='flex min-w-0 items-start gap-3'>
          {Icon && (
            <span className='overview-icon monitoring-tone' data-tone='info'>
              <Icon className='size-4' aria-hidden='true' />
            </span>
          )}
          <div className='min-w-0 flex-1'>
            <CardTitle>
              <h3 className='text-sm leading-normal wrap-anywhere'>{title}</h3>
            </CardTitle>
            {description && (
              <p className='text-xs wrap-anywhere text-muted-foreground'>
                {description}
              </p>
            )}
            {latestTemperature != null && (
              <p className='text-sm font-semibold wrap-anywhere tabular-nums'>
                {format(latestTemperature)}
              </p>
            )}
          </div>
        </div>
        {legend && (
          <ul
            className='mt-2 flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground'
            aria-label={`${title} series`}
          >
            {series.map(({ key, name, color }) => (
              <li key={key} className='flex items-center gap-1.5'>
                <span
                  aria-hidden='true'
                  className='size-2 shrink-0 rounded-full'
                  style={{ backgroundColor: color }}
                />
                {name}
              </li>
            ))}
          </ul>
        )}
      </CardHeader>
      <CardContent className='px-4'>
        {visible.length ? (
          <div className='@container h-48 min-w-0 [&_.recharts-wrapper]:max-w-[100cqw]'>
            <ResponsiveContainer width='100%' height='100%' minWidth={0}>
              <Plot
                accessibilityLayer
                title={title}
                data={points}
                reverseStackOrder={stacked}
                margin={{ top: 6, right: 9 }}
              >
                <CartesianGrid
                  vertical={false}
                  stroke='var(--border)'
                  strokeDasharray='3 3'
                />
                <XAxis
                  dataKey='time'
                  type='number'
                  domain={window ?? ['dataMin', 'dataMax']}
                  allowDataOverflow
                  tickCount={5}
                  minTickGap={22}
                  padding={{ left: 4, right: 4 }}
                  tickFormatter={(value: number) => times.axis.format(value)}
                  tick={axisText}
                  axisLine={false}
                  tickLine={false}
                />
                <YAxis
                  width={68}
                  tickCount={4}
                  domain={
                    temperature
                      ? ['auto', 'auto']
                      : [
                          0,
                          capacity
                            ? (max: number) => Math.max(max, capacity)
                            : 'auto',
                        ]
                  }
                  tickFormatter={format}
                  tick={axisText}
                  axisLine={false}
                  tickLine={false}
                />
                <Tooltip
                  isAnimationActive={false}
                  wrapperStyle={{ transform: 'none' }}
                  content={
                    <ChartTooltip
                      title={title}
                      timeFormat={times.full}
                      series={visible}
                      format={format}
                    />
                  }
                />
                {visible.map(({ key, name, color }) => {
                  const seriesProps = {
                    dataKey: key,
                    name,
                    stroke: color,
                    strokeWidth: 1.5,
                    isAnimationActive: false,
                    dot: counts.get(key) === 1 ? { r: 3 } : false,
                  }
                  return lines ? (
                    <Line key={key} {...seriesProps} />
                  ) : (
                    <Area
                      key={key}
                      {...seriesProps}
                      type='monotone'
                      stackId={stacked ? 'usage' : undefined}
                      fill={color}
                      fillOpacity={stacked ? 0.42 : 0.17}
                    />
                  )
                })}
              </Plot>
            </ResponsiveContainer>
          </div>
        ) : (
          <p className='grid h-48 place-items-center rounded-md border border-dashed bg-muted/30 px-3 text-center text-sm text-muted-foreground'>
            {temperature
              ? 'No temperature readings in this range.'
              : 'No measurements in this range.'}
          </p>
        )}
      </CardContent>
    </Card>
  )
}

function ChartTooltip({
  active,
  label,
  payload,
  coordinate,
  title,
  timeFormat,
  series,
  format,
}: Partial<
  Pick<TooltipContentProps, 'active' | 'label' | 'payload' | 'coordinate'>
> & {
  title: string
  timeFormat: Intl.DateTimeFormat
  series: Series[]
  format: Format
}) {
  if (!active || label == null || !payload?.length || !coordinate) return null
  const values = new Map(payload.map((item) => [item.dataKey, item.value]))
  return (
    <MetricPopover title={title} label={label} coordinate={coordinate}>
      <div className='mb-2 text-muted-foreground'>
        {timeFormat.format(Number(label))}
      </div>
      <ul className='grid gap-1'>
        {series.map(({ key, name, color }) => {
          const value = values.get(key)
          if (typeof value !== 'number') return null
          return (
            <li key={key} className='flex items-start gap-2'>
              <span
                aria-hidden='true'
                className='mt-1 size-2 shrink-0 rounded-full'
                style={{ backgroundColor: color }}
              />
              <span className='min-w-0 flex-1 wrap-anywhere'>{name}</span>
              <span className='shrink-0 font-medium tabular-nums'>
                {format(value)}
              </span>
            </li>
          )
        })}
      </ul>
    </MetricPopover>
  )
}

function MetricPopover({
  title,
  label,
  coordinate,
  children,
}: {
  title: string
  label: string | number
  coordinate: NonNullable<TooltipContentProps['coordinate']>
  children: ReactNode
}) {
  const [dismissedAt, setDismissedAt] = useState<
    typeof coordinate & { label: typeof label }
  >()
  const open =
    dismissedAt?.label !== label ||
    dismissedAt.x !== coordinate.x ||
    dismissedAt.y !== coordinate.y
  return (
    <Popover
      open={open}
      onOpenChange={(next) =>
        setDismissedAt(next ? undefined : { ...coordinate, label })
      }
    >
      <PopoverAnchor
        className='absolute size-px'
        style={{ left: coordinate.x, top: coordinate.y }}
      />
      <PopoverContent
        aria-label={title}
        tabIndex={0}
        align='start'
        sideOffset={0}
        sticky='always'
        collisionPadding={8}
        updatePositionStrategy='always'
        className='max-h-(--radix-popover-content-available-height) w-max max-w-[min(22rem,calc(100vw-16px))] overflow-auto overscroll-contain rounded-lg p-2.5 text-xs data-[state=closed]:animate-none data-[state=open]:animate-none'
        onOpenAutoFocus={(event) => event.preventDefault()}
        onFocus={(event) => event.stopPropagation()}
        onMouseMove={(event) => event.stopPropagation()}
        onTouchMove={(event) => event.stopPropagation()}
      >
        <div role='status'>{children}</div>
      </PopoverContent>
    </Popover>
  )
}
