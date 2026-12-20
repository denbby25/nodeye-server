import { monitoring } from '@/config/monitoring'
import {
  Activity as ActivityIcon,
  Server as ServerIcon,
  Star,
} from 'lucide-react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Skeleton } from '@/components/ui/skeleton'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { ActionButton, IconButton } from '@/components/action-button'
import type { LiveClient } from './api'
import { Title } from './components'
import { panelClass, tabClass, tabListClass } from './detail-tabs'
import { DockerInventory } from './docker-inventory'
import { DockerRegistry } from './docker-registry'
import type { Page, Selection, Server, Snapshot } from './model'
import { PruneDockerSection } from './prune-docker'
import { ServerContainers } from './server-containers'
import { ServerDashboard } from './server-dashboard'
import { AutoUpdatesForm } from './update-settings'
import { useCommand } from './use-command'
import type { ContainerActions } from './use-container-actions'

const inventoryTabs = [
  ['images', 'Images'],
  ['volumes', 'Volumes'],
  ['networks', 'Networks'],
] as const
const tabs = [
  ['overview', 'Overview'],
  ['containers', 'Containers'],
  ...inventoryTabs,
  ['registry', 'Registry'],
  ['settings', 'Settings'],
] as const

type DockerProps = {
  snapshot?: Snapshot
  selection: Selection
  live?: LiveClient
  containerActions: ContainerActions
  navigate: (page: Page, selection?: Selection) => void
}

export function DockerPage({
  snapshot,
  selection,
  live,
  containerActions,
  navigate,
}: DockerProps) {
  const servers = snapshot?.server_options
  const selected = snapshot?.docker_agent ?? undefined
  const item = snapshot?.servers?.find(({ id }) => id === selected)
  const isFavorite = Boolean(
    selected && selected === snapshot?.favorite_docker_agent
  )
  const command = useCommand(live)

  function toggleFavorite() {
    if (!selected) return
    if (selection.agent?.toLowerCase() !== selected) {
      navigate('docker', { ...selection, agent: selected })
    }
    void command.run(
      { op: 'save_docker_favorite', agent: selected, favorite: !isFavorite },
      isFavorite ? 'Favorite server cleared.' : 'Favorite server saved.'
    )
  }

  return (
    <>
      <header className='flex min-w-0 flex-wrap items-start justify-between gap-3'>
        <div className='min-w-0'>
          <Title title='Docker' />
          <p className='text-muted-foreground'>
            {monitoring.dockerDescription}
          </p>
        </div>
        <Button
          variant='outline'
          size='sm'
          disabled={!live}
          onClick={() => containerActions.activity.show()}
        >
          <ActivityIcon aria-hidden='true' />
          Docker events
          {containerActions.activity.runningCount > 0 && (
            <Badge>{containerActions.activity.runningCount}</Badge>
          )}
        </Button>
      </header>
      {!servers ? (
        <Skeleton
          className='h-16 w-full max-w-sm'
          aria-label='Loading servers'
        />
      ) : servers.length === 0 ? (
        <div className='grid justify-items-start gap-2 rounded-lg border p-4'>
          <p className='text-sm text-muted-foreground'>No servers enrolled.</p>
          <ActionButton
            icon={ServerIcon}
            variant='outline'
            onClick={() => navigate('servers')}
          >
            View servers
          </ActionButton>
        </div>
      ) : (
        <Card
          className='overview-tile monitoring-tone gap-4 py-4'
          data-tone='info'
        >
          <CardHeader className='px-4'>
            <CardTitle className='flex flex-wrap items-center gap-2'>
              <ServerIcon
                className='size-4 text-(--monitoring-info-text)'
                aria-hidden='true'
              />
              <h2>Server</h2>
            </CardTitle>
          </CardHeader>
          <CardContent className='min-w-0 px-4'>
            <div className='flex min-w-0 items-center gap-2'>
              <Select
                value={selected ?? ''}
                onValueChange={(agent) =>
                  navigate('docker', { ...selection, agent })
                }
              >
                <SelectTrigger
                  aria-label='Server'
                  className='h-auto min-h-9 min-w-0 flex-[0_1_22rem] text-start whitespace-normal *:data-[slot=select-value]:line-clamp-none *:data-[slot=select-value]:wrap-anywhere'
                >
                  <SelectValue placeholder='Select a server' />
                </SelectTrigger>
                <SelectContent>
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
              <IconButton
                icon={Star}
                label='Favorite server'
                aria-pressed={isFavorite}
                variant='outline'
                className='size-9 shrink-0 aria-pressed:[&_svg]:fill-current'
                disabled={!selected || !live}
                loading={command.busy}
                onClick={toggleFavorite}
              />
            </div>
          </CardContent>
        </Card>
      )}
      {item || servers ? (
        <DockerDetails
          key={item?.id}
          item={item}
          snapshot={snapshot}
          selection={selection}
          live={live}
          containerActions={containerActions}
          navigate={navigate}
        />
      ) : null}
      {item && (
        <footer className='min-w-0 border-t pt-4 text-sm text-muted-foreground'>
          Docker version{' '}
          <span className='font-medium text-foreground'>
            {item.host?.engine || '—'}
          </span>
        </footer>
      )}
    </>
  )
}

