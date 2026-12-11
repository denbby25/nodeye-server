import { useState, type FormEvent } from 'react'
import { Save } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Label } from '@/components/ui/label'
import { ActionButton } from '@/components/action-button'
import type { LiveClient } from '@/features/monitoring/api'
import {
  validRetentionDays,
  type GeneralSettings,
} from '@/features/monitoring/model'
import {
  RetentionField,
  TimezoneSelect,
} from '@/features/monitoring/preferences-fields'

export function GeneralSettingsForm({
  settings,
  live,
}: {
  settings: GeneralSettings
  live?: LiveClient
}) {
  const [zone, setZone] = useState(settings.time_zone)
  const [audit, setAudit] = useState(String(settings.audit_retention_days))
  const [alerts, setAlerts] = useState(String(settings.alert_retention_days))
  const [validate, setValidate] = useState(false)
  const [busy, setBusy] = useState(false)

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    setValidate(true)
    if (
      !live ||
      busy ||
      !validRetentionDays(audit) ||
      !validRetentionDays(alerts)
    )
      return
    setBusy(true)
    try {
      await notify.promise(
        live.request({
          op: 'save_general',
          settings: {
            time_zone: zone,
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
      <div className='grid min-w-0 gap-4 @min-[32rem]/content:grid-cols-2'>
        <RetentionField
          id='audit-retention'
          label='Audit log retention (days)'
          value={audit}
          error={validate && !validRetentionDays(audit)}
          disabled={busy}
          onChange={setAudit}
        />
        <RetentionField
          id='alert-retention'
          label='Alerts retention (days)'
          value={alerts}
          error={validate && !validRetentionDays(alerts)}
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
