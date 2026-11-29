import { useRef, type ReactNode } from 'react'
import { monitoringPath } from '@/config/monitoring'
import {
  Activity,
  Bell,
  Bot,
  Clock,
  Cpu,
  Ellipsis,
  HardDrive,
  LayoutGrid,
  MemoryStick,
  Network,
  Pencil,
  SlidersHorizontal,
  Table2,
  Trash2,
  type LucideIcon,
} from 'lucide-react'
import { cn } from '@/lib/utils'
import { Card, CardContent, CardHeader } from '@/components/ui/card'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Skeleton } from '@/components/ui/skeleton'
import { ActionButton, IconButton } from '@/components/action-button'
import { AgentVersion } from './agent-version'
import { ResourceTable, type RecordTableSubscription } from './components'
import {
  bytes,
  formatLoad,
  hostUptime,
  memoryPercentage,
  percentage,
  serverStatus,
  type Server,
} from './model'
import { NetworkRates } from './network-rates'

type ServerView = 'table' | 'grid'
type ServerActions = {
  select: (id: string) => void
  alerts: (id: string) => void
  edit: (server: Server, button: HTMLButtonElement) => void
  remove: (server: Server, button: HTMLButtonElement) => void
  canManage: boolean
}

function UsageBar({ value, className }: { value: number; className?: string }) {
  const rounded = Math.round(value * 10) / 10
  const level =
    rounded > 90
      ? 'red'
      : rounded >= 75
        ? 'amber'
        : rounded >= 15
          ? 'green'
          : 'blue'
  return (
    <div
      aria-hidden='true'
      className={cn('overflow-hidden rounded-full bg-muted', className)}
    >
      <div
        className='utilization-fill h-full rounded-full'
        data-usage={level}
        style={{ width: `${Math.min(100, Math.max(0, value))}%` }}
      />
    </div>
  )
}

function Utilization({
  value,
  detail,
}: {
  value: number | null
  detail?: string
}) {
  if (value == null && !detail) return '—'
  return (
    <div className='flex min-w-0 flex-col gap-1.5 tabular-nums'>
      {value != null && (
        <>
          <span className='truncate'>{percentage(value)}</span>
          <UsageBar value={value} className='h-1.5 w-full' />
        </>
      )}
      {detail && (
        <span
          className='min-w-0 truncate text-xs text-muted-foreground'
          title={detail}
        >
          {detail}
        </span>
      )}
    </div>
  )
}

export function ServerRecords({
  servers,
  serverVersion,
  view,
  changeView,
  subscription,
  ...actions
}: ServerActions & {
  servers?: Server[]
  serverVersion?: string
  view: ServerView
  changeView: (view: ServerView) => void
  subscription: Omit<RecordTableSubscription, 'statuses'>
}) {
  const { select, alerts, edit, remove, canManage } = actions
  return (
    <ResourceTable
      className='server-records'
      scrollLabel='Servers table'
      showActions
      subscription={{
        ...subscription,
        statuses: ['Offline', 'Online', 'Paused', 'Pending'],
      }}
      extraFilters={<ViewControl view={view} changeView={changeView} />}
      renderCards={
        view === 'grid'
          ? (rows, emptyMessage) => {
              if (rows?.length === 0)
                return (
                  <p className='rounded-md border p-8 text-center text-muted-foreground'>
                    {emptyMessage}
                  </p>
                )
              const byId = new Map(
                servers?.map((server) => [server.id, server])
              )
              return (
                <div
                  role='region'
                  aria-label='Servers grid'
                  className='grid min-w-0 gap-4 @min-[44rem]/records:grid-cols-2 @min-[60rem]/records:grid-cols-3'
                >
                  {rows
                    ? rows.map(({ key }) => {
                        const server = byId.get(key)
                        return (
                          server && (
                            <ServerCard
                              key={key}
                              item={server}
                              serverVersion={serverVersion}
                              {...actions}
                            />
                          )
                        )
                      })
                    : Array.from({ length: 3 }, (_, index) => (
                        <Skeleton
                          key={index}
                          className='h-64 w-full rounded-xl'
                        />
                      ))}
                </div>
              )
            }
          : undefined
      }
      columns={[
        'Server',
        'IP address',
        'CPU',
        'Memory',
        'Storage used',
        'Net',
        'Uptime',
      ]}
      rows={servers?.map((item) => {
        const status = serverStatus(item)
        const online = status === 'Online'
        const disk = item.storage
        const storage = disk
          ? `${bytes(disk.used)} of ${bytes(disk.capacity)}`
          : undefined
        const filesystem = disk
          ? (disk.disks ?? 1) > 1
            ? `Total across ${disk.disks} filesystems`
            : (disk.path ?? undefined)
          : undefined
        const storageTitle = [
          storage,
          filesystem,
          storage && !online && 'Last reported',
        ]
          .filter(Boolean)
          .join(' · ')
        const uptime = hostUptime(online ? item.uptime_seconds : null)
        return {
          key: item.id,
          status,
          searchable: `${item.name} ${item.host?.name || ''} ${item.ip_address ?? ''}`,
          action: (
            <div className='flex justify-end'>
              <IconButton
                icon={Bell}
                label='View server alerts'
                onClick={() => alerts(item.id)}
              />
              <IconButton
                icon={Pencil}
                label='Edit server'
                disabled={!canManage}
                onClick={(event) => edit(item, event.currentTarget)}
              />
              <IconButton
                icon={Trash2}
                label='Delete server'
                className='text-destructive hover:text-destructive'
                disabled={!canManage}
                onClick={(event) => remove(item, event.currentTarget)}
              />
            </div>
          ),
          cells: [
            <div className='flex items-center gap-2'>
              <ServerStatusDot status={status} />
              <ServerName
                item={item}
                select={select}
                className='truncate font-medium'
              />
            </div>,
            <span
              className='block truncate'
              title={item.ip_address ?? undefined}
            >
              {item.ip_address ?? '—'}
            </span>,
            <Utilization value={online ? item.cpu : null} />,
            <Utilization
              value={online ? memoryPercentage(item.memory) : null}
              detail={
                online && item.memory ? bytes(item.memory.used) : undefined
              }
            />,
            <div title={storageTitle || undefined}>
              <Utilization value={memoryPercentage(disk)} detail={storage} />
              {storage && !online && (
                <span className='sr-only'>Last reported</span>
              )}
            </div>,
            <NetworkRates rates={online ? item.network_rates : null} stacked />,
            <span className='block wrap-anywhere whitespace-normal tabular-nums'>
              {uptime ?? '—'}
            </span>,
          ],
        }
      })}
      onSelect={select}
      empty='No servers connected. Add a server to start receiving metrics.'
    />
  )
}

