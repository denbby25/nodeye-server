import { useRef, useState } from 'react'
import {
  CircleArrowUp,
  Ellipsis,
  FileText,
  Play,
  RefreshCw,
  RotateCw,
  Square,
  Trash2,
} from 'lucide-react'
import { Alert, AlertDescription } from '@/components/ui/alert'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'
import { IconButton } from '@/components/action-button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import {
  RecordTableSkeletonRows,
  Status,
  TruncatedValue,
  recordTableFrame,
} from './components'
import { InventoryPagination } from './inventory-pagination'
import {
  bytes,
  containerLogsPath,
  hostUptime,
  percentage,
  type Container,
  type Snapshot,
} from './model'
import { NetworkRates } from './network-rates'
import type { ContainerAction, ContainerActions } from './use-container-actions'
import { useInventoryPage } from './use-inventory-page'

const actions = {
  start: {
    label: 'Start',
    icon: Play,
    description: 'Docker will start this container.',
  },
  stop: {
    label: 'Stop',
    icon: Square,
    description:
      'The container will stop serving requests until it is started again.',
  },
  restart: {
    label: 'Restart',
    icon: RotateCw,
    description:
      'The container may be briefly unavailable while Docker restarts it.',
  },
  recreate: {
    label: 'Recreate',
    icon: RefreshCw,
    description:
      'Docker will replace the container using its configured image. Mounted volumes are kept. Changes in the container’s writable layer will be lost.',
  },
  remove: {
    label: 'Remove',
    icon: Trash2,
    description:
      'Docker will stop the container if it is running, then delete it and its writable layer. Named volumes are kept.',
  },
} as const

const columns = {
  Name: 'w-[14%]',
  'IP address': 'w-[12%]',
  Status: 'w-[8%] text-center',
  Health: 'w-[8%]',
  CPU: 'w-[5%]',
  Memory: 'w-[7%]',
  Net: 'w-[7.75rem] text-end',
  Ports: 'w-[10%]',
  Image: 'w-[11%]',
  Uptime: 'w-[8%] text-end',
}
const stateOrder = new Map([
  ['running', 0],
  ['restarting', 1],
  ['created', 2],
  ['exited', 4],
])
const otherStateOrder = 3

const stopped = ['stopped', 'exited', 'down', 'dead', 'created']
const cell = 'align-top wrap-anywhere whitespace-normal'
const actionCell =
  'end-0 w-20 border-s bg-background text-end @min-[30rem]:sticky group-hover/row:bg-muted'

