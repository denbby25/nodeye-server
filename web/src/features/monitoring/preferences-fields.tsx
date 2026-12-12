import { useState } from 'react'
import { Check, ChevronsUpDown } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import type { LiveClient } from './api'
import { formDialogContent, formDialogHeader } from './components'

export function RetentionField({
  id,
  label,
  value,
  error,
  disabled,
  onChange,
}: {
  id: string
  label: string
  value: string
  error: boolean
  disabled: boolean
  onChange: (value: string) => void
}) {
  return (
    <div className='grid min-w-0 gap-2'>
      <Label htmlFor={id}>{label}</Label>
      <Input
        id={id}
        type='number'
        min={1}
        max={36500}
        step={1}
        value={value}
        disabled={disabled}
        aria-invalid={error}
        aria-describedby={error ? `${id}-error` : undefined}
        onChange={(event) => onChange(event.target.value)}
      />
      {error && (
        <p id={`${id}-error`} className='text-sm text-destructive'>
          Enter a whole number from 1 to 36,500.
        </p>
      )}
    </div>
  )
}

export function TimezoneSelect({
  value,
  onChange,
  live,
  disabled,
}: {
  value: string
  onChange: (zone: string) => void
  live?: LiveClient
  disabled: boolean
}) {
  const [open, setOpen] = useState(false)
  const [search, setSearch] = useState('')
  const [zones, setZones] = useState<string[]>()
  const [loading, setLoading] = useState(false)
  const matches = zones?.filter((zone) =>
    zone
      .toLowerCase()
      .replaceAll('_', ' ')
      .includes(search.trim().toLowerCase().replaceAll('_', ' '))
  )

  function changeOpen(next: boolean) {
    setOpen(next)
    setSearch('')
    if (!next || !live || zones || loading) return
    setLoading(true)
    void live
      .request<string[]>({ op: 'time_zones' })
      .then((values) => {
        setZones(['UTC', ...values.filter((zone) => zone !== 'UTC').sort()])
      })
      .catch(() => notify.error(new Error('Could not load timezones.')))
      .finally(() => setLoading(false))
  }

  return (
    <Dialog open={open} onOpenChange={changeOpen}>
      <DialogTrigger asChild>
        <Button
          id='general-time-zone'
          type='button'
          variant='outline'
          disabled={disabled || !live}
          className='h-auto min-h-9 w-full max-w-sm justify-between text-start whitespace-normal'
        >
          <span className='min-w-0 wrap-anywhere'>{value}</span>
          <ChevronsUpDown aria-hidden='true' />
        </Button>
      </DialogTrigger>
      <DialogContent
        className={`${formDialogContent} min-w-0 grid-rows-[auto_auto_minmax(0,1fr)] gap-3`}
      >
        <DialogHeader className={formDialogHeader}>
          <DialogTitle>Choose a timezone</DialogTitle>
          <DialogDescription>Search by region or city.</DialogDescription>
        </DialogHeader>
        <Input
          type='search'
          aria-label='Search timezones'
          placeholder='Search timezones'
          value={search}
          onChange={(event) => setSearch(event.target.value)}
          autoComplete='off'
        />
        <div
          className='grid max-h-[min(50dvh,20rem)] min-w-0 gap-1 overflow-y-auto'
          aria-label='Timezones'
        >
          {matches?.map((zone) => (
            <Button
              key={zone}
              type='button'
              variant={zone === value ? 'secondary' : 'ghost'}
              aria-pressed={zone === value}
              className='h-auto min-h-9 min-w-0 justify-start text-start wrap-anywhere whitespace-normal'
              onClick={() => {
                onChange(zone)
                setOpen(false)
              }}
            >
              {zone === value && <Check aria-hidden='true' />}
              {zone}
            </Button>
          ))}
          {(!matches || matches.length === 0) && (
            <p
              role='status'
              className='px-2 py-2 text-sm text-muted-foreground'
            >
              {loading
                ? 'Loading timezones…'
                : matches
                  ? 'No matching timezones.'
                  : 'Timezones are unavailable.'}
            </p>
          )}
        </div>
      </DialogContent>
    </Dialog>
  )
}
