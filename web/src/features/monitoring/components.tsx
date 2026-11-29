import {
  lazy,
  Suspense,
  useRef,
  useState,
  type ComponentProps,
  type ReactNode,
} from 'react'
import { Search, X, type LucideIcon } from 'lucide-react'
import { cn } from '@/lib/utils'
import { Badge } from '@/components/ui/badge'
import { Input } from '@/components/ui/input'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import {
  Sheet,
  SheetClose,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
} from '@/components/ui/sheet'
import { Skeleton } from '@/components/ui/skeleton'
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
import { ActionButton } from '@/components/action-button'
import { CursorPagination } from '@/components/cursor-pagination'

export const formDialogContent =
  'max-h-[calc(100dvh-1.5rem)] max-w-[calc(100%-24px)] p-[min(1rem,16px)] sm:p-6'
export const formDialogHeader = 'pe-6 text-start'
export const formDialogFooter = 'monitoring-drawer-footer mt-4 flex-wrap'
export const formSheetContent =
  'grid h-dvh w-full grid-rows-[auto_minmax(0,1fr)] gap-0 sm:max-w-xl'
export const formSheetHeader =
  'max-h-[45dvh] overflow-y-auto border-b px-4 py-3 pe-12 sm:px-6 sm:pe-12'
export const formSheetBody = 'px-4 py-4 sm:px-6'
export const formSheetFooter =
  'monitoring-drawer-footer mt-0 max-h-[38dvh] flex-row flex-wrap justify-end overflow-y-auto border-t bg-card px-4 py-3 sm:px-6'

export function Title({
  title,
  description,
  actions,
}: {
  title: string
  description?: string
  actions?: ReactNode
}) {
  return (
    <div className='flex flex-wrap items-center justify-between gap-3'>
      <div className='min-w-0'>
        <h1 className='text-2xl font-bold tracking-tight'>{title}</h1>
        {description && <p className='text-muted-foreground'>{description}</p>}
      </div>
      {actions}
    </div>
  )
}

export function SectionHeading({
  children,
  icon: Icon,
  id,
}: {
  children: string
  icon: LucideIcon
  id?: string
}) {
  return (
    <h2 id={id} className='flex min-w-0 items-center gap-2 font-semibold'>
      <Icon
        className='size-4 shrink-0 text-muted-foreground'
        aria-hidden='true'
      />
      <span className='min-w-0 wrap-anywhere'>{children}</span>
    </h2>
  )
}

export function TruncatedValue({ children }: { children: string }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span
          tabIndex={0}
          className='block truncate rounded-sm focus-visible:outline-2 focus-visible:outline-ring'
        >
          {children}
        </span>
      </TooltipTrigger>
      <TooltipContent className='max-w-[min(32rem,calc(100vw-2rem))] wrap-anywhere'>
        {children}
      </TooltipContent>
    </Tooltip>
  )
}

const statusTones = new Map([
  ...[
    'active',
    'connected',
    'healthy',
    'live',
    'online',
    'resolved',
    'running',
    'succeeded',
    'up',
  ].map((state) => [state, 'success'] as const),
  ...[
    'muted',
    'silenced',
    'paused',
    'reconnecting',
    'restarting',
    'unhealthy',
    'unused',
  ].map((state) => [state, 'warning'] as const),
  ...[
    'dead',
    'down',
    'exited',
    'failed',
    'offline',
    'open',
    'rejected',
    'stopped',
    'unavailable',
  ].map((state) => [state, 'danger'] as const),
  ...[
    'connecting',
    'created',
    'initializing',
    'pending',
    'removing',
    'starting',
  ].map((state) => [state, 'info'] as const),
])

export function Status({
  children,
  showDot = true,
  tone,
}: {
  children: string
  showDot?: boolean
  tone?: 'success' | 'warning' | 'danger' | 'info'
}) {
  return (
    <Badge
      className={cn(
        'monitoring-status monitoring-tone max-w-full justify-start whitespace-normal capitalize',
        tone && 'rounded-full'
      )}
      variant='outline'
      data-tone={tone ?? statusTones.get(children.toLowerCase())}
    >
      {showDot && (
        <span
          aria-hidden='true'
          className='size-1.5 shrink-0 rounded-full bg-current'
        />
      )}
      <span className='min-w-0 [overflow-wrap:anywhere]'>{children}</span>
    </Badge>
  )
}

type Row = {
  key: string
  status: string
  searchable: string
  cells: ReactNode[]
  action?: ReactNode
}

export type RecordTableSubscription = {
  search: string
  status: string
  statuses: string[]
  onFilters: (search: string, status: string) => void
  pagination: ComponentProps<typeof CursorPagination>
}

