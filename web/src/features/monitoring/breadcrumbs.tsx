import { monitoringPath } from '@/config/monitoring'
import { ChevronRight } from 'lucide-react'
import type { Page } from './model'

export type Crumb = {
  label: string
  page?: Page
}

export function Breadcrumbs({
  items,
  navigate,
}: {
  items: Crumb[]
  navigate: (page: Page) => void
}) {
  return (
    <nav aria-label='Breadcrumb' className='min-w-0'>
      <ol className='flex min-w-0 flex-wrap items-center gap-1.5 text-sm'>
        {items.map((item, index) => {
          const current = index === items.length - 1
          return (
            <li
              key={`${item.page ?? item.label}-${index}`}
              className={
                current
                  ? 'flex min-w-0 items-center gap-1.5'
                  : 'hidden min-w-0 items-center gap-1.5 sm:flex'
              }
            >
              {index > 0 && (
                <ChevronRight
                  aria-hidden='true'
                  className='hidden size-3.5 shrink-0 text-muted-foreground sm:block'
                />
              )}
              {current || !item.page ? (
                <span
                  aria-current={current ? 'page' : undefined}
                  className='min-w-0 font-medium wrap-anywhere text-foreground'
                >
                  {item.label}
                </span>
              ) : (
                <a
                  href={monitoringPath(`/${item.page}`)}
                  className='min-w-0 rounded-sm wrap-anywhere text-muted-foreground hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none'
                  onClick={(event) => {
                    if (
                      event.metaKey ||
                      event.ctrlKey ||
                      event.shiftKey ||
                      event.altKey
                    )
                      return
                    event.preventDefault()
                    navigate(item.page!)
                  }}
                >
                  {item.label}
                </a>
              )}
            </li>
          )
        })}
      </ol>
    </nav>
  )
}
