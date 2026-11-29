import { HardDrive } from 'lucide-react'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { SectionHeading } from './components'
import { bytes, memoryPercentage, percentage, type Filesystem } from './model'

const measurements = Object.entries({
  Capacity: (disk: Filesystem) => bytes(disk.capacity),
  Used: (disk: Filesystem) => bytes(disk.used),
  Available: (disk: Filesystem) => bytes(disk.available),
  Usage: (disk: Filesystem) => percentage(memoryPercentage(disk)),
})

export function ServerStorage({ filesystems }: { filesystems?: Filesystem[] }) {
  const rows = filesystems?.map((disk, index) => ({
    key: `${disk.path}-${index}`,
    path: disk.path || 'Unknown mount',
    metrics: measurements.map(([label, measure]) => [label, measure(disk)]),
  }))

  return (
    <section aria-labelledby='server-storage' className='grid min-w-0 gap-3'>
      <SectionHeading id='server-storage' icon={HardDrive}>
        Mounted storage
      </SectionHeading>
      {rows?.length ? (
        <>
          <ul
            aria-label='Mounted storage metrics'
            className='grid min-w-0 gap-2 @min-[36rem]/content:hidden'
          >
            {rows.map(({ key, path, metrics }) => (
              <li
                key={key}
                className='grid min-w-0 gap-2 rounded-lg border bg-card p-3 text-sm'
              >
                <h3 className='font-medium wrap-anywhere'>{path}</h3>
                <dl className='grid gap-1'>
                  {metrics.map(([label, value]) => (
                    <div
                      key={label}
                      className='flex flex-wrap justify-between gap-x-2'
                    >
                      <dt className='text-muted-foreground'>{label}</dt>
                      <dd className='tabular-nums'>{value}</dd>
                    </div>
                  ))}
                </dl>
              </li>
            ))}
          </ul>
          <div className='hidden min-w-0 rounded-lg border @min-[36rem]/content:block [&_[data-slot=table-container]]:rounded-lg'>
            <Table aria-label='Mounted storage metrics' className='table-fixed'>
              <TableHeader className='bg-muted/45'>
                <TableRow>
                  <TableHead scope='col' className='w-[35%]'>
                    Mount path
                  </TableHead>
                  {measurements.map(([label]) => (
                    <TableHead key={label} scope='col' className='text-end'>
                      {label}
                    </TableHead>
                  ))}
                </TableRow>
              </TableHeader>
              <TableBody>
                {rows.map(({ key, path, metrics }) => (
                  <TableRow key={key}>
                    <TableCell className='wrap-anywhere whitespace-normal'>
                      {path}
                    </TableCell>
                    {metrics.map(([label, value]) => (
                      <TableCell key={label} className='text-end tabular-nums'>
                        {value}
                      </TableCell>
                    ))}
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        </>
      ) : (
        <p className='rounded-lg border px-4 py-8 text-center text-sm text-muted-foreground'>
          No mounted storage reported for this server.
        </p>
      )}
    </section>
  )
}
