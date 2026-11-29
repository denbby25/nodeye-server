export const monitorTypes = {
  http: 'HTTP / HTTPS',
  keyword: 'HTTP keyword',
  json_query: 'HTTP JSON query',
  tcp: 'TCP port',
  ping: 'Ping',
  dns: 'DNS',
  docker: 'Docker container',
  websocket: 'WebSocket',
  push: 'Push',
  manual: 'Manual',
  steam: 'Steam game server',
  ntp: 'NTP',
  smtp: 'SMTP',
  mqtt: 'MQTT',
  rabbitmq: 'RabbitMQ',
  redis: 'Redis',
  postgres: 'PostgreSQL',
  mysql: 'MySQL / MariaDB',
  mongodb: 'MongoDB',
  sqlserver: 'Microsoft SQL Server',
  snmp: 'SNMP',
  radius: 'RADIUS',
  sip: 'SIP OPTIONS',
  sftp: 'SFTP',
  kafka: 'Kafka producer',
  system_service: 'System service',
  pm2: 'PM2 process',
  tailscale: 'Tailscale ping',
  gamedig: 'GameDig',
  grpc_keyword: 'gRPC keyword',
  oracle: 'Oracle Database',
  browser: 'HTTP browser',
  group: 'Monitor group',
} as const

export type MonitorType = keyof typeof monitorTypes

export type MonitorSettings = {
  kind: MonitorType
  timeout: number
  retries: number
  retry_interval: number
  upside_down: boolean
  method: string
  headers: Record<string, string>
  body: string
  statuses: string
  redirects: number
  ignore_tls: boolean
  certificate_alert_days: number
  keyword: string
  invert_keyword: boolean
  json_path: string
  json_operator: string
  expected: string
  dns_record: string
  dns_resolver: string
  query: string
  topic: string
  manual_up: boolean
  username: string
  password: string
  secret: string
  oid: string
  snmp_version: string
  snmp_auth: string
  snmp_privacy: string
  privacy_password: string
  partition: number
  game: string
  grpc_method: string
  members: string[]
}

export function monitorTarget(target: string) {
  if (!target.includes('://')) return target
  try {
    const url = new URL(target)
    return `${url.protocol}//${url.host}${url.pathname === '/' ? '' : url.pathname}`
  } catch {
    return target
  }
}

export const portTypes = {
  tcp: 80,
  steam: 27015,
  ntp: 123,
  smtp: 25,
  snmp: 161,
  radius: 1812,
  sip: 5060,
  kafka: 9092,
  gamedig: 27015,
} as const
export function endpoint(target: string | undefined) {
  try {
    return target ? new URL(target) : undefined
  } catch {
    return undefined
  }
}
