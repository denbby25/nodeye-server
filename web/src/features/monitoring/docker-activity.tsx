import { useEffect, useRef, useState } from 'react'
import {
  Activity,
  ChevronDown,
  CircleCheck,
  CircleX,
  LoaderCircle,
} from 'lucide-react'
import { Badge } from '@/components/ui/badge'
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from '@/components/ui/sheet'
import type {
  DockerActivity,
  DockerActivityAction,
  DockerActivityController,
} from './use-docker-activity'

const actionLabels: Record<DockerActivityAction, [string, string]> = {
  start: ['Starting container', 'Container started'],
  stop: ['Stopping container', 'Container stopped'],
  restart: ['Restarting container', 'Container restarted'],
  recreate: ['Recreating container', 'Container recreated'],
  remove: ['Removing container', 'Container removed'],
  pull: ['Pulling image', 'Image pulled'],
}

function ActivityOutput({
  activity,
  defaultOpen,
}: {
  activity: DockerActivity
  defaultOpen: boolean
}) {
  const [open, setOpen] = useState(defaultOpen)
  return (
    <>
      <button
        type='button'
        aria-expanded={open}
        className='flex w-full items-center justify-between gap-2 rounded-md pt-1 text-start text-xs font-medium text-muted-foreground hover:text-foreground'
        onClick={() => setOpen((value) => !value)}
      >
        Output
        <ChevronDown
          aria-hidden='true'
          className={`size-4 transition-transform ${open ? 'rotate-180' : ''}`}
        />
      </button>
      {open && <ActivityTerminal text={activity.text} />}
    </>
  )
}

function ActivityTerminal({ text }: { text: string }) {
  const output = useRef<HTMLPreElement>(null)
  useEffect(() => {
    const element = output.current
    if (element) element.scrollTop = element.scrollHeight
  }, [text])
  return (
    <pre
      ref={output}
      tabIndex={0}
      aria-label='Docker activity output'
      className='mt-2 max-h-72 min-h-24 overflow-auto rounded-md border bg-muted/40 p-3 text-xs break-words whitespace-pre-wrap tabular-nums focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring'
    >
      {text || 'Waiting for Docker output…'}
    </pre>
  )
}

function ActivityIcon({ status }: { status: DockerActivity['status'] }) {
  if (status === 'running')
    return <LoaderCircle aria-hidden='true' className='size-4 animate-spin' />
  if (status === 'completed')
    return (
      <CircleCheck aria-hidden='true' className='size-4 text-emerald-600' />
    )
  return <CircleX aria-hidden='true' className='size-4 text-destructive' />
}

function ActivityRow({ activity }: { activity: DockerActivity }) {
  return (
    <li className='border-b py-3 last:border-b-0'>
      <div className='flex min-w-0 items-start gap-3'>
        <span className='mt-0.5 text-muted-foreground'>
          <ActivityIcon status={activity.status} />
        </span>
        <div className='grid min-w-0 flex-1 gap-1'>
          <div className='flex min-w-0 flex-wrap items-center gap-2'>
            <p className='min-w-0 font-medium wrap-anywhere'>
              {actionLabels[activity.action][0]}
            </p>
            <Badge
              variant={
                activity.status === 'failed'
                  ? 'destructive'
                  : activity.status === 'completed'
                    ? 'secondary'
                    : 'default'
              }
            >
              {activity.status === 'running'
                ? 'In progress'
                : activity.status === 'completed'
                  ? actionLabels[activity.action][1]
                  : 'Failed'}
            </Badge>
          </div>
          <p className='min-w-0 text-sm wrap-anywhere'>{activity.name}</p>
          <p className='text-xs text-muted-foreground'>
            {[activity.server, new Date(activity.createdAt).toLocaleString()]
              .filter(Boolean)
              .join(' · ')}
          </p>
          {activity.progress && (
            <p className='text-xs text-muted-foreground'>{activity.progress}</p>
          )}
          <ActivityOutput
            activity={activity}
            defaultOpen={activity.status === 'running'}
          />
        </div>
      </div>
    </li>
  )
}

export function DockerActivityDrawer({
  activity,
}: {
  activity: DockerActivityController
}) {
  const running = activity.runningCount
  return (
    <Sheet open={activity.open} onOpenChange={activity.setOpen}>
      <SheetContent side='right' className='w-full sm:max-w-[32rem]'>
        <SheetHeader className='border-b'>
          <SheetTitle className='flex items-center gap-2'>
            <Activity aria-hidden='true' className='size-4' />
            Docker events
          </SheetTitle>
          <SheetDescription>
            {activity.activities.length}{' '}
            {activity.activities.length === 1 ? 'event' : 'events'}
            {running > 0
              ? ` · ${running} in progress`
              : ' · All activity finished'}
          </SheetDescription>
        </SheetHeader>
        {activity.activities.length ? (
          <ol className='min-h-0 flex-1 overflow-y-auto px-4'>
            {activity.activities.map((item) => (
              <ActivityRow key={item.id} activity={item} />
            ))}
          </ol>
        ) : (
          <p className='px-4 text-sm text-muted-foreground'>
            No Docker activity yet.
          </p>
        )}
      </SheetContent>
    </Sheet>
  )
}
