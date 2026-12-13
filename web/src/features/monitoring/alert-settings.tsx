import {
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from 'react'
import { monitoring } from '@/config/monitoring'
import {
  Bell,
  Container,
  Gauge,
  RefreshCw,
  Save,
  Server,
  Settings2,
  X,
} from 'lucide-react'
import { notify } from '@/lib/notifications'
import { cn } from '@/lib/utils'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Separator } from '@/components/ui/separator'
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from '@/components/ui/sheet'
import { Skeleton } from '@/components/ui/skeleton'
import { Switch } from '@/components/ui/switch'
import { ActionButton } from '@/components/action-button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import type { LiveClient } from './api'
import {
  formSheetBody,
  formSheetContent,
  formSheetFooter,
  formSheetHeader,
} from './components'
import type { AlertSettings } from './model'

const usageRules = [
  { key: 'cpu', label: 'High CPU usage' },
  { key: 'memory', label: 'High memory usage' },
  { key: 'storage', label: 'High storage usage' },
  { key: 'swap', label: 'High swap usage' },
] as const
const maxServerTimeout = 4_294_967_295
const serverTimeoutId = 'alert-server-timeout'

export function AlertSettingsDrawer({ live }: { live?: LiveClient }) {
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState(false)
  const [attempt, setAttempt] = useState(0)
  const [result, setResult] = useState<{
    settings?: AlertSettings
    error?: string
  }>()
  useEffect(() => {
    if (!open || !live) return
    let active = true
    void live.request<AlertSettings>({ op: 'alert_settings' }).then(
      (settings) => {
        if (active) setResult({ settings })
      },
      (error: Error) => {
        if (!active) return
        setResult({ error: error.message })
        notify.error(error)
      }
    )
    return () => {
      active = false
    }
  }, [open, live, attempt])

  function close() {
    setOpen(false)
    setResult(undefined)
  }

  return (
    <Sheet
      open={open}
      onOpenChange={(next) => {
        if (busy) return
        if (next) setOpen(true)
        else close()
      }}
    >
      <SheetTrigger asChild>
        <ActionButton icon={Settings2} variant='outline' disabled={!live}>
          Settings
        </ActionButton>
      </SheetTrigger>
      <SheetContent
        className={cn(formSheetContent, busy && '[&>button]:hidden')}
      >
        <SheetHeader className={formSheetHeader}>
          <SheetTitle className='text-lg'>Alert settings</SheetTitle>
          <SheetDescription
            className={monitoring.hosted ? 'sr-only' : undefined}
          >
            Choose when uptime monitors, servers, and containers raise alerts.
          </SheetDescription>
        </SheetHeader>
        {result?.settings ? (
          <SettingsForm
            initial={result.settings}
            busy={busy}
            live={live}
            onBusy={setBusy}
            close={close}
          />
        ) : result?.error || !live ? (
          <div
            className={cn(
              'grid min-h-0 min-w-0 content-start justify-items-start gap-3 overflow-y-auto',
              formSheetBody
            )}
          >
            <p role='status' className='text-sm text-muted-foreground'>
              {result?.error ?? 'Waiting for the live connection.'}
            </p>
            {live && (
              <ActionButton
                icon={RefreshCw}
                variant='outline'
                onClick={() => {
                  setResult(undefined)
                  setAttempt((value) => value + 1)
                }}
              >
                Retry
              </ActionButton>
            )}
          </div>
        ) : (
          <div
            aria-label='Loading alert settings'
            className={cn(
              'grid min-h-0 content-start gap-3 overflow-y-auto',
              formSheetBody
            )}
          >
            <Skeleton className='h-10' />
            <Skeleton className='h-48' />
            <Skeleton className='h-24' />
          </div>
        )}
      </SheetContent>
    </Sheet>
  )
}

