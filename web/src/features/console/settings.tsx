import { useState, type FormEvent } from 'react'
import { LifeBuoy, Save, Settings2, Unplug } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Skeleton } from '@/components/ui/skeleton'
import { ActionButton } from '@/components/action-button'
import { ApiError, type LiveClient } from '@/features/monitoring/api'
import { Facts, Status, Title } from '@/features/monitoring/components'
import { CopyBlock } from '@/features/monitoring/copy-block'
import type { WorkspacePageProps } from '@/features/monitoring/workspace'
import { GeneralSettingsForm } from './general-settings'

const settingsSections = [
  { id: 'general', label: 'General', icon: Settings2 },
  { id: 'connections', label: 'Connections', icon: Unplug },
  { id: 'support', label: 'Support', icon: LifeBuoy },
] as const

export function SettingsPage({
  snapshot,
  selection,
  live,
  navigate,
}: WorkspacePageProps) {
  const selected =
    settingsSections.find((section) => section.id === selection.section) ||
    settingsSections[0]
  const installation = snapshot?.installation
  return (
    <>
      <Title
        title='Settings'
        description='Manage this installation and its monitoring preferences.'
      />
      <div className='grid min-w-0 items-start gap-4 lg:grid-cols-[minmax(12rem,16rem)_minmax(0,1fr)]'>
        <div className='grid gap-1' aria-label='Settings sections'>
          {settingsSections.map(({ id, label, icon }) => (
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
                    ['Connection', 'Self-hosted'],
                    ['Operator', installation?.name],
                    [
                      'Connection status',
                      <Status>{live ? 'Connected' : 'Reconnecting'}</Status>,
                    ],
                  ]}
                />
                {snapshot?.origin ? (
                  <ServerUrlForm url={snapshot.origin} live={live} />
                ) : (
                  <Skeleton className='h-20' aria-label='Loading server URL' />
                )}
              </>
            )}
            {selected.id === 'support' && installation && (
              <CopyBlock title='Installation ID' text={installation.id} />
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
