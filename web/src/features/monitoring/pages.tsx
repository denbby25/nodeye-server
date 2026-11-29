import { lazy, Suspense, useRef, useState, type FormEvent } from 'react'
import { monitoring, monitoringPath } from '@/config/monitoring'
import {
  Bell,
  BrushCleaning,
  Ellipsis,
  Pencil,
  Plus,
  Receipt,
  RotateCw,
  Save,
  Settings2,
  ShieldCheck,
  Trash2,
  Unplug,
  X,
} from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Skeleton } from '@/components/ui/skeleton'
import { Switch } from '@/components/ui/switch'
import { ActionButton, IconButton } from '@/components/action-button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { EnrollmentCommands, type Enrollment } from './agent-installation'
import { AlertsPage } from './alerts-page'
import { ApiError, type LiveClient } from './api'
import {
  Facts,
  Status,
  Title,
  formDialogContent,
  formDialogFooter,
  formDialogHeader,
  type RecordTableSubscription,
} from './components'
import { CopyBlock } from './copy-block'
import {
  type Page,
  type Plan,
  type Selection,
  type Server,
  type Snapshot,
} from './model'
import { Overview } from './overview'
import { PruneDockerDialog } from './prune-docker-dialog'
import { ServerDetailPage } from './server-detail'
import { ServerRecords } from './server-records'
import { GeneralSettingsForm } from './update-settings'
import { UptimePage } from './uptime-page'
import { useCommand } from './use-command'
import type { ContainerActions } from './use-container-actions'

const AuditLog = lazy(() => import('./audit-log'))

type PageProps = {
  snapshot?: Snapshot
  selection: Selection
  live?: LiveClient
  containerActions: ContainerActions
  recordList: Omit<RecordTableSubscription, 'statuses'>
  navigate: (page: Page, selection?: Selection) => void
}

export function ConsolePages(props: PageProps & { page: Page }) {
  const { page } = props
  switch (page) {
    case 'overview':
      return <Overview {...props} />
    case 'servers':
      return props.selection.agent ? (
        <ServerPage key={props.selection.agent} {...props} />
      ) : (
        <Servers {...props} />
      )
    case 'uptime':
      return <UptimePage {...props} />
    case 'alerts':
      return <AlertsPage {...props} />
    case 'plans':
      return (
        <>
          <Title
            title='Plans'
            description={`Compare available ${monitoring.name} plans.`}
          />
          <PlanCatalog plans={props.snapshot?.plans} />
        </>
      )
    case 'audit-logs':
      return (
        <Suspense
          fallback={
            <Skeleton className='h-64' aria-label='Loading audit log' />
          }
        >
          <AuditLog key={props.snapshot?.time_zone} live={props.live} />
        </Suspense>
      )
    case 'settings':
      return <SettingsPage {...props} />
  }
}

type ServerEditor = { enrollment: Enrollment } | { item: Server }
const serverViewStorageKey = 'nodeye-server-view'

