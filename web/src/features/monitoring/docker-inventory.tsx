import { useEffect, useMemo, useRef, useState } from 'react'
import { Download, RefreshCw } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { cn } from '@/lib/utils'
import { Alert, AlertDescription } from '@/components/ui/alert'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { ActionButton, IconButton } from '@/components/action-button'
import { ApiError, createRequestId, type LiveClient } from './api'
import {
  RecordTableSkeletonRows,
  Status,
  TruncatedValue,
  recordTableFrame,
} from './components'
import { InventoryPagination } from './inventory-pagination'
import { bytes } from './model'
import type { DockerActivityController } from './use-docker-activity'
import { useInventoryPage } from './use-inventory-page'

type Kind = 'volumes' | 'images' | 'networks'
type Inventory = {
  items: {
    id: string
    name: string
    mountpoint?: string | null
    driver: string
    scope: string
    size: number | null
    containers?: string[]
    pools?: { subnet: string | null }[]
    update_available?: boolean
    unused?: boolean | null
  }[]
  limited: boolean
}

function resourceKey(item: Inventory['items'][number]) {
  return JSON.stringify([item.id, item.name])
}

const cell = 'align-top wrap-anywhere whitespace-normal'
const sizeCell = 'text-right tabular-nums whitespace-nowrap'
const volumeWidths = [
  'w-[22%]',
  'w-[25%] @min-[46rem]/content:w-auto',
  'w-[19%]',
  'w-[12%] @min-[46rem]/content:w-22',
  'w-[12%] @min-[46rem]/content:w-18',
  'w-[10%] @min-[46rem]/content:w-26',
]
const networkWidths = ['w-[32%]', 'w-[14%]', 'w-[12%]', 'w-[42%]']
const imageWidths = ['w-[40%]', '', '', 'w-20 text-end']

