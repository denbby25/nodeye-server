import { useState } from 'react'
import { format, parseISO } from 'date-fns'
import { CalendarDays, Check, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Calendar } from '@/components/ui/calendar'
import { Label } from '@/components/ui/label'
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'

const hours = clockOptions(24)
const minutes = clockOptions(60)

function clockOptions(count: number) {
  return Array.from({ length: count }, (_, value) =>
    String(value).padStart(2, '0')
  )
}

export function AuditDateFilter({
  bound,
  value,
  localDate,
  onChange,
}: {
  bound: 'from' | 'to'
  value?: string
  localDate?: string
  onChange: (value?: string) => void
}) {
  const [open, setOpen] = useState(false)
  const [date, setDate] = useState<Date>()
  const [hour, setHour] = useState('00')
  const [minute, setMinute] = useState('00')
  const label = bound === 'from' ? 'From' : 'To'
  const time = value?.replace('T', ' ')
  const display = time ? `${label} ${time}` : label
  const today = localDate ? parseISO(localDate) : new Date()

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next)
        if (!next) return
        setDate(value ? parseISO(value.slice(0, 10)) : undefined)
        setHour(value?.slice(11, 13) ?? (bound === 'from' ? '00' : '23'))
        setMinute(value?.slice(14, 16) ?? (bound === 'from' ? '00' : '59'))
      }}
    >
      <PopoverTrigger asChild>
        <Button
          variant='outline'
          aria-label={`Date and time ${bound}${time ? ` ${time}` : ''}`}
          className='h-auto min-h-9 max-w-full whitespace-normal'
        >
          <CalendarDays />
          <span>{display}</span>
        </Button>
      </PopoverTrigger>
      <PopoverContent
        aria-label={`Date and time ${bound}`}
        align='end'
        collisionPadding={6}
        className='max-h-(--radix-popover-content-available-height) w-auto max-w-[calc(100vw-1rem)] overflow-y-auto p-2'
      >
        <Calendar
          className='max-w-full p-1 [--cell-size:min(2rem,11vw)] sm:p-3 [&_button[data-day]]:text-xs [&_button[data-day]]:tabular-nums'
          mode='single'
          selected={date}
          onSelect={setDate}
          today={today}
          defaultMonth={date ?? today}
          formatters={{
            formatCaption: (date) => format(date, 'MMM yyyy'),
            formatWeekdayName: (date) => format(date, 'EEEEE'),
          }}
        />
        <div className='grid grid-cols-2 gap-2 border-t pt-2'>
          <div className='grid gap-1.5'>
            <Label htmlFor={`audit-${bound}-hour`}>Hour</Label>
            <Select value={hour} onValueChange={setHour}>
              <SelectTrigger
                id={`audit-${bound}-hour`}
                className='w-full gap-1 px-2 tabular-nums [&>svg]:size-3'
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {hours.map((value) => (
                  <SelectItem key={value} value={value}>
                    {value}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <div className='grid gap-1.5'>
            <Label htmlFor={`audit-${bound}-minute`}>Minute</Label>
            <Select value={minute} onValueChange={setMinute}>
              <SelectTrigger
                id={`audit-${bound}-minute`}
                className='w-full gap-1 px-2 tabular-nums [&>svg]:size-3'
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {minutes.map((value) => (
                  <SelectItem key={value} value={value}>
                    {value}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        </div>
        <div className='mt-2 flex flex-wrap justify-between gap-2 border-t pt-2'>
          <Button
            variant='ghost'
            size='sm'
            onClick={() => {
              onChange(undefined)
              setOpen(false)
            }}
          >
            <X />
            Clear
          </Button>
          <Button
            size='sm'
            disabled={!date}
            onClick={() => {
              if (!date) return
              onChange(`${format(date, 'yyyy-MM-dd')}T${hour}:${minute}`)
              setOpen(false)
            }}
          >
            <Check />
            Apply
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  )
}