function Servers({
  snapshot,
  selection,
  live,
  navigate,
  recordList,
}: PageProps) {
  const [preferredView, setPreferredView] = useState<'table' | 'grid'>(() => {
    try {
      return localStorage.getItem(serverViewStorageKey) === 'grid'
        ? 'grid'
        : 'table'
    } catch {
      return 'table'
    }
  })
  const [editing, setEditing] = useState<ServerEditor>()
  const [preparing, setPreparing] = useState(false)
  const [deleting, setDeleting] = useState<Server>()
  const addButton = useRef<HTMLButtonElement>(null)
  const actionButton = useRef<HTMLButtonElement>(null)
  const command = useCommand(live)

  async function prepareServer() {
    if (!live || preparing) return
    setPreparing(true)
    try {
      const enrollment = await notify.promise(
        live.request<Enrollment>({ op: 'prepare_server' }),
        {
          loading: 'Generating enrollment token…',
        }
      )
      setEditing({ enrollment })
    } catch {
      // The notification reports the failure.
    } finally {
      setPreparing(false)
    }
  }

  function restoreFocus(event: Event) {
    event.preventDefault()
    const button = actionButton.current
    if (button?.isConnected) button.focus()
    else addButton.current?.focus()
  }

  return (
    <>
      <Title
        title='Servers'
        description='Manage enrolled agents and inspect live host metrics.'
        actions={
          <ActionButton
            ref={addButton}
            icon={Plus}
            disabled={!live}
            loading={preparing}
            onClick={(event) => {
              actionButton.current = event.currentTarget
              void prepareServer()
            }}
          >
            Add server
          </ActionButton>
        }
      />
      <ServerRecords
        servers={snapshot?.servers}
        serverVersion={snapshot?.version}
        subscription={recordList}
        view={selection.view === 'grid' ? 'grid' : preferredView}
        changeView={(view) => {
          setPreferredView(view)
          try {
            localStorage.setItem(serverViewStorageKey, view)
          } catch {
            // Keep the current choice when browser storage is unavailable.
          }
          navigate('servers', { view: view === 'grid' ? 'grid' : undefined })
        }}
        select={(agent) => navigate('servers', { agent })}
        alerts={(agent) => navigate('alerts', { agent })}
        canManage={!!live && !preparing}
        edit={(server, button) => {
          actionButton.current = button
          setEditing({ item: server })
        }}
        remove={(server, button) => {
          actionButton.current = button
          setDeleting(server)
        }}
      />
      {editing && (
        <ServerDialog
          editor={editing}
          live={live}
          close={() => setEditing(undefined)}
          restoreFocus={restoreFocus}
        />
      )}
      <ConfirmDialog
        open={!!deleting}
        onOpenChange={(open) => {
          if (!open) setDeleting(undefined)
        }}
        onCloseAutoFocus={restoreFocus}
        title='Delete server?'
        description={`Deleting ${deleting?.name ?? 'this server'} revokes its enrollment token and deletes its stored telemetry and operation records.`}
        confirmText='Delete server'
        destructive
        busy={command.busy}
        onConfirm={() => {
          if (!deleting) return
          void command
            .run({ op: 'remove_server', agent: deleting.id }, 'Server deleted.')
            .then((ok) => {
              if (ok) {
                actionButton.current = addButton.current
                setDeleting(undefined)
              }
            })
        }}
      />
    </>
  )
}

function ServerDialog({
  editor,
  live,
  close,
  restoreFocus,
}: {
  editor: ServerEditor
  live?: LiveClient
  close: () => void
  restoreFocus: (event: Event) => void
}) {
  const [error, setError] = useState(false)
  const command = useCommand(live)
  const { busy: saving } = command
  const item = 'item' in editor ? editor.item : undefined
  const enrollment = 'enrollment' in editor ? editor.enrollment : undefined

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (!live || saving) return
    const form = new FormData(event.currentTarget)
    const name = String(form.get('name') ?? '').trim()
    setError(!name)
    if (!name) return
    const saved =
      'item' in editor
        ? await command.run(serverUpdate(editor.item, form), 'Server updated.')
        : await command.run(
            { op: 'save_server', agent: editor.enrollment.agent, name },
            'Server added.'
          )
    if (saved) close()
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !saving && close()}>
      <DialogContent
        className={`${formDialogContent} grid-rows-[auto_minmax(0,1fr)]`}
        onCloseAutoFocus={restoreFocus}
        showCloseButton={!saving}
      >
        <DialogHeader className={formDialogHeader}>
          <DialogTitle>{item ? 'Edit server' : 'Add server'}</DialogTitle>
          <DialogDescription>
            {item
              ? 'Update the server name and connection settings.'
              : 'Save to activate the enrollment.'}
          </DialogDescription>
        </DialogHeader>
        <form
          className='grid min-h-0 min-w-0 grid-rows-[minmax(0,1fr)_auto] gap-4'
          onSubmit={save}
        >
          <div className='grid min-h-0 min-w-0 content-start gap-4 overflow-y-auto p-1'>
            <fieldset className='grid min-w-0 gap-4' disabled={saving}>
              <ServerFields
                item={item}
                error={error}
                clearError={() => setError(false)}
              />
            </fieldset>
            {enrollment && (
              <EnrollmentCommands enrollment={enrollment} tabbed />
            )}
          </div>
          <DialogFooter className={formDialogFooter}>
            <ActionButton
              icon={X}
              type='button'
              variant='outline'
              disabled={saving}
              onClick={close}
            >
              Cancel
            </ActionButton>
            <ActionButton
              icon={Save}
              type='submit'
              disabled={!live}
              loading={saving}
            >
              Save
            </ActionButton>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function ServerPage({
  snapshot,
  selection,
  live,
  navigate,
  containerActions,
}: PageProps) {
  const item = snapshot?.servers?.find(
    (server) => server.id === selection.agent?.toLowerCase()
  )
  return (
    <ServerDetailPage
      item={item}
      snapshot={snapshot}
      selection={selection}
      navigate={navigate}
      live={live}
      containerActions={containerActions}
      actions={
        item && (
          <ServerDetailActions
            item={item}
            live={live}
            navigate={navigate}
            pruneSupported={snapshot?.prune === true}
            dockerAvailable={snapshot?.chart?.docker_available === true}
          />
        )
      }
    />
  )
}