export function DockerInventory({
  kind,
  agent,
  live,
  activity,
  fresh,
  revision,
}: {
  kind: Kind
  agent: string
  live?: LiveClient
  activity: DockerActivityController
  fresh: boolean
  revision?: string | null
}) {
  const [inventory, setInventory] = useState<Inventory | null>()
  const [error, setError] = useState('')
  const [pulling, setPulling] = useState<string>()
  const [refreshKey, setRefreshKey] = useState(0)
  const liveRef = useRef(live)
  useEffect(() => {
    liveRef.current = live
  }, [live])
  useEffect(() => {
    if (!live) return
    const client = live
    let active = true
    let reported = false
    let timer: ReturnType<typeof setTimeout>
    async function refresh() {
      try {
        const result = await client.request<Inventory | null>({
          op: 'docker_inventory',
          agent,
          kind,
        })
        if (active) {
          setInventory(result)
          setError('')
          reported = false
        }
      } catch (error) {
        if (active) {
          setError(
            error instanceof Error
              ? error.message
              : 'Docker inventory is unavailable.'
          )
          if (!reported) notify.error(error)
          reported = true
        }
      } finally {
        if (active) timer = setTimeout(() => void refresh(), 10_000)
      }
    }
    void refresh()
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [agent, kind, live, revision, refreshKey])

  async function pull(item: Inventory['items'][number]) {
    if (!live || pulling || !fresh || !item.update_available) return
    const requestId = createRequestId()
    setPulling(resourceKey(item))
    activity.begin({
      id: requestId,
      agent,
      resource: 'image',
      action: 'pull',
      name: item.name || 'untagged image',
    })
    try {
      await notify.promise(
        (async () => {
          const deadline = Date.now() + 310_000
          const wait = () => new Promise((resolve) => setTimeout(resolve, 1000))
          let id: string | undefined
          while (!id && Date.now() < deadline) {
            const client = liveRef.current
            if (!client) {
              await wait()
              continue
            }
            try {
              id = (
                await client.request<{ id: string }>(
                  {
                    op: 'pull_image',
                    agent,
                    image: item.id,
                    tag: item.name,
                  },
                  requestId
                )
              ).id
            } catch (error) {
              if (error instanceof ApiError) throw error
              await wait()
            }
          }
          if (!id) throw new Error('The image pull could not be confirmed.')
          activity.accept(id)
          while (Date.now() < deadline) {
            const client = liveRef.current
            if (!client) {
              await wait()
              continue
            }
            let statuses: { state: string; message?: string }[]
            try {
              statuses = await client.request<
                { state: string; message?: string }[]
              >({
                op: 'operation_status',
                ids: [id],
              })
            } catch (error) {
              if (error instanceof ApiError) throw error
              await wait()
              continue
            }
            const [status] = statuses
            if (status?.state === 'succeeded') {
              activity.finish(id)
              setRefreshKey((value) => value + 1)
              return
            }
            if (status && status.state !== 'pending') {
              throw new Error(
                status.message || 'The image pull could not be confirmed.'
              )
            }
            await wait()
          }
          throw new Error('The image pull could not be confirmed.')
        })(),
        { loading: 'Pulling Docker image…', success: 'Docker image pulled.' }
      )
    } catch (error) {
      activity.finish(
        requestId,
        error instanceof Error ? error.message : undefined
      )
    } finally {
      setPulling(undefined)
    }
  }

  const images = kind === 'images'
  const volumes = kind === 'volumes'
  const networks = kind === 'networks'
  const columns = images
    ? ['Image', 'Image ID', 'Size', 'Actions']
    : volumes
      ? ['Name', 'Path', 'Containers', 'Driver', 'Scope', 'Used Size']
      : ['Name', 'Driver', 'Scope', 'Subnet']
  const items = inventory?.items
  const orderedItems = useMemo(
    () =>
      images && items
        ? [...items].sort(
            (first, second) =>
              Number(second.unused === true) - Number(first.unused === true)
          )
        : items,
    [images, items]
  )
  const { rows, pagination } = useInventoryPage(orderedItems)
  const widths = volumes ? volumeWidths : networks ? networkWidths : imageWidths
  const heading = `Docker ${kind}`
  const loading = Boolean(live) && inventory === undefined && !error
  return (
    <section aria-label={heading} className='grid min-w-0 gap-3'>
      <div className={recordTableFrame}>
        <Table
          aria-label={heading}
          aria-busy={loading}
          scrollLabel={`${heading} table`}
          className={volumes ? 'min-w-[48rem]' : undefined}
        >
          <TableHeader>
            <TableRow>
              {columns.map((column, index) => (
                <TableHead
                  key={column}
                  scope='col'
                  className={cn(
                    'whitespace-normal',
                    (column === 'Size' || column === 'Used Size') && 'text-end',
                    widths[index]
                  )}
                >
                  {column}
                </TableHead>
              ))}
            </TableRow>
          </TableHeader>
          <TableBody>
            {loading ? (
              <RecordTableSkeletonRows columns={columns.length} />
            ) : rows?.length ? (
              rows.map((item) => (
                <TableRow key={resourceKey(item)}>
                  <TableCell className={`${cell} font-medium`}>
                    <div className='flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1'>
                      <span className='max-w-full min-w-0'>
                        {item.name || (images ? '—' : item.id)}
                      </span>
                      {images && item.unused === true && (
                        <Status tone='warning' showDot={false}>
                          Unused
                        </Status>
                      )}
                    </div>
                  </TableCell>
                  {volumes && (
                    <TableCell className={cell}>
                      {item.mountpoint || '—'}
                    </TableCell>
                  )}
                  {volumes && (
                    <TableCell className={cell}>
                      {item.containers?.length ? (
                        <ul>
                          {item.containers.map((name) => (
                            <li key={name}>{name}</li>
                          ))}
                        </ul>
                      ) : (
                        'None'
                      )}
                    </TableCell>
                  )}
                  <TableCell className={cell}>
                    {images ? (
                      <TruncatedValue>{item.id}</TruncatedValue>
                    ) : (
                      item.driver || '—'
                    )}
                  </TableCell>
                  <TableCell className={cn(cell, images && sizeCell)}>
                    {images ? bytes(item.size ?? 0) : item.scope || '—'}
                  </TableCell>
                  {images && (
                    <TableCell className='py-1 text-end align-top'>
                      {(item.update_available ||
                        pulling === resourceKey(item)) && (
                        <IconButton
                          icon={Download}
                          label={`Pull update for ${item.name || 'untagged image'}`}
                          size='icon'
                          className='size-8 max-w-full'
                          loading={pulling === resourceKey(item)}
                          disabled={!live || !fresh || Boolean(pulling)}
                          onClick={() => void pull(item)}
                        />
                      )}
                    </TableCell>
                  )}
                  {volumes && (
                    <TableCell className={cn(cell, sizeCell)}>
                      {bytes(item.size ?? 0)}
                    </TableCell>
                  )}
                  {networks && (
                    <TableCell className={`${cell} tabular-nums`}>
                      <NetworkSubnets pools={item.pools} />
                    </TableCell>
                  )}
                </TableRow>
              ))
            ) : (
              <TableRow>
                <TableCell
                  colSpan={columns.length}
                  className='py-12 text-center whitespace-normal text-muted-foreground'
                >
                  <div className='sticky start-2 flex max-w-[calc(100cqw-1rem)] flex-col items-center gap-3'>
                    {error ? (
                      <>
                        <span role='status'>{error}</span>
                        <ActionButton
                          icon={RefreshCw}
                          variant='outline'
                          onClick={() => {
                            setError('')
                            setRefreshKey((value) => value + 1)
                          }}
                        >
                          Try again
                        </ActionButton>
                      </>
                    ) : (
                      `No ${kind} reported for this server.`
                    )}
                  </div>
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </div>
      <InventoryPagination {...pagination} label={`${heading} pages`} />
      {error && Boolean(rows?.length) && (
        <Alert>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      {inventory?.limited && (
        <Alert>
          <AlertDescription>
            Showing up to {inventory.items.length}{' '}
            {images ? 'image entries' : kind}.
          </AlertDescription>
        </Alert>
      )}
    </section>
  )
}

function NetworkSubnets({
  pools = [],
}: Pick<Inventory['items'][number], 'pools'>) {
  const subnets = new Set(
    pools.flatMap(({ subnet }) => (subnet ? [subnet] : []))
  )
  if (!subnets.size) return '—'
  return (
    <ul className='grid gap-1'>
      {[...subnets].map((subnet) => (
        <li key={subnet}>{subnet}</li>
      ))}
    </ul>
  )
}
