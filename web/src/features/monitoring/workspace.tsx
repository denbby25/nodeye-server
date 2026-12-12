import { lazy, Suspense, useEffect, useState, type ReactNode } from 'react'
import { monitoring, monitoringPath } from '@/config/monitoring'
import {
  Activity,
  Boxes,
  ClipboardList,
  LayoutGrid,
  LogOut,
  RefreshCw,
  Server,
} from 'lucide-react'
import { getCookie } from '@/lib/cookies'
import { notify } from '@/lib/notifications'
import { useLayout, LayoutProvider } from '@/context/layout-provider'
import { useTheme } from '@/context/theme-provider'
import { Alert, AlertDescription } from '@/components/ui/alert'
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarInset,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarProvider,
  SidebarRail,
  useSidebar,
} from '@/components/ui/sidebar'
import { Skeleton } from '@/components/ui/skeleton'
import { ActionButton } from '@/components/action-button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { Header } from '@/components/layout/header'
import { ThemeSwitch } from '@/components/theme-switch'
import { AlertNotifications } from './alert-notifications'
import {
  createRequestId,
  type LiveClient,
  type LiveSession,
  type Operator,
} from './api'
import { Breadcrumbs, type Crumb } from './breadcrumbs'
import { Status } from './components'
import { DockerActivityDrawer } from './docker-activity'
import {
  containerLogsPath,
  type Page,
  type Selection,
  type Snapshot,
} from './model'
import { ConsolePages } from './pages'
import { ProfileDropdown, SidebarProfile } from './profile-dropdown'
import { recordChart } from './server-history'
import { useContainerActions } from './use-container-actions'
import { useDockerActivity } from './use-docker-activity'

const nav = [
  { page: 'overview', label: 'Overview', icon: LayoutGrid },
  { page: 'servers', label: 'Servers', icon: Server },
  { page: 'docker', label: 'Docker', icon: Boxes },
  { page: 'uptime', label: 'Uptime', icon: Activity },
  { page: 'audit-logs', label: 'Audit log', icon: ClipboardList },
] as const
const pageLabels: Record<Page, string> = {
  overview: 'Overview',
  servers: 'Servers',
  docker: 'Docker',
  uptime: 'Uptime',
  alerts: 'Alerts',
  'audit-logs': 'Audit log',
  account: 'Account',
  settings: 'Settings',
}
const connectionLabels = {
  connecting: 'Connecting',
  ready: 'Live',
  offline: 'Reconnecting',
} as const
const uuid = /^[\da-f]{8}(?:-[\da-f]{4}){3}-[\da-f]{12}$/i
const ContainerLogsPage = lazy(() => import('./container-logs'))

function readRoute(hasSettings: boolean): { page: Page; selection: Selection } {
  const path = location.pathname.slice(monitoring.basePath.length)
  const logs = /^\/containers\/([^/]+)\/logs\/?$/.exec(path)
  if (logs) {
    const agent = new URLSearchParams(location.search).get('agent')
    return {
      page: 'docker',
      selection: {
        agent: agent && uuid.test(agent) ? agent.toLowerCase() : undefined,
        container: logs[1].toLowerCase(),
      },
    }
  }
  const detail = /^\/servers\/([^/]+)\/?$/.exec(path)
  const routeSegment = path.slice(1).replace(/\/$/, '')
  const segment = routeSegment === 'audit-log' ? 'audit-logs' : routeSegment
  const page = detail
    ? 'servers'
    : (segment !== 'settings' || hasSettings) &&
        Object.hasOwn(pageLabels, segment)
      ? (segment as Page)
      : 'overview'
  const params = new URLSearchParams(location.search)
  params.delete('container')
  if (detail) {
    params.delete('interface')
    params.delete('probe')
  }
  const selection = Object.fromEntries(params) as Selection
  if (detail) selection.agent = detail[1]
  if (page === 'alerts' && selection.agent && !uuid.test(selection.agent))
    delete selection.agent
  return { page, selection }
}

export function Logo() {
  const { resolvedTheme } = useTheme()
  return (
    <img
      src={
        resolvedTheme === 'dark' ? monitoring.logoDark : monitoring.logoLight
      }
      width={36}
      height={36}
      alt=''
      className='size-9 shrink-0 rounded-md object-contain'
    />
  )
}