function SettingsForm({
  initial,
  live,
  busy,
  onBusy,
  close,
}: {
  initial: AlertSettings
  live?: LiveClient
  busy: boolean
  onBusy: (busy: boolean) => void
  close: () => void
}) {
  const [settings, setSettings] = useState(initial)
  const [serverTimeout, setServerTimeout] = useState(
    String(initial.server_timeout_seconds ?? 30)
  )
  const [thresholds, setThresholds] = useState({
    cpu: String(initial.cpu.threshold),
    memory: String(initial.memory.threshold),
    storage: String(initial.storage.threshold),
    swap: String(initial.swap.threshold),
  })
  const [validate, setValidate] = useState(false)
  const [confirmation, setConfirmation] = useState<{
    settings: AlertSettings
    title: string
    description: string
  }>()
  const saveButton = useRef<HTMLButtonElement>(null)
  const disabled = busy
  const supportsDockerNotices =
    initial.container_updates !== undefined &&
    initial.container_prune_reminder !== undefined

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    setValidate(true)
    if (!live || busy) return
    if (monitoring.hosted && !validNumber(serverTimeout, maxServerTimeout)) {
      event.currentTarget
        .querySelector<HTMLInputElement>(`#${serverTimeoutId}`)
        ?.focus()
      return
    }
    const invalid = usageRules.find(
      ({ key }) => !validNumber(thresholds[key], 100)
    )
    if (invalid) {
      event.currentTarget
        .querySelector<HTMLInputElement>(`#alert-${invalid.key}-threshold`)
        ?.focus()
      return
    }
    const value = { ...settings }
    if (monitoring.hosted) value.server_timeout_seconds = Number(serverTimeout)
    for (const { key } of usageRules) {
      value[key] = { ...value[key], threshold: Number(thresholds[key]) }
    }
    const uptimeChanged = (value.uptime ?? true) !== (initial.uptime ?? true)
    const serverChanged =
      monitoring.hosted && value.server_offline !== initial.server_offline
    const dockerChanged =
      (value.container_updates ?? true) !==
        (initial.container_updates ?? true) ||
      (value.container_prune_reminder ?? true) !==
        (initial.container_prune_reminder ?? true)
    if (dockerChanged) {
      setConfirmation({
        settings: value,
        title: 'Save alert changes?',
        description: 'Apply your new alert preferences.',
      })
      return
    }
    if (uptimeChanged && serverChanged) {
      setConfirmation({
        settings: value,
        title: 'Save alert changes?',
        description:
          'Apply your new uptime and server connection alert preferences.',
      })
      return
    }
    if (uptimeChanged) {
      setConfirmation({
        settings: value,
        title: value.uptime
          ? 'Enable uptime alerts?'
          : 'Disable uptime alerts?',
        description: value.uptime
          ? 'Alerts will show outages, recoveries, and configured TLS expiry warnings.'
          : 'Uptime monitors will stop adding new alerts.',
      })
      return
    }
    if (serverChanged) {
      setConfirmation({
        settings: value,
        title: value.server_offline
          ? 'Enable server connection alerts?'
          : 'Disable server connection alerts?',
        description: value.server_offline
          ? 'Server outages and recoveries can raise alerts.'
          : 'Server outages and recoveries will stop raising alerts.',
      })
      return
    }
    void save(value)
  }

  async function save(value: AlertSettings) {
    if (!live || busy) return
    onBusy(true)
    try {
      await notify.promise(
        live.request({ op: 'save_alert_settings', settings: value }),
        {
          loading: 'Saving alert settings…',
          success: 'Alert settings saved.',
        }
      )
      close()
    } catch {
      // Sonner reports the failure.
    } finally {
      onBusy(false)
    }
  }

  const usageFields = usageRules.map((rule) => {
    const thresholdId = `alert-${rule.key}-threshold`
    return (
      <UsageRule
        key={rule.key}
        rule={rule}
        enabled={settings[rule.key].enabled ?? true}
        threshold={thresholds[rule.key]}
        thresholdId={thresholdId}
        error={validate && !validNumber(thresholds[rule.key], 100)}
        disabled={disabled}
        onToggle={(enabled) =>
          setSettings((value) => ({
            ...value,
            [rule.key]: { ...value[rule.key], enabled },
          }))
        }
        onThresholdChange={(threshold) =>
          setThresholds((values) => ({ ...values, [rule.key]: threshold }))
        }
      />
    )
  })

  return (
    <form
      className='grid min-h-0 min-w-0 grid-rows-[minmax(0,1fr)_auto]'
      onSubmit={submit}
      noValidate
    >
      <div
        className={cn(
          'grid min-h-0 min-w-0 content-start gap-4 overflow-y-auto',
          formSheetBody
        )}
      >
        <div className='flex min-w-0 items-center justify-between gap-3'>
          <Label
            htmlFor='alert-enabled'
            className='min-w-0 font-medium wrap-anywhere'
          >
            Enable alerting
          </Label>
          <Switch
            id='alert-enabled'
            checked={settings.enabled ?? true}
            disabled={busy}
            onCheckedChange={(enabled) =>
              setSettings((value) => ({ ...value, enabled }))
            }
          />
        </div>
        <Separator />
        <ToggleRow
          id='alert-uptime'
          label='Uptime alerts'
          checked={settings.uptime ?? true}
          disabled={disabled}
          onChange={(uptime) => setSettings((value) => ({ ...value, uptime }))}
        />
        <Separator />
        <fieldset disabled={disabled} className='min-w-0 disabled:opacity-65'>
          <legend className='mb-2 flex items-center gap-2 text-sm font-semibold'>
            <Server
              aria-hidden='true'
              className='size-4 text-muted-foreground'
            />
            {monitoring.hosted ? 'Server alerts' : 'Server'}
          </legend>
          <div className='grid min-w-0 gap-2'>
            <ToggleRow
              id='alert-offline'
              label={
                monitoring.hosted
                  ? 'Server offline and recovery alerts'
                  : 'Server goes offline'
              }
              checked={settings.server_offline ?? true}
              disabled={disabled}
              onChange={(server_offline) =>
                setSettings((value) => ({ ...value, server_offline }))
              }
            />
            {monitoring.hosted ? (
              <AlertNumberField
                id={serverTimeoutId}
                label={
                  <>
                    Server timeout<span className='sr-only'> in seconds</span>
                  </>
                }
                unit='s'
                max={maxServerTimeout}
                value={serverTimeout}
                error={
                  validate && !validNumber(serverTimeout, maxServerTimeout)
                    ? 'Enter a whole number of seconds from 1 to 4294967295.'
                    : undefined
                }
                disabled={disabled}
                onChange={setServerTimeout}
              />
            ) : (
              usageFields
            )}
          </div>
        </fieldset>
        {monitoring.hosted && (
          <>
            <Separator />
            <fieldset
              disabled={disabled}
              className='min-w-0 disabled:opacity-65'
            >
              <legend className='mb-2 flex items-center gap-2 text-sm font-semibold'>
                <Gauge
                  aria-hidden='true'
                  className='size-4 text-muted-foreground'
                />
                Resource alerts
              </legend>
              <div className='grid min-w-0 gap-2'>{usageFields}</div>
            </fieldset>
          </>
        )}
        <Separator />
        <fieldset disabled={disabled} className='min-w-0 disabled:opacity-65'>
          <legend className='mb-2 flex items-center gap-2 text-sm font-semibold'>
            <Container
              aria-hidden='true'
              className='size-4 text-muted-foreground'
            />
            Docker
          </legend>
          <div className='grid min-w-0 gap-2'>
            <ToggleRow
              id='alert-unhealthy'
              label='Container becomes unhealthy'
              checked={settings.container_unhealthy ?? true}
              disabled={disabled}
              onChange={(container_unhealthy) =>
                setSettings((value) => ({ ...value, container_unhealthy }))
              }
            />
            <ToggleRow
              id='alert-restart'
              label='Container restarts automatically'
              checked={settings.container_restart ?? true}
              disabled={disabled}
              onChange={(container_restart) =>
                setSettings((value) => ({ ...value, container_restart }))
              }
            />
            {supportsDockerNotices && (
              <>
                <ToggleRow
                  id='alert-container-updates'
                  label='Container updates'
                  checked={settings.container_updates ?? true}
                  disabled={disabled}
                  onChange={(container_updates) =>
                    setSettings((value) => ({ ...value, container_updates }))
                  }
                />
                <ToggleRow
                  id='alert-container-prune-reminder'
                  label='Container prune reminder'
                  checked={settings.container_prune_reminder ?? true}
                  disabled={disabled}
                  onChange={(container_prune_reminder) =>
                    setSettings((value) => ({
                      ...value,
                      container_prune_reminder,
                    }))
                  }
                />
              </>
            )}
          </div>
        </fieldset>
      </div>
      <SheetFooter className={formSheetFooter}>
        <ActionButton
          icon={X}
          type='button'
          variant='outline'
          disabled={busy}
          onClick={close}
        >
          Cancel
        </ActionButton>
        <ActionButton
          ref={saveButton}
          icon={Save}
          type='submit'
          disabled={!live}
          loading={busy}
        >
          Save settings
        </ActionButton>
      </SheetFooter>
      {confirmation && (
        <ConfirmDialog
          open
          onOpenChange={(open) => !open && setConfirmation(undefined)}
          onCloseAutoFocus={(event) => {
            event.preventDefault()
            saveButton.current?.focus()
          }}
          title={confirmation.title}
          description={confirmation.description}
          confirmText='Save settings'
          icon={Bell}
          busy={busy}
          onConfirm={() => void save(confirmation.settings)}
        />
      )}
    </form>
  )
}

