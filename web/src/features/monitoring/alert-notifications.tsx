import { useCallback, useEffect, useEffectEvent, useRef, useState } from 'react'
import { monitoringPath } from '@/config/monitoring'
import {
  Activity,
  ArrowDown,
  ArrowRight,
  Bell,
  Megaphone,
  RefreshCw,
  Server,
} from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover'
import { Skeleton } from '@/components/ui/skeleton'
import { ActionButton, IconButton } from '@/components/action-button'
import type { LiveClient } from './api'
import { clockFormat, formatTime, type AlertEntry } from './model'

type NotificationPage = {
  alerts: AlertEntry[]
  next_cursor: string | null
  seen_through?: number
  previously_seen_through?: number
}

type Feed = NotificationPage & {
  client: LiveClient
  revision?: number | null
}

type Seen = { client?: LiveClient; through: number }

export function AlertNotifications({
  live,
  count = 0,
  latest,
  timeZone,
  viewAll,
}: {
  live?: LiveClient
  count?: number
  latest?: number | null
  timeZone?: string
  viewAll: () => void
}) {
  const [open, setOpen] = useState(false)
  const [seen, setSeen] = useState<Seen>()
  const [opening, setOpening] = useState<Seen>()
  const markRead = useCallback((client: LiveClient, through?: number) => {
    setOpening(undefined)
    if (through !== undefined) setSeen({ client, through })
  }, [])
  const unread =
    latest != null &&
    [seen, opening].some(
      (marker) => marker?.client === live && latest <= (marker?.through ?? 0)
    )
      ? 0
      : count
  const unreadLabel =
    unread === 1 ? '1 unread alert' : `${unread.toLocaleString()} unread alerts`

  return (
    <Popover
      open={open}
      onOpenChange={(value) => {
        setOpen(value)
        setOpening(
          value && latest != null
            ? { client: live, through: latest }
            : undefined
        )
      }}
    >
      <PopoverTrigger asChild>
        <IconButton
          label={unread ? `Notifications, ${unreadLabel}` : 'Notifications'}
          className='relative size-11 shrink-0'
        >
          <Bell aria-hidden='true' />
          {unread > 0 && (
            <span
              aria-hidden='true'
              className='absolute end-0 top-0 grid min-h-4 min-w-4 place-items-center rounded-full bg-(--monitoring-danger-text) px-1 text-[0.625rem] leading-4 font-semibold text-(--monitoring-danger-bg) tabular-nums'
            >
              {unread > 99 ? '99+' : unread}
            </span>
          )}
        </IconButton>
      </PopoverTrigger>
      <span role='status' className='sr-only'>
        {unread > 0 ? unreadLabel : ''}
      </span>
      <PopoverContent
        aria-label='Notifications'
        align='end'
        sideOffset={6}
        collisionPadding={8}
        className='grid max-h-(--radix-popover-content-available-height) w-[min(24rem,calc(100vw-1rem))] min-w-0 grid-rows-[auto_minmax(0,1fr)_auto] overflow-hidden p-0 motion-reduce:animate-none'
      >
        <h2 className='border-b px-4 py-3 text-sm font-semibold'>
          Notifications
        </h2>
        {open && (
          <NotificationFeed
            live={live}
            latest={latest}
            timeZone={timeZone}
            onSeen={markRead}
          />
        )}
        <div className='border-t p-2'>
          <Button asChild variant='ghost' className='w-full'>
            <a
              href={monitoringPath('/alerts')}
              onClick={(event) => {
                if (
                  event.metaKey ||
                  event.ctrlKey ||
                  event.shiftKey ||
                  event.altKey
                )
                  return
                event.preventDefault()
                setOpen(false)
                setOpening(undefined)
                viewAll()
              }}
            >
              View all
              <ArrowRight aria-hidden='true' />
            </a>
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  )
}

