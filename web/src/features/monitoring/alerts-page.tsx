import { Badge } from '@/components/ui/badge'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { AlertSettingsDrawer } from './alert-settings'
import type { LiveClient } from './api'
import {
  ResourceTable,
  Title,
  type RecordTableSubscription,
} from './components'
import type { Page, Selection, Snapshot } from './model'

export function AlertsPage({
  snapshot,
  selection,
  recordList,
  live,
  navigate,
}: {
  snapshot?: Snapshot
  selection: Selection
  recordList: Omit<RecordTableSubscription, 'statuses'>
  live?: LiveClient
  navigate: (page: Page, selection?: Selection) => void
}) {
  const agent = selection.agent?.toLowerCase()
  const servers = snapshot?.server_options ?? []
  return (
    <>
      <Title title='Alerts' actions={<AlertSettingsDrawer live={live} />} />
      <ResourceTable
        className='alert-records'
        alwaysPaginate
        filter={{ label: 'Source', all: 'All sources' }}
        subscription={{ ...recordList, statuses: ['SERVER', 'UPTIME'] }}
        extraFilters={
          <Select
            value={agent ?? 'all'}
            onValueChange={(value) =>
              navigate('alerts', { agent: value === 'all' ? undefined : value })
            }
          >
            <SelectTrigger
              aria-label='Filter by server'
              className='max-w-[min(18rem,100%)]'
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value='all'>All servers</SelectItem>
              {agent && !servers.some((server) => server.id === agent) && (
                <SelectItem value={agent}>Selected server</SelectItem>
              )}
              {servers.map((server) => (
                <SelectItem
                  key={server.id}
                  value={server.id}
                  className='wrap-anywhere'
                >
                  {server.name}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        }
        columns={['Timestamp', 'Alert message', 'Source']}
        rows={snapshot?.alerts?.map((alert) => ({
          key: String(alert.id),
          status: alert.source,
          searchable: alert.message,
          cells: [
            <time
              className='font-semibold text-foreground/75 tabular-nums dark:text-foreground/80'
              dateTime={alert.created_at}
            >
              {alert.timestamp}
            </time>,
            <div>
              {alert.message}
              <div className='mt-1 text-xs text-muted-foreground @min-[30rem]/records:hidden'>
                <span className='sr-only'>Source </span>
                {alert.source}
              </div>
            </div>,
            <Badge
              variant='secondary'
              className='h-auto max-w-full wrap-anywhere whitespace-normal'
            >
              {alert.source}
            </Badge>,
          ],
        }))}
        empty={
          agent
            ? 'No alerts recorded for this server.'
            : 'No alerts recorded yet.'
        }
        error={!live ? 'Waiting for the live connection.' : undefined}
      />
    </>
  )
}