function ViewControl({
  view,
  changeView,
}: {
  view: ServerView
  changeView: (view: ServerView) => void
}) {
  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <ActionButton
          icon={SlidersHorizontal}
          variant='outline'
          size='sm'
          type='button'
        >
          View
        </ActionButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent align='end' className='w-36'>
        <DropdownMenuLabel>Server view</DropdownMenuLabel>
        <DropdownMenuSeparator />
        <DropdownMenuRadioGroup
          value={view}
          onValueChange={(value) =>
            changeView(value === 'grid' ? 'grid' : 'table')
          }
        >
          <DropdownMenuRadioItem value='table'>
            <Table2 aria-hidden='true' /> Table
          </DropdownMenuRadioItem>
          <DropdownMenuRadioItem value='grid'>
            <LayoutGrid aria-hidden='true' /> Grid
          </DropdownMenuRadioItem>
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

function ServerName({
  item,
  select,
  className,
}: Pick<ServerActions, 'select'> & { item: Server; className: string }) {
  return (
    <a
      href={monitoringPath(`/servers/${encodeURIComponent(item.id)}`)}
      draggable={false}
      className={cn(
        'block min-w-0 rounded-sm underline-offset-4 hover:underline',
        className
      )}
      title={item.name}
      onClick={(event) => {
        if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey)
          return
        event.preventDefault()
        if (!event.detail || !getSelection()?.toString()) select(item.id)
      }}
    >
      {item.name}
    </a>
  )
}

function ServerStatusDot({
  status,
  className,
}: {
  status: string
  className?: string
}) {
  return (
    <span
      role='img'
      aria-label={status}
      title={status}
      className={cn(
        'size-2.5 shrink-0 rounded-full',
        status === 'Online'
          ? 'bg-(--monitoring-success-text)'
          : 'bg-(--monitoring-danger-text)',
        className
      )}
    />
  )
}

