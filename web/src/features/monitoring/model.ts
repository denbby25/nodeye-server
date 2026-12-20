import { monitoringPath } from '@/config/monitoring'
import type { ChartFrame } from './server-history'
import type { MonitorSettings, MonitorType } from './uptime-model'

export type Page =
  | 'overview'
  | 'servers'
  | 'docker'
  | 'uptime'
  | 'alerts'
  | 'audit-logs'
  | 'account'
  | 'settings'
export type Selection = {
  agent?: string
  container?: string
  probe?: string
  section?: string
  view?: 'grid'
  range?: string
  tab?: string
}

export function containerLogsPath(container: string, agent?: string) {
  const path = monitoringPath(
    `/containers/${encodeURIComponent(container)}/logs`
  )
  return agent ? `${path}?agent=${encodeURIComponent(agent)}` : path
}

export type Memory = { used: number; capacity: number }
export type GpuReading = {
  id: string
  name: string
  supported: ('utilization' | 'memory' | 'temperature' | 'power')[]
  utilization_percent?: number | null
  memory?: Memory | null
  temperature_celsius?: number | null
  power_watts?: number | null
}
type NetworkRates = {
  receive_rate: number | null
  transmit_rate: number | null
}
export type Network = NetworkRates & {
  name: string
  received?: number | null
  transmitted?: number | null
}
export type Filesystem = {
  path?: string | null
  disks?: number
  capacity: number
  used: number
  available: number
}
export type Metrics = {
  cpu: number | null
  memory: Memory | null
  network: Network[] | null
  filesystems?: Filesystem[]
  addresses?: { interface: string; address: string }[]
  uptime_seconds?: number | null
  load?: {
    one_minute: number
    five_minutes: number
    fifteen_minutes: number
  } | null
  swap?: Memory | null
  gpus?: GpuReading[]
  block_io?: { read: number; write: number } | null
  observed_at?: string
}
export type Server = {
  id: string
  name: string
  enabled: boolean
  online: boolean
  last_seen_at: string | null
  agent_version?: string | null
  host: { name: string; os: string; engine: string; cpus: number | null } | null
  cpu: number | null
  memory: Memory | null
  containers: number
  network_rates?: NetworkRates | null
  load?: Metrics['load']
  uptime_seconds?: number | null
  ip_address?: string | null
  storage?: Filesystem | null
}
export type Container = {
  id: string
  agent: string
  name: string
  image: string
  nodeye_agent?: boolean
  image_update?: boolean
  state: string
  health: string
  started_at: string | null
  exit_code: number | null
  server_name: string
  fresh: boolean
  addresses?: { ip: string }[]
  ports?: { ip: string; port: number; protocol?: string }[]
}
export type ProbeSummary = {
  id: string
  name: string
  target: string
  status: string
  enabled: boolean
  latency_ms: number | null
}
export type Probe = ProbeSummary & {
  heartbeats?: (HeartbeatStatus | null)[]
  maintenance?: boolean
  kind: MonitorType
  settings: MonitorSettings | null
  agent_name?: string | null
  last_checked_at?: string | null
  last_checked_timestamp?: string | null
  message?: string | null
  certificate_days?: number | null
  agent_id?: string | null
  interval_seconds: number
  availability: number | null
}
export type HeartbeatStatus = 'up' | 'down' | 'pending'
export type HeartbeatSlot = {
  status: HeartbeatStatus | null
  observed_at?: string | null
}
export type UptimeEvent = {
  probe: string
  name: string
  observed_at: string
  timestamp: string
  status: 'up' | 'down'
  message: string
}
export type UptimeSummary = {
  average_ms: number | null
  month: number | null
  year: number | null
}
export type AlertSource = 'SERVER' | 'UPTIME'
export type AlertEntry = {
  id: number
  created_at: string
  timestamp: string
  message: string
  source: AlertSource
  details?: { kind?: string; title?: string } | null
}
export type AlertThreshold = {
  enabled: boolean
  threshold: number
}
export type AlertSettings = {
  enabled: boolean
  uptime?: boolean
  server_offline: boolean
  server_timeout_seconds?: number
  cpu: AlertThreshold
  memory: AlertThreshold
  storage: AlertThreshold
  swap: AlertThreshold
  container_unhealthy: boolean
  container_restart: boolean
  container_updates?: boolean
  container_prune_reminder?: boolean
}
export type History = {
  time: string
  cpu: number | null
  memory: Memory | null
  network?: Network[] | null
}
export type ProbeResult = {
  timestamp?: string | null
  message?: string | null
  pending?: boolean
  observed_at: string
  success: boolean
  latency_ms: number | null
}
export type AccountPreferences = {
  time_zone: string
  alert_retention_days: number
}
export type GeneralSettings = AccountPreferences & {
  audit_retention_days: number
}

export type AutoUpdates = {
  enabled: boolean
  scheduled_at: string
  containers: string[] | null
}

