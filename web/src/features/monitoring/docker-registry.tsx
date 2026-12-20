import { useEffect, useRef, useState, type FormEvent } from 'react'
import { monitoring } from '@/config/monitoring'
import { Pencil, Plus, RefreshCw, Save, Trash2, X } from 'lucide-react'
import { notify } from '@/lib/notifications'
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { ActionButton, IconButton } from '@/components/action-button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { CursorPagination } from '@/components/cursor-pagination'
import { PasswordInput } from '@/components/password-input'
import { ApiError, type LiveClient } from './api'
import {
  formDialogContent,
  formDialogFooter,
  formDialogHeader,
  recordTableFrame,
  RecordTableSkeletonRows,
} from './components'
import { CredentialField } from './credential-field'
import { useCommand } from './use-command'
import { useInventoryPage } from './use-inventory-page'

type Credential = { registry: string; username: string }
type RegistryResult = {
  client: LiveClient
  attempt: number
  credentials?: Credential[]
  error?: string
}

const registries = [
  ['docker.io', 'Docker Hub (docker.io)'],
  ['ghcr.io', 'GitHub (ghcr.io)'],
  ['registry.gitlab.com', 'GitLab (registry.gitlab.com)'],
  ['quay.io', 'Quay (quay.io)'],
  ['custom', 'Custom'],
] as const

