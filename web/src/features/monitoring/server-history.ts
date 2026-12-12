import {
  useCallback,
  useEffect,
  useEffectEvent,
  useMemo,
  useRef,
  useState,
} from 'react'
import { monitoring } from '@/config/monitoring'
import { ApiError, type LiveClient } from './api'
import type { GpuReading, Memory, Metrics } from './model'

export const chartRanges = {
  live: 'Live',
  '1h': '1 hour',
  '12h': '12 hours',
  '24h': '24 hours',
  '7d': '7 days',
  '30d': '30 days',
} as const

export type ChartRange = keyof typeof chartRanges

export function chartRange(value?: string): ChartRange {
  return value && Object.hasOwn(chartRanges, value)
    ? (value as ChartRange)
    : monitoring.defaultChartRange
}

export type ContainerUsage = [
  id: string,
  name: string | null,
  cpu: number | null,
  memory: number | null,
  receive: number | null,
  transmit: number | null,
  diskRead?: number | null,
  diskWrite?: number | null,
]

export type ChartFrame = {
  time: string
  cpu?: number | null
  memory?: Memory | null
  swap?: Memory | null
  load?: Metrics['load']
  bandwidth?: { receive_rate: number | null; transmit_rate: number | null }
  disk_io?: { read_rate: number; write_rate: number } | null
  temperatures?: { id: string; name: string; celsius: number }[] | null
  gpus?: GpuReading[] | null
  containers?: ContainerUsage[]
  docker_available?: boolean
}

type ChartHistory = {
  start: number
  end: number
  step: number
  frames: ChartFrame[]
}

const liveWindow = 60_000

export function recordChart(previous: ChartFrame[], frame?: ChartFrame | null) {
  const time = frame && Date.parse(frame.time)
  if (time == null || !Number.isFinite(time)) return previous
  const last = previous.at(-1)
  if (!frame || (last && Date.parse(last.time) >= time)) return previous
  return [
    ...previous.filter((point) => Date.parse(point.time) >= time - liveWindow),
    frame,
  ].slice(-61)
}

export type ChartView = 'host' | 'docker' | 'temperatures'

const hostSeries = [
  'cpu',
  'memory',
  'load',
  'bandwidth',
  'disk_io',
  'temperature',
] as const
const dockerSeries = [
  'docker_cpu',
  'docker_memory',
  'docker_network',
  'docker_disk_io',
] as const
export const gpuMetrics = [
  'utilization',
  'memory',
  'temperature',
  'power',
] as const

type ChartSeries =
  | (typeof hostSeries)[number]
  | (typeof dockerSeries)[number]
  | `gpu_${(typeof gpuMetrics)[number]}:${string}`

function chartSeries(view: ChartView, gpus: GpuReading[]): ChartSeries[] {
  if (view === 'docker') return [...dockerSeries]
  if (view === 'temperatures') return ['temperature']
  return [
    ...hostSeries,
    ...gpus.flatMap(({ id, supported }) =>
      gpuMetrics
        .filter((metric) => supported.includes(metric))
        .map((metric) => `gpu_${metric}:${id}` as const)
    ),
  ]
}

export type ChartState = {
  frames: ChartFrame[]
  window?: [number, number]
  gap: number
  loading: boolean
  error?: string
}

type Result = { history?: ChartHistory; error?: string }
type ChartResult = Partial<Record<ChartSeries | 'combined', Result>>
export type ChartReader = (chart: ChartSeries) => ChartState

function chartCommand(chart: ChartSeries) {
  const separator = chart.indexOf(':')
  return separator < 0
    ? { series: chart }
    : { series: chart.slice(0, separator), gpu_id: chart.slice(separator + 1) }
}

const emptyFrames: ChartFrame[] = []
const refreshPeriod = 60_000

