import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { LiveClient } from './api'
import type { ContainerAction } from './use-container-actions'

const maxCharacters = 256 * 1024
const maxLines = 1000

export type DockerActivityAction = ContainerAction | 'pull'

export type DockerActivityInput = {
  id: string
  agent: string
  container?: string
  resource: 'container' | 'image'
  action: DockerActivityAction
  name: string
  server?: string
}

export type DockerActivity = DockerActivityInput & {
  createdAt: string
  status: 'running' | 'completed' | 'failed'
  progress: string
  text: string
  accepted: boolean
}

export type DockerActivityController = {
  activities: DockerActivity[]
  runningCount: number
  open: boolean
  show: () => void
  setOpen: (open: boolean) => void
  begin: (input: DockerActivityInput) => void
  accept: (id: string) => void
  finish: (id: string, error?: string) => void
}

function clampText(text: string) {
  let value = text.slice(-maxCharacters)
  const lines = value.split('\n')
  if (lines.length > maxLines) value = lines.slice(-maxLines).join('\n')
  return value
}

function appendText(text: string, chunk: string) {
  return clampText(text + chunk)
}

function terminalStatus(state: string | null | undefined) {
  return state === 'succeeded' ? 'completed' : 'failed'
}

function keepActivities(activities: DockerActivity[]) {
  let finished = 0
  return activities.filter(
    (activity) => activity.status === 'running' || ++finished <= 50
  )
}

export function useDockerActivity(live?: LiveClient): DockerActivityController {
  const [activities, setActivities] = useState<DockerActivity[]>([])
  const [open, setOpen] = useState(false)
  const current = useRef<DockerActivity[]>([])
  useEffect(() => {
    current.current = activities
  }, [activities])

  const update = useCallback(
    (id: string, change: (activity: DockerActivity) => DockerActivity) => {
      setActivities((previous) => {
        let changed = false
        const next = previous.map((activity) => {
          if (activity.id !== id) return activity
          changed = true
          return change(activity)
        })
        return changed ? keepActivities(next) : previous
      })
    },
    []
  )

  useEffect(() => {
    if (!live) return
    const stop = live.listen((event) => {
      if (!('operation' in event)) return
      const id = event.operation
      switch (event.type) {
        case 'operation.snapshot':
          update(id, (activity) => ({
            ...activity,
            accepted: true,
            text: clampText(event.text),
            progress: event.progress ?? '',
            status: event.ended ? terminalStatus(event.state) : activity.status,
          }))
          break
        case 'operation.chunk':
          update(id, (activity) => ({
            ...activity,
            accepted: true,
            text: appendText(activity.text, event.text),
          }))
          break
        case 'operation.progress':
          update(id, (activity) => ({
            ...activity,
            accepted: true,
            progress: event.message,
          }))
          break
        case 'operation.end':
          update(id, (activity) => ({
            ...activity,
            accepted: true,
            progress: '',
            status: terminalStatus(event.state),
            text: event.message
              ? appendText(activity.text, `${event.message}\n`)
              : activity.text,
          }))
          break
      }
    })
    for (const activity of current.current) {
      if (activity.status === 'running' && activity.accepted) {
        void live
          .request({ op: 'watch_operation', operation: activity.id })
          .catch(() => {
            // Polling still confirms the operation.
          })
      }
    }
    return stop
  }, [live, update])

  const begin = useCallback((input: DockerActivityInput) => {
    setActivities((previous) => {
      if (previous.some((activity) => activity.id === input.id)) {
        return previous
      }
      return keepActivities([
        {
          ...input,
          createdAt: new Date().toISOString(),
          status: 'running',
          progress: '',
          text: '',
          accepted: false,
        },
        ...previous,
      ])
    })
  }, [])

  const accept = useCallback(
    (id: string) => {
      update(id, (activity) => ({ ...activity, accepted: true }))
      void live?.request({ op: 'watch_operation', operation: id }).catch(() => {
        // Polling still confirms the operation.
      })
    },
    [update, live]
  )

  const finish = useCallback(
    (id: string, error?: string) => {
      update(id, (activity) => {
        if (activity.status !== 'running') return activity
        const failed = Boolean(error)
        return {
          ...activity,
          status: failed ? 'failed' : 'completed',
          progress: '',
          text: error ? appendText(activity.text, `${error}\n`) : activity.text,
        }
      })
    },
    [update]
  )

  const runningCount = activities.filter(
    (activity) => activity.status === 'running'
  ).length

  return useMemo(
    () => ({
      activities,
      runningCount,
      open,
      show: () => setOpen(true),
      setOpen,
      begin,
      accept,
      finish,
    }),
    [activities, runningCount, open, begin, accept, finish]
  )
}
