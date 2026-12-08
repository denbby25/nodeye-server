import { useEffect, useRef, useState, type FormEvent } from 'react'
import {
  Bell,
  Container,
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
          <SheetDescription>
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
  const [thresholds, setThresholds] = useState({
    cpu: String(initial.cpu.threshold),
    memory: String(initial.memory.threshold),
    storage: String(initial.storage.threshold),
    swap: String(initial.swap.threshold),
  })
  const [validate, setValidate] = useState(false)
  const [confirmation, setConfirmation] = useState<AlertSettings>()
  const saveButton = useRef<HTMLButtonElement>(null)
  const disabled = busy

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    setValidate(true)
    if (!live || busy) return
    const invalid = usageRules.find(
      ({ key }) => !validThreshold(thresholds[key])
    )
    if (invalid) {
      event.currentTarget
        .querySelector<HTMLInputElement>(`#alert-${invalid.key}-threshold`)
        ?.focus()
      return
    }
    const value = { ...settings }
    for (const { key } of usageRules) {
      value[key] = { ...value[key], threshold: Number(thresholds[key]) }
    }
    if ((value.uptime ?? true) !== (initial.uptime ?? true)) {
      setConfirmation(value)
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
            Server
          </legend>
          <div className='grid min-w-0 gap-2'>
            <ToggleRow
              id='alert-offline'
              label='Server goes offline'
              checked={settings.server_offline ?? true}
              disabled={disabled}
              onChange={(server_offline) =>
                setSettings((value) => ({ ...value, server_offline }))
              }
            />
            {usageRules.map((rule) => {
              const thresholdId = `alert-${rule.key}-threshold`
              return (
                <UsageRule
                  key={rule.key}
                  rule={rule}
                  enabled={settings[rule.key].enabled ?? true}
                  threshold={thresholds[rule.key]}
                  thresholdId={thresholdId}
                  error={validate && !validThreshold(thresholds[rule.key])}
                  disabled={disabled}
                  onToggle={(enabled) =>
                    setSettings((value) => ({
                      ...value,
                      [rule.key]: { ...value[rule.key], enabled },
                    }))
                  }
                  onThresholdChange={(threshold) =>
                    setThresholds((value) => ({
                      ...value,
                      [rule.key]: threshold,
                    }))
                  }
                />
              )
            })}
          </div>
        </fieldset>
        <Separator />
        <fieldset disabled={disabled} className='min-w-0 disabled:opacity-65'>
          <legend className='mb-2 flex items-center gap-2 text-sm font-semibold'>
            <Container
              aria-hidden='true'
              className='size-4 text-muted-foreground'
            />
            Containers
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
          title={
            confirmation.uptime
              ? 'Enable uptime alerts?'
              : 'Disable uptime alerts?'
          }
          description={
            confirmation.uptime
              ? 'Alerts will show outages, recoveries, and configured TLS expiry warnings.'
              : 'Uptime monitors will stop adding new alerts.'
          }
          confirmText='Save settings'
          icon={Bell}
          busy={busy}
          onConfirm={() => void save(confirmation)}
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
      <div className='flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted-foreground'>
        <Label htmlFor={thresholdId} className='font-normal'>
          Threshold{' '}
          <span className='sr-only'>for {rule.label.toLowerCase()}</span>
        </Label>
        <div className='flex items-center gap-2'>
          <Input
            id={thresholdId}
            type='number'
            min={1}
            max={100}
            step={1}
            value={threshold}
            disabled={disabled}
            aria-invalid={error || undefined}
            aria-describedby={error ? `${thresholdId}-error` : undefined}
            className='h-8 w-20 text-base tabular-nums md:text-sm'
            onChange={(event) => onThresholdChange(event.target.value)}
          />
          <span aria-hidden='true'>%</span>
        </div>
        {error && (
          <p
            id={`${thresholdId}-error`}
            className='basis-full text-destructive'
          >
            Enter a whole percentage from 1 to 100.
          </p>
        )}
      </div>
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

function validThreshold(value: string) {
  const number = Number(value)
  return Number.isInteger(number) && number >= 1 && number <= 100
}
