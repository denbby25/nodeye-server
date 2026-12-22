import { useId, useRef, useState, type FormEvent, type ReactNode } from 'react'
import { Save, X } from 'lucide-react'
import { cn } from '@/lib/utils'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Sheet,
  SheetContent,
  SheetFooter,
  SheetHeader,
  SheetTitle,
} from '@/components/ui/sheet'
import { ActionButton } from '@/components/action-button'
import type { LiveClient } from './api'
import {
  formSheetBody,
  formSheetContent,
  formSheetFooter,
  formSheetHeader,
} from './components'
import type { Probe, Server } from './model'
import {
  Choice,
  DnsFields,
  DockerField,
  Field,
  PortFields,
  SnmpFields,
  TextField,
  Toggle,
} from './uptime-fields'
import {
  endpoint,
  portTypes,
  monitorTypes,
  type MonitorSettings,
  type MonitorType,
} from './uptime-model'
import { useCommand } from './use-command'

const httpTypes: MonitorType[] = ['http', 'keyword', 'json_query', 'rabbitmq']
const connectionExamples: Partial<Record<MonitorType, string>> = {
  redis: 'redis://cache.example:6379/0',
  postgres: 'postgres://user:pass@db.example/app',
  mysql: 'mysql://user:pass@db.example/app',
  mongodb: 'mongodb://db.example:27017',
  sqlserver: 'mssql://user:pass@db.example/app',
  mqtt: 'mqtt://broker.example:1883',
  sftp: 'sftp://user@files.example:22/',
  grpc_keyword: 'grpcs://api.example:443',
  oracle: 'oracle://user:pass@db.example:1521/app',
}
const targetExamples: Partial<Record<MonitorType, string>> = {
  dns: 'example.com',
  ping: '192.0.2.10',
  tailscale: 'edge-server',
  system_service: 'nginx.service',
  pm2: 'web-worker',
  websocket: 'wss://example.com/ws',
}
const statusCodesExample = '200-299, 304'
const comparisons = [
  ['eq', 'Equals'],
  ['ne', 'Does not equal'],
  ['contains', 'Contains'],
  ['exists', 'Exists'],
  ['gt', 'Greater than'],
  ['ge', 'Greater than or equal'],
  ['lt', 'Less than'],
  ['le', 'Less than or equal'],
] as const

function portType(kind: MonitorType): kind is keyof typeof portTypes {
  return kind in portTypes
}

function MonitorFormCard({
  title,
  children,
}: {
  title: string
  children: ReactNode
}) {
  const titleId = useId()
  return (
    <Card role='group' aria-labelledby={titleId} className='min-w-0 gap-3 py-4'>
      <CardHeader className='px-[min(1rem,16px)]'>
        <CardTitle>
          <h3 id={titleId} className='wrap-anywhere'>
            {title}
          </h3>
        </CardTitle>
      </CardHeader>
      <CardContent className='grid min-w-0 gap-4 px-[min(1rem,16px)]'>
        {children}
      </CardContent>
    </Card>
  )
}