export function ResourceTable({
  columns,
  rows,
  empty,
  onSelect,
  className,
  scrollLabel,
  showActions = false,
  alwaysPaginate = false,
  extraFilters,
  filter = { label: 'Status', all: 'All statuses' },
  error,
  errorAction,
  renderCards,
  subscription,
}: {
  columns: string[]
  rows?: Row[]
  empty: string
  onSelect?: (id: string) => void
  className?: string
  scrollLabel?: string
  showActions?: boolean
  alwaysPaginate?: boolean
  extraFilters?: ReactNode
  filter?: { label: string; all: string }
  error?: string
  errorAction?: ReactNode
  renderCards?: (rows: Row[] | undefined, emptyMessage: string) => ReactNode
  subscription?: RecordTableSubscription
}) {
  const [localSearch, setSearch] = useState('')
  const [localStatus, setStatus] = useState('all')
  const [page, setPage] = useState(1)
  const search = subscription?.search ?? localSearch
  const status = subscription?.status ?? localStatus
  const statuses =
    subscription?.statuses ??
    [...new Set((rows || []).map((row) => row.status))].sort()
  const filtered = subscription
    ? rows
    : rows?.filter(
        (row) =>
          (status === 'all' || row.status === status) &&
          row.searchable.toLowerCase().includes(search.trim().toLowerCase())
      )
  const size = 10
  const active = Math.min(
    page,
    Math.max(1, Math.ceil((filtered?.length || 0) / size))
  )
  const visible = subscription
    ? rows
    : filtered?.slice((active - 1) * size, active * size)
  const pagination = subscription
    ? subscription.pagination
    : {
        page: active,
        busy: false,
        hasNext: active * size < (filtered?.length ?? 0),
        onPrevious: () => setPage(active - 1),
        onNext: () => setPage(active + 1),
      }
  const hasActions = showActions || rows?.some((row) => row.action)
  const columnCount = columns.length + (hasActions ? 1 : 0)
  const emptyMessage =
    search || status !== 'all' ? 'No records match these filters.' : empty
  const cellClass = (index: number) =>
    scrollLabel
      ? 'whitespace-nowrap'
      : cn(
          '[overflow-wrap:anywhere] whitespace-normal',
          index > 1 && 'hidden @min-[30rem]/records:table-cell'
        )
  function changeFilters(search: string, status: string) {
    if (subscription) {
      subscription.onFilters(search, status)
      return
    }
    setSearch(search)
    setStatus(status)
    setPage(1)
  }
  return (
    <div className={cn('@container/records grid min-w-0 gap-3', className)}>
      <div className='flex flex-wrap items-center justify-between gap-2'>
        <div className='relative w-full sm:w-64'>
          <Search
            aria-hidden='true'
            className='absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground'
          />
          <Input
            aria-label='Search records'
            placeholder='Search records…'
            className='ps-9'
            value={search}
            maxLength={subscription ? 256 : undefined}
            onChange={(event) => changeFilters(event.target.value, status)}
          />
        </div>
        <div className='ms-auto flex min-w-0 flex-wrap items-center justify-end gap-2'>
          <Select
            value={status}
            onValueChange={(value) => changeFilters(search, value)}
          >
            <SelectTrigger
              aria-label={`Filter by ${filter.label.toLowerCase()}`}
            >
              <SelectValue placeholder={filter.label} />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value='all'>{filter.all}</SelectItem>
              {statuses.map((value) => (
                <SelectItem className='capitalize' key={value} value={value}>
                  {value}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          {extraFilters}
        </div>
      </div>
      <div
        className={
          renderCards
            ? 'grid min-w-0 gap-3'
            : 'overflow-hidden rounded-md border [&_[data-slot=table]]:table-fixed'
        }
      >
        {renderCards ? (
          renderCards(visible, emptyMessage)
        ) : (
          <Table scrollLabel={scrollLabel}>
            <TableHeader>
              <TableRow>
                {columns.map((column, index) => (
                  <TableHead className={cellClass(index)} key={column}>
                    {column}
                  </TableHead>
                ))}
                {hasActions && (
                  <TableHead className='w-20 text-right whitespace-normal'>
                    Actions
                  </TableHead>
                )}
              </TableRow>
            </TableHeader>
            <TableBody>
              {error ? (
                <TableRow>
                  <TableCell
                    colSpan={columnCount}
                    className='py-12 text-center whitespace-normal text-muted-foreground'
                  >
                    <div className='flex flex-col items-center gap-3'>
                      <span role='status'>{error}</span>
                      {errorAction}
                    </div>
                  </TableCell>
                </TableRow>
              ) : !visible ? (
                Array.from({ length: 3 }, (_, index) => (
                  <TableRow key={index}>
                    <TableCell colSpan={columnCount}>
                      <Skeleton className='h-6 w-full' />
                    </TableCell>
                  </TableRow>
                ))
              ) : visible.length === 0 ? (
                <TableRow>
                  <TableCell
                    colSpan={columnCount}
                    className='py-12 text-center whitespace-normal text-muted-foreground'
                  >
                    <span
                      className={
                        scrollLabel
                          ? 'sticky start-2 block max-w-[calc(100cqi-1rem-2px)]'
                          : undefined
                      }
                    >
                      {emptyMessage}
                    </span>
                  </TableCell>
                </TableRow>
              ) : (
                visible.map((row) => (
                  <TableRow
                    key={row.key}
                    tabIndex={onSelect ? 0 : undefined}
                    className={onSelect ? 'cursor-pointer' : undefined}
                    onClick={(event) => {
                      if (
                        getSelection()?.toString() ||
                        (event.target as HTMLElement).closest(
                          'button, a, [data-actions]'
                        )
                      )
                        return
                      onSelect?.(row.key)
                    }}
                    onKeyDown={(event) => {
                      if (
                        event.currentTarget === event.target &&
                        ['Enter', ' '].includes(event.key)
                      ) {
                        event.preventDefault()
                        onSelect?.(row.key)
                      }
                    }}
                  >
                    {row.cells.map((cell, index) => (
                      <TableCell
                        className={cellClass(index)}
                        key={columns[index]}
                      >
                        {cell}
                      </TableCell>
                    ))}
                    {hasActions && (
                      <TableCell className='text-right' data-actions>
                        {row.action}
                      </TableCell>
                    )}
                  </TableRow>
                ))
              )}
            </TableBody>
          </Table>
        )}
        {(alwaysPaginate || pagination.page > 1 || pagination.hasNext) && (
          <div className='border-t px-2'>
            <CursorPagination {...pagination} />
          </div>
        )}
      </div>
    </div>
  )
}

export function Detail({
  title,
  description,
  close,
  children,
  actions,
}: {
  title: string
  description: string
  close: () => void
  children: ReactNode
  actions?: ReactNode
}) {
  const trigger = useRef<Element | null>(document.activeElement)
  const heading = useRef<HTMLHeadingElement>(null)
  return (
    <Sheet
      open
      onOpenChange={(open) => {
        if (!open) close()
      }}
    >
      <SheetContent
        className='w-full gap-0 overflow-hidden! sm:max-w-xl'
        onOpenAutoFocus={(event) => {
          if (!heading.current) return
          event.preventDefault()
          heading.current.focus({ preventScroll: true })
        }}
        onCloseAutoFocus={(event) => {
          if (
            trigger.current instanceof HTMLElement &&
            trigger.current.isConnected
          ) {
            event.preventDefault()
            trigger.current.focus()
          }
        }}
      >
        <SheetHeader className='max-h-[45dvh] shrink-0 overflow-y-auto border-b p-[min(1rem,24px)] sm:px-6'>
          <SheetTitle
            ref={heading}
            tabIndex={-1}
            className='pe-[min(2rem,40px)] text-lg [overflow-wrap:anywhere] outline-none'
          >
            {title}
          </SheetTitle>
          <SheetDescription>{description}</SheetDescription>
        </SheetHeader>
        <div
          role='region'
          aria-label='Details'
          tabIndex={0}
          className='monitoring-drawer-body min-h-0 flex-1 overflow-y-auto overscroll-contain'
        >
          <div className='grid min-w-0 gap-4 p-4 sm:p-6'>{children}</div>
        </div>
        <SheetFooter className='monitoring-drawer-footer mt-0 max-h-[38dvh] shrink-0 flex-row flex-wrap justify-end gap-[min(0.5rem,8px)] overflow-y-auto border-t bg-card px-[min(1rem,24px)] py-[min(0.75rem,16px)] sm:px-6'>
          <SheetClose asChild>
            <ActionButton icon={X} variant='outline'>
              Close
            </ActionButton>
          </SheetClose>
          {actions}
        </SheetFooter>
      </SheetContent>
    </Sheet>
  )
}

export function Facts({ items }: { items: [string, ReactNode][] }) {
  return (
    <dl className='grid min-w-0 grid-cols-1 gap-3 sm:grid-cols-2'>
      {items.map(([name, value]) => (
        <div className='min-w-0 [overflow-wrap:anywhere]' key={name}>
          <dt className='text-sm text-muted-foreground'>{name}</dt>
          <dd className='font-medium'>{value ?? '—'}</dd>
        </div>
      ))}
    </dl>
  )
}

const TrendChart = lazy(() => import('./trend'))

export function Trend(props: ComponentProps<typeof TrendChart>) {
  return (
    <Suspense fallback={<Skeleton className='h-48 w-full' />}>
      <TrendChart {...props} />
    </Suspense>
  )
}