function ServerFields({
  item,
  error,
  clearError,
}: {
  item?: Server
  error?: boolean
  clearError?: () => void
}) {
  return (
    <>
      <div className='grid min-w-0 gap-2'>
        <Label htmlFor='agent-name'>Server name</Label>
        <Input
          id='agent-name'
          name='name'
          defaultValue={item?.name}
          required
          maxLength={80}
          aria-invalid={error || undefined}
          aria-describedby={error ? 'agent-name-error' : undefined}
          onChange={clearError}
        />
        {error && (
          <p id='agent-name-error' className='text-sm text-destructive'>
            Enter a server name.
          </p>
        )}
      </div>
      {item && (
        <div className='flex items-center gap-2'>
          <Switch
            id='agent-enabled'
            name='enabled'
            defaultChecked={item.enabled}
          />
          <Label htmlFor='agent-enabled'>Allow agent connection</Label>
        </div>
      )}
    </>
  )
}

function serverUpdate(item: Server, form: FormData) {
  return {
    op: 'update_server',
    agent: item.id,
    name: String(form.get('name') ?? '').trim(),
    enabled: form.has('enabled'),
  }
}

function ServerDetailActions({
  item,
  live,
  navigate,
  pruneSupported,
  dockerAvailable,
}: {
  item: Server
  live?: LiveClient
  navigate: PageProps['navigate']
  pruneSupported: boolean
  dockerAvailable: boolean
}) {
  const [dialog, setDialog] = useState<'edit' | 'prune' | 'delete'>()
  const trigger = useRef<HTMLButtonElement>(null)
  const command = useCommand(live)

  function restoreFocus(event: Event) {
    if (trigger.current?.isConnected) {
      event.preventDefault()
      trigger.current.focus()
    }
  }

  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <IconButton
            ref={trigger}
            icon={Ellipsis}
            label='Server actions'
            variant='outline'
          />
        </DropdownMenuTrigger>
        <DropdownMenuContent
          align='end'
          onCloseAutoFocus={(event) => {
            if (dialog) event.preventDefault()
          }}
        >
          <DropdownMenuItem asChild>
            <a
              href={monitoringPath(
                `/alerts?agent=${encodeURIComponent(item.id)}`
              )}
              onClick={(event) => {
                if (
                  event.metaKey ||
                  event.ctrlKey ||
                  event.shiftKey ||
                  event.altKey
                )
                  return
                event.preventDefault()
                navigate('alerts', { agent: item.id })
              }}
            >
              <Bell aria-hidden='true' />
              View alerts
            </a>
          </DropdownMenuItem>
          <DropdownMenuItem disabled={!live} onSelect={() => setDialog('edit')}>
            <Pencil aria-hidden='true' />
            Edit server
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={() => setDialog('prune')}>
            <BrushCleaning aria-hidden='true' />
            Prune Docker
          </DropdownMenuItem>
          <DropdownMenuItem
            disabled={!live}
            variant='destructive'
            onSelect={() => setDialog('delete')}
          >
            <Trash2 aria-hidden='true' />
            Delete server
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      {dialog === 'edit' && (
        <ServerDialog
          editor={{ item }}
          live={live}
          close={() => setDialog(undefined)}
          restoreFocus={restoreFocus}
        />
      )}
      {dialog === 'prune' && (
        <PruneDockerDialog
          item={item}
          live={live}
          unavailable={
            !live
              ? 'Waiting for the console connection.'
              : !item.online
                ? 'The agent is offline.'
                : !pruneSupported
                  ? 'Update the agent to prune Docker.'
                  : !dockerAvailable
                    ? 'Docker inventory is unavailable on this server.'
                    : undefined
          }
          close={() => setDialog(undefined)}
          restoreFocus={restoreFocus}
        />
      )}
      <ConfirmDialog
        open={dialog === 'delete'}
        onOpenChange={(open) => {
          if (!open) setDialog(undefined)
        }}
        onCloseAutoFocus={restoreFocus}
        title='Delete server?'
        description={`Deleting ${item.name} revokes its enrollment token and removes its operation records.`}
        confirmText='Delete server'
        destructive
        busy={command.busy}
        onConfirm={() =>
          void command
            .run({ op: 'remove_server', agent: item.id }, 'Server deleted.')
            .then((removed) => {
              if (removed) navigate('servers')
            })
        }
      />
    </>
  )
}

