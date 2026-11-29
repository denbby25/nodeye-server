import { LogOut, Settings, UserRound } from 'lucide-react'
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

type ProfileMenuProps = {
  name: string
  onAccount: () => void
  onSettings: () => void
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

export function ProfileDropdown({
  name,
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
          <span
            aria-hidden='true'
            className='grid size-8 shrink-0 place-items-center rounded-full bg-muted text-xs font-medium'
          >
            {initials(name)}
          </span>
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent className='w-56' sideOffset={4}>
        <DropdownMenuLabel className='font-normal'>
          <p className='text-sm leading-none font-medium wrap-anywhere'>
            {name}
          </p>
        </DropdownMenuLabel>
        <DropdownMenuSeparator />
        <DropdownMenuGroup>
          <DropdownMenuItem onSelect={onAccount}>
            <UserRound />
            Account
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={onSettings}>
            <Settings />
            Settings
          </DropdownMenuItem>
        </DropdownMenuGroup>
        <DropdownMenuSeparator />
        <DropdownMenuItem variant='destructive' onSelect={onSignOut}>
          <LogOut />
          Sign out
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
