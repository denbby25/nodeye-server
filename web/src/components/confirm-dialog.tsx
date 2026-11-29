import type { ReactNode } from 'react'
import { type LucideIcon, Check, Trash2, X } from 'lucide-react'
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog'
import { ActionButton } from '@/components/action-button'

export function ConfirmDialog({
  open,
  onOpenChange,
  onCloseAutoFocus,
  title,
  description,
  confirmText = 'Confirm',
  destructive = false,
  busy = false,
  confirmDisabled = false,
  children,
  contentClassName,
  icon,
  onConfirm,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  onCloseAutoFocus?: (event: Event) => void
  title: string
  description: string
  confirmText?: string
  destructive?: boolean
  busy?: boolean
  confirmDisabled?: boolean
  children?: ReactNode
  contentClassName?: string
  icon?: LucideIcon
  onConfirm: () => void
}) {
  return (
    <AlertDialog
      open={open}
      onOpenChange={(next) => {
        if (!busy) onOpenChange(next)
      }}
    >
      <AlertDialogContent
        className={contentClassName}
        onCloseAutoFocus={onCloseAutoFocus}
      >
        <AlertDialogHeader className='text-start'>
          <AlertDialogTitle>{title}</AlertDialogTitle>
          <AlertDialogDescription className='wrap-anywhere'>
            {description}
          </AlertDialogDescription>
        </AlertDialogHeader>
        {children}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={busy}>
            <X aria-hidden='true' />
            Cancel
          </AlertDialogCancel>
          <ActionButton
            type='button'
            variant={destructive ? 'destructive' : 'default'}
            icon={icon ?? (destructive ? Trash2 : Check)}
            loading={busy}
            disabled={confirmDisabled}
            onClick={onConfirm}
          >
            {confirmText}
          </ActionButton>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  )
}