function Navigation({
  page,
  name,
  plan,
  version,
  navigate,
  onSignOut,
}: {
  page: Page
  name: string
  plan?: string
  version?: string
  navigate: (page: Page) => void
  onSignOut: () => void
}) {
  const { collapsible, variant } = useLayout()
  const { setOpenMobile } = useSidebar()
  function openPage(page: Page) {
    navigate(page)
    setOpenMobile(false)
  }
  function go(event: React.MouseEvent<HTMLAnchorElement>, page: Page) {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    event.preventDefault()
    openPage(page)
  }
  return (
    <Sidebar collapsible={collapsible} variant={variant}>
      <SidebarHeader>
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton size='lg' asChild>
              <a
                href={monitoringPath('/overview')}
                onClick={(event) => go(event, 'overview')}
              >
                <Logo />
                <div className='grid min-w-0 flex-1 text-start leading-tight'>
                  <span className='font-semibold'>{monitoring.name}</span>
                  {version && <span className='text-xs'>v{version}</span>}
                </div>
              </a>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarHeader>
      <SidebarContent>
        <SidebarGroup>
          <SidebarGroupLabel>Monitoring</SidebarGroupLabel>
          <SidebarGroupContent>
            <SidebarMenu>
              {nav.map(({ page: route, label, icon: Icon }) => (
                <SidebarMenuItem key={route}>
                  <SidebarMenuButton
                    isActive={page === route}
                    tooltip={label}
                    asChild
                  >
                    <a
                      href={monitoringPath(`/${route}`)}
                      aria-current={page === route ? 'page' : undefined}
                      onClick={(event) => go(event, route)}
                    >
                      <Icon aria-hidden='true' />
                      <span>{label}</span>
                    </a>
                  </SidebarMenuButton>
                </SidebarMenuItem>
              ))}
            </SidebarMenu>
          </SidebarGroupContent>
        </SidebarGroup>
      </SidebarContent>
      {plan !== undefined && (
        <SidebarFooter>
          <SidebarProfile
            name={name}
            plan={plan}
            onAccount={() => openPage('account')}
            onSignOut={onSignOut}
          />
        </SidebarFooter>
      )}
      <SidebarRail />
    </Sidebar>
  )
}

export type WorkspacePageProps = {
  snapshot?: Snapshot
  selection: Selection
  live?: LiveClient
  navigate: (page: Page, selection?: Selection) => void
}

