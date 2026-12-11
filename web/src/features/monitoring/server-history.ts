import { useEffect, useState } from 'react'
import { monitoring } from '@/config/monitoring'
import { ApiError, type LiveClient } from './api'
import type { Memory, Metrics } from './model'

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
  cpu: number | null
  memory: Memory | null
  load?: Metrics['load']
  bandwidth: { receive_rate: number | null; transmit_rate: number | null }
  disk_io?: { read_rate: number; write_rate: number } | null
  temperatures?: { id: string; name: string; celsius: number }[] | null
  containers: ContainerUsage[]
  docker_available: boolean
}

type ChartHistory = {
  start: number
  end: number
  step: number
  frames: ChartFrame[]
}

export function recordChart(previous: ChartFrame[], frame?: ChartFrame | null) {
  const time = frame && Date.parse(frame.time)
  if (time == null || !Number.isFinite(time)) return previous
  const last = previous.at(-1)
  if (!frame || (last && Date.parse(last.time) >= time)) return previous
  return [
    ...previous.filter((point) => Date.parse(point.time) >= time - 60_000),
    frame,
  ].slice(-61)
}

export function useChartHistory(
  live: LiveClient | undefined,
  agent: string | undefined,
  range: ChartRange,
  frames: ChartFrame[]
) {
  const key = `${agent}/${range}`
  const [result, setResult] = useState<{
    key: string
    history?: ChartHistory
    error?: string
  }>()
  useEffect(() => {
    if (!live || !agent) return
    let active = true
    let timer: ReturnType<typeof setTimeout>
    let retryDelay = 1_500
    async function request(client: LiveClient, id: string) {
      let refresh = range === 'live' ? 0 : 60_000
      try {
        const history = await client.request<ChartHistory>(
          { op: 'chart_history', agent: id, range },
          undefined,
          20_000
        )
        retryDelay = 1_500
        if (active) setResult({ key, history })
      } catch (error) {
        const code = error instanceof ApiError ? error.code : undefined
        const busy = code === 'history_busy' || code === 'rate_limited'
        if (
          busy ||
          !code ||
          ['history_unavailable', 'agent_offline', 'unavailable'].includes(code)
        ) {
          refresh = retryDelay
          retryDelay = Math.min(retryDelay * 2, 30_000)
        }
        if (!busy && active) {
          setResult((previous) => ({
            key,
            history: previous?.key === key ? previous.history : undefined,
            error:
              error instanceof Error
                ? error.message
                : 'History is unavailable.',
          }))
        }
      } finally {
        if (active && refresh)
          timer = setTimeout(() => void request(client, id), refresh)
      }
    }
    void request(live, agent)
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [live, agent, range, key])

  const current = result?.key === key ? result : undefined
  const history = current?.history
  if (range !== 'live') {
    return {
      frames: history?.frames ?? [],
      window: history
        ? ([history.start, history.end] as [number, number])
        : undefined,
      gap: (history?.step ?? 1) * 1_650,
      loading: !current && Boolean(live),
      error:
        current?.error ??
        (!live && !history ? 'Reconnect to load chart history.' : undefined),
    }
  }
  const stored = history?.frames ?? []
  const currentStart = Date.parse(frames[0]?.time ?? '')
  const end = Math.max(
    Date.parse(frames.at(-1)?.time ?? '') || 0,
    history?.end ?? 0
  )
  const merged = [
    ...stored.filter(
      (frame) =>
        !Number.isFinite(currentStart) || Date.parse(frame.time) < currentStart
    ),
    ...frames,
  ].filter((frame) => Date.parse(frame.time) >= end - 60_000)
  return {
    frames: merged,
    window: end ? ([end - 60_000, end] as [number, number]) : undefined,
    gap: 4_000,
    loading: !current && Boolean(live) && frames.length === 0,
    error: merged.length ? undefined : current?.error,
  }
}
