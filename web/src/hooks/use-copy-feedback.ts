import { useCallback, useEffect, useRef, useState } from 'react'

const feedbackDuration = 2000

export function useCopyFeedback() {
  const [copied, setCopied] = useState(false)
  const timeout = useRef<number | undefined>(undefined)

  useEffect(() => () => window.clearTimeout(timeout.current), [])

  const markCopied = useCallback(() => {
    setCopied(true)
    window.clearTimeout(timeout.current)
    timeout.current = window.setTimeout(
      () => setCopied(false),
      feedbackDuration
    )
  }, [])

  return { copied, markCopied }
}
