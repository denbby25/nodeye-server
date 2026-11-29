import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useState,
  type FormEvent,
  type ReactNode,
} from 'react'
import { monitoring, monitoringPath } from '@/config/monitoring'
import {
  Activity,
  Bell,
  ClipboardList,
  Layers,
  LayoutGrid,
  LogIn,
  LogOut,
  RefreshCw,
  Server,
  ShieldCheck,
} from 'lucide-react'
import { getCookie } from '@/lib/cookies'
import { notify } from '@/lib/notifications'
import { useLayout, LayoutProvider } from '@/context/layout-provider'
import { useTheme } from '@/context/theme-provider'
import { Alert, AlertDescription } from '@/components/ui/alert'
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { Input } from '@/components/ui/input'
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
  SidebarMenuBadge,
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
import { PasswordInput } from '@/components/password-input'
import { ThemeSwitch } from '@/components/theme-switch'
import { AccountPage } from './account'
import {
  ApiError,
  createRequestId,
  LiveClient,
  sessionRequest,
  type Operator,
  type Session,
} from './api'
import { Breadcrumbs, type Crumb } from './breadcrumbs'
import { Status } from './components'
import { CredentialField as Field } from './credential-field'
import {
  containerLogsPath,
  type Page,
  type Plan,
  type Selection,
  type Snapshot,
} from './model'
import { ConsolePages } from './pages'
import { ProfileDropdown, SidebarProfile } from './profile-dropdown'
import { recordChart } from './server-history'
import { useContainerActions } from './use-container-actions'

