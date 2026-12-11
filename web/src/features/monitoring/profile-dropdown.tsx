import { ChevronsUpDown, LogOut, Settings, UserRound } from 'lucide-react'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import {
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  useSidebar,
} from '@/components/ui/sidebar'

type ProfileMenuProps = {
  name: string
  plan?: string
  onAccount: () => void
  onSettings?: () => void
  onSignOut: () => void
}

function initials(name: string) {
  const letters = name
    .trim()
    .split(/\s+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((part) => Array.from(part)[0])
    .join('')
    .toUpperCase()
  return letters || '?'
}

function ProfileAvatar({
  name,
  className,
}: {
  name: string
  className?: string
}) {
  return (
    <span
      aria-hidden='true'
      className={cn(
        'grid size-8 shrink-0 place-items-center bg-muted text-xs font-medium',
        className
      )}
    >
      {initials(name)}
    </span>
  )
}

function ProfileMenuContent({
  name,
  plan,
  onAccount,
  onSettings,
  onSignOut,
  className,
  side,
  align,
  sideOffset = 4,
}: ProfileMenuProps & {
  className?: string
  side?: 'top' | 'right' | 'bottom' | 'left'
  align?: 'start' | 'center' | 'end'
  sideOffset?: number
}) {
  return (
    <DropdownMenuContent
      className={cn('w-56', className)}
      side={side}
      align={align}
      sideOffset={sideOffset}
    >
      <DropdownMenuLabel className='font-normal'>
        <div className='grid min-w-0 gap-1.5'>
          <p className='text-sm leading-none font-medium wrap-anywhere'>
            {name}
          </p>
          {plan !== undefined && (
            <p className='text-xs leading-none wrap-anywhere text-muted-foreground'>
              {plan}
            </p>
          )}
        </div>
      </DropdownMenuLabel>
      <DropdownMenuSeparator />
      <DropdownMenuGroup>
        <DropdownMenuItem onSelect={onAccount}>
          <UserRound />
          Account
        </DropdownMenuItem>
        {onSettings && (
          <DropdownMenuItem onSelect={onSettings}>
            <Settings />
            Settings
          </DropdownMenuItem>
        )}
      </DropdownMenuGroup>
      <DropdownMenuSeparator />
      <DropdownMenuItem variant='destructive' onSelect={onSignOut}>
        <LogOut />
        Sign out
      </DropdownMenuItem>
    </DropdownMenuContent>
  )
}

export function ProfileDropdown({
  name,
  plan,
  onAccount,
  onSettings,
  onSignOut,
}: ProfileMenuProps) {
  return (
    <DropdownMenu modal={false}>
      <DropdownMenuTrigger asChild>
        <Button
          variant='ghost'
          size='icon'
          className='rounded-full'
          aria-label={`Profile menu for ${name}`}
          title={name}
        >
          <ProfileAvatar name={name} className='rounded-full' />
        </Button>
      </DropdownMenuTrigger>
      <ProfileMenuContent
        name={name}
        plan={plan}
        onAccount={onAccount}
        onSettings={onSettings}
        onSignOut={onSignOut}
      />
    </DropdownMenu>
  )
}

export function SidebarProfile({
  name,
  plan,
  onAccount,
  onSignOut,
}: ProfileMenuProps) {
  const { isMobile } = useSidebar()
  return (
    <SidebarMenu>
      <SidebarMenuItem>
        <DropdownMenu modal={false}>
          <DropdownMenuTrigger asChild>
            <SidebarMenuButton
              size='lg'
              className='data-[state=open]:bg-sidebar-accent data-[state=open]:text-sidebar-accent-foreground'
            >
              <ProfileAvatar name={name} className='rounded-lg' />
              <div className='grid min-w-0 flex-1 text-start text-sm leading-tight'>
                <span className='truncate font-semibold'>{name}</span>
                <span className='truncate text-xs text-muted-foreground'>
                  {plan}
                </span>
              </div>
              <ChevronsUpDown className='ms-auto size-4' />
            </SidebarMenuButton>
          </DropdownMenuTrigger>
          <ProfileMenuContent
            name={name}
            plan={plan}
            onAccount={onAccount}
            onSignOut={onSignOut}
            className='w-(--radix-dropdown-menu-trigger-width) min-w-56 rounded-lg'
            side={isMobile ? 'bottom' : 'right'}
            align='end'
          />
        </DropdownMenu>
      </SidebarMenuItem>
    </SidebarMenu>
  )
}
