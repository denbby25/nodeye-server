import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { monitoringPath } from '@/config/monitoring'
import {
  ArrowLeft,
  Download,
  Pause,
  Play,
  RefreshCw,
  Search,
  Terminal,
} from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { ConfirmDialog } from '@/components/confirm-dialog'
import type { LiveClient } from './api'
import { SectionHeading, Status } from './components'
import {
  containerLogsPath,
  type Container,
  type Page,
  type Selection,
} from './model'
import { useContainerLogs } from './use-container-logs'

const dockerTimestamp =
  /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.\d{1,9})?(Z|[+-]\d{2}:\d{2})([ \t])/
const dateOptions: Intl.DateTimeFormatOptions = {
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hourCycle: 'h23',
}
const maxLines = 1000
const statusLabels = {
  connecting: 'Connecting',
  live: 'Live',
  offline: 'Disconnected',
  ended: 'Stream ended',
}

function logDateFormatter(timeZone: string) {
  try {
    return new Intl.DateTimeFormat('en-GB', { ...dateOptions, timeZone })
  } catch (error) {
    if (!(error instanceof RangeError)) throw error
    return new Intl.DateTimeFormat('en-GB', { ...dateOptions, timeZone: 'UTC' })
  }
}

type LogLine = { text: string; timestamp?: { label: string; dateTime: string } }

function formatLogLine(
  line: string,
  formatter: Intl.DateTimeFormat | null
): LogLine {
  const match = dockerTimestamp.exec(line)
  if (!match) return { text: line }

  const [prefix, seconds, offset, separator] = match
  const message = line.slice(prefix.length)
  if (!formatter) return { text: message }

  const dateTime = `${seconds}${offset}`
  const date = new Date(dateTime)
  if (Number.isNaN(date.getTime())) return { text: line }

  const { year, month, day, hour, minute, second } = Object.fromEntries(
    formatter.formatToParts(date).map(({ type, value }) => [type, value])
  )
  const label = `${year.padStart(4, '0')}-${month}-${day} ${hour}:${minute}:${second}`
  return {
    text: `${label}${separator}${message}`,
    timestamp: { label, dateTime },
  }
}

export default function ContainerLogsPage({
  containerId,
  agent,
  containers,
  timeZone = 'UTC',
  lookupFailed,
  live,
  navigate,
}: {
  containerId: string
  agent?: string
  containers?: Container[]
  timeZone?: string
  lookupFailed: boolean
  live?: LiveClient
  navigate: (page: Page, selection?: Selection) => void
}) {
  const heading = useRef<HTMLHeadingElement>(null)
  useEffect(() => {
    heading.current?.focus({ preventScroll: true })
  }, [])

  const container = containers?.length === 1 ? containers[0] : undefined
  const server = container?.agent ?? agent
  const back = server ? { agent: server, tab: 'containers' } : undefined
  const loading = !containers && !lookupFailed

  return (
    <div className='grid min-w-0 gap-4'>
      <header className='grid min-w-0 gap-2'>
        <Button
          asChild
          variant='ghost'
          size='sm'
          className='-ms-2 w-fit max-w-full'
        >
          <a
            href={
              server
                ? monitoringPath(
                    `/docker?agent=${encodeURIComponent(server)}&tab=containers`
                  )
                : monitoringPath('/docker')
            }
            onClick={(event) => {
              if (
                event.metaKey ||
                event.ctrlKey ||
                event.shiftKey ||
                event.altKey
              )
                return
              event.preventDefault()
              navigate('docker', back)
            }}
          >
            <ArrowLeft aria-hidden='true' />
            {server ? 'Back to containers' : 'Back to Docker'}
          </a>
        </Button>
        <h1
          ref={heading}
          tabIndex={-1}
          className='text-2xl font-bold tracking-tight'
        >
          Container logs
        </h1>
        <p className='text-sm wrap-anywhere text-muted-foreground'>
          {container?.name || containerId}
          {container?.server_name && <> on {container.server_name}</>}
        </p>
      </header>
      {container ? (
        <LogViewer
          key={container.agent}
          container={container}
          live={live}
          timeZone={timeZone}
        />
      ) : loading ? (
        <p role='status' className='text-sm text-muted-foreground'>
          {live ? 'Finding container…' : 'Connecting to the console…'}
        </p>
      ) : containers?.length ? (
        <div className='grid gap-2 text-sm'>
          <p>Choose the server whose logs you want to view.</p>
          <ul className='grid gap-2'>
            {containers.map((item) => (
              <li key={item.agent} className='wrap-anywhere'>
                <a
                  className='underline underline-offset-4'
                  href={containerLogsPath(containerId, item.agent)}
                >
                  {item.server_name}
                </a>
              </li>
            ))}
          </ul>
        </div>
      ) : !lookupFailed ? (
        <p className='text-sm text-muted-foreground'>Container not found.</p>
      ) : null}
    </div>
  )
}