function ServerCard({
  item,
  serverVersion,
  select,
  alerts,
  edit,
  remove,
  canManage,
}: ServerActions & { item: Server; serverVersion?: string }) {
  const status = serverStatus(item)
  const online = status === 'Online'
  const trigger = useRef<HTMLButtonElement>(null)
  const opensDialog = useRef(false)
  const pointerStart = useRef<{ x: number; y: number } | null>(null)
  const load = online ? formatLoad(item.load) : undefined

  function openAction(action: ServerActions['edit']) {
    const button = trigger.current
    if (!button) return
    opensDialog.current = true
    action(item, button)
  }

  return (
    <Card
      role='article'
      aria-label={item.name}
      className='@container/server-card min-w-0 cursor-pointer gap-0 py-0'
      onPointerDown={(event) => {
        pointerStart.current = { x: event.clientX, y: event.clientY }
      }}
      onClick={(event) => {
        const start = pointerStart.current
        pointerStart.current = null
        const target = event.target as Element
        if (
          event.defaultPrevented ||
          !event.currentTarget.contains(target) ||
          target.closest('a, [data-actions]') ||
          getSelection()?.toString() ||
          (start &&
            Math.hypot(event.clientX - start.x, event.clientY - start.y) > 5)
        )
          return
        select(item.id)
      }}
    >
      <CardHeader className='flex items-start justify-between gap-2 rounded-t-xl border-b bg-muted/25 px-4 py-3 [.border-b]:pb-3'>
        <div className='flex min-w-0 items-start gap-2'>
          <ServerStatusDot status={status} className='mt-1.5' />
          <div className='grid min-w-0 gap-1'>
            <h2 className='min-w-0 font-semibold'>
              <ServerName
                item={item}
                select={select}
                className='wrap-anywhere'
              />
            </h2>
            {item.ip_address && (
              <span className='min-w-0 text-xs wrap-anywhere text-muted-foreground'>
                <span className='sr-only'>IP address </span>
                {item.ip_address}
              </span>
            )}
          </div>
        </div>
        <div className='flex shrink-0 items-center' data-actions>
          <IconButton
            icon={Bell}
            label='View server alerts'
            onClick={() => alerts(item.id)}
          />
          <DropdownMenu modal={false}>
            <DropdownMenuTrigger asChild>
              <IconButton
                ref={trigger}
                icon={Ellipsis}
                label='Server options'
                disabled={!canManage}
              />
            </DropdownMenuTrigger>
            <DropdownMenuContent
              align='end'
              onCloseAutoFocus={(event) => {
                if (opensDialog.current) event.preventDefault()
                opensDialog.current = false
              }}
            >
              <DropdownMenuItem onSelect={() => openAction(edit)}>
                <Pencil aria-hidden='true' /> Edit server
              </DropdownMenuItem>
              <DropdownMenuItem
                variant='destructive'
                onSelect={() => openAction(remove)}
              >
                <Trash2 aria-hidden='true' /> Delete server
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </CardHeader>
      <CardContent className='px-4 py-4'>
        <dl className='grid grid-cols-[fit-content(45%)_minmax(0,1fr)] items-start gap-x-3 gap-y-3 text-sm'>
          <CardMetric label='CPU' icon={Cpu}>
            <CardUsage value={online ? item.cpu : null} />
          </CardMetric>
          <CardMetric label='Memory' icon={MemoryStick}>
            <CardUsage value={online ? memoryPercentage(item.memory) : null} />
          </CardMetric>
          <CardMetric label='Storage used' icon={HardDrive}>
            <CardUsage value={memoryPercentage(item.storage)} />
            {item.storage && !online && (
              <span className='text-xs text-muted-foreground'>
                Last reported
              </span>
            )}
          </CardMetric>
          <CardMetric label='Load average' icon={Activity}>
            {load ?? '—'}
          </CardMetric>
          <CardMetric label='Net' icon={Network}>
            <NetworkRates rates={online ? item.network_rates : null} />
          </CardMetric>
          <CardMetric label='Uptime' icon={Clock}>
            {hostUptime(online ? item.uptime_seconds : null) ?? '—'}
          </CardMetric>
          <CardMetric label='Agent' icon={Bot}>
            <AgentVersion
              version={online ? item.agent_version : undefined}
              serverVersion={serverVersion}
            />
          </CardMetric>
        </dl>
      </CardContent>
    </Card>
  )
}

function CardMetric({
  label,
  icon: Icon,
  children,
}: {
  label: string
  icon: LucideIcon
  children: ReactNode
}) {
  return (
    <>
      <dt className='flex min-w-0 items-start gap-2 text-muted-foreground'>
        <Icon aria-hidden='true' className='mt-0.5 size-4 shrink-0' />
        <span className='min-w-0 wrap-anywhere'>{label}</span>
      </dt>
      <dd className='min-w-0 wrap-anywhere tabular-nums'>{children}</dd>
    </>
  )
}

function CardUsage({ value }: { value?: number | null }) {
  if (value == null) return '—'
  return (
    <div className='grid min-w-0 items-center gap-1 @min-[16rem]/server-card:grid-cols-[3.75rem_minmax(0,1fr)] @min-[16rem]/server-card:gap-2'>
      <span className='font-medium'>{percentage(value)}</span>
      <UsageBar value={value} className='h-2.5' />
    </div>
  )
}
