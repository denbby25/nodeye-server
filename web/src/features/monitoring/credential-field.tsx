import type { ReactNode } from 'react'
import { Label } from '@/components/ui/label'

export function CredentialField({
  name,
  label,
  error,
  children,
}: {
  name: string
  label: string
  error?: string
  children: ReactNode
}) {
  return (
    <div className='grid min-w-0 gap-2'>
      <Label htmlFor={name}>{label}</Label>
      {children}
      {error && (
        <p
          id={`${name}-error`}
          role='alert'
          className='text-sm text-destructive'
        >
          {error}
        </p>
      )}
    </div>
  )
}