export type DockerUsage = {
  unused: number
  reclaimable_bytes: number | null
  reclaimable_max_bytes?: number | null
}

export type Snapshot = {
  observed_at?: string
  time_zone?: string
  general?: GeneralSettings
  plan_name?: string
  preferences?: AccountPreferences
  auto_updates?: AutoUpdates
  docker_agent?: string | null
  favorite_docker_agent?: string | null
  docker_inventory_revision?: string | null
  docker_summary?: {
    images: DockerUsage | null
    volumes: DockerUsage | null
    running: number | null
    total: number | null
    unhealthy?: number | null
    updates: number | null
    updates_checked_at?: string | null
  } | null
  counts?: Record<
    'servers' | 'online' | 'containers' | 'uptime' | 'checks' | 'alerts',
    number
  > &
    Partial<Record<'checks_down' | 'checks_pending' | 'checks_paused', number>>
  servers?: Server[]
  next_cursor?: string | null
  server_options?: Pick<Server, 'id' | 'name'>[]
  alerts?: AlertEntry[]
  unread_alerts?: number
  latest_alert_id?: number | null
  containers?: Container[]
  limited?: boolean
  chart?: ChartFrame | null
  live_frames?: ChartFrame[]
  chart_history_concurrency?: number
  chart_history_end?: number
  controls?: boolean
  recreate?: boolean
  recreate_local?: boolean
  remove?: boolean
  prune?: boolean
  probes?: Probe[]
  heartbeat_slots?: HeartbeatSlot[]
  push_url?: string | null
  uptime_events?: UptimeEvent[]
  uptime_summary?: UptimeSummary | null
  detail?: { metrics: Metrics | null; observed_at: string | null }
  grpc_traffic?: { received_bytes: number; sent_bytes: number } | null
  history?: History[] | ProbeResult[]
  installation?: { id: string; name: string }
  origin?: string
  version?: string
}

export function clockFormat(
  timeZone = 'UTC',
  options?: Intl.DateTimeFormatOptions
) {
  try {
    return new Intl.DateTimeFormat(undefined, { ...options, timeZone })
  } catch {
    return new Intl.DateTimeFormat(undefined, { ...options, timeZone: 'UTC' })
  }
}

export const formatTime = (date?: string | null, timeZone?: string) =>
  date
    ? clockFormat(timeZone, { dateStyle: 'short', timeStyle: 'medium' }).format(
        new Date(date)
      )
    : '—'

export const percentage = (value?: number | null) =>
  value == null ? '—' : `${Math.round(value * 10) / 10}%`

const decimalUnits = ['B', 'KB', 'MB', 'GB', 'TB', 'PB', 'EB']
const binaryUnits = ['B', 'KiB', 'MiB', 'GiB', 'TiB']
const byteNumber = new Intl.NumberFormat(undefined, {
  maximumFractionDigits: 1,
})

export function bytes(
  value?: number | null,
  system: 'decimal' | 'binary' = 'decimal'
) {
  if (value == null) return '—'
  const scale = system === 'binary' ? 1024 : 1000
  const units = system === 'binary' ? binaryUnits : decimalUnits
  const unit = Math.min(
    units.length - 1,
    Math.floor(Math.log(Math.max(1, value)) / Math.log(scale))
  )
  return `${byteNumber.format(value / scale ** unit)} ${units[unit]}`
}

export const decimalByteRate = (value?: number | null) =>
  value == null ? '—' : `${bytes(value)}/s`

export function hostUptime(seconds?: number | null) {
  if (seconds == null) return undefined
  if (seconds < 60) return `${seconds}s`
  const minutes = Math.floor(seconds / 60)
  const hours = Math.floor(minutes / 60)
  if (hours === 0) return `${minutes}m`
  if (hours < 24) return `${hours}h ${minutes % 60}m`
  return `${Math.floor(hours / 24)}d ${hours % 24}h`
}

const loadNumber = new Intl.NumberFormat(undefined, {
  maximumFractionDigits: 2,
})

export const formatLoadValue = (value: number) => loadNumber.format(value)

export function formatLoad(load: Metrics['load']) {
  if (!load) return undefined
  return [load.one_minute, load.five_minutes, load.fifteen_minutes]
    .map(formatLoadValue)
    .join(' / ')
}

export const serverStatus = (server: Server) =>
  !server.enabled
    ? 'Paused'
    : server.online
      ? 'Online'
      : server.last_seen_at
        ? 'Offline'
        : 'Pending'

export function containerStatus(item: Container) {
  if (!item.fresh) return 'Unknown'
  if (
    item.state === 'running' &&
    ['healthy', 'unhealthy', 'starting'].includes(item.health)
  )
    return item.health
  return item.state
}

export function memoryPercentage(memory?: Memory | null) {
  return memory?.capacity ? (memory.used * 100) / memory.capacity : null
}

export function validRetentionDays(days: string) {
  return /^\d+$/.test(days) && Number(days) >= 1 && Number(days) <= 36500
}
