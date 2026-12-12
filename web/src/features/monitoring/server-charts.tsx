import { memo, useMemo, useState, type ReactNode } from 'react'
import {
  Activity,
  Cpu,
  HardDrive,
  MemoryStick,
  Network,
  Thermometer,
  Zap,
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
import { Skeleton } from '@/components/ui/skeleton'
import { SectionHeading } from './components'
import {
  bytes,
  clockFormat,
  decimalByteRate,
  formatLoadValue,
  percentage,
  type Container,
  type Filesystem,
  type GpuReading,
} from './model'
import {
  gpuMetrics,
  type ChartFrame,
  type ChartRange,
  type ChartReader,
  type ChartState,
  type ChartView,
} from './server-history'

type Point = { time: number; [key: string]: number | null }
type Series = { key: string; name: string; color: string; outline?: boolean }
type Format = (value: number) => string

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

const hostGrid = 'grid min-w-0 gap-4 @min-[41rem]/charts:grid-cols-2'
const dockerGrid = 'grid min-w-0 gap-4 @min-[31rem]/charts:grid-cols-2'

const gpuCharts = {
  utilization: {
    title: 'GPU utilization',
    icon: Activity,
    format: percentage,
    name: 'GPU',
    value: (gpu?: GpuReading) => gpu?.utilization_percent,
  },
  memory: {
    title: 'VRAM',
    icon: MemoryStick,
    format: bytes,
    name: 'Used',
    value: (gpu?: GpuReading) => gpu?.memory?.used,
  },
  temperature: {
    title: 'GPU temperature',
    icon: Thermometer,
    format: celsius,
    name: 'Temperature',
    value: (gpu?: GpuReading) => gpu?.temperature_celsius,
  },
  power: {
    title: 'GPU power',
    icon: Zap,
    format: (value: number) => `${temperatureNumber.format(value)} W`,
    name: 'Power',
    value: (gpu?: GpuReading) => gpu?.power_watts,
  },
}

function ServerCharts({
  timeZone,
  history,
  range,
  containers,
  storage,
  gpus,
  view,
}: {
  timeZone?: string
  history: ChartReader
  range: ChartRange
  containers: Container[]
  storage?: Filesystem | null
  gpus: GpuReading[]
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
  if (view === 'temperatures') {
    const metrics = history('temperature')
    const sensors = new Map<string, string>()
    const readings = metrics.frames.map((frame) => {
      const values = new Map<string, number>()
      for (const { id, name, celsius } of frame.temperatures ?? []) {
        sensors.set(id, name)
        values.set(id, celsius)
      }
      return { time: Date.parse(frame.time), values }
    })
    if (!sensors.size) {
      return (
        <Chart
          {...metrics}
          times={times}
          title='Temperature sensors'
          icon={Thermometer}
          data={[]}
          series={[]}
          format={celsius}
          temperature
        />
      )
    }
    return (
      <div className={hostGrid}>
        {[...sensors]
          .sort(
            ([leftId, left], [rightId, right]) =>
              left.localeCompare(right) || leftId.localeCompare(rightId)
          )
          .map(([id, name]) => (
            <Chart
              key={id}
              {...metrics}
              times={times}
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
    const metrics = [
      {
        key: 'docker_cpu',
        column: 2,
        title: 'Docker CPU usage',
        description: 'Per container · 100% equals total host CPU capacity',
        icon: Cpu,
        format: percentage,
        stacked: true,
      },
      {
        key: 'docker_memory',
        column: 3,
        title: 'Docker memory usage',
        description: 'Working set by container',
        icon: MemoryStick,
        format: bytes,
        stacked: true,
      },
      {
        key: 'docker_network',
        column: 4,
        title: 'Docker network I/O',
        description: 'Receive and transmit rates combined per container',
        icon: Network,
        format: decimalByteRate,
      },
      {
        key: 'docker_disk_io',
        column: 6,
        title: 'Docker disk I/O',
        description: 'Read and write rates combined per container',
        icon: HardDrive,
        format: decimalByteRate,
        lines: true,
      },
    ] as const
    return (
      <div className={dockerGrid}>
        {metrics.map(({ key, column, ...chart }) => {
          const state = history(key)
          return (
            <Chart
              key={key}
              {...state}
              {...chart}
              times={times}
              {...dockerSeries(state.frames, names, column)}
            />
          )
        })}
      </div>
    )
  }

  const cpu = history('cpu')
  const memory = history('memory')
  const load = history('load')
  const network = history('bandwidth')
  const disk = history('disk_io')
  const temperature = history('temperature')
  const memoryCapacity = [...memory.frames]
    .reverse()
    .find((frame) => frame.memory != null)?.memory?.capacity

  return (
    <div className='grid min-w-0 gap-4'>
      <div className={hostGrid}>
        <Chart
          {...cpu}
          times={times}
          title='CPU usage'
          icon={Cpu}
          data={chartPoints(cpu.frames, (frame) => ({
            cpu: frame.cpu ?? null,
          }))}
          series={[{ key: 'cpu', name: 'Host CPU', color: blue }]}
          format={percentage}
          capacity={100}
        />
        <Chart
          {...memory}
          times={times}
          title='Memory usage'
          description={
            memoryCapacity ? `${bytes(memoryCapacity)} installed` : undefined
          }
          icon={MemoryStick}
          data={chartPoints(memory.frames, (frame) => ({
            memory: frame.memory?.used ?? null,
            swap: frame.swap?.used ?? null,
          }))}
          series={[
            { key: 'memory', name: 'RAM', color: teal },
            { key: 'swap', name: 'Swap', color: violet },
          ]}
          format={bytes}
          capacity={memoryCapacity}
          legend
        />
        <StorageChart storage={storage} />
        <Chart
          {...load}
          times={times}
          title='Load average'
          icon={Activity}
          data={chartPoints(load.frames, (frame) => ({
            one: frame.load?.one_minute ?? null,
            five: frame.load?.five_minutes ?? null,
            fifteen: frame.load?.fifteen_minutes ?? null,
          }))}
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
      <Chart
        {...network}
        times={times}
        title='Bandwidth'
        icon={Network}
        data={chartPoints(network.frames, (frame) => ({
          receive: frame.bandwidth?.receive_rate ?? null,
          transmit: frame.bandwidth?.transmit_rate ?? null,
        }))}
        series={[
          { key: 'receive', name: 'Receive', color: teal },
          { key: 'transmit', name: 'Transmit', color: violet },
        ]}
        format={decimalByteRate}
      />
      <div className={hostGrid}>
        <Chart
          {...disk}
          times={times}
          title='Root disk I/O'
          icon={HardDrive}
          data={chartPoints(disk.frames, (frame) => ({
            diskRead: frame.disk_io?.read_rate ?? null,
            diskWrite: frame.disk_io?.write_rate ?? null,
          }))}
          series={[
            { key: 'diskRead', name: 'Read', color: blue },
            { key: 'diskWrite', name: 'Write', color: violet },
          ]}
          format={decimalByteRate}
          lines
          legend
        />
        <Chart
          {...temperature}
          times={times}
          title='Hottest sensor'
          icon={Thermometer}
          data={chartPoints(temperature.frames, (frame) => ({
            hottest: frame.temperatures?.length
              ? Math.max(...frame.temperatures.map(({ celsius }) => celsius))
              : null,
          }))}
          series={[{ key: 'hottest', name: 'Hottest sensor', color: blue }]}
          format={celsius}
          temperature
          lines
        />
      </div>
      {gpus.map(({ id, name, supported }) => (
        <section key={id} aria-label={name} className='grid min-w-0 gap-3'>
          <SectionHeading icon={Cpu}>{name}</SectionHeading>
          <div className={hostGrid}>
            {gpuMetrics
              .filter((metric) => supported.includes(metric))
              .map((metric) => {
                const state = history(`gpu_${metric}:${id}`)
                const { value, name, ...chart } = gpuCharts[metric]
                const memory = metric === 'memory'
                return (
                  <Chart
                    key={metric}
                    {...state}
                    {...chart}
                    times={times}
                    data={chartPoints(state.frames, (frame) => {
                      const gpu = frame.gpus?.find((gpu) => gpu.id === id)
                      return {
                        value: value(gpu) ?? null,
                        capacity: memory
                          ? (gpu?.memory?.capacity ?? null)
                          : null,
                      }
                    })}
                    series={[
                      { key: 'value', name, color: blue },
                      ...(memory
                        ? [
                            {
                              key: 'capacity',
                              name: 'Capacity',
                              color: teal,
                              outline: true,
                            },
                          ]
                        : []),
                    ]}
                    legend={memory}
                    capacity={metric === 'utilization' ? 100 : undefined}
                    temperature={metric === 'temperature'}
                  />
                )
              })}
          </div>
        </section>
      ))}
    </div>
  )
}

export default memo(ServerCharts, (previous, next) => {
  if (
    previous.view !== next.view ||
    previous.timeZone !== next.timeZone ||
    previous.history !== next.history ||
    previous.range !== next.range
  )
    return false

  if (next.view === 'docker') {
    return (
      previous.containers.length === next.containers.length &&
      previous.containers.every(
        ({ id, name }, index) =>
          id === next.containers[index].id &&
          name === next.containers[index].name
      )
    )
  }
  if (next.view === 'temperatures') return true
  return (
    previous.storage?.capacity === next.storage?.capacity &&
    previous.storage?.used === next.storage?.used &&
    previous.storage?.available === next.storage?.available &&
    previous.gpus.length === next.gpus.length &&
    previous.gpus.every(({ id, name, supported }, index) => {
      const gpu = next.gpus[index]
      return (
        id === gpu.id &&
        name === gpu.name &&
        supported.length === gpu.supported.length &&
        supported.every((metric) => gpu.supported.includes(metric))
      )
    })
  )
})

function chartPoints(
  frames: ChartFrame[],
  values: (frame: ChartFrame) => Omit<Point, 'time'>
): Point[] {
  return frames.map((frame) => ({
    ...values(frame),
    time: Date.parse(frame.time),
  }))
}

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
    for (const row of frame.containers ?? []) {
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
  loading,
  error,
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
} & Pick<ChartState, 'loading' | 'error'>) {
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
        {legend && visible.length > 0 && (
          <ul
            className='mt-2 flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground'
            aria-label={`${title} series`}
          >
            {visible.map(({ key, name, color }) => (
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
      <CardContent className='mt-auto px-4'>
        {loading ? (
          <Skeleton
            role='status'
            className='h-48'
            aria-label={`Loading ${title}`}
          />
        ) : visible.length ? (
          <div className='@container h-48 min-w-0 [&_.recharts-surface]:max-w-full [&_.recharts-wrapper]:max-w-[100cqw]'>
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
                {visible.map(({ key, name, color, outline }) => {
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
                      fillOpacity={outline ? 0 : stacked ? 0.42 : 0.17}
                    />
                  )
                })}
              </Plot>
            </ResponsiveContainer>
          </div>
        ) : (
          <p className='grid h-48 place-items-center rounded-md border border-dashed bg-muted/30 px-3 text-center text-sm text-muted-foreground'>
            {error ??
              (temperature
                ? 'No temperature readings in this range.'
                : 'No measurements in this range.')}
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
