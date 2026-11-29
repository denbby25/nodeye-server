import { ChevronLeft, ChevronRight } from 'lucide-react'
import { IconButton } from '@/components/action-button'

export function CursorPagination({
  page,
  hasNext,
  busy,
  loadingDirection,
  onPrevious,
  onNext,
}: {
  page: number
  hasNext: boolean
  busy: boolean
  loadingDirection?: 'previous' | 'next' | null
  onPrevious: () => void
  onNext: () => void
}) {
  return (
    <nav
      aria-label='Table pagination'
      className='flex items-center justify-between gap-4 py-2'
    >
      <p className='text-sm text-muted-foreground' aria-live='polite'>
        Page {page}
      </p>
      <div className='flex items-center gap-2'>
        <IconButton
          label='Previous page'
          icon={ChevronLeft}
          variant='outline'
          loading={loadingDirection === 'previous'}
          disabled={page === 1 || busy}
          onClick={onPrevious}
        />
        <IconButton
          label='Next page'
          icon={ChevronRight}
          variant='outline'
          loading={loadingDirection === 'next'}
          disabled={!hasNext || busy}
          onClick={onNext}
        />
      </div>
    </nav>
  )
}
