import { useState, type FormEvent } from 'react'
import { Check, ChevronsUpDown, Save } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog'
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
import { formDialogContent, formDialogHeader } from './components'
import type { AutoUpdates, Container, GeneralSettings } from './model'

export function GeneralSettingsForm({
  settings,
  live,
}: {
  settings: GeneralSettings
  live?: LiveClient
}) {
  const [zone, setZone] = useState(settings.time_zone)
  const [checker, setChecker] = useState(settings.image_update_checker)
  const [audit, setAudit] = useState(String(settings.audit_retention_days))
  const [alerts, setAlerts] = useState(String(settings.alert_retention_days))
  const [validate, setValidate] = useState(false)
  const [busy, setBusy] = useState(false)
  const validDays = (days: string) =>
    /^\d+$/.test(days) && Number(days) >= 1 && Number(days) <= 36500

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    setValidate(true)
    if (!live || busy || !validDays(audit) || !validDays(alerts)) return
    setBusy(true)
    try {
      await notify.promise(
        live.request({
          op: 'save_general',
          settings: {
            time_zone: zone,
            image_update_checker: checker,
            audit_retention_days: Number(audit),
            alert_retention_days: Number(alerts),
          },
        }),
        {
          loading: 'Saving general settings…',
          success: 'General settings saved.',
        }
      )
    } catch {
      // The notification reports the failure.
    } finally {
      setBusy(false)
    }
  }

  return (
    <form className='grid min-w-0 gap-5' onSubmit={save} noValidate>
      <div className='grid min-w-0 gap-2'>
        <Label htmlFor='general-time-zone'>Timezone</Label>
        <TimezoneSelect
          value={zone}
          onChange={setZone}
          live={live}
          disabled={busy}
        />
        <p className='text-sm text-muted-foreground'>
          Used for console timestamps and scheduled container updates.
        </p>
      </div>
      <div className='flex min-w-0 items-start justify-between gap-3 border-y py-4'>
        <div className='grid min-w-0 gap-1'>
          <Label htmlFor='image-checker'>Container update checker</Label>
          <p id='image-checker-help' className='text-sm text-muted-foreground'>
            Check connected servers for image updates every five minutes.
          </p>
        </div>
        <Switch
          id='image-checker'
          aria-describedby='image-checker-help'
          checked={checker}
          onCheckedChange={setChecker}
          disabled={busy}
        />
      </div>
      <div className='grid min-w-0 gap-4 @min-[32rem]/content:grid-cols-2'>
        <RetentionField
          id='audit-retention'
          label='Audit log retention (days)'
          value={audit}
          error={validate && !validDays(audit)}
          disabled={busy}
          onChange={setAudit}
        />
        <RetentionField
          id='alert-retention'
          label='Alerts retention (days)'
          value={alerts}
          error={validate && !validDays(alerts)}
          disabled={busy}
          onChange={setAlerts}
        />
      </div>
      <p className='text-sm text-muted-foreground'>
        Retention periods are saved for future cleanup.
      </p>
      <ActionButton
        type='submit'
        icon={Save}
        loading={busy}
        disabled={!live}
        className='h-auto min-h-9 max-w-full justify-self-start text-start whitespace-normal'
      >
        Save general settings
      </ActionButton>
    </form>
  )
}

function RetentionField({
  id,
  label,
  value,
  error,
  disabled,
  onChange,
}: {
  id: string
  label: string
  value: string
  error: boolean
  disabled: boolean
  onChange: (value: string) => void
}) {
  return (
    <div className='grid min-w-0 gap-2'>
      <Label htmlFor={id}>{label}</Label>
      <Input
        id={id}
        type='number'
        min={1}
        max={36500}
        step={1}
        value={value}
        disabled={disabled}
        aria-invalid={error}
        aria-describedby={error ? `${id}-error` : undefined}
        onChange={(event) => onChange(event.target.value)}
      />
      {error && (
        <p id={`${id}-error`} className='text-sm text-destructive'>
          Enter a whole number from 1 to 36,500.
        </p>
      )}
    </div>
  )
}

function TimezoneSelect({
  value,
  onChange,
  live,
  disabled,
}: {
  value: string
  onChange: (zone: string) => void
  live?: LiveClient
  disabled: boolean
}) {
  const [open, setOpen] = useState(false)
  const [search, setSearch] = useState('')
  const [zones, setZones] = useState<string[]>()
  const [loading, setLoading] = useState(false)
  const matches = zones?.filter((zone) =>
    zone
      .toLowerCase()
      .replaceAll('_', ' ')
      .includes(search.trim().toLowerCase().replaceAll('_', ' '))
  )

  function changeOpen(next: boolean) {
    setOpen(next)
    setSearch('')
    if (!next || !live || zones || loading) return
    setLoading(true)
    void live
      .request<string[]>({ op: 'time_zones' })
      .then((values) => {
        setZones(['UTC', ...values.filter((zone) => zone !== 'UTC').sort()])
      })
      .catch(() => notify.error(new Error('Could not load timezones.')))
      .finally(() => setLoading(false))
  }

  return (
    <Dialog open={open} onOpenChange={changeOpen}>
      <DialogTrigger asChild>
        <Button
          id='general-time-zone'
          type='button'
          variant='outline'
          disabled={disabled || !live}
          className='h-auto min-h-9 w-full max-w-sm justify-between text-start whitespace-normal'
        >
          <span className='min-w-0 wrap-anywhere'>{value}</span>
          <ChevronsUpDown aria-hidden='true' />
        </Button>
      </DialogTrigger>
      <DialogContent
        className={`${formDialogContent} min-w-0 grid-rows-[auto_auto_minmax(0,1fr)] gap-3`}
      >
        <DialogHeader className={formDialogHeader}>
          <DialogTitle>Choose a timezone</DialogTitle>
          <DialogDescription>Search by region or city.</DialogDescription>
        </DialogHeader>
        <Input
          type='search'
          aria-label='Search timezones'
          placeholder='Search timezones'
          value={search}
          onChange={(event) => setSearch(event.target.value)}
          autoComplete='off'
        />
        <div
          className='grid max-h-[min(50dvh,20rem)] min-w-0 gap-1 overflow-y-auto'
          aria-label='Timezones'
        >
          {matches?.map((zone) => (
            <Button
              key={zone}
              type='button'
              variant={zone === value ? 'secondary' : 'ghost'}
              aria-pressed={zone === value}
              className='h-auto min-h-9 min-w-0 justify-start text-start wrap-anywhere whitespace-normal'
              onClick={() => {
                onChange(zone)
                setOpen(false)
              }}
            >
              {zone === value && <Check aria-hidden='true' />}
              {zone}
            </Button>
          ))}
          {(!matches || matches.length === 0) && (
            <p
              role='status'
              className='px-2 py-2 text-sm text-muted-foreground'
            >
              {loading
                ? 'Loading timezones…'
                : matches
                  ? 'No matching timezones.'
                  : 'Timezones are unavailable.'}
            </p>
          )}
        </div>
      </DialogContent>
    </Dialog>
  )
}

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