const settingsSections = [
  { id: 'general', label: 'General', icon: Settings2 },
  { id: 'connections', label: 'Connections', icon: Unplug },
  { id: 'license', label: 'License status', icon: ShieldCheck },
  { id: 'restore', label: 'Restore purchases', icon: RotateCw },
  { id: 'support', label: 'Purchase and support IDs', icon: Receipt },
] as const

function SettingsPage({ snapshot, selection, live, navigate }: PageProps) {
  const sections = monitoring.hosted
    ? settingsSections.filter(({ id }) => id !== 'license' && id !== 'restore')
    : settingsSections
  const selected =
    sections.find((section) => section.id === selection.section) ||
    settingsSections[0]
  const installation = snapshot?.installation
  const unavailable = {
    restore:
      'Restore a purchase through the client and account used to make it.',
  } as Record<string, string>
  return (
    <>
      <Title
        title='Settings'
        description={
          monitoring.hosted
            ? 'Manage your monitoring preferences.'
            : 'Manage this installation and its monitoring preferences.'
        }
      />
      <div className='grid min-w-0 items-start gap-4 lg:grid-cols-[minmax(12rem,16rem)_minmax(0,1fr)]'>
        <div className='grid gap-1' aria-label='Settings sections'>
          {sections.map(({ id, label, icon }) => (
            <ActionButton
              key={id}
              icon={icon}
              className='h-auto min-h-9 min-w-0 justify-start text-start whitespace-normal'
              variant={id === selected.id ? 'secondary' : 'ghost'}
              aria-current={id === selected.id ? 'page' : undefined}
              onClick={() => navigate('settings', { section: id })}
            >
              {label}
            </ActionButton>
          ))}
        </div>
        <Card>
          <CardHeader>
            <CardTitle>{selected.label}</CardTitle>
          </CardHeader>
          <CardContent className='grid min-w-0 gap-4'>
            {selected.id === 'general' &&
              (snapshot?.general ? (
                <GeneralSettingsForm
                  key={JSON.stringify(snapshot.general)}
                  settings={snapshot.general}
                  live={live}
                />
              ) : (
                <Skeleton
                  className='h-32'
                  aria-label='Loading general settings'
                />
              ))}
            {selected.id === 'connections' && (
              <>
                <Facts
                  items={[
                    ['Connection', monitoring.hosted ? 'Cloud' : 'Self-hosted'],
                    ...(monitoring.hosted
                      ? []
                      : [
                          ['Operator', installation?.name] as [
                            string,
                            string | undefined,
                          ],
                        ]),
                    [
                      'Connection status',
                      <Status>{live ? 'Connected' : 'Reconnecting'}</Status>,
                    ],
                  ]}
                />
                {monitoring.hosted && snapshot?.origin ? (
                  <Facts items={[['Server URL', snapshot.origin]]} />
                ) : snapshot?.origin ? (
                  <ServerUrlForm url={snapshot.origin} live={live} />
                ) : (
                  <Skeleton className='h-20' aria-label='Loading server URL' />
                )}
              </>
            )}
            {selected.id === 'license' && (
              <Facts items={[['Current plan', snapshot?.plan_name]]} />
            )}
            {selected.id in unavailable && (
              <p className='text-sm text-muted-foreground'>
                {unavailable[selected.id]}
              </p>
            )}
            {selected.id === 'support' && (
              <>
                <p className='text-sm text-muted-foreground'>
                  Use the installation ID when contacting support. Purchase IDs
                  are available in the app that made the purchase.
                </p>
                {installation && (
                  <CopyBlock title='Installation ID' text={installation.id} />
                )}
              </>
            )}
          </CardContent>
        </Card>
      </div>
    </>
  )
}

