import { Fragment } from 'react'
import { ChevronLeft, ChevronRight } from 'lucide-react'
import { Button } from '@/components/ui/button'

export function InventoryPagination({
  page,
  pageCount,
  setPage,
  label,
  disabled = false,
}: {
  page: number
  pageCount: number
  setPage: (page: number) => void
  label: string
  disabled?: boolean
}) {
  if (pageCount === 0) return null

  const pageNumbers =
    pageCount <= 7
      ? Array.from({ length: pageCount }, (_, index) => index + 1)
      : [...new Set([1, page - 1, page, page + 1, pageCount])].filter(
          (number) => number >= 1 && number <= pageCount
        )

  return (
    <nav
      aria-label={label}
      className='flex min-w-0 flex-wrap items-center justify-between gap-2'
    >
      <span className='text-sm font-medium tabular-nums' aria-live='polite'>
        Page {page} of {pageCount}
      </span>
      {pageCount > 1 && (
        <div className='ms-auto flex min-w-0 flex-wrap items-center justify-end gap-1.5'>
          <Button
            type='button'
            variant='outline'
            size='icon'
            className='size-8'
            aria-label='Previous page'
            disabled={disabled || page === 1}
            onClick={() => setPage(page - 1)}
          >
            <ChevronLeft aria-hidden='true' />
          </Button>
          {pageNumbers.map((number, index) => (
            <Fragment key={number}>
              {index > 0 && number - pageNumbers[index - 1] > 1 && (
                <span aria-hidden='true' className='px-1 text-muted-foreground'>
                  …
                </span>
              )}
              <Button
                type='button'
                variant={number === page ? 'default' : 'outline'}
                size='sm'
                className='min-w-8 px-2 tabular-nums'
                aria-label={`Page ${number}`}
                aria-current={number === page ? 'page' : undefined}
                disabled={disabled}
                onClick={() => setPage(number)}
              >
                {number}
              </Button>
            </Fragment>
          ))}
          <Button
            type='button'
            variant='outline'
            size='icon'
            className='size-8'
            aria-label='Next page'
            disabled={disabled || page === pageCount}
            onClick={() => setPage(page + 1)}
          >
            <ChevronRight aria-hidden='true' />
          </Button>
        </div>
      )}
    </nav>
  )
}