export function Workspace({
  operator,
  signedOut,
  account,
  audit,
  settings,
  access,
  onLiveClose,
  openLive,
  getLiveSession,
  endSession,
  pushUrl,
}: {
  operator: Operator
  signedOut: () => void
  account: (snapshot: Snapshot | undefined, live?: LiveClient) => ReactNode
  audit: (snapshot: Snapshot | undefined, live?: LiveClient) => ReactNode
  settings?: (props: WorkspacePageProps) => ReactNode
  access?: {
    enabled: boolean
    plan?: string
    unavailable: (title: string) => ReactNode
  }
  onLiveClose?: (code: number) => void
  openLive: (
    proof: string | null,
    onOpen: () => void,
    onClose: (code: number) => void
  ) => LiveClient
  getLiveSession: () => Promise<LiveSession>
  endSession: () => Promise<void>
  pushUrl: (url: string) => void
}) {
  const hasSettings = Boolean(settings)
  const [route, setRoute] = useState(() => readRoute(hasSettings))
  const canMonitor = access?.enabled ?? true
  const monitoringPage = [
    'overview',
    'servers',
    'docker',
    'uptime',
    'alerts',
  ].includes(route.page)
  const [live, setLive] = useState<LiveClient>()
  const [connection, setConnection] = useState<
    'connecting' | 'ready' | 'offline'
  >('connecting')
  const [viewState, setViewState] = useState<{
    key: string
    server?: string
    data?: Snapshot
    error?: string
  }>()
  const [notificationStatus, setNotificationStatus] = useState<
    Pick<Snapshot, 'unread_alerts' | 'latest_alert_id' | 'time_zone'>
  >({})
  const [confirm, setConfirm] = useState(false)
  const [busy, setBusy] = useState(false)
  const [retry, setRetry] = useState(0)
  const [serverList, setServerList] = useState({
    search: '',
    status: 'all',
    cursors: [] as string[],
  })
  const [alertList, setAlertList] = useState(serverList)
  const [alertAgent, setAlertAgent] = useState<string>()
  const activity = useDockerActivity(live)
  const containerActions = useContainerActions(live, activity)
  const logContainer = route.selection.container
  const selectedAgent = route.selection.agent || undefined
  const agentFilter =
    selectedAgent && uuid.test(selectedAgent)
      ? selectedAgent.toLowerCase()
      : undefined
  const server =
    route.page === 'servers' && !logContainer ? agentFilter : undefined
  const alertsView = route.page === 'alerts'
  const dockerView = route.page === 'docker' && !logContainer
  if (alertsView && alertAgent !== agentFilter) {
    setAlertAgent(agentFilter)
    setAlertList((previous) => ({ ...previous, cursors: [] }))
  }
  const list = alertsView ? alertList : serverList
  const setList = alertsView ? setAlertList : setServerList
  const listView =
    alertsView || (route.page === 'servers' && !server && !logContainer)
  const filterSearch = list.search.trim()
  const subscriptionPage = route.page === 'audit-logs' ? 'account' : route.page
  const view = JSON.stringify({
    page: logContainer ? 'container_logs' : subscriptionPage,
    container: logContainer,
    agent: alertsView || dockerView || logContainer ? agentFilter : server,
    charts: server ? true : undefined,
    list: listView
      ? {
          search: filterSearch || undefined,
          status:
            !alertsView && list.status !== 'all'
              ? list.status.toLowerCase()
              : undefined,
          source: alertsView && list.status !== 'all' ? list.status : undefined,
          after: list.cursors.at(-1),
        }
      : undefined,
    probe:
      (server || route.page === 'uptime') &&
      route.selection.probe &&
      uuid.test(route.selection.probe)
        ? route.selection.probe.toLowerCase()
        : undefined,
  })
  const active = viewState?.key === view ? viewState : undefined
  const previousUptime: Snapshot | undefined =
    route.page === 'uptime' && viewState?.data?.probes
      ? {
          probes: viewState.data.probes,
          server_options: viewState.data.server_options,
          time_zone: viewState.data.time_zone,
        }
      : undefined
  const previousDocker =
    dockerView && viewState?.data && 'docker_agent' in viewState.data
      ? viewState.data
      : undefined
  const dockerSnapshot =
    previousDocker && agentFilter && previousDocker.docker_agent !== agentFilter
      ? {
          docker_agent: agentFilter,
          server_options: previousDocker.server_options,
          favorite_docker_agent: previousDocker.favorite_docker_agent,
        }
      : previousDocker
  const snapshot =
    active?.data ??
    (server && viewState?.server === server && !viewState.data?.docker_agent
      ? viewState.data
      : undefined) ??
    dockerSnapshot ??
    previousUptime
  const currentPlan = access
    ? (access.plan ?? viewState?.data?.plan_name ?? '')
    : undefined
  const serverName = server
    ? (
        snapshot?.servers?.find((item) => item.id === server.toLowerCase()) ??
        snapshot?.server_options?.find(
          (item) => item.id === server.toLowerCase()
        )
      )?.name
    : undefined
  const crumbs: Crumb[] = logContainer
    ? [
        { label: 'Overview', page: 'overview' },
        { label: 'Docker', page: 'docker' },
        { label: 'Container logs' },
      ]
    : route.page === 'overview'
      ? [{ label: 'Overview' }]
      : route.page === 'servers' && server
        ? [
            { label: 'Overview', page: 'overview' },
            { label: 'Servers', page: 'servers' },
            { label: serverName ?? 'Server' },
          ]
        : [
            { label: 'Overview', page: 'overview' },
            { label: pageLabels[route.page] },
          ]

  useEffect(() => {
    const pop = () => setRoute(readRoute(hasSettings))
    window.addEventListener('popstate', pop)
    return () => window.removeEventListener('popstate', pop)
  }, [hasSettings])

  useEffect(() => {
    if (!canMonitor) return
    let stopped = false
    let client: LiveClient
    let timer: ReturnType<typeof setTimeout>
    let delay = 500
    const reconnect = () => {
      if (stopped) return
      setLive(undefined)
      setConnection('offline')
      timer = setTimeout(() => void connect(), delay)
      delay = Math.min(delay * 2, 15_000)
    }
    async function connect() {
      try {
        const state = await getLiveSession()
        if (stopped) return
        if (!state.session) {
          signedOut()
          return
        }
        client = openLive(
          state.request_proof,
          () => {
            if (stopped) return
            delay = 500
            setLive(client)
            setConnection('ready')
          },
          (code) => {
            if (stopped) return
            if (code === 4401) signedOut()
            else {
              onLiveClose?.(code)
              reconnect()
            }
          }
        )
      } catch {
        reconnect()
      }
    }
    void connect()
    return () => {
      stopped = true
      clearTimeout(timer)
      client?.close()
    }
  }, [canMonitor, getLiveSession, onLiveClose, openLive, signedOut])

  useEffect(() => {
    if (!live) return
    const id = createRequestId()
    let active = true
    function receive(data: Snapshot) {
      const chartAgent = server ?? data.docker_agent ?? undefined
      setNotificationStatus({
        unread_alerts: data.unread_alerts,
        latest_alert_id: data.latest_alert_id,
        time_zone: data.time_zone,
      })
      setViewState((previous) => ({
        key: view,
        server: chartAgent,
        data: chartAgent
          ? {
              ...data,
              detail:
                data.detail ??
                (previous?.server === chartAgent &&
                Boolean(previous.data?.docker_agent) ===
                  Boolean(data.docker_agent)
                  ? previous.data?.detail
                  : undefined),
              live_frames: recordChart(
                previous?.server === chartAgent
                  ? (previous?.data?.live_frames ?? [])
                  : [],
                data.chart
              ),
            }
          : data,
      }))
    }
    const stop = live.listen((event) => {
      if (!('subscription' in event) || event.subscription !== id) return
      if (event.type === 'snapshot') receive(event.data as Snapshot)
      else
        setViewState((previous) => ({
          key: view,
          server,
          data: previous?.key === view ? previous.data : undefined,
          error: event.message,
        }))
    })
    function subscribe(client: LiveClient) {
      client
        .request<Snapshot>({ op: 'subscribe', view: JSON.parse(view) }, id)
        .then(
          (data) => {
            if (active) receive(data)
          },
          (error: Error) => {
            if (active) {
              setViewState((previous) => ({
                key: view,
                server,
                data:
                  server && previous?.server === server
                    ? previous.data
                    : undefined,
                error: error.message,
              }))
              notify.error(error)
            }
          }
        )
    }
    // Coalesce search input changes before replacing the active subscription.
    const timer =
      listView && filterSearch
        ? setTimeout(() => subscribe(live), 200)
        : undefined
    if (!timer) subscribe(live)
    return () => {
      active = false
      clearTimeout(timer)
      stop()
    }
  }, [live, view, retry, server, listView, filterSearch])

  function navigate(page: Page, selection: Selection = {}) {
    const { agent, container, ...rest } = selection
    const serverPath = page === 'servers' && agent
    const params = new URLSearchParams(
      Object.entries(serverPath ? rest : selection).filter(
        ([, value]) => value !== undefined
      )
    )
    const path = serverPath
      ? `/servers/${encodeURIComponent(agent)}`
      : `/${page}`
    const url =
      container && page === 'docker'
        ? containerLogsPath(container, agent)
        : monitoringPath(`${path}${params.size ? `?${params}` : ''}`)
    if (url !== location.pathname + location.search) {
      pushUrl(url)
      const sameServer =
        page === 'servers' &&
        route.page === page &&
        !container &&
        !logContainer &&
        agent &&
        agent === route.selection.agent
      const sameDocker =
        page === 'docker' && route.page === page && !container && !logContainer
      if (!sameServer && !sameDocker) window.scrollTo(0, 0)
    }
    setRoute({ page, selection })
  }

  async function logout() {
    if (busy) return
    setBusy(true)
    try {
      await notify.promise(endSession(), {
        loading: 'Signing out…',
        success: 'Signed out.',
      })
      signedOut()
    } catch {
      // Sonner reports the failure.
    } finally {
      setBusy(false)
    }
  }

  return (
    <LayoutProvider>
      <SidebarProvider
        defaultOpen={getCookie('sidebar_state') !== 'false'}
        className='admin-workspace'
      >
        <Navigation
          page={route.page}
          name={operator.name}
          plan={currentPlan}
          version={viewState?.data?.version}
          navigate={navigate}
          onSignOut={() => setConfirm(true)}
        />
        <SidebarInset className='@container/content min-w-0'>
          <Header className='h-auto min-h-16 [&>div]:min-h-16 [&>div]:flex-wrap [&>div]:py-3'>
            <Breadcrumbs items={crumbs} navigate={navigate} />
            <div className='ms-auto flex min-w-0 flex-wrap items-center gap-2'>
              {canMonitor && (
                <span role='status'>
                  <Status>{connectionLabels[connection]}</Status>
                </span>
              )}
              {canMonitor && (
                <AlertNotifications
                  live={live}
                  count={notificationStatus.unread_alerts}
                  latest={notificationStatus.latest_alert_id}
                  timeZone={notificationStatus.time_zone}
                  viewAll={() => navigate('alerts')}
                />
              )}
              <ThemeSwitch />
              <ProfileDropdown
                name={operator.name}
                plan={currentPlan}
                onAccount={() => navigate('account')}
                onSettings={settings ? () => navigate('settings') : undefined}
                onSignOut={() => setConfirm(true)}
              />
            </div>
          </Header>
          <main
            id='monitoring-main'
            aria-label={pageLabels[route.page]}
            className='flex min-w-0 flex-1 flex-col gap-4 px-4 pt-2 pb-6 sm:px-6'
          >
            {active?.error && (
              <Alert variant='destructive'>
                <AlertDescription className='flex flex-wrap items-center gap-2'>
                  {active.error}
                  <ActionButton
                    icon={RefreshCw}
                    variant='outline'
                    onClick={() => setRetry(retry + 1)}
                  >
                    Retry
                  </ActionButton>
                </AlertDescription>
              </Alert>
            )}
            {!canMonitor && monitoringPage ? (
              access?.unavailable(pageLabels[route.page])
            ) : logContainer ? (
              <Suspense
                fallback={
                  <Skeleton
                    className='h-64'
                    aria-label='Loading container logs'
                  />
                }
              >
                <ContainerLogsPage
                  key={`${route.selection.agent ?? ''}/${logContainer}`}
                  containerId={logContainer}
                  agent={route.selection.agent}
                  containers={snapshot?.containers}
                  timeZone={snapshot?.time_zone}
                  lookupFailed={Boolean(active?.error)}
                  live={live}
                  navigate={navigate}
                />
              </Suspense>
            ) : route.page === 'account' ? (
              account(snapshot, live)
            ) : route.page === 'audit-logs' ? (
              audit(snapshot, live)
            ) : route.page === 'settings' ? (
              settings?.({
                snapshot,
                selection: route.selection,
                live,
                navigate,
              })
            ) : (
              <ConsolePages
                key={route.page}
                page={route.page}
                selection={route.selection}
                snapshot={snapshot}
                live={live}
                navigate={navigate}
                containerActions={containerActions}
                recordList={{
                  search: list.search,
                  status: list.status,
                  onFilters: (search, status) =>
                    setList({ search, status, cursors: [] }),
                  pagination: {
                    page: list.cursors.length + 1,
                    hasNext: Boolean(
                      (!alertsView || live) && snapshot?.next_cursor
                    ),
                    busy:
                      !alertsView &&
                      !snapshot &&
                      !active?.error &&
                      Boolean(live),
                    onPrevious: () =>
                      setList((previous) => ({
                        ...previous,
                        cursors: previous.cursors.slice(0, -1),
                      })),
                    onNext: () => {
                      const cursor = snapshot?.next_cursor
                      if (cursor)
                        setList((previous) => ({
                          ...previous,
                          cursors: [...previous.cursors, cursor],
                        }))
                    },
                  },
                }}
              />
            )}
          </main>
        </SidebarInset>
        <DockerActivityDrawer activity={activity} />
        <ConfirmDialog
          open={confirm}
          onOpenChange={setConfirm}
          title='Sign out?'
          description='This ends your current session.'
          confirmText='Sign out'
          icon={LogOut}
          busy={busy}
          onConfirm={() => void logout()}
        />
      </SidebarProvider>
    </LayoutProvider>
  )
}
