import { useEffect, useState } from 'react'
import { notify } from '@/lib/notifications'
import { createRequestId, type LiveClient } from './api'

const maxCharacters = 256 * 1024
type LogStatus = 'connecting' | 'live' | 'offline' | 'ended'

export function useContainerLogs(
  live: LiveClient | undefined,
  agent: string,
  container: string,
  ready: boolean
) {
  const [attempt, setAttempt] = useState(0)
  const [output, setOutput] = useState({
    text: '',
    state: 'connecting' as Exclude<LogStatus, 'offline'>,
    error: '',
    live: undefined as LiveClient | undefined,
    attempt: -1,
  })

  useEffect(() => {
    if (!live || !ready) return
    const requested = createRequestId()
    let stream: string | undefined
    let active = true
    let frame = 0
    let text = ''

    function publish(state: 'live' | 'ended', error = '') {
      cancelAnimationFrame(frame)
      frame = 0
      setOutput({ text, state, error, live, attempt })
    }

    const stop = live.listen((event) => {
      if (!('stream' in event) || stream !== event.stream) return
      if (event.type === 'log.end') {
        stream = undefined
        publish('ended', event.error ?? '')
        if (event.error) notify.error(new Error(event.error))
      } else {
        text = (text + event.text).slice(-maxCharacters)
        if (!frame) frame = requestAnimationFrame(() => publish('live'))
      }
    })

    void live
      .request<{ stream: string }>({
        op: 'open_logs',
        agent,
        container,
        stream: requested,
      })
      .then(
        (reply) => {
          if (!active) return
          stream = reply.stream
          publish('live')
        },
        (error: Error) => {
          if (!active) return
          setOutput((previous) => ({
            ...previous,
            state: 'ended',
            error: error.message,
            live,
            attempt,
          }))
          notify.error(error)
        }
      )

    return () => {
      active = false
      stop()
      cancelAnimationFrame(frame)
      // The client-generated stream ID also cancels an open request still in flight.
      void live.request({ op: 'close_logs', stream: requested }).catch(() => {})
    }
  }, [live, agent, container, ready, attempt])

  const current = output.live === live && output.attempt === attempt
  const status: LogStatus =
    !live || !ready ? 'offline' : current ? output.state : 'connecting'
  return {
    text: output.text,
    status,
    error: live && ready && current ? output.error : '',
    retry: () => setAttempt((previous) => previous + 1),
  }
}