function UsageRule({
  rule,
  enabled,
  threshold,
  thresholdId,
  error,
  disabled,
  onToggle,
  onThresholdChange,
}: {
  rule: (typeof usageRules)[number]
  enabled: boolean
  threshold: string
  thresholdId: string
  error: boolean
  disabled: boolean
  onToggle: (enabled: boolean) => void
  onThresholdChange: (threshold: string) => void
}) {
  return (
    <div className='grid min-w-0 gap-2 border-t pt-2'>
      <div className='flex min-w-0 items-center justify-between gap-3'>
        <Label
          htmlFor={`alert-${rule.key}`}
          className='min-w-0 flex-1 text-sm wrap-anywhere'
        >
          {rule.label}
        </Label>
        <Switch
          id={`alert-${rule.key}`}
          checked={enabled}
          disabled={disabled}
          onCheckedChange={onToggle}
        />
      </div>
      <AlertNumberField
        id={thresholdId}
        label={
          <>
            Threshold
            <span className='sr-only'> for {rule.label.toLowerCase()}</span>
          </>
        }
        max={100}
        unit='%'
        value={threshold}
        error={error ? 'Enter a whole percentage from 1 to 100.' : undefined}
        disabled={disabled}
        onChange={onThresholdChange}
      />
    </div>
  )
}