export function useChartHistory({
  live,
  agent,
  range,
  view,
  gpus,
  frames = emptyFrames,
  concurrency,
  windowEnd,
}: {
  live?: LiveClient
  agent: string
  range: ChartRange
  view: ChartView
  gpus: GpuReading[]
  frames?: ChartFrame[]
  concurrency?: number
  windowEnd?: number
}): ChartReader {
  const key = `${agent}/${view}/${range}`
  const seriesKey =
    range === 'live' || concurrency == null
      ? ''
      : JSON.stringify(chartSeries(view, gpus))
  const [result, setResult] = useState<{ key: string; charts: ChartResult }>()
  const previousBatch = useRef(Promise.resolve())
  const readWindowEnd = useEffectEvent(() => windowEnd)

  useEffect(() => {
    if (!live) return
    const client = live
    const charts: ChartSeries[] = seriesKey ? JSON.parse(seriesKey) : []
    const workers = Math.max(1, Math.min(concurrency ?? 1, 10))
    let combined = !charts.length
    let active = true
    let timer: ReturnType<typeof setTimeout>
    let retryDelay = 1_500
    let nextDispatch = 0
    let remaining = new Set(charts)

    function publish(chart: ChartSeries | 'combined', update: Result) {
      if (!active) return
      setResult((previous) => {
        const entries = previous?.key === key ? previous.charts : {}
        return {
          key,
          charts: {
            ...(chart === 'combined' && update.history ? {} : entries),
            [chart]: {
              history: update.history ?? entries[chart]?.history,
              error: update.error,
            },
          },
        }
      })
    }

    async function refresh() {
      let retry = false
      let stop = false
      let fallback = false
      const snapshotEnd = readWindowEnd()
      let end =
        snapshotEnd != null && Math.abs(Date.now() - snapshotEnd) < 240_000
          ? snapshotEnd
          : undefined

      function failed(chart: ChartSeries | 'combined', error: unknown) {
        const code = error instanceof ApiError ? error.code : undefined
        if (code === 'history_series_unavailable' && chart !== 'combined') {
          fallback = true
          stop = true
          return
        }
        const busy = code === 'history_busy' || code === 'rate_limited'
        const transient =
          !code ||
          ['history_unavailable', 'agent_offline', 'unavailable'].includes(code)
        const shared =
          busy ||
          code === 'agent_offline' ||
          code === 'agent_upgrade_required' ||
          code === 'unauthorized'
        retry ||= busy || transient
        stop ||= shared
        if (!busy) {
          publish(shared ? 'combined' : chart, {
            error:
              error instanceof Error
                ? error.message
                : 'History is unavailable.',
          })
        }
        if (chart !== 'combined' && !shared && !transient)
          remaining.delete(chart)
      }

      async function read(chart?: ChartSeries) {
        try {
          const history = await client.request<ChartHistory>(
            {
              op: 'chart_history',
              agent,
              range,
              ...(chart && { chart: chartCommand(chart), end }),
            },
            undefined,
            20_000
          )
          if (!active) return
          end ??= history.end
          publish(chart ?? 'combined', { history })
          if (chart) remaining.delete(chart)
        } catch (error) {
          if (active) failed(chart ?? 'combined', error)
        }
      }

      if (!combined) {
        const queue = [...remaining].values()
        async function work() {
          for (const chart of queue) {
            if (!active || stop) return
            if (workers > 1) {
              // Leave room for interactive commands under the socket's rate limit.
              const now = performance.now()
              const dispatch = Math.max(nextDispatch, now)
              nextDispatch = dispatch + 55
              if (dispatch > now) {
                await new Promise((resolve) =>
                  setTimeout(resolve, dispatch - now)
                )
                if (!active || stop) return
              }
            }
            await read(chart)
          }
        }
        await Promise.all(
          Array.from({ length: Math.min(remaining.size, workers) }, work)
        )
        if (fallback) {
          combined = true
          retry = false
        }
      }
      if (combined && active) await read()
      if (!active) return

      if (retry) {
        timer = setTimeout(start, retryDelay)
        retryDelay = Math.min(retryDelay * 2, 30_000)
      } else if (range !== 'live') {
        retryDelay = 1_500
        remaining = new Set(charts)
        timer = setTimeout(start, refreshPeriod)
      }
    }

    function start() {
      // Drain earlier range requests before taking their slots on the same connection.
      previousBatch.current = previousBatch.current.then(() => {
        if (active) return refresh()
      })
    }
    start()
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [live, key, agent, range, concurrency, seriesKey])

  const current = result?.key === key ? result.charts : undefined
  const combined = current?.combined
  const liveState = useMemo<ChartState | undefined>(() => {
    if (range !== 'live') return
    const history = combined?.history
    const first = Date.parse(frames[0]?.time ?? '')
    const end = Math.max(
      Date.parse(frames.at(-1)?.time ?? '') || 0,
      history?.end ?? 0
    )
    const merged = [
      ...(history?.frames ?? []).filter(
        (frame) => !Number.isFinite(first) || Date.parse(frame.time) < first
      ),
      ...frames,
    ].filter((frame) => Date.parse(frame.time) >= end - liveWindow)
    return {
      frames: merged,
      window: end ? [end - liveWindow, end] : undefined,
      gap: 4_000,
      loading: !combined && Boolean(live) && !merged.length,
      error: merged.length ? undefined : combined?.error,
    }
  }, [combined, frames, live, range])

  const connected = Boolean(live)
  return useCallback(
    (chart) => {
      if (liveState) return liveState
      const entry = current?.[chart]
      const history = entry?.history ?? combined?.history
      const error = entry?.error ?? (!history ? combined?.error : undefined)
      return {
        frames: history?.frames ?? emptyFrames,
        window: history ? [history.start, history.end] : undefined,
        gap: (history?.step ?? 1) * 1_650,
        loading: connected && !history && !error,
        error:
          error ??
          (!connected && !history
            ? 'Reconnect to load chart history.'
            : undefined),
      }
    },
    [liveState, current, combined, connected]
  )
}
