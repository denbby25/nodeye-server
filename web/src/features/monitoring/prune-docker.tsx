import { useRef, useState } from 'react'
import { BrushCleaning } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Alert, AlertDescription } from '@/components/ui/alert'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { ActionButton } from '@/components/action-button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import { ApiError, type LiveClient } from './api'
import { bytes, type Server } from './model'

const choices = [
  { key: 'images', label: 'Dangling images' },
  {
    key: 'all_unused_images',
    label: 'Include tagged images unused by any container',
  },
  { key: 'containers', label: 'Stopped containers' },
  { key: 'networks', label: 'Unused networks' },
  { key: 'build_cache', label: 'Unused build cache' },
  { key: 'volumes', label: 'Unused volumes, including named volumes' },
] as const

const resourceNames: Record<string, string> = {
  images: 'images',
  containers: 'containers',
  networks: 'networks',
  build_cache: 'build cache',
  volumes: 'volumes',
}

type PruneResult = {
  rejection: string | null
  steps: {
    resource: string
    completed: boolean
    removed: boolean
    reclaimed_bytes: number
    storage_reduction_bytes?: number | null
  }[]
}

export function PruneDockerSection({
  item,
  live,
  unavailable,
}: {
  item: Server
  live?: LiveClient
  unavailable?: string
}) {
  const [options, setOptions] = useState({
    images: true,
    all_unused_images: true,
    containers: false,
    networks: false,
    build_cache: false,
    volumes: false,
  })
  const [confirming, setConfirming] = useState(false)
  const [busy, setBusy] = useState(false)
  const pending = useRef(false)
  const trigger = useRef<HTMLButtonElement>(null)
  const anySelected = choices.some(
    ({ key }) => key !== 'all_unused_images' && options[key]
  )

  async function submit() {
    if (!live || unavailable || pending.current || !anySelected) return
    pending.current = true
    setBusy(true)

    const request = live
      .request<PruneResult>(
        { op: 'prune_docker', agent: item.id, options },
        undefined,
        100_000
      )
      .catch((error: unknown) => {
        if (error instanceof ApiError) throw error
        throw new Error(
          'The prune result is unknown. Check Docker inventory before trying again.'
        )
      })
      .then(({ rejection, steps }) => {
        if (rejection) throw new Error(rejection)
        const imageReduction = steps.find(
          (step) => step.resource === 'images'
        )?.storage_reduction_bytes
        const reported = steps.reduce(
          (total, step) =>
            total +
            (step.storage_reduction_bytes == null ? step.reclaimed_bytes : 0),
          0
        )
        const details = [
          imageReduction != null &&
            (imageReduction > 0
              ? `Image disk usage fell by ${bytes(imageReduction)}.`
              : 'Image storage reduction was 0 B.'),
          reported > 0 &&
            `Docker reported ${bytes(reported)} reclaimed${imageReduction != null ? ' from other resources' : ''}.`,
        ]
          .filter(Boolean)
          .join(' ')
        const failed = steps.find((step) => !step.completed)
        if (failed || !steps.length) {
          const resource = failed ? resourceNames[failed.resource] : undefined
          const prefix = details ? `${details} ` : ''
          throw new Error(
            `${prefix}Docker did not confirm cleanup${resource ? ` for ${resource}` : ''}. Check inventory before trying again.`
          )
        }
        if (!steps.some((step) => step.removed))
          return 'No unused Docker resources matched your selection.'
        return details || 'Docker prune completed. Removed unused resources.'
      })

    try {
      await notify.promise(request, {
        loading: 'Pruning Docker resources…',
        success: (message) => message,
      })
    } catch {
      // Sonner reports the outcome, including partial completion.
    } finally {
      pending.current = false
      setBusy(false)
      setConfirming(false)
    }
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Prune Docker</h2>
        </CardTitle>
      </CardHeader>
      <CardContent className='grid min-w-0 gap-4'>
        {unavailable && (
          <Alert>
            <AlertDescription>{unavailable}</AlertDescription>
          </Alert>
        )}
        <fieldset
          disabled={busy || Boolean(unavailable)}
          className='grid min-w-0 gap-1'
        >
          <legend className='sr-only'>Resources to prune</legend>
          {choices.map(({ key, label }) => (
            <label
              key={key}
              className={`flex min-h-8 min-w-0 items-start gap-3 py-1 text-sm wrap-anywhere has-disabled:text-muted-foreground ${key === 'all_unused_images' ? 'ms-6' : ''}`}
            >
              <input
                type='checkbox'
                className='mt-0.5 size-4 shrink-0 accent-primary focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring'
                checked={options[key]}
                disabled={key === 'all_unused_images' && !options.images}
                onChange={(event) => {
                  const checked = event.target.checked
                  setOptions((current) => ({
                    ...current,
                    [key]: checked,
                    ...(key === 'images' && !checked
                      ? { all_unused_images: false }
                      : {}),
                  }))
                }}
              />
              <span className='min-w-0'>{label}</span>
            </label>
          ))}
        </fieldset>
        <ActionButton
          ref={trigger}
          icon={BrushCleaning}
          variant='outline'
          className='justify-self-start'
          aria-haspopup='dialog'
          disabled={Boolean(unavailable) || !anySelected}
          onClick={() => setConfirming(true)}
        >
          Prune Docker
        </ActionButton>
      </CardContent>
      {confirming && (
        <ConfirmDialog
          open
          onOpenChange={(open) => {
            if (!open) setConfirming(false)
          }}
          onCloseAutoFocus={(event) => {
            if (trigger.current?.isConnected) {
              event.preventDefault()
              trigger.current.focus()
            }
          }}
          title='Prune Docker?'
          description={`Docker will permanently remove the selected unused resources from ${item.name}. Do you want to continue?`}
          confirmText='Prune Docker'
          destructive
          icon={BrushCleaning}
          busy={busy}
          confirmDisabled={Boolean(unavailable) || !anySelected}
          onConfirm={() => void submit()}
        />
      )}
    </Card>
  )
}
