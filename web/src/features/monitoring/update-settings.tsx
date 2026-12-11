import { useState, type FormEvent } from 'react'
import { Save } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { ActionButton } from '@/components/action-button'
import type { LiveClient } from './api'
import type { AutoUpdates, Container } from './model'

const digits = (value: number) => String(value).padStart(2, '0')

export function AutoUpdatesForm({
  agent,
  settings,
  containers,
  timeZone = 'UTC',
  live,
}: {
  agent: string
  settings: AutoUpdates
  containers: Container[]
  timeZone?: string
  live?: LiveClient
}) {
  const [savedSettings, setSavedSettings] = useState(settings)
  const [enabled, setEnabled] = useState(settings.enabled)
  const [scheduled, setScheduled] = useState(settings.scheduled_at)
  const [all, setAll] = useState(settings.containers === null)
  const [selected, setSelected] = useState(settings.containers ?? [])
  const [search, setSearch] = useState('')
  const [validate, setValidate] = useState(false)
  const [busy, setBusy] = useState(false)
  const names = [
    ...new Set([...selected, ...containers.map((container) => container.name)]),
  ].sort()
  const matches = names.filter((name) =>
    name.toLowerCase().includes(search.trim().toLowerCase())
  )
  const [hour, minute] = scheduled.split(':')
  const invalid = enabled && !all && selected.length === 0
  const savedContainers = savedSettings.containers
  const scopeChanged = all
    ? savedContainers !== null
    : savedContainers === null ||
      selected.length !== savedContainers.length ||
      !savedContainers.every((name) => selected.includes(name))
  const hasChanges =
    enabled !== savedSettings.enabled ||
    scheduled !== savedSettings.scheduled_at ||
    scopeChanged

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (!live || busy || !hasChanges) return
    setValidate(true)
    if (invalid) return
    setBusy(true)
    try {
      const saved = await notify.promise(
        live.request<AutoUpdates>({
          op: 'save_auto_updates',
          agent,
          settings: {
            enabled,
            scheduled_at: scheduled,
            containers: all ? null : selected,
          },
        }),
        {
          loading: 'Saving server settings…',
          success: 'Server settings saved.',
        }
      )
      setSavedSettings(saved)
    } catch {
      // The notification reports the failure.
    } finally {
      setBusy(false)
    }
  }

  return (
    <form className='grid min-w-0 gap-4' onSubmit={save}>
      <div className='flex min-w-0 items-start gap-3'>
        <Switch
          id='auto-updates'
          checked={enabled}
          onCheckedChange={setEnabled}
          disabled={busy}
          aria-describedby='auto-updates-help'
        />
        <div className='grid min-w-0 gap-1'>
          <Label htmlFor='auto-updates'>Container auto updates</Label>
          <p id='auto-updates-help' className='text-sm text-muted-foreground'>
            Pull available updates and recreate containers. Mounted volumes are
            kept. Changes in a container’s writable layer are lost.
          </p>
        </div>
      </div>
      {enabled && (
        <>
          <fieldset className='grid min-w-0 gap-2' disabled={busy}>
            <legend className='mb-2 text-sm font-medium'>Scheduled at</legend>
            <div className='flex flex-wrap items-center gap-2'>
              <TimePart
                label='Hour'
                value={hour}
                count={24}
                disabled={busy}
                onChange={(value) => setScheduled(`${value}:${minute}`)}
              />
              <TimePart
                label='Minute'
                value={minute}
                count={60}
                disabled={busy}
                onChange={(value) => setScheduled(`${hour}:${value}`)}
              />
            </div>
            <p className='text-sm wrap-anywhere text-muted-foreground'>
              Daily in {timeZone}
            </p>
          </fieldset>
          <div className='grid min-w-0 gap-2'>
            <Label htmlFor='auto-update-scope'>Update scope</Label>
            <Select
              value={all ? 'all' : 'selected'}
              onValueChange={(value) => setAll(value === 'all')}
              disabled={busy}
            >
              <SelectTrigger id='auto-update-scope' className='w-full max-w-sm'>
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value='all'>All containers</SelectItem>
                <SelectItem value='selected'>Selected containers</SelectItem>
              </SelectContent>
            </Select>
          </div>
          {!all && (
            <fieldset
              className='grid min-w-0 gap-2 rounded-md border p-3'
              disabled={busy}
              aria-describedby={
                validate && invalid ? 'auto-update-selection-error' : undefined
              }
            >
              <legend className='px-1 text-sm font-medium'>
                Containers ({selected.length} selected)
              </legend>
              <Input
                type='search'
                aria-label='Search containers'
                placeholder='Search containers'
                value={search}
                onChange={(event) => setSearch(event.target.value)}
              />
              <div className='grid max-h-48 min-w-0 gap-1 overflow-y-auto'>
                {matches.map((name) => (
                  <label
                    key={name}
                    className='flex min-h-9 min-w-0 items-center gap-2 rounded-sm px-1 text-sm hover:bg-muted'
                  >
                    <input
                      type='checkbox'
                      className='size-4 shrink-0 accent-primary'
                      checked={selected.includes(name)}
                      onChange={(event) =>
                        setSelected(
                          event.target.checked
                            ? [...selected, name]
                            : selected.filter((item) => item !== name)
                        )
                      }
                    />
                    <span className='min-w-0 wrap-anywhere'>{name}</span>
                  </label>
                ))}
                {matches.length === 0 && (
                  <p className='py-1 text-sm text-muted-foreground'>
                    {names.length
                      ? 'No matching containers.'
                      : 'No containers available.'}
                  </p>
                )}
              </div>
              {validate && invalid && (
                <p
                  id='auto-update-selection-error'
                  className='text-sm text-destructive'
                >
                  Select at least one container.
                </p>
              )}
            </fieldset>
          )}
        </>
      )}
      <ActionButton
        type='submit'
        icon={Save}
        loading={busy}
        disabled={!live || !hasChanges}
        className='h-auto min-h-9 max-w-full justify-self-start text-start whitespace-normal'
      >
        Save settings
      </ActionButton>
    </form>
  )
}

function TimePart({
  label,
  value,
  count,
  onChange,
  disabled,
}: {
  label: string
  value: string
  count: number
  onChange: (value: string) => void
  disabled: boolean
}) {
  return (
    <Select value={value} onValueChange={onChange} disabled={disabled}>
      <SelectTrigger aria-label={label} className='w-20'>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {Array.from({ length: count }, (_, index) => (
          <SelectItem key={index} value={digits(index)}>
            {digits(index)}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}