const nav = [
  { page: 'overview', label: 'Overview', icon: LayoutGrid },
  { page: 'servers', label: 'Servers', icon: Server },
  { page: 'uptime', label: 'Uptime', icon: Activity },
  { page: 'alerts', label: 'Alerts', icon: Bell },
  { page: 'plans', label: 'Plans', icon: Layers },
  { page: 'audit-logs', label: 'Audit log', icon: ClipboardList },
] as const
const pageLabels: Record<Page, string> = {
  overview: 'Overview',
  servers: 'Servers',
  uptime: 'Uptime',
  alerts: 'Alerts',
  plans: 'Plans',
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

function readRoute(): { page: Page; selection: Selection } {
  const path = location.pathname.slice(monitoring.basePath.length)
  const logs = /^\/containers\/([^/]+)\/logs\/?$/.exec(path)
  if (logs) {
    const agent = new URLSearchParams(location.search).get('agent')
    return {
      page: 'servers',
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
    : Object.hasOwn(pageLabels, segment)
      ? (segment as Page)
      : 'overview'
  const params = new URLSearchParams(location.search)
  params.delete('container')
  if (detail) {
    params.delete('interface')
    params.delete('probe')
  }
  const selection = Object.fromEntries(params) as Selection
  if (page === 'settings' && selection.section === 'plans')
    return { page: 'plans', selection: {} }
  if (detail) selection.agent = detail[1]
  if (page === 'alerts' && selection.agent && !uuid.test(selection.agent))
    delete selection.agent
  return { page, selection }
}

function Logo() {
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

const key = new URLSearchParams(location.hash.slice(1)).get('setup')
if (key && !monitoring.hosted) {
  sessionStorage.setItem('nodeye-setup-key', key)
  history.replaceState(null, '', location.pathname + location.search)
}

function openDashboard() {
  if (location.pathname === '/') {
    history.replaceState(null, '', '/overview')
  }
}

export function MonitoringApp() {
  const [state, setState] = useState<Session>()
  const [error, setError] = useState('')
  const [attempt, setAttempt] = useState(0)
  const signedOut = useCallback(
    () =>
      setState({ setup_required: false, session: null, request_proof: null }),
    []
  )

  useEffect(() => {
    let active = true
    sessionRequest<Session>('session').then(
      (result) => {
        if (!active) return
        if (result.session) openDashboard()
        setState(result)
      },
      (reason: Error) => {
        if (active) {
          setError(reason.message)
          notify.error(reason)
        }
      }
    )
    return () => {
      active = false
    }
  }, [attempt])

  if (!state) {
    return (
      <main className='container mx-auto flex min-h-svh items-center justify-center p-4'>
        {error ? (
          <Card className='w-full max-w-sm'>
            <CardHeader>
              <CardTitle>Unable to reach {monitoring.name}</CardTitle>
              <CardDescription>{error}</CardDescription>
            </CardHeader>
            <CardContent>
              <ActionButton
                icon={RefreshCw}
                onClick={() => {
                  setError('')
                  setAttempt(attempt + 1)
                }}
              >
                Retry
              </ActionButton>
            </CardContent>
          </Card>
        ) : (
          <Skeleton
            className='h-40 w-full max-w-sm'
            aria-label='Loading session'
          />
        )}
      </main>
    )
  }
  if (state.session) {
    return (
      <Workspace
        operator={state.session}
        signedOut={signedOut}
        onNameChange={(name) =>
          setState((current) =>
            current?.session
              ? { ...current, session: { ...current.session, name } }
              : current
          )
        }
      />
    )
  }
  return (
    <Credentials
      key={String(state.setup_required)}
      setup={state.setup_required}
      signedIn={(session) => {
        openDashboard()
        setState({ setup_required: false, session, request_proof: null })
      }}
    />
  )
}

function Credentials({
  setup,
  signedIn,
}: {
  setup: boolean
  signedIn: (session: Operator) => void
}) {
  const [busy, setBusy] = useState(false)
  const [errors, setErrors] = useState<Record<string, string>>({})
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (busy) return
    const fields = new FormData(event.currentTarget)
    const password = String(fields.get('password') || '')
    const name = String(fields.get('name') || '').trim()
    const repeat_password = String(fields.get('repeat_password') || '')
    const invalid: Record<string, string> = {}
    if (setup && !name) invalid.name = 'Enter your name.'
    if (
      setup &&
      ([...password].length < 8 ||
        !/\p{Lu}/u.test(password) ||
        !/[0-9]/.test(password))
    ) {
      invalid.password =
        'Use at least eight characters, including an uppercase letter and a number.'
    } else if (!password) invalid.password = 'Enter your password.'
    if (setup && password !== repeat_password)
      invalid.repeat_password = 'Passwords do not match.'
    setErrors(invalid)
    if (Object.keys(invalid).length) return
    setBusy(true)
    try {
      const operator = await notify.promise(
        sessionRequest<Operator>(
          setup ? 'setup' : 'session',
          'POST',
          setup ? { name, password, repeat_password } : { password },
          setup
            ? sessionStorage.getItem('nodeye-setup-key') || undefined
            : undefined
        ),
        {
          loading: setup ? 'Creating your account…' : 'Signing in…',
          success: setup ? 'Setup complete.' : 'Signed in.',
        }
      )
      sessionStorage.removeItem('nodeye-setup-key')
      signedIn(operator)
    } catch (error) {
      if (error instanceof ApiError) {
        const field =
          error.code === 'invalid_name'
            ? 'name'
            : error.code === 'password_mismatch'
              ? 'repeat_password'
              : [
                    'forbidden',
                    'untrusted_origin',
                    'setup_key_required',
                  ].includes(error.code)
                ? 'form'
                : 'password'
        setErrors({ [field]: error.message })
      }
    } finally {
      setBusy(false)
    }
  }
  return (
    <main className='container grid min-h-svh max-w-none items-center justify-center px-4'>
      <div className='mx-auto flex w-full flex-col justify-center space-y-2 py-8 sm:p-8'>
        <div className='mb-4 flex items-center justify-center gap-2'>
          <Logo />
          <h1 className='text-xl font-medium'>{monitoring.name}</h1>
        </div>
        <Card className='w-full max-w-sm gap-4'>
          <CardHeader>
            <CardTitle className='text-lg tracking-tight'>
              {setup ? 'Set up your server' : 'Sign in'}
            </CardTitle>
            <CardDescription>
              {setup
                ? 'Create the operator account for this installation.'
                : 'Enter your server password.'}
            </CardDescription>
          </CardHeader>
          <CardContent>
            <form className='grid gap-4' onSubmit={submit} noValidate>
              {setup && (
                <Field label='Your name' name='name' error={errors.name}>
                  <Input
                    id='name'
                    name='name'
                    autoComplete='name'
                    maxLength={80}
                    aria-invalid={!!errors.name}
                    aria-describedby={errors.name ? 'name-error' : undefined}
                    required
                  />
                </Field>
              )}
              <Field label='Password' name='password' error={errors.password}>
                <PasswordInput
                  id='password'
                  name='password'
                  autoComplete={setup ? 'new-password' : 'current-password'}
                  maxLength={256}
                  aria-invalid={!!errors.password}
                  aria-describedby={
                    errors.password
                      ? 'password-error'
                      : setup
                        ? 'password-rules'
                        : undefined
                  }
                  required
                />
                {setup && !errors.password && (
                  <p
                    id='password-rules'
                    className='text-sm text-muted-foreground'
                  >
                    Use at least eight characters, including an uppercase letter
                    and a number.
                  </p>
                )}
              </Field>
              {setup && (
                <Field
                  label='Repeat password'
                  name='repeat_password'
                  error={errors.repeat_password}
                >
                  <PasswordInput
                    id='repeat_password'
                    name='repeat_password'
                    autoComplete='new-password'
                    maxLength={256}
                    aria-invalid={!!errors.repeat_password}
                    aria-describedby={
                      errors.repeat_password
                        ? 'repeat_password-error'
                        : undefined
                    }
                    required
                  />
                </Field>
              )}
              {errors.form && (
                <Alert variant='destructive'>
                  <AlertDescription>{errors.form}</AlertDescription>
                </Alert>
              )}
              <ActionButton
                className='w-full'
                type='submit'
                icon={setup ? ShieldCheck : LogIn}
                loading={busy}
              >
                {setup ? 'Complete setup' : 'Sign in'}
              </ActionButton>
            </form>
          </CardContent>
        </Card>
      </div>
    </main>
  )
}

function Navigation({
  page,
  name,
  plan,
  version,
  unreadAlerts = 0,
  navigate,
  onSignOut,
}: {
  page: Page
  name: string
  plan: string
  version?: string
  unreadAlerts?: number
  navigate: (page: Page) => void
  onSignOut: () => void
}) {
  const { collapsible, variant } = useLayout()
  const { setOpenMobile } = useSidebar()
  const alertCount = unreadAlerts.toLocaleString()
  const unreadLabel =
    unreadAlerts === 1 ? '1 unread alert' : `${alertCount} unread alerts`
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
              {nav.map(({ page: route, label, icon: Icon }) => {
                const hasBadge = route === 'alerts' && unreadAlerts > 0
                const menuLabel = hasBadge ? `${label}, ${unreadLabel}` : label
                return (
                  <SidebarMenuItem key={route}>
                    <SidebarMenuButton
                      isActive={page === route}
                      tooltip={menuLabel}
                      className={
                        hasBadge
                          ? 'gap-0 group-data-[collapsible=icon]:overflow-visible'
                          : undefined
                      }
                      asChild
                    >
                      <a
                        href={monitoringPath(`/${route}`)}
                        aria-current={page === route ? 'page' : undefined}
                        aria-label={hasBadge ? menuLabel : undefined}
                        onClick={(event) => go(event, route)}
                      >
                        <Icon
                          className={
                            hasBadge
                              ? 'me-2 group-data-[collapsible=icon]:me-0'
                              : undefined
                          }
                        />
                        <span
                          className={
                            hasBadge
                              ? 'min-w-0 wrap-anywhere group-data-[collapsible=icon]:sr-only'
                              : undefined
                          }
                        >
                          {label}
                        </span>
                        {hasBadge && (
                          <SidebarMenuBadge
                            aria-hidden='true'
                            className='static ms-auto shrink-0 rounded-full bg-destructive text-white group-data-[collapsible=icon]:absolute group-data-[collapsible=icon]:inset-e-[-0.25rem] group-data-[collapsible=icon]:top-[-0.125rem] group-data-[collapsible=icon]:flex group-data-[collapsible=icon]:h-3.5 group-data-[collapsible=icon]:min-w-3.5 group-data-[collapsible=icon]:px-0.5 group-data-[collapsible=icon]:text-[0.625rem] dark:bg-destructive/60'
                          >
                            <span className='group-data-[collapsible=icon]:hidden'>
                              {alertCount}
                            </span>
                            <span className='hidden group-data-[collapsible=icon]:inline'>
                              {unreadAlerts > 9 ? '9+' : unreadAlerts}
                            </span>
                          </SidebarMenuBadge>
                        )}
                      </a>
                    </SidebarMenuButton>
                    {route === 'alerts' && (
                      <span role='status' className='sr-only'>
                        {hasBadge ? unreadLabel : ''}
                      </span>
                    )}
                  </SidebarMenuItem>
                )
              })}
            </SidebarMenu>
          </SidebarGroupContent>
        </SidebarGroup>
      </SidebarContent>
      <SidebarFooter>
        <SidebarProfile
          name={name}
          plan={plan}
          onAccount={() => openPage('account')}
          onSettings={() => navigate('settings')}
          onSignOut={onSignOut}
        />
      </SidebarFooter>
      <SidebarRail />
    </Sidebar>
  )
}

const localLiveSession = () => sessionRequest<Session>('session')
const localSignOut = () => sessionRequest<void>('session', 'DELETE')
const localNavigation = (url: string) => history.pushState(null, '', url)

export function Workspace({
  operator,
  signedOut,
  onNameChange,
  account,
  plans,
  getLiveSession = localLiveSession,
  endSession = localSignOut,
  pushUrl = localNavigation,
}: {
  operator: Operator
  signedOut: () => void
  onNameChange?: (name: string) => void
  account?: ReactNode
  plans?: Plan[]
  getLiveSession?: () => Promise<Session>
  endSession?: () => Promise<void>
  pushUrl?: (url: string) => void
}) {
  const [route, setRoute] = useState(readRoute)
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
  const containerActions = useContainerActions(live)
  const logContainer = route.selection.container
  const selectedAgent = route.selection.agent || undefined
  const agentFilter =
    selectedAgent && uuid.test(selectedAgent)
      ? selectedAgent.toLowerCase()
      : undefined
  const server =
    route.page === 'servers' && !logContainer ? agentFilter : undefined
  const alertsView = route.page === 'alerts'
  if (alertsView && alertAgent !== agentFilter) {
    setAlertAgent(agentFilter)
    setAlertList((previous) => ({ ...previous, cursors: [] }))
  }
  const list = alertsView ? alertList : serverList
  const setList = alertsView ? setAlertList : setServerList
  const listView =
    alertsView || (route.page === 'servers' && !server && !logContainer)
  const filterSearch = list.search.trim()
  const subscriptionPage =
    route.page === 'plans'
      ? 'settings'
      : route.page === 'audit-logs'
        ? 'account'
        : route.page
  const view = JSON.stringify({
    page: logContainer ? 'container_logs' : subscriptionPage,
    container: logContainer,
    plans: route.page === 'plans' && !monitoring.hosted ? true : undefined,
    agent: alertsView || logContainer ? agentFilter : server,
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
  const snapshot =
    active?.data ??
    (server && viewState?.server === server ? viewState.data : undefined) ??
    previousUptime
  const currentPlan = viewState?.data?.plan_name ?? ''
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
        { label: 'Servers', page: 'servers' },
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
    const pop = () => setRoute(readRoute())
    window.addEventListener('popstate', pop)
    return () => window.removeEventListener('popstate', pop)
  }, [])

  useEffect(() => {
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
        client = new LiveClient(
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
            else reconnect()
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
  }, [getLiveSession, signedOut])

  useEffect(() => {
    if (!live) return
    const id = createRequestId()
    let active = true
    function receive(data: Snapshot) {
      setViewState((previous) => ({
        key: view,
        server,
        data: server
          ? {
              ...data,
              detail:
                data.detail ??
                (previous?.server === server
                  ? previous?.data?.detail
                  : undefined),
              live_frames: recordChart(
                previous?.server === server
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
      container && page === 'servers'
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
      if (!sameServer) window.scrollTo(0, 0)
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
          unreadAlerts={viewState?.data?.unread_alerts}
          navigate={navigate}
          onSignOut={() => setConfirm(true)}
        />
        <SidebarInset className='@container/content min-w-0'>
          <Header className='h-auto min-h-16 [&>div]:min-h-16 [&>div]:flex-wrap'>
            <Breadcrumbs items={crumbs} navigate={navigate} />
            <div className='ms-auto flex min-w-0 flex-wrap items-center gap-2'>
              <span role='status'>
                <Status>{connectionLabels[connection]}</Status>
              </span>
              <ThemeSwitch />
              <ProfileDropdown
                name={operator.name}
                plan={currentPlan}
                onAccount={() => navigate('account')}
                onSettings={() => navigate('settings')}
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
            {logContainer ? (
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
              (account ??
              (onNameChange && (
                <AccountPage
                  name={operator.name}
                  onNameChange={onNameChange}
                  onSessionExpired={signedOut}
                />
              )))
            ) : (
              <ConsolePages
                key={route.page}
                page={route.page}
                selection={route.selection}
                snapshot={
                  monitoring.hosted && route.page === 'plans'
                    ? { ...snapshot, plans }
                    : snapshot
                }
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
