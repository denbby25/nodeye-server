import { ArrowDown, ArrowUp } from 'lucide-react'
import { cn } from '@/lib/utils'
import { decimalByteRate, type Server } from './model'

export function NetworkRates({
  rates,
  stacked = false,
}: {
  rates: Server['network_rates']
  stacked?: boolean
}) {
  if (rates?.receive_rate == null && rates?.transmit_rate == null) return '—'
  return (
    <NetworkTraffic
      receive={decimalByteRate(rates.receive_rate)}
      transmit={decimalByteRate(rates.transmit_rate)}
      stacked={stacked}
    />
  )
}

export function NetworkTraffic({
  receive,
  transmit,
  stacked = false,
}: {
  receive?: string
  transmit?: string
  stacked?: boolean
}) {
  if (receive == null || transmit == null) return '—'
  return (
    <div
      className={cn(
        'flex gap-x-2 gap-y-1 tabular-nums',
        stacked
          ? 'flex-col items-end [&>span>svg]:order-last'
          : 'flex-wrap items-center'
      )}
      title={`Receive ${receive}, transmit ${transmit}`}
    >
      <span className='inline-flex max-w-full min-w-0 items-center gap-0.5'>
        <ArrowDown
          className='size-3 shrink-0 text-[var(--monitoring-danger-text,var(--destructive))]'
          aria-hidden='true'
        />
        <span className='truncate'>
          <span className='sr-only'>Receive </span>
          {receive}
        </span>
      </span>
      <span className='inline-flex max-w-full min-w-0 items-center gap-0.5'>
        <ArrowUp
          className='size-3 shrink-0 text-[var(--monitoring-success-text,var(--color-green-700))] dark:text-[var(--monitoring-success-text,var(--color-green-300))]'
          aria-hidden='true'
        />
        <span className='truncate'>
          <span className='sr-only'>Transmit </span>
          {transmit}
        </span>
      </span>
    </div>
  )
}