export function DockerRegistry({ live }: { live?: LiveClient }) {
  const [result, setResult] = useState<RegistryResult>()
  const [attempt, setAttempt] = useState(0)
  const [editor, setEditor] = useState<{ credential?: Credential }>()
  const [removing, setRemoving] = useState<Credential>()
  const addButton = useRef<HTMLButtonElement>(null)
  const actionButton = useRef<HTMLButtonElement>(null)
  const command = useCommand(live)

  useEffect(() => {
    if (!live) return
    const client = live
    let active = true
    client.request<Credential[]>({ op: 'docker_credentials' }).then(
      (credentials) => {
        if (active) setResult({ client, attempt, credentials })
      },
      (error: unknown) => {
        if (!active) return
        notify.error(error)
        setResult({
          client,
          attempt,
          error:
            error instanceof Error
              ? error.message
              : 'Could not load registries.',
        })
      }
    )
    return () => {
      active = false
    }
  }, [live, attempt])

  const current =
    result?.client === live && result?.attempt === attempt ? result : undefined
  const credentials = current?.credentials
  const error = live ? current?.error : 'Waiting for the live connection.'
  const loading = !error && !credentials
  const { rows, pagination } = useInventoryPage(credentials)

  function restoreFocus(event: Event) {
    event.preventDefault()
    const button = actionButton.current
    if (button?.isConnected) button.focus()
    else addButton.current?.focus()
  }

  function updateCredentials(registry: string, saved?: Credential) {
    setResult((previous) => {
      if (!previous?.credentials || previous.client !== live) return previous
      const updated = previous.credentials.filter(
        (entry) => entry.registry !== registry
      )
      if (saved) updated.push(saved)
      updated.sort((first, second) =>
        first.registry.localeCompare(second.registry)
      )
      return { ...previous, credentials: updated }
    })
  }

  return (
    <section aria-label='Docker registry' className='grid min-w-0 gap-3'>
      <div className='flex flex-wrap justify-end gap-2'>
        <ActionButton
          ref={addButton}
          icon={Plus}
          disabled={!credentials}
          onClick={(event) => {
            actionButton.current = event.currentTarget
            setEditor({})
          }}
        >
          Add registry
        </ActionButton>
      </div>
      <div className={recordTableFrame}>
        <Table
          aria-label='Docker registry users'
          scrollLabel='Docker registry table'
          aria-busy={loading}
          className='min-w-[26rem]'
        >
          <TableHeader>
            <TableRow>
              <TableHead scope='col' className='whitespace-normal'>
                Registry
              </TableHead>
              <TableHead scope='col' className='whitespace-normal'>
                Username
              </TableHead>
              <TableHead
                scope='col'
                className='w-24 text-end whitespace-normal'
              >
                Actions
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {loading ? (
              <RecordTableSkeletonRows columns={3} />
            ) : rows?.length ? (
              rows.map((credential) => (
                <TableRow key={credential.registry}>
                  <TableCell className='font-medium wrap-anywhere whitespace-normal'>
                    {credential.registry}
                  </TableCell>
                  <TableCell className='wrap-anywhere whitespace-normal'>
                    {credential.username}
                  </TableCell>
                  <TableCell className='text-end'>
                    <IconButton
                      icon={Pencil}
                      label={`Edit ${credential.registry}`}
                      size='icon'
                      className='size-8'
                      onClick={(event) => {
                        actionButton.current = event.currentTarget
                        setEditor({ credential })
                      }}
                    />
                    <IconButton
                      icon={Trash2}
                      label={`Remove ${credential.registry}`}
                      size='icon'
                      className='size-8 text-destructive hover:text-destructive'
                      onClick={(event) => {
                        actionButton.current = event.currentTarget
                        setRemoving(credential)
                      }}
                    />
                  </TableCell>
                </TableRow>
              ))
            ) : (
              <TableRow>
                <TableCell
                  colSpan={3}
                  className='py-12 text-center whitespace-normal text-muted-foreground'
                >
                  <div className='sticky start-2 flex max-w-[calc(100cqw-1rem)] flex-col items-center gap-3'>
                    <span role='status'>{error || 'No registries yet.'}</span>
                    {error && live && (
                      <ActionButton
                        icon={RefreshCw}
                        variant='outline'
                        onClick={() => setAttempt((value) => value + 1)}
                      >
                        Try again
                      </ActionButton>
                    )}
                  </div>
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </div>
      <CursorPagination
        page={pagination.page}
        hasNext={pagination.page < pagination.pageCount}
        busy={loading}
        onPrevious={() => pagination.setPage(pagination.page - 1)}
        onNext={() => pagination.setPage(pagination.page + 1)}
      />
      {editor && (
        <RegistryEditor
          credential={editor.credential}
          live={live}
          close={() => setEditor(undefined)}
          restoreFocus={restoreFocus}
          onSaved={(saved) => updateCredentials(saved.registry, saved)}
        />
      )}
      <ConfirmDialog
        open={!!removing}
        onOpenChange={(open) => !open && setRemoving(undefined)}
        onCloseAutoFocus={restoreFocus}
        title='Remove registry?'
        description={`${monitoring.name} will no longer use this credential for ${removing?.registry ?? 'this registry'}.`}
        contentClassName={`${formDialogContent} monitoring-drawer-footer grid-cols-[minmax(0,1fr)] overflow-y-auto`}
        confirmText='Remove'
        destructive
        busy={command.busy}
        confirmDisabled={!live}
        onConfirm={() => {
          if (!removing) return
          const registry = removing.registry
          void command
            .run(
              { op: 'remove_docker_credential', registry },
              'Registry removed.'
            )
            .then((ok) => {
              if (ok) {
                updateCredentials(registry)
                actionButton.current = addButton.current
                setRemoving(undefined)
              }
            })
        }}
      />
    </section>
  )
}

function RegistryEditor({
  credential,
  live,
  close,
  restoreFocus,
  onSaved,
}: {
  credential?: Credential
  live?: LiveClient
  close: () => void
  restoreFocus: (event: Event) => void
  onSaved: (saved: Credential) => void
}) {
  const [selection, setSelection] = useState('')
  const [errors, setErrors] = useState<Record<string, string>>({})
  const [saving, setSaving] = useState(false)

  function clearError(field: string) {
    setErrors((current) => ({ ...current, [field]: '' }))
  }

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (!live || saving) return
    const form = new FormData(event.currentTarget)
    const registry =
      credential?.registry ??
      (selection === 'custom'
        ? String(form.get('registry') ?? '').trim()
        : selection)
    const username = String(form.get('username') ?? '').trim()
    const password = String(form.get('password') ?? '')
    const invalid: Record<string, string> = {}
    const encoder = new TextEncoder()
    if (!credential && !selection) invalid.registry = 'Select a registry.'
    else if (!registry) invalid.registry = 'Enter the registry hostname.'
    if (
      !username ||
      encoder.encode(username).length > 256 ||
      username.includes(':')
    )
      invalid.username = 'Enter a valid registry username.'
    if (!password || encoder.encode(password).length > 4096)
      invalid.password = 'Enter a valid password or access token.'
    setErrors(invalid)
    if (Object.keys(invalid).length) return
    const { protocol, hostname } = window.location
    if (
      protocol !== 'https:' &&
      hostname !== 'localhost' &&
      hostname !== '[::1]' &&
      !/^127\.\d+\.\d+\.\d+$/.test(hostname)
    ) {
      notify.error(
        new Error(
          'Connect to this server using HTTPS to save Docker credentials.'
        )
      )
      return
    }
    setSaving(true)
    try {
      const saved = await notify.promise(
        live.request<Credential>({
          op: 'save_docker_credential',
          credential: { registry, username, password },
          replace: Boolean(credential),
        }),
        {
          loading: 'Saving…',
          success: credential ? 'Registry updated.' : 'Registry added.',
        }
      )
      onSaved(saved)
      close()
    } catch (error) {
      if (error instanceof ApiError) {
        const field = {
          invalid_registry: 'registry',
          registry_exists: 'registry',
          invalid_registry_username: 'username',
          invalid_registry_password: 'password',
        }[error.code]
        if (field) setErrors({ [field]: error.message })
      }
    } finally {
      setSaving(false)
    }
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !saving && close()}>
      <DialogContent
        className={`${formDialogContent} grid-rows-[auto_minmax(0,1fr)]`}
        onCloseAutoFocus={restoreFocus}
        showCloseButton={!saving}
        aria-describedby={undefined}
      >
        <DialogHeader className={formDialogHeader}>
          <DialogTitle>
            {credential ? 'Edit registry' : 'Add registry'}
          </DialogTitle>
        </DialogHeader>
        <form
          className='grid min-h-0 min-w-0 grid-rows-[minmax(0,1fr)_auto] gap-4'
          onSubmit={save}
        >
          <div className='grid min-h-0 min-w-0 content-start gap-4 overflow-y-auto p-1'>
            <fieldset className='grid min-w-0 gap-4' disabled={saving}>
              {!credential && (
                <CredentialField
                  name='registry-choice'
                  label='Registry'
                  error={selection !== 'custom' ? errors.registry : undefined}
                >
                  <Select
                    value={selection}
                    disabled={saving}
                    onValueChange={(value) => {
                      setSelection(value)
                      clearError('registry')
                    }}
                  >
                    <SelectTrigger
                      id='registry-choice'
                      className='h-auto min-h-9 w-full min-w-0 text-start whitespace-normal *:data-[slot=select-value]:line-clamp-none *:data-[slot=select-value]:wrap-anywhere'
                      aria-invalid={Boolean(
                        selection !== 'custom' && errors.registry
                      )}
                      aria-describedby={
                        selection !== 'custom' && errors.registry
                          ? 'registry-choice-error'
                          : undefined
                      }
                    >
                      <SelectValue placeholder='Select registry' />
                    </SelectTrigger>
                    <SelectContent className='max-w-(--radix-select-content-available-width)'>
                      {registries.map(([value, label]) => (
                        <SelectItem
                          key={value}
                          value={value}
                          className='wrap-anywhere'
                        >
                          {label}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </CredentialField>
              )}
              {(credential || selection === 'custom') && (
                <CredentialField
                  name='registry-host'
                  label={credential ? 'Registry' : 'Hostname'}
                  error={errors.registry}
                >
                  <Input
                    id='registry-host'
                    name='registry'
                    defaultValue={credential?.registry}
                    readOnly={Boolean(credential)}
                    placeholder='registry.example.com'
                    autoComplete='off'
                    aria-invalid={Boolean(errors.registry)}
                    aria-describedby={
                      errors.registry ? 'registry-host-error' : undefined
                    }
                    onChange={() => clearError('registry')}
                  />
                </CredentialField>
              )}
              <CredentialField
                name='registry-username'
                label='Username'
                error={errors.username}
              >
                <Input
                  id='registry-username'
                  name='username'
                  defaultValue={credential?.username}
                  placeholder='deploy-bot'
                  autoComplete='off'
                  aria-invalid={Boolean(errors.username)}
                  aria-describedby={
                    errors.username ? 'registry-username-error' : undefined
                  }
                  onChange={() => clearError('username')}
                />
              </CredentialField>
              <CredentialField
                name='registry-password'
                label='Password or access token'
                error={errors.password}
              >
                <PasswordInput
                  id='registry-password'
                  name='password'
                  placeholder='Password or token'
                  autoComplete='new-password'
                  disabled={saving}
                  aria-invalid={Boolean(errors.password)}
                  aria-describedby={
                    errors.password ? 'registry-password-error' : undefined
                  }
                  onChange={() => clearError('password')}
                />
              </CredentialField>
            </fieldset>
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