export function MonitorEditor({
  probe,
  cloning,
  onlineAgents,
  monitors,
  live,
  close,
}: {
  probe?: Probe
  cloning?: boolean
  onlineAgents: Pick<Server, 'id' | 'name'>[]
  monitors: Probe[]
  live?: LiveClient
  close: () => void
}) {
  const [kind, setKind] = useState<MonitorType>(probe?.kind ?? 'http')
  const sourceIsOnline = onlineAgents.some(({ id }) => id === probe?.agent_id)
  const [agent, setAgent] = useState(
    (!cloning || sourceIsOnline ? probe?.agent_id : undefined) ??
      (onlineAgents.length === 1 ? onlineAgents[0].id : '')
  )
  const [container, setContainer] = useState(
    probe?.kind === 'docker' && (!cloning || sourceIsOnline) ? probe.target : ''
  )
  const [error, setError] = useState<{
    field: 'agent' | 'target' | 'headers'
    message: string
  }>()
  const command = useCommand(live)
  const trigger = useRef(document.activeElement)
  const saved = kind === probe?.kind ? probe.settings : undefined
  const previousTarget = kind === probe?.kind ? probe.target : undefined
  const hasTarget = kind !== 'push' && kind !== 'manual' && kind !== 'group'
  const isHttp = httpTypes.includes(kind)
  const connectionExample = connectionExamples[kind]
  const agentOptions = onlineAgents.map(({ id, name }) => [id, name] as const)
  const currentAgent = cloning ? undefined : probe?.agent_id
  if (currentAgent && !onlineAgents.some(({ id }) => id === currentAgent)) {
    agentOptions.unshift([
      currentAgent,
      `${probe?.agent_name ?? 'Current server'} (offline)`,
    ])
  }
  const selectedAgent = agentOptions.some(([id]) => id === agent) ? agent : ''
  const dockerAgent = onlineAgents.some(({ id }) => id === selectedAgent)
    ? selectedAgent
    : ''

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const form = new FormData(event.currentTarget)
    const value = (name: string) => String(form.get(name) ?? '').trim()
    if (!selectedAgent) {
      setError({
        field: 'agent',
        message: 'Choose an online server to run this monitor.',
      })
      return
    }
    let target = value('target')
    if (portType(kind)) {
      const host = value('target').replace(/^\[|\]$/g, '')
      const scheme = kind === 'smtp' ? value('smtp_scheme') : kind
      const username = value('smtp_username')
      const auth = username
        ? `${encodeURIComponent(username)}:${encodeURIComponent(String(form.get('smtp_password') ?? ''))}@`
        : ''
      target = `${scheme}://${auth}${host.includes(':') ? `[${host}]` : host}:${value('port')}`
    }
    if (kind === 'docker') target = container
    const validTarget =
      !hasTarget ||
      (target &&
        (!portType(kind) ||
          (endpoint(target)?.port && !/[\s/?#@]/.test(value('target')))))
    if (!validTarget) {
      setError({
        field: 'target',
        message:
          kind === 'docker'
            ? 'Select a Docker container.'
            : 'Enter a valid target.',
      })
      return
    }
    let headers: Record<string, string> = {}
    if (value('headers')) {
      try {
        const parsed: unknown = JSON.parse(value('headers'))
        if (
          !parsed ||
          typeof parsed !== 'object' ||
          Array.isArray(parsed) ||
          Object.values(parsed).some((header) => typeof header !== 'string')
        )
          throw new Error()
        headers = parsed as Record<string, string>
      } catch {
        setError({
          field: 'headers',
          message: 'Enter a JSON object with string values.',
        })
        return
      }
    }
    setError(undefined)
    const settings: Partial<MonitorSettings> = {
      kind,
      timeout: Number(value('timeout') || (probe?.settings?.timeout ?? 5)),
      retries: value('retries') ? Number(value('retries')) : 0,
      retry_interval: Number(
        value('retry_interval') ||
          (probe?.settings?.retry_interval ?? (probe ? 10 : 30))
      ),
      upside_down: form.has('upside_down'),
      ...(isHttp
        ? {
            method: value('method'),
            statuses: value('statuses'),
            redirects: Number(value('redirects')),
            ignore_tls: form.has('ignore_tls'),
            certificate_alert_days: Number(value('certificate_alert_days')),
            headers,
            body: String(form.get('body') ?? ''),
          }
        : {}),
      ...(kind === 'browser' ? { statuses: value('statuses') } : {}),
      ...(kind === 'keyword'
        ? {
            keyword: value('keyword'),
            invert_keyword: form.has('invert_keyword'),
          }
        : {}),
      ...(kind === 'json_query'
        ? {
            json_path: value('json_path'),
            json_operator: value('json_operator'),
            expected: value('expected'),
          }
        : {}),
      ...(kind === 'dns'
        ? {
            dns_record: value('dns_record'),
            dns_resolver: value('dns_resolver'),
            expected: value('expected'),
          }
        : {}),
      ...(kind === 'mqtt'
        ? { topic: value('topic'), expected: value('expected') }
        : {}),
      ...(['postgres', 'mysql'].includes(kind)
        ? { query: value('query') }
        : {}),
      ...(kind === 'radius' || kind === 'snmp'
        ? {
            username: value('username'),
            password: String(form.get('password') ?? ''),
            secret: String(form.get('secret') ?? ''),
          }
        : {}),
      ...(kind === 'snmp'
        ? {
            oid: value('oid'),
            expected: value('expected'),
            snmp_version: value('snmp_version'),
            snmp_auth: value('snmp_auth') || 'none',
            snmp_privacy: value('snmp_privacy') || 'none',
            privacy_password: String(form.get('privacy_password') ?? ''),
          }
        : {}),
      ...(kind === 'kafka'
        ? {
            topic: value('topic'),
            partition: Number(value('partition')),
            body: String(form.get('body') ?? ''),
          }
        : {}),
      ...(kind === 'gamedig' ? { game: value('game') } : {}),
      ...(kind === 'group'
        ? { members: form.getAll('members').map(String) }
        : {}),
      ...(kind === 'grpc_keyword'
        ? {
            grpc_method: value('grpc_method'),
            keyword: value('keyword'),
            body: String(form.get('body') ?? ''),
          }
        : {}),
      ...(kind === 'manual'
        ? { manual_up: value('manual_status') === 'up' }
        : {}),
    }
    if (
      await command.run(
        {
          op: 'save_probe',
          probe: cloning ? undefined : probe?.id,
          server: { agent: selectedAgent },
          name: value('name'),
          target,
          interval_seconds: Number(value('interval')),
          enabled: form.has('enabled'),
          maintenance: form.has('maintenance'),
          settings,
        },
        'Monitor saved.'
      )
    )
      close()
  }

  return (
    <Sheet open onOpenChange={(open) => !open && !command.busy && close()}>
      <SheetContent
        aria-describedby={undefined}
        onCloseAutoFocus={(event) => {
          if (
            trigger.current instanceof HTMLElement &&
            trigger.current.isConnected
          ) {
            event.preventDefault()
            trigger.current.focus()
          }
        }}
        className={cn(formSheetContent, command.busy && '[&>button]:hidden')}
      >
        <SheetHeader
          className={cn(
            formSheetHeader,
            'px-[min(1rem,16px)] py-[min(0.75rem,12px)] pe-[min(3rem,64px)]'
          )}
        >
          <SheetTitle className='text-lg'>
            {cloning ? 'Clone monitor' : probe ? 'Edit monitor' : 'Add monitor'}
          </SheetTitle>
        </SheetHeader>
        <form
          onSubmit={save}
          className='grid min-h-0 min-w-0 grid-rows-[minmax(0,1fr)_auto]'
        >
          <div
            className={cn(
              'grid min-h-0 min-w-0 content-start gap-4 overflow-y-auto overscroll-contain',
              formSheetBody,
              'px-[min(1rem,16px)]'
            )}
          >
            <MonitorFormCard title='Monitor details'>
              <Field
                label='Name'
                name='name'
                defaultValue={
                  cloning && probe
                    ? `${Array.from(probe.name).slice(0, 73).join('')} (copy)`
                    : probe?.name
                }
                maxLength={80}
                required
              />
              <div className='grid min-w-0 gap-4 sm:grid-cols-2'>
                <Choice
                  label='Monitor type'
                  name='kind'
                  value={kind}
                  onValueChange={(value) => {
                    setKind(value as MonitorType)
                    setError(undefined)
                  }}
                  options={Object.entries(monitorTypes)}
                />
                <Choice
                  label='Monitor from server'
                  name='agent'
                  value={selectedAgent}
                  onValueChange={(value) => {
                    setAgent(value)
                    setContainer('')
                    setError(undefined)
                  }}
                  placeholder='Select server'
                  options={agentOptions}
                  disabled={agentOptions.length === 0}
                  error={
                    error?.field === 'agent'
                      ? error.message
                      : agentOptions.length === 0
                        ? 'Connect an agent from Servers to create a monitor.'
                        : undefined
                  }
                />
              </div>
            </MonitorFormCard>
            {(hasTarget || kind === 'manual') && (
              <MonitorFormCard key={`target:${kind}`} title='Check settings'>
                {kind === 'docker' ? (
                  <DockerField
                    key={dockerAgent}
                    agent={dockerAgent}
                    live={live}
                    value={selectedAgent ? container : ''}
                    onChange={setContainer}
                    validation={
                      error?.field === 'target' ? error.message : undefined
                    }
                  />
                ) : portType(kind) ? (
                  <PortFields
                    kind={kind}
                    target={previousTarget}
                    error={
                      error?.field === 'target' ? error.message : undefined
                    }
                  />
                ) : hasTarget ? (
                  <Field
                    label={
                      kind === 'dns'
                        ? 'DNS name'
                        : kind === 'ping' || kind === 'tailscale'
                          ? 'Hostname or IP address'
                          : kind === 'system_service'
                            ? 'Service unit'
                            : kind === 'pm2'
                              ? 'Process name'
                              : connectionExample
                                ? 'Connection URL'
                                : 'URL'
                    }
                    name='target'
                    defaultValue={previousTarget}
                    placeholder={
                      connectionExample ??
                      targetExamples[kind] ??
                      'https://example.com/health'
                    }
                    maxLength={768}
                    required
                    error={
                      error?.field === 'target' ? error.message : undefined
                    }
                  />
                ) : null}
                {kind === 'keyword' && (
                  <>
                    <Field
                      label='Keyword'
                      name='keyword'
                      defaultValue={saved?.keyword}
                      placeholder='Service available'
                      maxLength={512}
                      required
                    />
                    <Toggle
                      label='Fail if keyword is found'
                      name='invert_keyword'
                      defaultChecked={saved?.invert_keyword}
                    />
                  </>
                )}
                {kind === 'json_query' && (
                  <>
                    <Field
                      label='JSONPath expression'
                      name='json_path'
                      defaultValue={saved?.json_path ?? '$'}
                      placeholder='$.status'
                      maxLength={512}
                      required
                    />
                    <Choice
                      label='Comparison'
                      name='json_operator'
                      defaultValue={saved?.json_operator ?? 'eq'}
                      options={comparisons}
                    />
                    <Field
                      label='Expected value'
                      name='expected'
                      defaultValue={saved?.expected}
                      placeholder='healthy'
                      maxLength={512}
                    />
                  </>
                )}
                {kind === 'dns' && <DnsFields saved={saved} />}
                {kind === 'snmp' && <SnmpFields saved={saved} />}
                {kind === 'gamedig' && (
                  <Field
                    label='GameDig game ID'
                    name='game'
                    defaultValue={saved?.game}
                    placeholder='counterstrike'
                    maxLength={100}
                    required
                  />
                )}
                {kind === 'browser' && (
                  <Field
                    label='Accepted status codes'
                    name='statuses'
                    defaultValue={saved?.statuses ?? '200-299'}
                    placeholder={statusCodesExample}
                    maxLength={160}
                    required
                  />
                )}
                {kind === 'grpc_keyword' && (
                  <>
                    <Field
                      label='Service and method'
                      name='grpc_method'
                      defaultValue={saved?.grpc_method}
                      placeholder='grpc.health.v1.Health/Check'
                      maxLength={256}
                      required
                    />
                    <Field
                      label='Keyword'
                      name='keyword'
                      defaultValue={saved?.keyword}
                      placeholder='"SERVING"'
                      maxLength={512}
                      required
                    />
                    <TextField
                      label='Request body (JSON)'
                      name='body'
                      defaultValue={saved?.body}
                      placeholder='{"service": ""}'
                    />
                  </>
                )}
                {kind === 'radius' && (
                  <>
                    <Field
                      label='Username'
                      name='username'
                      defaultValue={saved?.username}
                      maxLength={253}
                      required
                      autoComplete='off'
                    />
                    <Field
                      label='Password'
                      name='password'
                      type='password'
                      defaultValue={saved?.password}
                      maxLength={128}
                      required
                      autoComplete='new-password'
                    />
                    <Field
                      label='Shared secret'
                      name='secret'
                      type='password'
                      defaultValue={saved?.secret}
                      required
                      autoComplete='new-password'
                    />
                  </>
                )}
                {kind === 'kafka' && (
                  <>
                    <div className='grid min-w-0 gap-4 sm:grid-cols-[2fr_1fr]'>
                      <Field
                        label='Topic'
                        name='topic'
                        defaultValue={saved?.topic}
                        placeholder='health-checks'
                        maxLength={249}
                        required
                      />
                      <Field
                        label='Partition'
                        name='partition'
                        type='number'
                        defaultValue={saved?.partition ?? 0}
                        min={0}
                        max={2147483647}
                        required
                      />
                    </div>
                    <TextField
                      label='Message'
                      name='body'
                      defaultValue={saved?.body ?? 'nodeye health check'}
                    />
                  </>
                )}
                {kind === 'manual' && (
                  <Choice
                    label='Status'
                    name='manual_status'
                    defaultValue={saved?.manual_up === false ? 'down' : 'up'}
                    options={[
                      ['up', 'Up'],
                      ['down', 'Down'],
                    ]}
                  />
                )}
                {kind === 'mqtt' && (
                  <>
                    <Field
                      label='Topic'
                      name='topic'
                      defaultValue={saved?.topic}
                      placeholder='devices/router/status'
                      maxLength={512}
                      required
                    />
                    <Field
                      label='Expected message (optional)'
                      name='expected'
                      defaultValue={saved?.expected}
                      placeholder='online'
                      maxLength={512}
                    />
                  </>
                )}
                {['postgres', 'mysql'].includes(kind) && (
                  <Field
                    label='Query (optional)'
                    name='query'
                    defaultValue={saved?.query}
                    placeholder='SELECT 1'
                    maxLength={1000}
                  />
                )}
              </MonitorFormCard>
            )}
            {kind === 'group' && (
              <MonitorFormCard key={selectedAgent} title='Group members'>
                {monitors
                  .filter(
                    (monitor) =>
                      monitor.agent_id === selectedAgent &&
                      monitor.id !== probe?.id &&
                      monitor.kind !== 'group'
                  )
                  .map((monitor) => (
                    <Toggle
                      key={monitor.id}
                      label={monitor.name}
                      name='members'
                      value={monitor.id}
                      defaultChecked={saved?.members?.includes(monitor.id)}
                    />
                  ))}
              </MonitorFormCard>
            )}
            <MonitorFormCard title='Heartbeat'>
              <div className='grid min-w-0 gap-3 sm:grid-cols-2'>
                <Field
                  label='Heartbeat interval (seconds)'
                  name='interval'
                  type='number'
                  min={10}
                  max={3600}
                  defaultValue={probe?.interval_seconds ?? 30}
                  required
                />
                {!['manual', 'group', 'push'].includes(kind) && (
                  <Field
                    label='Heartbeat timeout (seconds)'
                    name='timeout'
                    type='number'
                    min={1}
                    max={60}
                    defaultValue={probe?.settings?.timeout ?? 5}
                    required
                  />
                )}
                {!['manual', 'group'].includes(kind) && (
                  <>
                    <Field
                      label='Retries'
                      name='retries'
                      type='number'
                      min={0}
                      max={10}
                      defaultValue={probe?.settings?.retries ?? (probe ? 2 : 3)}
                      required
                    />
                    <Field
                      label='Heartbeat retry interval (seconds)'
                      name='retry_interval'
                      type='number'
                      min={1}
                      max={3600}
                      defaultValue={
                        probe?.settings?.retry_interval ?? (probe ? 10 : 30)
                      }
                      required
                    />
                  </>
                )}
              </div>
            </MonitorFormCard>
            {isHttp && (
              <MonitorFormCard
                key={`http-options:${kind}`}
                title='HTTP options'
              >
                <div className='grid gap-3 sm:grid-cols-2'>
                  <Choice
                    label='HTTP method'
                    name='method'
                    defaultValue={saved?.method ?? 'GET'}
                    options={[
                      'GET',
                      'HEAD',
                      'POST',
                      'PUT',
                      'PATCH',
                      'DELETE',
                      'OPTIONS',
                    ].map((method) => [method, method])}
                  />
                  <Field
                    label='Accepted status codes'
                    name='statuses'
                    defaultValue={saved?.statuses ?? '200-299'}
                    placeholder={statusCodesExample}
                    maxLength={160}
                  />
                </div>
                <Field
                  label='Maximum redirects'
                  name='redirects'
                  type='number'
                  min={0}
                  max={10}
                  defaultValue={saved?.redirects ?? 0}
                />
                <TextField
                  label='Request headers (JSON)'
                  name='headers'
                  placeholder='{"Accept": "application/json"}'
                  defaultValue={
                    saved && Object.keys(saved.headers).length
                      ? JSON.stringify(saved.headers, null, 2)
                      : ''
                  }
                  error={error?.field === 'headers' ? error.message : undefined}
                />
                <TextField
                  label='Request body'
                  name='body'
                  defaultValue={saved?.body}
                  placeholder='{"status": "ok"}'
                />
                <Field
                  label='TLS expiry alert (days, 0 to disable)'
                  name='certificate_alert_days'
                  type='number'
                  min={0}
                  max={365}
                  defaultValue={saved?.certificate_alert_days ?? 0}
                />
                <Toggle
                  label='Ignore TLS certificate errors'
                  name='ignore_tls'
                  defaultChecked={saved?.ignore_tls}
                />
              </MonitorFormCard>
            )}
            <MonitorFormCard title='Monitor status'>
              <Toggle
                label='Invert monitor status'
                description='Treat successful checks as failures and failed checks as successes.'
                name='upside_down'
                defaultChecked={probe?.settings?.upside_down}
              />
              <Toggle
                label='Enabled'
                description='Turn off to pause this monitor and stop running checks.'
                name='enabled'
                defaultChecked={probe?.enabled ?? true}
              />
              <Toggle
                label='Mute alerts and events'
                description='Checks keep running and still count toward uptime.'
                name='maintenance'
                defaultChecked={probe?.maintenance}
              />
            </MonitorFormCard>
          </div>
          <SheetFooter
            className={cn(
              formSheetFooter,
              'max-h-none gap-[min(0.5rem,8px)] overflow-visible px-[min(1rem,16px)] py-[min(0.75rem,12px)]'
            )}
          >
            <ActionButton
              icon={X}
              variant='outline'
              type='button'
              disabled={command.busy}
              onClick={close}
            >
              Cancel
            </ActionButton>
            <ActionButton
              icon={Save}
              type='submit'
              disabled={!live || agentOptions.length === 0}
              loading={command.busy}
            >
              Save monitor
            </ActionButton>
          </SheetFooter>
        </form>
      </SheetContent>
    </Sheet>
  )
}