function ServerUrlForm({ url, live }: { url: string; live?: LiveClient }) {
  const [draft, setDraft] = useState<{ base: string; value: string }>()
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const value = draft?.base === url ? draft.value : url

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const next = value.trim()
    if (!live || busy || next === url) return
    setError('')
    setBusy(true)
    try {
      await notify.promise(live.request({ op: 'save_server_url', url: next }), {
        loading: 'Saving server URL…',
        success: 'Server URL saved.',
      })
    } catch (error) {
      if (error instanceof ApiError && error.code === 'invalid_server_url')
        setError(error.message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <form className='grid min-w-0 gap-2' noValidate onSubmit={save}>
      <Label htmlFor='server-url'>Server URL</Label>
      <Input
        id='server-url'
        type='url'
        value={value}
        readOnly={busy}
        aria-describedby={
          error ? 'server-url-error server-url-help' : 'server-url-help'
        }
        aria-invalid={!!error}
        onChange={(event) => {
          setDraft({ base: url, value: event.target.value })
          setError('')
        }}
      />
      {error && (
        <p id='server-url-error' className='text-sm text-destructive'>
          {error}
        </p>
      )}
      <p id='server-url-help' className='text-sm text-muted-foreground'>
        Used in Docker commands when enrolling agents.
      </p>
      <ActionButton
        type='submit'
        icon={Save}
        loading={busy}
        disabled={!live || value.trim() === url}
        className='justify-self-start'
      >
        Save server URL
      </ActionButton>
    </form>
  )
}

const planPrice = new Intl.NumberFormat(undefined, {
  style: 'currency',
  currency: monitoring.currency,
})

function PlanCatalog({ plans }: { plans?: Plan[] }) {
  if (!plans) return <Skeleton className='h-32' aria-label='Loading plans' />
  if (!plans.length)
    return (
      <p className='text-sm text-muted-foreground'>No plans are available.</p>
    )

  return (
    <ul className='grid min-w-0 gap-3 @2xl/content:grid-cols-2'>
      {plans.map((plan) => (
        <li
          key={plan.id}
          className='grid min-w-0 content-start gap-3 rounded-md border p-4'
        >
          <h2 className='font-semibold wrap-anywhere'>{plan.name}</h2>
          <p className='text-sm wrap-anywhere text-muted-foreground'>
            {plan.description}
          </p>
          <p className='text-lg font-semibold'>
            {planPrice.format(plan.price)}
            {plan.billing !== 'FREE' && (
              <span className='text-sm font-normal text-muted-foreground'>
                {plan.billing === 'MONTHLY' ? ' / month' : ' once'}
              </span>
            )}
          </p>
          <Facts
            items={[
              ['Servers', plan.serverCount ?? 'Unlimited'],
              [
                'Uptime monitoring',
                plan.uptimeMonitoring ? 'Included' : 'Unavailable',
              ],
              [
                'Push notifications',
                plan.pushNotifications ? 'Included' : 'Unavailable',
              ],
            ]}
          />
        </li>
      ))}
    </ul>
  )
}
