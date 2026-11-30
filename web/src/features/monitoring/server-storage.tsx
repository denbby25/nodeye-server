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
      <div className='min-w-0 rounded-lg border [&_[data-slot=table-container]]:rounded-lg'>
        <Table
          aria-label='Mounted storage metrics'
          scrollLabel='Mounted storage metrics'
          className='min-w-[48rem] table-fixed'
        >
          <TableHeader className='bg-muted/45'>
            <TableRow>
              <TableHead scope='col' className='w-[35%] whitespace-normal'>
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
            {rows?.length ? (
              rows.map(({ key, path, metrics }) => (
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
              ))
            ) : (
              <TableRow>
                <TableCell
                  colSpan={measurements.length + 1}
                  className='py-8 text-center whitespace-normal text-muted-foreground'
                >
                  <span className='sticky start-2 block max-w-[calc(100cqw-1rem)]'>
                    No mounted storage reported for this server.
                  </span>
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </div>
    </section>
  )
}