function LogViewer({
  container,
  live,
  timeZone,
}: {
  container: Container
  live?: LiveClient
  timeZone: string
}) {
  const { text, status, error, retry } = useContainerLogs(
    live,
    container.agent,
    container.id,
    container.fresh
  )
  const [search, setSearch] = useState('')
  const [showTimestamps, setShowTimestamps] = useState(true)
  const [paused, setPaused] = useState<string>()
  const [confirm, setConfirm] = useState(false)
  const viewport = useRef<HTMLPreElement>(null)
  const follow = useRef(true)
  const source = paused ?? text
  const query = search.trim().toLowerCase()
  const formatter = useMemo(
    () => (showTimestamps ? logDateFormatter(timeZone) : null),
    [showTimestamps, timeZone]
  )
  const output = useMemo(() => {
    const lines = (source.endsWith('\n') ? source.slice(0, -1) : source)
      .split('\n')
      .slice(-maxLines)
    return lines
      .map((line) => formatLogLine(line, formatter))
      .filter(({ text }) => !query || text.toLowerCase().includes(query))
  }, [source, query, formatter])
  const hasOutput = output.length > 1 || Boolean(output[0]?.text)

  useLayoutEffect(() => {
    const element = viewport.current
    if (paused === undefined && follow.current && element)
      element.scrollTop = element.scrollHeight
  }, [output, paused])

  function togglePause() {
    if (paused === undefined) setPaused(text)
    else {
      follow.current = true
      setPaused(undefined)
    }
  }

  function download() {
    const content = output.map(({ text }) => text).join('\n')
    const url = URL.createObjectURL(
      new Blob([content + '\n'], { type: 'text/plain;charset=utf-8' })
    )
    const link = document.createElement('a')
    link.href = url
    link.download = `${container.name || container.id}.log`
    link.click()
    setTimeout(() => URL.revokeObjectURL(url), 1000)
  }

  const label =
    status === 'live' && paused !== undefined ? 'Paused' : statusLabels[status]
  const message =
    error ||
    (status === 'offline'
      ? live
        ? 'Waiting for the agent to report this container.'
        : 'Waiting for the console connection.'
      : status === 'connecting'
        ? 'Opening log stream…'
        : '')

  return (
    <section aria-labelledby='docker-output' className='grid min-w-0 gap-3'>
      <div className='flex min-w-0 flex-wrap items-center gap-2'>
        <div className='relative min-w-0 flex-[1_1_13rem] sm:max-w-xs'>
          <Search
            aria-hidden='true'
            className='pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground'
          />
          <Input
            type='search'
            aria-label='Search logs'
            placeholder='Search logs…'
            className='ps-9'
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </div>
        <div className='flex min-w-0 flex-wrap items-center gap-2 px-1'>
          <Switch
            id='log-timestamps'
            checked={showTimestamps}
            onCheckedChange={setShowTimestamps}
          />
          <Label htmlFor='log-timestamps' className='wrap-anywhere'>
            Timestamps
          </Label>
        </div>
        <div className='flex min-w-0 flex-wrap gap-2 sm:ms-auto'>
          <Button variant='outline' onClick={togglePause}>
            {paused === undefined ? (
              <Pause aria-hidden='true' />
            ) : (
              <Play aria-hidden='true' />
            )}
            {paused === undefined ? 'Pause' : 'Resume'}
          </Button>
          <Button variant='outline' onClick={download} disabled={!hasOutput}>
            <Download aria-hidden='true' />
            Download
          </Button>
        </div>
      </div>
      <div className='grid min-w-0 rounded-lg border bg-card'>
        <div className='flex min-w-0 flex-wrap items-center justify-between gap-2 border-b px-4 py-3'>
          <SectionHeading id='docker-output' icon={Terminal}>
            Docker output
          </SectionHeading>
          <span role='status'>
            <Status>{label}</Status>
          </span>
        </div>
        {(message || status === 'ended') && (
          <div className='flex min-w-0 flex-wrap items-center gap-2 border-b px-4 py-2 text-sm text-muted-foreground'>
            {message && <p className='min-w-0 wrap-anywhere'>{message}</p>}
            {status === 'ended' && (
              <Button
                variant='outline'
                size='sm'
                onClick={() => setConfirm(true)}
              >
                <RefreshCw aria-hidden='true' />
                Reconnect
              </Button>
            )}
          </div>
        )}
        <pre
          ref={viewport}
          tabIndex={0}
          aria-label='Container log output'
          onScroll={(event) => {
            const { scrollTop, scrollHeight, clientHeight } =
              event.currentTarget
            follow.current = scrollHeight - scrollTop - clientHeight < 16
          }}
          className='h-[clamp(12rem,60svh,42rem)] min-w-0 overflow-auto rounded-b-lg bg-muted/40 text-sm leading-relaxed whitespace-pre tabular-nums focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring'
        >
          {hasOutput ? (
            <span className='block w-max min-w-full py-1'>
              {output.map(({ text, timestamp }, index) => (
                <span
                  key={index}
                  className={`grid min-h-[1lh] even:bg-muted/35 ${showTimestamps ? 'grid-cols-[12rem_1fr]' : 'grid-cols-1'}`}
                >
                  {showTimestamps && (
                    <span className='border-e bg-muted/50 px-3 py-0.5 text-muted-foreground'>
                      {timestamp && (
                        <time dateTime={timestamp.dateTime}>
                          {timestamp.label}
                        </time>
                      )}
                    </span>
                  )}
                  <span className='px-3 py-0.5'>
                    {timestamp ? text.slice(timestamp.label.length + 1) : text}
                  </span>
                </span>
              ))}
            </span>
          ) : (
            <span className='block px-3 py-2 text-muted-foreground'>
              {source && query
                ? 'No matching log entries.'
                : 'No log output yet.'}
            </span>
          )}
        </pre>
      </div>
      <ConfirmDialog
        open={confirm}
        onOpenChange={setConfirm}
        title='Reconnect to container logs?'
        description='This opens a fresh stream with the latest output from Docker.'
        confirmText='Reconnect'
        icon={RefreshCw}
        onConfirm={() => {
          setConfirm(false)
          setPaused(undefined)
          follow.current = true
          retry()
        }}
      />
    </section>
  )
}
