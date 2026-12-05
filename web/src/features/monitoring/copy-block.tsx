import { useRef, useState } from 'react'
import { Check, Copy } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { cn } from '@/lib/utils'
import { useCopyFeedback } from '@/hooks/use-copy-feedback'
import { ActionButton, IconButton } from '@/components/action-button'

export function CopyBlock({
  title,
  text,
  code = false,
}: {
  title: string
  text: string
  code?: boolean
}) {
  const block = useRef<HTMLPreElement>(null)
  const [busy, setBusy] = useState(false)
  const { copied, markCopied } = useCopyFeedback()
  async function copy() {
    setBusy(true)
    try {
      if (navigator.clipboard) {
        await navigator.clipboard.writeText(text)
      } else {
        const selection = window.getSelection()
        if (!selection || !block.current)
          throw new Error('Unable to copy text.')

        const range = new Range()
        range.selectNodeContents(block.current)
        selection.removeAllRanges()
        selection.addRange(range)
        if (!document.execCommand('copy')) {
          throw new Error(
            'Use your browser’s Copy command to copy the selected text.'
          )
        }
        selection.removeAllRanges()
      }
      markCopied()
    } catch (error) {
      notify.error(error)
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className='grid min-w-0 gap-2'>
      <span role='status' className='sr-only'>
        {copied ? 'Copied to clipboard.' : ''}
      </span>
      <div className='flex flex-wrap items-center justify-between gap-2'>
        <span className='text-sm font-medium'>{title}</span>
        {!code && (
          <ActionButton
            icon={copied ? Check : Copy}
            type='button'
            variant='outline'
            size='sm'
            loading={busy}
            aria-label={`Copy ${title}`}
            onClick={() => void copy()}
          >
            Copy
          </ActionButton>
        )}
      </div>
      <div
        className={cn(
          'min-w-0 rounded-md border bg-muted',
          code && 'grid grid-cols-[minmax(0,1fr)_auto]'
        )}
      >
        <pre
          ref={block}
          aria-label={code ? title : undefined}
          tabIndex={code ? 0 : undefined}
          className={cn(
            'max-h-56 min-w-0 overflow-auto rounded-md p-3 text-sm',
            code
              ? 'whitespace-pre focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring'
              : 'wrap-anywhere whitespace-pre-wrap'
          )}
        >
          {text}
        </pre>
        {code && (
          <IconButton
            label={`Copy ${title}`}
            icon={copied ? Check : Copy}
            variant='outline'
            className='me-1 mt-1 size-8 self-start dark:bg-muted dark:hover:bg-accent'
            loading={busy}
            onClick={() => void copy()}
          />
        )}
      </div>
    </div>
  )
}