function DockerDetails({
  item,
  snapshot,
  selection,
  live,
  containerActions,
  navigate,
}: DockerProps & { item?: Server }) {
  const tab = tabs.find(([value]) => value === selection.tab)?.[0] ?? 'overview'

  return (
    <Tabs
      value={tab}
      activationMode='manual'
      onValueChange={(value) =>
        navigate('docker', {
          ...selection,
          tab: value === 'overview' ? undefined : value,
        })
      }
      className='min-w-0 gap-4'
    >
      <TabsList aria-label='Docker resources' className={tabListClass}>
        {tabs.map(([value, label]) => (
          <TabsTrigger
            key={value}
            value={value}
            className={tabClass}
            disabled={!item && value !== 'registry'}
          >
            {label}
          </TabsTrigger>
        ))}
      </TabsList>
      <TabsContent value='overview' className={panelClass}>
        {tab === 'overview' && item && (
          <ServerDashboard
            view='docker'
            item={item}
            snapshot={snapshot}
            live={live}
            selection={selection}
            onRangeChange={(range) =>
              navigate('docker', { ...selection, range })
            }
          />
        )}
      </TabsContent>
      <TabsContent value='containers' className={panelClass}>
        {tab === 'containers' && item && (
          <ServerContainers
            snapshot={snapshot}
            serverOnline={item.online}
            controls={containerActions}
            openLogs={(container) =>
              navigate('docker', {
                agent: container.agent,
                container: container.id,
              })
            }
          />
        )}
      </TabsContent>
      {inventoryTabs.map(([kind]) => (
        <TabsContent key={kind} value={kind} className={panelClass}>
          {tab === kind && item && (
            <DockerInventory
              kind={kind}
              agent={item.id}
              live={live}
              activity={containerActions.activity}
              revision={snapshot?.docker_inventory_revision}
              fresh={
                Boolean(live) &&
                item.online &&
                snapshot?.chart?.docker_available === true
              }
            />
          )}
        </TabsContent>
      ))}
      <TabsContent value='registry' className={panelClass}>
        {tab === 'registry' && <DockerRegistry live={live} />}
      </TabsContent>
      <TabsContent value='settings' className={panelClass}>
        {tab === 'settings' && item && (
          <DockerSettings item={item} snapshot={snapshot} live={live} />
        )}
      </TabsContent>
      {!item &&
        tab !== 'registry' &&
        Boolean(snapshot?.server_options?.length) && (
          <Skeleton className='h-44' aria-label='Loading Docker metrics' />
        )}
    </Tabs>
  )
}

function DockerSettings({
  item,
  live,
  snapshot,
}: Pick<DockerProps, 'live' | 'snapshot'> & { item: Server }) {
  return (
    <div className='grid min-w-0 gap-4'>
      <Card>
        <CardHeader>
          <CardTitle>
            <h2>Container updates</h2>
          </CardTitle>
        </CardHeader>
        <CardContent className='min-w-0'>
          {snapshot?.auto_updates ? (
            <AutoUpdatesForm
              key={JSON.stringify(snapshot.auto_updates)}
              agent={item.id}
              settings={snapshot.auto_updates}
              containers={snapshot.containers ?? []}
              timeZone={snapshot.time_zone}
              live={live}
            />
          ) : (
            <Skeleton
              className='h-24'
              aria-label='Loading container update settings'
            />
          )}
        </CardContent>
      </Card>
      <PruneDockerSection
        item={item}
        live={live}
        unavailable={
          !live
            ? 'Waiting for the console connection.'
            : !item.online
              ? 'The agent is offline.'
              : snapshot?.prune !== true
                ? 'Update the agent to prune Docker.'
                : snapshot.chart?.docker_available !== true
                  ? 'Docker inventory is unavailable on this server.'
                  : undefined
        }
      />
    </div>
  )
}
