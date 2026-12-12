import { useRef, useState, type FormEvent } from 'react'
import { monitoringPath } from '@/config/monitoring'
import { Bell, Ellipsis, Pencil, Plus, Save, Trash2, X } from 'lucide-react'
import { notify } from '@/lib/notifications'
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
import { Switch } from '@/components/ui/switch'
import { ActionButton, IconButton } from '@/components/action-button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { EnrollmentCommands, type Enrollment } from './agent-installation'
import { AlertsPage } from './alerts-page'
import { type LiveClient } from './api'
import {
  Title,
  formDialogContent,
  formDialogFooter,
  formDialogHeader,
  type RecordTableSubscription,
} from './components'
import { DockerPage } from './docker-page'
import { type Page, type Selection, type Server, type Snapshot } from './model'
import { Overview } from './overview'
import { ServerDetailPage } from './server-detail'
import { ServerRecords } from './server-records'
import { UptimePage } from './uptime-page'
import { useCommand } from './use-command'
import type { ContainerActions } from './use-container-actions'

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
    case 'docker':
      return <DockerPage {...props} />
    case 'uptime':
      return <UptimePage {...props} />
    case 'alerts':
      return <AlertsPage {...props} />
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
      return localStorage.getItem(serverViewStorageKey) === 'table'
        ? 'table'
        : 'grid'
    } catch {
      return 'grid'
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

function ServerPage({ snapshot, selection, live, navigate }: PageProps) {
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
      actions={
        item && (
          <ServerDetailActions item={item} live={live} navigate={navigate} />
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
}: {
  item: Server
  live?: LiveClient
  navigate: PageProps['navigate']
}) {
  const [dialog, setDialog] = useState<'edit' | 'delete'>()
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
