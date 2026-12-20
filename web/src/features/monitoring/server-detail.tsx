import { useEffect, useRef, type MouseEvent, type ReactNode } from 'react'
import { monitoring, monitoringPath } from '@/config/monitoring'
import {
  ArrowLeft,
  ArrowDown,
  ArrowUp,
  Bot,
  Clock3,
  Cpu,
  Globe,
  Layers,
  MemoryStick,
  Server as ServerIcon,
  Terminal,
  type LucideIcon,
} from 'lucide-react'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/skeleton'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { ServerInstallation } from './agent-installation'
import { AgentVersion } from './agent-version'
import type { LiveClient } from './api'
import { Status } from './components'
import { panelClass, tabClass, tabListClass } from './detail-tabs'
import {
  bytes,
  hostUptime,
  serverStatus,
  type Page,
  type Selection,
  type Server,
  type Snapshot,
} from './model'
import { ServerDashboard } from './server-dashboard'
import { ServerProcesses } from './server-processes'
import { ServerStorage } from './server-storage'

const serverTabs = [
  ['dashboard', 'Dashboard'],
  ['processes', 'Processes'],
  ['storage', 'Storage'],
  ['temperatures', 'Temperatures'],
  ['settings', 'Settings'],
] as const
export function ServerDetailPage({
  item,
  snapshot,
  selection,
  navigate,
  live,
  actions,
}: {
  item?: Server
  snapshot?: Snapshot
  selection: Selection
  navigate: (page: Page, selection?: Selection) => void
  live?: LiveClient
  actions?: ReactNode
}) {
  const heading = useRef<HTMLHeadingElement>(null)
  useEffect(() => {
    heading.current?.focus({ preventScroll: true })
  }, [])

  function follow(event: MouseEvent<HTMLAnchorElement>, page: Page) {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    event.preventDefault()
    navigate(page)
  }

  const tab =
    selection.tab === 'installation'
      ? 'settings'
      : (serverTabs.find(([value]) => value === selection.tab)?.[0] ??
        'dashboard')
  const metrics = snapshot?.detail?.metrics
  const traffic = snapshot?.grpc_traffic
  const swap = metrics?.swap
  const address = metrics?.addresses?.[0]?.address ?? item?.ip_address
  const hostFacts: { label: string; value: ReactNode; icon: LucideIcon }[] = [
    { label: 'Hostname', value: item?.host?.name, icon: ServerIcon },
    { label: 'Operating system', value: item?.host?.os, icon: Terminal },
    { label: 'Logical CPUs', value: item?.host?.cpus, icon: Cpu },
    {
      label: 'Installed memory',
      value: metrics?.memory && bytes(metrics.memory.capacity),
      icon: MemoryStick,
    },
    {
      label: 'Agent',
      value: (
        <AgentVersion
          version={item?.agent_version}
          serverVersion={snapshot?.version}
        />
      ),
      icon: Bot,
    },
    {
      label: 'Uptime',
      value: hostUptime(metrics?.uptime_seconds),
      icon: Clock3,
    },
    {
      label: 'IP address',
      value: address,
      icon: Globe,
    },
    {
      label: 'Swap used',
      value:
        swap &&
        (swap.capacity
          ? `${bytes(swap.used)} of ${bytes(swap.capacity)}`
          : 'No swap configured'),
      icon: Layers,
    },
  ]
  if (traffic) {
    hostFacts.push(
      {
        label: 'Traffic received',
        value: bytes(traffic.received_bytes),
        icon: ArrowDown,
      },
      { label: 'Traffic sent', value: bytes(traffic.sent_bytes), icon: ArrowUp }
    )
  }
  return (
    <div className='grid min-w-0 gap-6'>
      <header className='grid min-w-0 gap-3'>
        <Button asChild variant='ghost' size='sm' className='-ms-2 w-fit'>
          <a
            href={monitoringPath('/servers')}
            onClick={(event) => follow(event, 'servers')}
          >
            <ArrowLeft aria-hidden='true' />
            All servers
          </a>
        </Button>
        <div className='flex min-w-0 flex-wrap items-start justify-between gap-3'>
          <div className='grid min-w-0 flex-[1_1_16rem] gap-2'>
            <div className='flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2'>
              <h1
                ref={heading}
                tabIndex={-1}
                className='min-w-0 text-2xl font-bold tracking-tight wrap-anywhere outline-none'
              >
                {item?.name ?? 'Server details'}
              </h1>
              {item && <Status>{serverStatus(item)}</Status>}
            </div>
          </div>
          {item && (
            <div className='ms-auto flex max-w-full min-w-0 flex-wrap justify-end gap-2'>
              {actions}
            </div>
          )}
        </div>
      </header>

      {!item &&
        (snapshot ? (
          <Alert>
            <AlertDescription>
              This server is no longer available.
            </AlertDescription>
          </Alert>
        ) : (
          <Skeleton
            className='h-44 w-full'
            aria-label='Loading server details'
          />
        ))}
      {item && (
        <Tabs
          value={tab}
          onValueChange={(value) =>
            navigate('servers', {
              ...selection,
              tab: value === 'dashboard' ? undefined : value,
            })
          }
          activationMode='manual'
          className='min-w-0 gap-4'
        >
          <TabsList aria-label='Server details' className={tabListClass}>
            {serverTabs.map(([value, label]) => (
              <TabsTrigger key={value} value={value} className={tabClass}>
                {label}
              </TabsTrigger>
            ))}
          </TabsList>
          <TabsContent value='dashboard' className={panelClass}>
            {tab === 'dashboard' && (
              <div className='grid min-w-0 gap-6'>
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
                      <h2>Host information</h2>
                    </CardTitle>
                  </CardHeader>
                  <CardContent className='grid min-w-0 gap-4 px-4'>
                    <dl className='grid min-w-0 gap-x-4 gap-y-4 @min-[20rem]/content:grid-cols-2 @min-[55rem]/content:grid-cols-4'>
                      {hostFacts.map(({ label, value, icon: Icon }) => (
                        <div
                          key={label}
                          className='flex min-w-0 items-start gap-2.5'
                        >
                          <span
                            className='overview-icon monitoring-tone'
                            data-tone='info'
                          >
                            <Icon className='size-4' aria-hidden='true' />
                          </span>
                          <div className='grid min-w-0 gap-0.5'>
                            <dt className='text-xs text-muted-foreground'>
                              {label}
                            </dt>
                            <dd className='text-sm font-medium wrap-anywhere'>
                              {value ?? '—'}
                            </dd>
                          </div>
                        </div>
                      ))}
                    </dl>
                  </CardContent>
                </Card>
                <ServerDashboard
                  item={item}
                  snapshot={snapshot}
                  live={live}
                  selection={selection}
                  onRangeChange={(value) =>
                    navigate('servers', {
                      ...selection,
                      range:
                        value === 'live' && !monitoring.hosted
                          ? undefined
                          : value,
                    })
                  }
                />
              </div>
            )}
          </TabsContent>
          <TabsContent value='processes' className={panelClass}>
            {tab === 'processes' && (
              <ServerProcesses
                agent={item.id}
                online={item.online}
                live={live}
              />
            )}
          </TabsContent>
          <TabsContent value='storage' className={panelClass}>
            <ServerStorage
              agent={item.id}
              online={item.online}
              live={live}
              filesystems={metrics?.filesystems}
            />
          </TabsContent>
          <TabsContent value='temperatures' className={panelClass}>
            {tab === 'temperatures' && (
              <ServerDashboard
                item={item}
                snapshot={snapshot}
                live={live}
                selection={selection}
                view='temperatures'
                onRangeChange={(value) =>
                  navigate('servers', {
                    ...selection,
                    range:
                      value === 'live' && !monitoring.hosted
                        ? undefined
                        : value,
                  })
                }
              />
            )}
          </TabsContent>
          <TabsContent value='settings' className={panelClass}>
            <div className='grid min-w-0 gap-4'>
              <Card>
                <CardContent className='min-w-0'>
                  <ServerInstallation
                    key={item.id}
                    agent={item.id}
                    origin={snapshot?.origin}
                    live={live}
                  />
                </CardContent>
              </Card>
            </div>
          </TabsContent>
        </Tabs>
      )}
    </div>
  )
}
