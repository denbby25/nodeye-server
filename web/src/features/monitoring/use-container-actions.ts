import { useEffect, useState } from 'react'
import { toast } from 'sonner'
import { ApiError, createRequestId, type LiveClient } from './api'
import type { Container } from './model'
import type { DockerActivityController } from './use-docker-activity'

export type ContainerAction =
  'start' | 'stop' | 'restart' | 'recreate' | 'remove'

type Task = {
  container: Container
  action: ContainerAction
  deadline: number
  progress: string
}
type Operation = {
  id: string
  state: 'pending' | 'succeeded' | 'rejected' | 'failed' | 'unknown'
  progress?: string | null
  message?: string | null
  confirmed: boolean
}

const position = 'bottom-right' as const
const initial = {
  start: 'Requesting container start',
  stop: 'Requesting container stop',
  restart: 'Requesting container restart',
  recreate: 'Requesting container recreation',
  remove: 'Requesting container removal',
}

const confirmedMessage = {
  start: 'Container is running',
  stop: 'Container stopped',
  restart: 'Container is running',
  recreate: 'Container is running',
  remove: 'Container removed',
}

export function useContainerActions(
  live: LiveClient | undefined,
  activity: DockerActivityController
) {
  const [tasks, setTasks] = useState<Record<string, Task>>({})
  const finishActivity = activity.finish

  async function run(
    container: Container,
    action: ContainerAction,
    repull = true
  ) {
    if (
      !live ||
      Object.values(tasks).some(
        (task) =>
          task.container.agent === container.agent &&
          task.container.id === container.id
      )
    )
      return
    const id = createRequestId()
    const deadline = Date.now() + (action === 'recreate' ? 330_000 : 75_000)
    const progress = initial[action]
    setTasks((previous) => ({
      ...previous,
      [id]: { container, action, deadline, progress },
    }))
    activity.begin({
      id,
      agent: container.agent,
      container: container.id,
      resource: 'container',
      action,
      name: container.name,
      server: container.server_name,
    })
    toast.loading(progress, {
      id,
      description: container.name,
      duration: Infinity,
      dismissible: false,
      position,
    })
    try {
      await live.request(
        {
          op: 'container_action',
          agent: container.agent,
          container: container.id,
          action: action === 'recreate' && !repull ? 'recreate_local' : action,
        },
        id
      )
      activity.accept(id)
    } catch (error) {
      if (error instanceof ApiError) {
        activity.finish(id, error.message)
        toast.error(error.message, {
          id,
          description: container.name,
          duration: Infinity,
          dismissible: true,
          position,
        })
        setTasks((previous) => {
          const next = { ...previous }
          delete next[id]
          return next
        })
      }
      // A transport error can follow dispatch. Follow the request ID instead of repeating the action.
    }
  }

  useEffect(() => {
    const requests = Object.entries(tasks)
    if (!requests.length) return
    let active = true
    let timer: ReturnType<typeof setTimeout>
    async function update() {
      try {
        const ids = requests.map(([id]) => id)
        const operations: Operation[] = []
        if (live) {
          for (let index = 0; index < ids.length; index += 24) {
            operations.push(
              ...(await live.request<Operation[]>({
                op: 'operation_status',
                ids: ids.slice(index, index + 24),
              }))
            )
          }
        }
        if (!active) return
        const byId = new Map(
          operations.map((operation) => [operation.id, operation])
        )
        const changes = new Map<string, string | null>()
        for (const [id, task] of requests) {
          const operation = byId.get(id)
          if (operation?.confirmed) {
            finishActivity(id)
            toast.success(confirmedMessage[task.action], {
              id,
              description: operation.message || task.container.name,
              duration: 4500,
              dismissible: true,
              position,
            })
            changes.set(id, null)
          } else if (
            (operation &&
              ['rejected', 'failed', 'unknown'].includes(operation.state)) ||
            Date.now() >= task.deadline
          ) {
            finishActivity(
              id,
              operation?.message ??
                'The container state could not be confirmed.'
            )
            toast.error(
              operation?.message ??
                'The container state could not be confirmed.',
              {
                id,
                description: task.container.name,
                duration: Infinity,
                dismissible: true,
                position,
              }
            )
            changes.set(id, null)
          } else {
            const progress = !live
              ? 'Waiting for the connection'
              : operation?.state === 'succeeded'
                ? 'Waiting for Docker inventory to update'
                : operation?.progress || task.progress
            if (progress === task.progress) continue
            toast.loading(progress, {
              id,
              description: task.container.name,
              duration: Infinity,
              dismissible: false,
              position,
            })
            changes.set(id, progress)
          }
        }
        if (changes.size) {
          setTasks((previous) => {
            const next = { ...previous }
            for (const [id, progress] of changes) {
              if (next[id] && progress) next[id] = { ...next[id], progress }
              else delete next[id]
            }
            return next
          })
          return
        }
      } catch {
        // Resume status checks on this connection or after the workspace reconnects.
      }
      if (active) timer = setTimeout(() => void update(), 1000)
    }
    timer = setTimeout(() => void update(), 400)
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [live, tasks, finishActivity])

  return {
    available: Boolean(live),
    run,
    activity,
    pending: Object.values(tasks).map(
      ({ container }) => `${container.agent}/${container.id}`
    ),
  }
}

export type ContainerActions = ReturnType<typeof useContainerActions>
