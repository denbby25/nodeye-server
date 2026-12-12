import { useState, type FormEvent } from 'react'
import { KeyRound, Save } from 'lucide-react'
import { notify } from '@/lib/notifications'
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { ActionButton } from '@/components/action-button'
import { PasswordInput } from '@/components/password-input'
import { ApiError, type Operator } from '@/features/monitoring/api'
import { Title } from '@/features/monitoring/components'
import { CredentialField } from '@/features/monitoring/credential-field'
import { sessionRequest } from './session'

const passwordRules =
  'Use at least eight characters, including an uppercase letter and a number.'
const passwordFields = [
  ['current_password', 'Current password', 'current-password'],
  ['password', 'New password', 'new-password'],
  ['repeat_password', 'Confirm new password', 'new-password'],
] as const
type PasswordField = (typeof passwordFields)[number][0]
const passwordErrorFields: Record<string, PasswordField | undefined> = {
  invalid_current_password: 'current_password',
  invalid_password: 'password',
  password_unchanged: 'password',
  password_mismatch: 'repeat_password',
}

type AccountProps = {
  name: string
  onNameChange: (name: string) => void
  onSessionExpired: () => void
}

function DisplayNameForm({
  name,
  onNameChange,
  onSessionExpired,
}: AccountProps) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (busy) return
    const form = event.currentTarget
    const value = (new FormData(form).get('name') as string).trim()
    if (!value || [...value].length > 80 || /\p{Cc}/u.test(value)) {
      setError('Enter a display name using 1 to 80 characters.')
      return
    }
    setError('')
    setBusy(true)
    try {
      const profile = await notify.promise(
        sessionRequest<Operator>('account', 'PATCH', { name: value }),
        { loading: 'Saving display name…', success: 'Display name saved.' }
      )
      form.reset()
      onNameChange(profile.name)
    } catch (error) {
      if (error instanceof ApiError) {
        if (error.code === 'invalid_name') setError(error.message)
        if (error.code === 'unauthorized') onSessionExpired()
      }
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card>
      <CardHeader className='px-3 sm:px-6'>
        <CardTitle>
          <h2>Profile</h2>
        </CardTitle>
      </CardHeader>
      <CardContent className='px-3 sm:px-6'>
        <form className='grid gap-4' onSubmit={submit} noValidate>
          <CredentialField
            name='account-name'
            label='Display name'
            error={error}
          >
            <Input
              key={name}
              id='account-name'
              name='name'
              autoComplete='name'
              defaultValue={name}
              disabled={busy}
              aria-invalid={Boolean(error)}
              aria-describedby={error ? 'account-name-error' : undefined}
              required
            />
          </CredentialField>
          <ActionButton
            className='justify-self-start'
            type='submit'
            icon={Save}
            loading={busy}
          >
            Save display name
          </ActionButton>
        </form>
      </CardContent>
    </Card>
  )
}

function ChangePasswordForm({
  onSessionExpired,
}: Pick<AccountProps, 'onSessionExpired'>) {
  const [busy, setBusy] = useState(false)
  const [revision, setRevision] = useState(0)
  const [errors, setErrors] = useState<Partial<Record<PasswordField, string>>>(
    {}
  )

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (busy) return
    const fields = new FormData(event.currentTarget)
    const current_password = fields.get('current_password') as string
    const password = fields.get('password') as string
    const repeat_password = fields.get('repeat_password') as string
    const invalid: typeof errors = {}
    if (!current_password)
      invalid.current_password = 'Enter your current password.'
    if (
      [...password].length < 8 ||
      !/\p{Uppercase}/u.test(password) ||
      !/[0-9]/.test(password)
    ) {
      invalid.password = passwordRules
    } else if (new TextEncoder().encode(password).length > 256) {
      invalid.password = 'Use a shorter password.'
    }
    if (!repeat_password) invalid.repeat_password = 'Confirm your new password.'
    else if (password !== repeat_password)
      invalid.repeat_password = 'Passwords do not match.'
    setErrors(invalid)
    if (Object.keys(invalid).length) return
    setBusy(true)
    try {
      await notify.promise(
        sessionRequest<void>('account/password', 'PUT', {
          current_password,
          password,
          repeat_password,
        }),
        { loading: 'Changing password…', success: 'Password changed.' }
      )
      setRevision((value) => value + 1)
    } catch (error) {
      if (error instanceof ApiError) {
        const field = passwordErrorFields[error.code]
        if (field) setErrors({ [field]: error.message })
        if (error.code === 'unauthorized') onSessionExpired()
      }
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card>
      <CardHeader className='px-3 sm:px-6'>
        <CardTitle>
          <h2>Password</h2>
        </CardTitle>
        <CardDescription>
          Changing your password signs out other sessions.
        </CardDescription>
      </CardHeader>
      <CardContent className='px-3 sm:px-6'>
        <form className='grid gap-4' onSubmit={submit} noValidate>
          <div key={revision} className='grid min-w-0 gap-4'>
            {passwordFields.map(([field, label, autoComplete]) => {
              const id = `account-${field}`
              const error = errors[field]
              const showRules = field === 'password' && !error
              return (
                <CredentialField key={id} name={id} label={label} error={error}>
                  <PasswordInput
                    id={id}
                    name={field}
                    autoComplete={autoComplete}
                    visibilityLabel={label.toLowerCase()}
                    disabled={busy}
                    aria-invalid={Boolean(error)}
                    aria-describedby={
                      error
                        ? `${id}-error`
                        : showRules
                          ? 'account-password-rules'
                          : undefined
                    }
                    maxLength={256}
                    required
                  />
                  {showRules && (
                    <p
                      id='account-password-rules'
                      className='text-sm text-muted-foreground'
                    >
                      {passwordRules}
                    </p>
                  )}
                </CredentialField>
              )
            })}
          </div>
          <ActionButton
            className='justify-self-start'
            type='submit'
            icon={KeyRound}
            loading={busy}
          >
            Change password
          </ActionButton>
        </form>
      </CardContent>
    </Card>
  )
}

export function AccountPage(props: AccountProps) {
  return (
    <div className='grid w-full max-w-xl gap-4'>
      <Title title='Account' />
      <DisplayNameForm {...props} />
      <ChangePasswordForm onSessionExpired={props.onSessionExpired} />
    </div>
  )
}
