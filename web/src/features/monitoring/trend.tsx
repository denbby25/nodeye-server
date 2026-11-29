import { type ReactNode } from 'react'
import { type LucideIcon } from 'lucide-react'
import {
  Area,
  AreaChart,
  CartesianGrid,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from 'recharts'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { clockFormat } from './model'

export default function Trend({
  timeZone,
  title,
  data,
  unit,
  formatValue,
  overview,
  percentScale,
  timeWindow,
  metric,
  actions,
  tickTime,
}: {
  timeZone?: string
  title: string
  data: { time: string | number; value: number | null }[]
  unit: string
  formatValue?: (value: number) => string
  overview?: { icon: LucideIcon; current: string; description?: string }
  percentScale?: boolean
  timeWindow?: [number, number]
  metric?: 'cpu' | 'memory'
  actions?: ReactNode
  tickTime?: Intl.DateTimeFormatOptions
}) {
  const clock = clockFormat(
    timeZone,
    tickTime ?? {
      hour: 'numeric',
      minute: '2-digit',
      second: '2-digit',
    }
  )
  const points = data.map(({ time, value }) => ({
    time: typeof time === 'number' ? time : Date.parse(time),
    value,
  }))
  const count = points.filter(({ value }) => value != null).length
  const Icon = overview?.icon

  return (
    <Card className='monitoring-trend min-w-0 gap-3 py-4' data-metric={metric}>
      <CardHeader className='px-4'>
        <div className='flex flex-wrap items-start justify-between gap-2'>
          <div className='min-w-0 space-y-1'>
            <CardTitle className='flex items-center gap-2 text-sm leading-normal'>
              {Icon && <Icon aria-hidden='true' className='size-4 shrink-0' />}
              {title}
            </CardTitle>
            {overview?.description && (
              <p className='text-xs text-muted-foreground'>
                {overview.description}
              </p>
            )}
          </div>
          {actions}
          {overview && (
            <strong className='text-2xl leading-none font-semibold tracking-tight tabular-nums'>
              {overview.current}
            </strong>
          )}
        </div>
      </CardHeader>
      <CardContent className='px-4'>
        {count > 0 ? (
          <div className={overview ? 'h-36 min-w-0' : 'h-48 min-w-0'}>
            <ResponsiveContainer width='100%' height='100%' minWidth={0}>
              <AreaChart
                data={points}
                accessibilityLayer
                margin={{ top: 8, right: 10 }}
              >
                <CartesianGrid
                  vertical={false}
                  stroke='var(--border)'
                  strokeDasharray='3 3'
                />
                <XAxis
                  dataKey='time'
                  type='number'
                  domain={timeWindow ?? ['dataMin', 'dataMax']}
                  tickCount={4}
                  minTickGap={16}
                  tickFormatter={clock.format}
                  tick={{ fill: 'var(--muted-foreground)', fontSize: 11 }}
                  tickLine={false}
                  axisLine={false}
                />
                <YAxis
                  width={formatValue ? 82 : unit === '%' ? 36 : 48}
                  unit={formatValue ? undefined : unit}
                  tickFormatter={
                    formatValue
                      ? (value: number) =>
                          formatValue(value).replaceAll(' ', '\u00a0')
                      : undefined
                  }
                  domain={percentScale ? [0, 100] : undefined}
                  tickCount={5}
                  tick={{ fill: 'var(--muted-foreground)', fontSize: 11 }}
                  tickLine={false}
                  axisLine={false}
                />
                <Tooltip
                  contentStyle={{
                    backgroundColor: 'var(--popover)',
                    borderColor: 'var(--border)',
                    borderRadius: 'var(--radius)',
                    color: 'var(--popover-foreground)',
                  }}
                  labelFormatter={(value) => clock.format(Number(value))}
                  formatter={(value) => [
                    formatValue?.(Number(value)) ??
                      `${Number(value).toFixed(1)}${unit}`,
                    title,
                  ]}
                />
                <Area
                  isAnimationActive={false}
                  dataKey='value'
                  stroke='var(--metric-accent, var(--chart-1))'
                  strokeWidth={2}
                  fill='var(--metric-accent, var(--chart-1))'
                  fillOpacity={0.13}
                  dot={count === 1 ? { r: 3 } : false}
                />
              </AreaChart>
            </ResponsiveContainer>
          </div>
        ) : (
          <p
            className={
              overview
                ? 'grid min-h-36 place-items-center rounded-md border border-dashed bg-muted/30 p-3 text-center text-sm text-muted-foreground'
                : 'text-sm text-muted-foreground'
            }
          >
            Waiting for measurements.
          </p>
        )}
      </CardContent>
    </Card>
  )
}