function NotificationFeed({
  live,
  latest,
  timeZone,
  onSeen,
}: {
  live?: LiveClient
  latest?: number | null
  timeZone?: string
  onSeen: (client: LiveClient, through?: number) => void
}) {
  const [feed, setFeed] = useState<Feed>()
  const [previouslySeen, setPreviouslySeen] = useState<number>()
  const [headError, setHeadError] = useState('')
  const [olderError, setOlderError] = useState('')
  const [retry, setRetry] = useState(0)
  const [loadingOlder, setLoadingOlder] = useState(false)
  const [now, setNow] = useState(Date.now)
  const scroll = useRef<HTMLDivElement>(null)
  const more = useRef<HTMLDivElement>(null)
  const firstOpen = useRef(true)
  const fetchingOlder = useRef(false)
  const revisionAtRequest = useEffectEvent(() => latest)
  const current = feed?.client === live ? feed : undefined
  const loaded = current !== undefined
  const revision = current?.revision
  const cursor = current?.next_cursor

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000)
    return () => window.clearInterval(timer)
  }, [])

  useEffect(() => {
    if (!live) return
    let active = true
    const markSeen = firstOpen.current
    const revision = revisionAtRequest()
    live
      .request<NotificationPage>({
        op: 'alert_notifications',
        mark_seen: markSeen,
      })
      .then(
        (page) => {
          if (!active) return
          firstOpen.current = false
          if (markSeen) {
            setPreviouslySeen(page.previously_seen_through)
            onSeen(live, page.seen_through)
          }
          setHeadError('')
          setOlderError('')
          setFeed({ ...page, client: live, revision })
        },
        (error: Error) => {
          if (!active) return
          if (markSeen) onSeen(live)
          setHeadError(error.message)
        }
      )
    return () => {
      active = false
    }
  }, [live, onSeen, retry])

  useEffect(() => {
    if (!live || !loaded || latest === revision) return
    let active = true
    live.request<NotificationPage>({ op: 'alert_notifications' }).then(
      (page) => {
        if (!active) return
        setHeadError('')
        setFeed((previous) => {
          if (previous?.client !== live) return previous
          const head = new Set(page.alerts.map(({ id }) => id))
          if (
            !page.next_cursor ||
            !previous.alerts.some(({ id }) => head.has(id))
          ) {
            return { ...page, client: live, revision: latest }
          }
          return {
            ...previous,
            alerts: [
              ...page.alerts,
              ...previous.alerts.filter(({ id }) => !head.has(id)),
            ],
            revision: latest,
          }
        })
      },
      (error: Error) => {
        if (active) setHeadError(error.message)
      }
    )
    return () => {
      active = false
    }
  }, [live, loaded, latest, revision])

  const loadOlder = useCallback(async () => {
    if (!live || !cursor || fetchingOlder.current) return
    fetchingOlder.current = true
    setOlderError('')
    setLoadingOlder(true)
    try {
      const page = await live.request<NotificationPage>({
        op: 'alert_notifications',
        after: cursor,
      })
      setFeed((previous) => {
        if (previous?.client !== live || previous.next_cursor !== cursor)
          return previous
        const ids = new Set(previous.alerts.map(({ id }) => id))
        return {
          ...previous,
          alerts: [
            ...previous.alerts,
            ...page.alerts.filter(({ id }) => !ids.has(id)),
          ],
          next_cursor: page.next_cursor,
        }
      })
    } catch (error) {
      setOlderError(
        error instanceof Error
          ? error.message
          : 'Unable to load older notifications.'
      )
    } finally {
      fetchingOlder.current = false
      setLoadingOlder(false)
    }
  }, [cursor, live])

  useEffect(() => {
    if (!cursor || loadingOlder || olderError || !more.current) return
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (entry.isIntersecting) void loadOlder()
      },
      { root: scroll.current, rootMargin: '80px' }
    )
    observer.observe(more.current)
    return () => observer.disconnect()
  }, [cursor, loadOlder, loadingOlder, olderError])

  const calendar = clockFormat(timeZone, {
    calendar: 'gregory',
    numberingSystem: 'latn',
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
  })

  return (
    <div
      ref={scroll}
      role='region'
      tabIndex={0}
      aria-label='Notification history'
      className='max-h-[min(24rem,55dvh)] min-h-0 min-w-0 overflow-y-auto overscroll-contain focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset'
    >
      {!live ? (
        <p className='p-4 text-sm text-muted-foreground'>
          Waiting for the live connection.
        </p>
      ) : !current && !headError ? (
        <div className='grid gap-3 p-4' aria-label='Loading notifications'>
          <Skeleton className='h-12' />
          <Skeleton className='h-12' />
        </div>
      ) : current?.alerts.length ? (
        <ul className='divide-y'>
          {current.alerts.map((alert) => {
            const Icon =
              alert.details?.kind === 'announcement'
                ? Megaphone
                : alert.source === 'UPTIME'
                  ? Activity
                  : Server
            const unread = previouslySeen != null && alert.id > previouslySeen
            return (
              <li
                key={alert.id}
                data-unread={unread}
                className='flex min-w-0 items-start gap-3 px-4 py-3 data-[unread=true]:bg-accent/45'
              >
                {unread && <span className='sr-only'>Unread alert</span>}
                <span className='grid size-8 shrink-0 place-items-center rounded-full bg-muted text-muted-foreground'>
                  <Icon className='size-4' aria-hidden='true' />
                </span>
                <div className='min-w-0 space-y-1'>
                  {alert.details?.title && (
                    <p className='text-sm font-medium wrap-anywhere'>
                      {alert.details.title}
                    </p>
                  )}
                  <p className='text-sm wrap-anywhere whitespace-pre-line'>
                    {alert.message}
                  </p>
                  <time
                    dateTime={alert.created_at}
                    title={formatTime(alert.created_at, timeZone)}
                    className='block text-xs text-muted-foreground'
                  >
                    {relativeTime(alert.created_at, now, calendar)}
                  </time>
                </div>
              </li>
            )
          })}
        </ul>
      ) : !headError ? (
        <p className='p-4 text-sm text-muted-foreground'>
          No notifications yet.
        </p>
      ) : null}
      {headError && live && (
        <div className='grid justify-items-start gap-2 p-4'>
          <p role='alert' className='text-sm text-destructive'>
            {headError}
          </p>
          <ActionButton
            icon={RefreshCw}
            variant='outline'
            size='sm'
            onClick={() => {
              setHeadError('')
              setRetry(retry + 1)
            }}
          >
            Retry
          </ActionButton>
        </div>
      )}
      {cursor && (
        <div
          ref={more}
          className='grid justify-items-center gap-2 border-t p-2'
        >
          {olderError && (
            <p role='alert' className='text-sm text-destructive'>
              {olderError}
            </p>
          )}
          <ActionButton
            icon={olderError ? RefreshCw : ArrowDown}
            variant='ghost'
            size='sm'
            loading={loadingOlder}
            onClick={() => void loadOlder()}
          >
            {olderError ? 'Retry' : 'Load more'}
          </ActionButton>
        </div>
      )}
    </div>
  )
}

const relative = new Intl.RelativeTimeFormat('en', { numeric: 'auto' })

function relativeTime(
  value: string,
  now: number,
  calendar: Intl.DateTimeFormat
) {
  const instant = Date.parse(value)
  if (!Number.isFinite(instant)) return '—'
  const minutes = Math.max(0, Math.floor((now - instant) / 60_000))
  if (minutes < 1) return 'Just now'
  if (minutes < 60) return relative.format(-minutes, 'minute')
  if (minutes < 1_440) return relative.format(-Math.floor(minutes / 60), 'hour')
  function day(at: number) {
    const parts = calendar.formatToParts(at)
    const field = (type: string) =>
      Number(parts.find((part) => part.type === type)?.value)
    return (
      Date.UTC(field('year'), field('month') - 1, field('day')) / 86_400_000
    )
  }
  return relative.format(day(instant) - day(now), 'day')
}