function AlertNumberField({
  id,
  label,
  unit,
  max,
  value,
  error,
  disabled,
  onChange,
}: {
  id: string
  label: ReactNode
  unit: '%' | 's'
  max: number
  value: string
  error?: string
  disabled: boolean
  onChange: (value: string) => void
}) {
  return (
    <div className='flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted-foreground'>
      <Label htmlFor={id} className='min-w-0 font-normal wrap-anywhere'>
        {label}
      </Label>
      <div className='flex min-w-0 items-center gap-2'>
        <Input
          id={id}
          type='number'
          min={1}
          max={max}
          step={1}
          value={value}
          disabled={disabled}
          aria-invalid={Boolean(error) || undefined}
          aria-describedby={error ? `${id}-error` : undefined}
          className='h-8 w-20 min-w-0 text-base tabular-nums md:text-sm'
          onChange={(event) => onChange(event.target.value)}
        />
        <span aria-hidden='true'>{unit}</span>
      </div>
      {error && (
        <p id={`${id}-error`} className='basis-full text-destructive'>
          {error}
        </p>
      )}
    </div>
  )
}

function ToggleRow({
  id,
  label,
  checked,
  disabled,
  onChange,
}: {
  id: string
  label: string
  checked: boolean
  disabled: boolean
  onChange: (checked: boolean) => void
}) {
  return (
    <div className='flex min-w-0 items-center justify-between gap-3'>
      <Label htmlFor={id} className='min-w-0 flex-1 wrap-anywhere'>
        {label}
      </Label>
      <Switch
        id={id}
        checked={checked}
        disabled={disabled}
        onCheckedChange={onChange}
      />
    </div>
  )
}

function validNumber(value: string, max: number) {
  const number = Number(value)
  return Number.isInteger(number) && number >= 1 && number <= max
}
