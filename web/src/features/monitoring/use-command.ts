import { useState } from 'react'
import { notify } from '@/lib/notifications'
import type { LiveClient } from './api'

export function useCommand(live?: LiveClient) {
  const [busy, setBusy] = useState(false)
  async function run(command: object, success: string) {
    if (!live || busy) return false
    setBusy(true)
    try {
      await notify.promise(live.request(command), {
        loading: 'Saving…',
        success,
      })
      return true
    } catch {
      return false
    } finally {
      setBusy(false)
    }
  }
  return { run, busy }
}
