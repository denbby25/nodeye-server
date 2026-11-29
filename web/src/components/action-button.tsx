import { type ComponentProps, type ReactNode } from 'react'
import { type LucideIcon, LoaderCircle } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/ui/tooltip'

type ActionButtonProps = Omit<ComponentProps<typeof Button>, 'asChild'> & {
  icon: LucideIcon
  loading?: boolean
}

export function ActionButton({
  icon: Icon,
  loading = false,
  disabled,
  children,
  ...props
}: ActionButtonProps) {
  return (
    <Button
      {...props}
      disabled={disabled || loading}
      aria-busy={loading || undefined}
    >
      {loading ? (
        <LoaderCircle className='motion-safe:animate-spin' aria-hidden='true' />
      ) : (
        <Icon aria-hidden='true' />
      )}
      {children}
    </Button>
  )
}

type IconButtonProps = Omit<
  ComponentProps<typeof Button>,
  'children' | 'asChild'
> & {
  label: string
} & (
    | { icon: LucideIcon; children?: never; loading?: boolean }
    | { icon?: never; children: ReactNode; loading?: never }
  )

export function IconButton({
  label,
  icon,
  children,
  loading,
  ...props
}: IconButtonProps) {
  const buttonProps = {
    type: 'button',
    variant: 'ghost',
    size: 'icon',
    'aria-label': label,
    ...props,
  } satisfies ComponentProps<typeof Button>

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        {icon ? (
          <ActionButton {...buttonProps} icon={icon} loading={loading} />
        ) : (
          <Button {...buttonProps}>{children}</Button>
        )}
      </TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}
