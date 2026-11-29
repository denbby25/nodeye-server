import { useEffect, useMemo, useState } from 'react'
import { Download, HardDrive, Layers, Network } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Skeleton } from '@/components/ui/skeleton'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { IconButton } from '@/components/action-button'
import type { LiveClient } from './api'
import { SectionHeading, Status, TruncatedValue } from './components'
import { InventoryPagination } from './inventory-pagination'
import { bytes } from './model'
import { useInventoryPage } from './use-inventory-page'

type Kind = 'volumes' | 'images' | 'networks'
const inventoryIcons = { volumes: HardDrive, images: Layers, networks: Network }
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

const cell = 'py-2.5 align-top whitespace-normal wrap-anywhere'
const sizeCell = 'text-right tabular-nums'
const wideVolumeMetadata = 'hidden @min-[26rem]/content:table-cell'
const volumeWidths = [
  'w-[25%] @min-[26rem]/content:w-[22%]',
  'w-[28%] @min-[26rem]/content:w-[25%] @min-[46rem]/content:w-auto',
  'w-[25%] @min-[26rem]/content:w-[19%]',
  `${wideVolumeMetadata} w-[12%] @min-[46rem]/content:w-22`,
  `${wideVolumeMetadata} w-[12%] @min-[46rem]/content:w-18`,
  'w-[22%] @min-[26rem]/content:w-[10%] @min-[46rem]/content:w-26',
]
const wideNetworkMetadata = 'hidden @min-[34rem]/content:table-cell'
const networkWidths = [
  'w-1/2 @min-[34rem]/content:w-[32%]',
  `${wideNetworkMetadata} w-[14%]`,
  `${wideNetworkMetadata} w-[12%]`,
  'w-1/2 @min-[34rem]/content:w-[42%]',
]

export function DockerInventory({
  kind,
  agent,
  live,
  fresh,
  revision,
}: {
  kind: Kind
  agent: string
  live?: LiveClient
  fresh: boolean
  revision?: string | null
}) {
  const [inventory, setInventory] = useState<Inventory | null>()
  const [error, setError] = useState('')
  const [pulling, setPulling] = useState<string>()
  const [refreshKey, setRefreshKey] = useState(0)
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
    setPulling(resourceKey(item))
    try {
      await notify.promise(
        (async () => {
          const { id } = await live.request<{ id: string }>({
            op: 'pull_image',
            agent,
            image: item.id,
            tag: item.name,
          })
          const deadline = Date.now() + 310_000
          while (Date.now() < deadline) {
            const [status] = await live.request<
              { state: string; message?: string }[]
            >({
              op: 'operation_status',
              ids: [id],
            })
            if (status?.state === 'succeeded') {
              setRefreshKey((value) => value + 1)
              return
            }
            if (status && status.state !== 'pending') {
              throw new Error(
                status.message || 'The image pull could not be confirmed.'
              )
            }
            await new Promise((resolve) => setTimeout(resolve, 1000))
          }
          throw new Error('The image pull could not be confirmed.')
        })(),
        { loading: 'Pulling Docker image…', success: 'Docker image pulled.' }
      )
    } catch {
      // The notification reports the failure.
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
  const padding = images || volumes ? 'px-1.5 sm:px-3' : 'px-3'
  const wideImageId = 'hidden @min-[35rem]/content:table-cell'
  const heading = `Docker ${kind}`
  return (
    <section aria-label={heading} className='grid min-w-0 gap-3'>
      <div className='flex min-w-0 flex-wrap items-center justify-between gap-2'>
        <SectionHeading icon={inventoryIcons[kind]}>{heading}</SectionHeading>
        {inventory && (!fresh || error) && (
          <span className='text-xs text-muted-foreground'>
            Last reported inventory
          </span>
        )}
      </div>
      {error && (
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
      <div className='min-w-0 rounded-lg border'>
        <Table aria-label={heading} className='table-fixed'>
          <TableHeader className='bg-muted/45'>
            <TableRow>
              {columns.map((column, index) => (
                <TableHead
                  key={column}
                  scope='col'
                  aria-label={column === 'Actions' ? column : undefined}
                  className={`${padding} ${cell} ${column === 'Size' || column === 'Used Size' ? sizeCell : ''} ${
                    volumes
                      ? volumeWidths[index]
                      : networks
                        ? networkWidths[index]
                        : column === 'Actions'
                          ? 'w-[21%] text-end @min-[35rem]/content:w-16'
                          : index === 0
                            ? 'w-[52%] @min-[35rem]/content:w-[40%]'
                            : index === 1
                              ? wideImageId
                              : ''
                  }`}
                >
                  {column !== 'Actions' && column}
                </TableHead>
              ))}
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows?.length ? (
              rows.map((item) => (
                <TableRow key={resourceKey(item)}>
                  <TableCell className={`${padding} ${cell} font-medium`}>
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
                    {images && (
                      <div className='mt-1 text-xs font-normal text-muted-foreground @min-[35rem]/content:hidden'>
                        <span className='sr-only'>Image ID </span>
                        <TruncatedValue>{item.id}</TruncatedValue>
                      </div>
                    )}
                    {!images && (item.driver || item.scope) && (
                      <div
                        className={`mt-1 text-xs font-normal text-muted-foreground ${volumes ? '@min-[26rem]/content:hidden' : '@min-[34rem]/content:hidden'}`}
                      >
                        {item.driver && <div>Driver {item.driver}</div>}
                        {item.scope && <div>Scope {item.scope}</div>}
                      </div>
                    )}
                  </TableCell>
                  {volumes && (
                    <TableCell className={`${padding} ${cell} text-xs`}>
                      {item.mountpoint || '—'}
                    </TableCell>
                  )}
                  {volumes && (
                    <TableCell className={`${padding} ${cell}`}>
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
                  <TableCell
                    className={`${padding} ${cell} ${images ? `${wideImageId} text-xs` : volumes ? wideVolumeMetadata : wideNetworkMetadata}`}
                  >
                    {images ? (
                      <TruncatedValue>{item.id}</TruncatedValue>
                    ) : (
                      item.driver || '—'
                    )}
                  </TableCell>
                  <TableCell
                    className={`${padding} ${cell} ${images ? sizeCell : volumes ? wideVolumeMetadata : wideNetworkMetadata}`}
                  >
                    {images ? bytes(item.size ?? 0) : item.scope || '—'}
                  </TableCell>
                  {images && (
                    <TableCell className='p-1 text-end align-top'>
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
                    <TableCell className={`${padding} ${cell} ${sizeCell}`}>
                      {bytes(item.size ?? 0)}
                    </TableCell>
                  )}
                  {networks && (
                    <TableCell className={`${padding} ${cell} tabular-nums`}>
                      <NetworkSubnets pools={item.pools} />
                    </TableCell>
                  )}
                </TableRow>
              ))
            ) : (
              <TableRow>
                <TableCell
                  colSpan={columns.length}
                  className={`${padding} ${cell} py-8 text-center text-muted-foreground`}
                >
                  {live && inventory === undefined && !error ? (
                    <Skeleton
                      className='mx-auto h-5 w-32 max-w-full'
                      aria-label={`Loading ${kind}`}
                    />
                  ) : (
                    `No ${kind} reported for this server.`
                  )}
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </div>
      <InventoryPagination {...pagination} label={`${heading} pages`} />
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
