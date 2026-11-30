import { useState } from 'react'

const pageSize = 10

export function useInventoryPage<T>(items: T[] | undefined) {
  const [preferredPage, setPage] = useState(1)
  const pageCount = Math.max(1, Math.ceil((items?.length ?? 0) / pageSize))
  const page = Math.min(preferredPage, pageCount)
  if (items && preferredPage !== page) setPage(page)

  const start = (page - 1) * pageSize
  return {
    rows: items?.slice(start, start + pageSize),
    pagination: { page, pageCount, setPage },
  }
}
