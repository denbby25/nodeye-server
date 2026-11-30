import {
  useEffect,
  useState,
  type MouseEventHandler,
  type ReactNode,
} from 'react'
import { monitoringPath } from '@/config/monitoring'
import { Trash2 } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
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
import { IconButton } from '@/components/action-button'
import type { LiveClient } from './api'
import { Status, Trend } from './components'
import type { ProbeResult, UptimeEvent } from './model'

export function MonitorMetrics({
  items,
}: {
  items: { label: string; window?: string; value: ReactNode }[]
}) {
  return (
    <Card className='min-w-0 gap-3 py-4'>
      <CardContent className='@container/uptime-metrics min-w-0 px-4'>
        <dl className='grid min-w-0 grid-cols-2 gap-x-3 gap-y-4 @min-[26rem]/uptime-metrics:grid-cols-3 @min-[38rem]/uptime-metrics:grid-cols-5'>
          {items.map(({ label, window, value }) => (
            <div key={label + (window ?? '')} className='min-w-0'>
              <dt className='text-sm font-medium wrap-anywhere'>{label}</dt>
              {window && (
                <dd className='text-xs text-muted-foreground'>{window}</dd>
              )}
              <dd className='mt-1 text-lg font-semibold wrap-anywhere tabular-nums'>
                {value}
              </dd>
            </div>
          ))}
        </dl>
      </CardContent>
    </Card>
  )
}

export function MonitorEvents({
  events,
  select,
  clear,
  canClear,
  selected,
}: {
  events?: UptimeEvent[]
  select: (id: string) => void
  clear: MouseEventHandler<HTMLButtonElement>
  canClear: boolean
  selected: boolean
}) {
  return (
    <Card className='min-w-0 gap-3 py-4'>
      <CardHeader className='px-4'>
        <div className='flex min-w-0 flex-wrap items-center justify-between gap-3'>
          <CardTitle>Events</CardTitle>
          <IconButton
            label={selected ? 'Clear monitor events' : 'Clear all events'}
            icon={Trash2}
            variant='outline'
            className='text-destructive hover:text-destructive'
            disabled={!canClear || !events?.length}
            onClick={clear}
          />
        </div>
      </CardHeader>
      <CardContent className='min-w-0 px-4'>
        {events ? (
          events.length ? (
            <div className='overflow-hidden rounded-md border'>
              <Table scrollLabel='Uptime events' className='table-fixed'>
                <TableHeader>
                  <TableRow>
                    <TableHead className='w-[23%] wrap-anywhere whitespace-normal'>
                      Name
                    </TableHead>
                    <TableHead className='w-[17%] wrap-anywhere whitespace-normal'>
                      Status
                    </TableHead>
                    <TableHead className='w-[29%] wrap-anywhere whitespace-normal'>
                      Timestamp
                    </TableHead>
                    <TableHead className='wrap-anywhere whitespace-normal'>
                      Message
                    </TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {events.map((event) => (
                    <TableRow key={`${event.probe}:${event.observed_at}`}>
                      <TableCell className='align-top wrap-anywhere whitespace-normal'>
                        <a
                          href={monitoringPath(
                            `/uptime?probe=${encodeURIComponent(event.probe)}`
                          )}
                          className='font-medium underline-offset-4 hover:underline focus-visible:outline-ring'
                          onClick={(click) => {
                            if (
                              click.button !== 0 ||
                              click.altKey ||
                              click.ctrlKey ||
                              click.metaKey ||
                              click.shiftKey
                            )
                              return
                            click.preventDefault()
                            select(event.probe)
                          }}
                        >
                          {event.name}
                        </a>
                      </TableCell>
                      <TableCell className='align-top whitespace-normal'>
                        <Status>{event.status}</Status>
                      </TableCell>
                      <TableCell className='align-top wrap-anywhere whitespace-normal'>
                        <time
                          dateTime={event.observed_at}
                          className='font-semibold text-foreground/75 tabular-nums dark:text-foreground/80'
                        >
                          {event.timestamp}
                        </time>
                      </TableCell>
                      <TableCell className='align-top wrap-anywhere whitespace-normal'>
                        {event.message || '—'}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </div>
          ) : (
            <p className='text-sm text-muted-foreground'>
              No events recorded yet.
            </p>
          )
        ) : (
          <Skeleton className='h-20' aria-label='Loading uptime events' />
        )}
      </CardContent>
    </Card>
  )
}

const ranges = [
  ['recent', 'Recent'],
  ['1h', '1 hour'],
  ['24h', '24 hours'],
  ['7d', '7 days'],
  ['30d', '30 days'],
  ['1y', '1 year'],
] as const

type ChartRange = (typeof ranges)[number][0]

type ChartData = {
  start: number
  end: number
  points: { time: number; value: number | null }[]
}

export function MonitorResponseChart({
  probe,
  live,
  results,
  timeZone,
}: {
  probe: string
  live?: LiveClient
  results: ProbeResult[]
  timeZone?: string
}) {
  const [range, setRange] = useState<ChartRange>('recent')
  const [history, setHistory] = useState<{
    range: ChartRange
    data: ChartData
  }>()
  useEffect(() => {
    if (!live || range === 'recent') return
    let active = true
    void live
      .request<ChartData>({ op: 'uptime_chart', probe, range })
      .then((data) => {
        if (active) setHistory({ range, data })
      })
      .catch((error) => {
        if (active) {
          notify.error(error)
          setRange('recent')
        }
      })
    return () => {
      active = false
    }
  }, [live, probe, range])
  const historic = history?.range === range ? history.data : undefined
  return (
    <Trend
      title='Response time'
      unit=' ms'
      timeZone={timeZone}
      data={
        range === 'recent'
          ? results
              .slice()
              .reverse()
              .map((sample) => ({
                time: sample.observed_at,
                value: sample.latency_ms,
              }))
          : (historic?.points ?? [])
      }
      timeWindow={historic ? [historic.start, historic.end] : undefined}
      tickTime={
        range === '7d' || range === '30d' || range === '1y'
          ? { month: 'short', day: 'numeric' }
          : { hourCycle: 'h23', hour: '2-digit', minute: '2-digit' }
      }
      actions={
        <Select
          value={range}
          onValueChange={(value) => setRange(value as ChartRange)}
          disabled={!live}
        >
          <SelectTrigger aria-label='Response time range' size='sm'>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {ranges.map(([key, label]) => (
              <SelectItem key={key} value={key}>
                {label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      }
    />
  )
}
