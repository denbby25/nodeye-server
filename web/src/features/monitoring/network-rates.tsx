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
  const receive = decimalByteRate(rates.receive_rate)
  const transmit = decimalByteRate(rates.transmit_rate)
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
          className='size-3 shrink-0 text-(--monitoring-danger-text)'
          aria-hidden='true'
        />
        <span className='truncate'>
          <span className='sr-only'>Receive </span>
          {receive}
        </span>
      </span>
      <span className='inline-flex max-w-full min-w-0 items-center gap-0.5'>
        <ArrowUp
          className='size-3 shrink-0 text-(--monitoring-success-text)'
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