export function ServerContainers({
  snapshot,
  serverOnline,
  controls,
  openLogs,
}: {
  snapshot?: Snapshot
  serverOnline: boolean
  controls: ContainerActions
  openLogs: (container: Container) => void
}) {
  const [selected, setSelected] = useState<{
    container: Container
    action: ContainerAction
    repull: boolean
  }>()
  const actionTrigger = useRef<HTMLButtonElement | null>(null)
  const sorted = snapshot?.containers
    ?.map((container) => ({
      container,
      state:
        container.fresh && container.state && container.state !== 'unspecified'
          ? container.state
          : 'Unknown',
    }))
    .sort(
      (first, second) =>
        (stateOrder.get(first.state) ?? otherStateOrder) -
        (stateOrder.get(second.state) ?? otherStateOrder)
    )
  const { rows, pagination } = useInventoryPage(sorted)
  const usage = new Map(
    snapshot?.chart?.containers?.map((sample) => [sample[0], sample])
  )
  const observed = Date.parse(
    snapshot?.chart?.time ?? snapshot?.detail?.observed_at ?? ''
  )
  const confirmation = selected && actions[selected.action]
  return (
    <section aria-label='Docker containers' className='grid min-w-0 gap-3'>
      <div className={recordTableFrame}>
        <Table
          scrollLabel='Docker container inventory'
          aria-busy={!rows}
          className='min-w-[70rem]'
        >
          <TableHeader>
            <TableRow>
              {Object.entries(columns).map(([column, className]) => (
                <TableHead
                  key={column}
                  scope='col'
                  className={`whitespace-normal ${className}`}
                >
                  {column}
                </TableHead>
              ))}
              <TableHead scope='col' className={actionCell}>
                Actions
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows?.map(({ container, state }) => {
              const sample = container.fresh
                ? usage.get(container.id)
                : undefined
              const health =
                state === 'running' &&
                ['healthy', 'unhealthy', 'starting'].includes(container.health)
                  ? container.health
                  : undefined
              const start = Date.parse(container.started_at ?? '')
              const uptime =
                state === 'running' && observed >= start
                  ? hostUptime(Math.floor((observed - start) / 1000))
                  : undefined
              const unavailableReason = !controls.available
                ? 'Waiting for the console connection.'
                : !serverOnline
                  ? 'The agent is offline.'
                  : !snapshot?.controls
                    ? 'Update this agent to use container controls.'
                    : !container.fresh
                      ? 'Waiting for fresh Docker inventory.'
                      : undefined
              const pending = controls.pending.includes(
                `${container.agent}/${container.id}`
              )
              return (
                <TableRow key={container.id} className='group/row'>
                  <TableCell className={`${cell} font-medium`}>
                    <TruncatedValue>
                      {container.name || container.id.slice(0, 12)}
                    </TruncatedValue>
                  </TableCell>
                  <TableCell className={`${cell} tabular-nums`}>
                    <ContainerAddresses addresses={container.addresses} />
                  </TableCell>
                  <TableCell className={`${cell} text-center`}>
                    <Status
                      tone={
                        state === 'running'
                          ? 'success'
                          : ['stopped', 'exited', 'down'].includes(state)
                            ? 'danger'
                            : ['starting', 'restarting'].includes(state)
                              ? 'warning'
                              : 'info'
                      }
                    >
                      {state}
                    </Status>
                  </TableCell>
                  <TableCell className={cell}>
                    {health ? (
                      <Status
                        tone={health === 'healthy' ? 'success' : 'warning'}
                      >
                        {health}
                      </Status>
                    ) : (
                      '—'
                    )}
                  </TableCell>
                  <TableCell className={`${cell} tabular-nums`}>
                    {percentage(sample?.[2])}
                  </TableCell>
                  <TableCell className={`${cell} tabular-nums`}>
                    {bytes(sample?.[3])}
                  </TableCell>
                  <TableCell className={`${cell} text-end`}>
                    <NetworkRates
                      rates={
                        sample && {
                          receive_rate: sample[4],
                          transmit_rate: sample[5],
                        }
                      }
                      stacked
                    />
                  </TableCell>
                  <TableCell className={cell}>
                    <Ports ports={container.ports} />
                  </TableCell>
                  <TableCell className={`${cell} text-muted-foreground`}>
                    {container.image ? (
                      <span className='flex min-w-0 items-start gap-1.5'>
                        {container.image_update && (
                          <Tooltip>
                            <TooltipTrigger asChild>
                              <span
                                tabIndex={0}
                                role='img'
                                aria-label='Image update available'
                                className='mt-0.5 shrink-0 rounded-sm text-(--monitoring-info-text) focus-visible:ring-2 focus-visible:ring-ring'
                              >
                                <CircleArrowUp
                                  className='size-4'
                                  aria-hidden='true'
                                />
                              </span>
                            </TooltipTrigger>
                            <TooltipContent>
                              Image update available
                            </TooltipContent>
                          </Tooltip>
                        )}
                        <TruncatedValue>{container.image}</TruncatedValue>
                      </span>
                    ) : (
                      '—'
                    )}
                  </TableCell>
                  <TableCell className={`${cell} text-end tabular-nums`}>
                    {uptime ?? '—'}
                  </TableCell>
                  <TableCell className={`py-1 align-top ${actionCell}`}>
                    <DropdownMenu>
                      <DropdownMenuTrigger asChild>
                        <IconButton
                          icon={Ellipsis}
                          label={`Actions for ${container.name || container.id.slice(0, 12)}`}
                          size='icon'
                          className='size-8'
                          onPointerDown={(event) => {
                            actionTrigger.current = event.currentTarget
                          }}
                          onKeyDown={(event) => {
                            actionTrigger.current = event.currentTarget
                          }}
                        />
                      </DropdownMenuTrigger>
                      <DropdownMenuContent
                        align='end'
                        className='max-w-[calc(100vw-1rem)]'
                      >
                        <DropdownMenuItem asChild>
                          <a
                            href={containerLogsPath(
                              container.id,
                              container.agent
                            )}
                            onClick={(event) => {
                              if (
                                event.metaKey ||
                                event.ctrlKey ||
                                event.shiftKey ||
                                event.altKey
                              )
                                return
                              event.preventDefault()
                              openLogs(container)
                            }}
                          >
                            <FileText aria-hidden='true' />
                            Logs
                          </a>
                        </DropdownMenuItem>
                        {unavailableReason && (
                          <DropdownMenuLabel className='max-w-52 whitespace-normal text-muted-foreground'>
                            {unavailableReason}
                          </DropdownMenuLabel>
                        )}
                        {pending && (
                          <DropdownMenuLabel className='text-muted-foreground'>
                            Action in progress
                          </DropdownMenuLabel>
                        )}
                        {Object.entries(actions).map(
                          ([key, { label, icon: Icon }]) => {
                            const action = key as ContainerAction
                            if (
                              container.nodeye_agent &&
                              (action === 'stop' || action === 'remove')
                            ) {
                              return null
                            }
                            const needsRemoveUpdate =
                              action === 'remove' && !snapshot?.remove
                            const unavailable =
                              Boolean(unavailableReason) ||
                              pending ||
                              needsRemoveUpdate ||
                              (action === 'recreate' && !snapshot?.recreate) ||
                              (action === 'start' &&
                                !stopped.includes(state)) ||
                              (action === 'stop' && stopped.includes(state))
                            return (
                              <DropdownMenuItem
                                key={key}
                                disabled={unavailable}
                                variant={
                                  action === 'remove'
                                    ? 'destructive'
                                    : 'default'
                                }
                                onSelect={() =>
                                  action === 'start'
                                    ? void controls.run(container, action)
                                    : setSelected({
                                        container,
                                        action,
                                        repull: true,
                                      })
                                }
                              >
                                <Icon aria-hidden='true' />
                                {needsRemoveUpdate && !unavailableReason
                                  ? `${label} (update agent)`
                                  : label}
                              </DropdownMenuItem>
                            )
                          }
                        )}
                      </DropdownMenuContent>
                    </DropdownMenu>
                  </TableCell>
                </TableRow>
              )
            })}
            {!rows ? (
              <RecordTableSkeletonRows
                columns={Object.keys(columns).length + 1}
              />
            ) : (
              rows.length === 0 && (
                <TableRow>
                  <TableCell
                    colSpan={Object.keys(columns).length + 1}
                    className='py-12 text-center whitespace-normal text-muted-foreground'
                  >
                    <span className='sticky start-2 block max-w-[calc(100cqw-1rem)]'>
                      No containers reported for this server.
                    </span>
                  </TableCell>
                </TableRow>
              )
            )}
          </TableBody>
        </Table>
      </div>
      <InventoryPagination {...pagination} label='Docker container pages' />
      {snapshot?.limited && (
        <Alert>
          <AlertDescription>
            Showing the first 500 containers on this server.
          </AlertDescription>
        </Alert>
      )}
      <ConfirmDialog
        open={Boolean(selected)}
        onOpenChange={(open) => {
          if (!open) setSelected(undefined)
        }}
        onCloseAutoFocus={(event) => {
          if (actionTrigger.current?.isConnected) {
            event.preventDefault()
            actionTrigger.current.focus()
          }
        }}
        title={
          selected
            ? `${confirmation?.label} ${selected.container.name || 'container'}?`
            : 'Container action'
        }
        description={
          selected?.action === 'recreate' && selected.repull
            ? 'Docker will pull the configured image and replace the container. Mounted volumes are kept. Changes in the container’s writable layer will be lost.'
            : (confirmation?.description ?? '')
        }
        contentClassName={
          selected?.action === 'recreate'
            ? 'max-w-[calc(100%-1rem)] grid-cols-[minmax(0,1fr)] p-4 sm:max-w-lg sm:p-6'
            : undefined
        }
        confirmText={confirmation?.label}
        destructive={
          selected?.action === 'remove' || selected?.action === 'recreate'
        }
        confirmDisabled={
          selected?.action === 'recreate' &&
          !selected.repull &&
          !snapshot?.recreate_local
        }
        icon={confirmation?.icon}
        onConfirm={() => {
          if (!selected) return
          void controls.run(
            selected.container,
            selected.action,
            selected.repull
          )
          setSelected(undefined)
        }}
      >
        {selected?.action === 'recreate' && snapshot?.recreate_local && (
          <div className='flex items-center justify-between gap-3'>
            <Label htmlFor='container-repull'>Re-pull image</Label>
            <Switch
              id='container-repull'
              checked={selected.repull}
              onCheckedChange={(repull) => setSelected({ ...selected, repull })}
            />
          </div>
        )}
      </ConfirmDialog>
    </section>
  )
}

function ContainerAddresses({
  addresses = [],
}: {
  addresses?: Container['addresses']
}) {
  if (!addresses.length) return '—'
  const ips = [...new Set(addresses.map(({ ip }) => ip))]
  return (
    <ul className='grid gap-1'>
      {ips.map((ip) => (
        <li key={ip}>{ip}</li>
      ))}
    </ul>
  )
}

function Ports({ ports = [] }: { ports?: Container['ports'] }) {
  const bindings = [
    ...new Set(
      ports.map(({ ip, port, protocol }) => {
        const host = ip.replace(/^\[|\]$/g, '')
        const address = host.toLowerCase().replace(/^::ffff:/, '')
        const label =
          protocol && protocol !== 'tcp' ? `${port}/${protocol}` : `${port}`
        if (
          !address ||
          ['0.0.0.0', '::', '::1'].includes(address) ||
          address.startsWith('127.')
        )
          return label

        const binding = host.includes(':') ? `[${host}]` : host
        return `${binding}:${label}`
      })
    ),
  ]
  if (!bindings.length) return '—'
  return (
    <div className='grid gap-1'>
      {bindings.map((port) => (
        <span key={port}>{port}</span>
      ))}
    </div>
  )
}
