import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useState,
  type FormEvent,
} from 'react'
import { monitoring } from '@/config/monitoring'
import { LogIn, RefreshCw, ShieldCheck } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Alert, AlertDescription } from '@/components/ui/alert'
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Skeleton } from '@/components/ui/skeleton'
import { ActionButton } from '@/components/action-button'
import { PasswordInput } from '@/components/password-input'
import { ApiError, LiveClient, type Operator } from '@/features/monitoring/api'
import { CredentialField as Field } from '@/features/monitoring/credential-field'
import { Logo, Workspace } from '@/features/monitoring/workspace'
import { AccountPage } from './account'
import { sessionRequest, type Session } from './session'
import { SettingsPage } from './settings'

const AuditLog = lazy(() => import('./audit-log'))
const openLive = (
  proof: string | null,
  onOpen: () => void,
  onClose: (code: number) => void
) => new LiveClient(monitoring.liveUrl, proof, onOpen, onClose)
const getLiveSession = () => sessionRequest<Session>('session')
const endSession = () => sessionRequest<void>('session', 'DELETE')
const pushUrl = (url: string) => history.pushState(null, '', url)

function openDashboard() {
  if (location.pathname === '/') {
    history.replaceState(null, '', '/overview')
  }
}

export function MonitoringApp() {
  const [state, setState] = useState<Session>()
  const [error, setError] = useState('')
  const [attempt, setAttempt] = useState(0)
  const signedOut = useCallback(
    () =>
      setState({ setup_required: false, session: null, request_proof: null }),
    []
  )

  useEffect(() => {
    let active = true
    sessionRequest<Session>('session').then(
      (result) => {
        if (!active) return
        if (result.session) openDashboard()
        setState(result)
      },
      (reason: Error) => {
        if (active) {
          setError(reason.message)
          notify.error(reason)
        }
      }
    )
    return () => {
      active = false
    }
  }, [attempt])

  if (!state) {
    return (
      <main className='container mx-auto flex min-h-svh items-center justify-center p-4'>
        {error ? (
          <Card className='w-full max-w-sm'>
            <CardHeader>
              <CardTitle>Unable to reach {monitoring.name}</CardTitle>
              <CardDescription>{error}</CardDescription>
            </CardHeader>
            <CardContent>
              <ActionButton
                icon={RefreshCw}
                onClick={() => {
                  setError('')
                  setAttempt(attempt + 1)
                }}
              >
                Retry
              </ActionButton>
            </CardContent>
          </Card>
        ) : (
          <Skeleton
            className='h-40 w-full max-w-sm'
            aria-label='Loading session'
          />
        )}
      </main>
    )
  }
  const operator = state.session
  if (operator) {
    return (
      <Workspace
        operator={operator}
        signedOut={signedOut}
        openLive={openLive}
        getLiveSession={getLiveSession}
        endSession={endSession}
        pushUrl={pushUrl}
        audit={(snapshot, live) => (
          <Suspense
            fallback={
              <Skeleton className='h-64' aria-label='Loading audit log' />
            }
          >
            <AuditLog key={snapshot?.time_zone} live={live} />
          </Suspense>
        )}
        settings={(props) => <SettingsPage {...props} />}
        account={() => (
          <AccountPage
            name={operator.name}
            onSessionExpired={signedOut}
            onNameChange={(name) =>
              setState((current) =>
                current?.session
                  ? { ...current, session: { ...current.session, name } }
                  : current
              )
            }
          />
        )}
      />
    )
  }
  return (
    <Credentials
      key={String(state.setup_required)}
      setup={state.setup_required}
      signedIn={(session) => {
        openDashboard()
        setState({ setup_required: false, session, request_proof: null })
      }}
    />
  )
}

function Credentials({
  setup,
  signedIn,
}: {
  setup: boolean
  signedIn: (session: Operator) => void
}) {
  const [busy, setBusy] = useState(false)
  const [errors, setErrors] = useState<Record<string, string>>({})
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (busy) return
    const fields = new FormData(event.currentTarget)
    const password = String(fields.get('password') || '')
    const name = String(fields.get('name') || '').trim()
    const repeat_password = String(fields.get('repeat_password') || '')
    const invalid: Record<string, string> = {}
    if (setup && !name) invalid.name = 'Enter your name.'
    if (
      setup &&
      ([...password].length < 8 ||
        !/\p{Lu}/u.test(password) ||
        !/[0-9]/.test(password))
    ) {
      invalid.password =
        'Use at least eight characters, including an uppercase letter and a number.'
    } else if (!password) invalid.password = 'Enter your password.'
    if (setup && password !== repeat_password)
      invalid.repeat_password = 'Passwords do not match.'
    setErrors(invalid)
    if (Object.keys(invalid).length) return
    setBusy(true)
    try {
      const operator = await notify.promise(
        sessionRequest<Operator>(
          setup ? 'setup' : 'session',
          'POST',
          setup ? { name, password, repeat_password } : { password }
        ),
        {
          loading: setup ? 'Creating your account…' : 'Signing in…',
          success: setup ? 'Setup complete.' : 'Signed in.',
        }
      )
      signedIn(operator)
    } catch (error) {
      if (error instanceof ApiError) {
        const field =
          error.code === 'invalid_name'
            ? 'name'
            : error.code === 'password_mismatch'
              ? 'repeat_password'
              : ['forbidden', 'untrusted_origin'].includes(error.code)
                ? 'form'
                : 'password'
        setErrors({ [field]: error.message })
      }
    } finally {
      setBusy(false)
    }
  }
  return (
    <main className='container grid min-h-svh max-w-none items-center justify-center px-4'>
      <div className='mx-auto flex w-full flex-col justify-center space-y-2 py-8 sm:p-8'>
        <div className='mb-4 flex items-center justify-center gap-2'>
          <Logo />
          <h1 className='text-xl font-medium'>{monitoring.name}</h1>
        </div>
        <Card className='w-full max-w-sm gap-4'>
          <CardHeader>
            <CardTitle className='text-lg tracking-tight'>
              {setup ? 'Set up your server' : 'Sign in'}
            </CardTitle>
            <CardDescription>
              {setup
                ? 'Create the operator account for this installation.'
                : 'Enter your server password.'}
            </CardDescription>
          </CardHeader>
          <CardContent>
            <form className='grid gap-4' onSubmit={submit} noValidate>
              {setup && (
                <Field label='Your name' name='name' error={errors.name}>
                  <Input
                    id='name'
                    name='name'
                    autoComplete='name'
                    maxLength={80}
                    aria-invalid={!!errors.name}
                    aria-describedby={errors.name ? 'name-error' : undefined}
                    required
                  />
                </Field>
              )}
              <Field label='Password' name='password' error={errors.password}>
                <PasswordInput
                  id='password'
                  name='password'
                  autoComplete={setup ? 'new-password' : 'current-password'}
                  maxLength={256}
                  aria-invalid={!!errors.password}
                  aria-describedby={
                    errors.password
                      ? 'password-error'
                      : setup
                        ? 'password-rules'
                        : undefined
                  }
                  required
                />
                {setup && !errors.password && (
                  <p
                    id='password-rules'
                    className='text-sm text-muted-foreground'
                  >
                    Use at least eight characters, including an uppercase letter
                    and a number.
                  </p>
                )}
              </Field>
              {setup && (
                <Field
                  label='Repeat password'
                  name='repeat_password'
                  error={errors.repeat_password}
                >
                  <PasswordInput
                    id='repeat_password'
                    name='repeat_password'
                    autoComplete='new-password'
                    maxLength={256}
                    aria-invalid={!!errors.repeat_password}
                    aria-describedby={
                      errors.repeat_password
                        ? 'repeat_password-error'
                        : undefined
                    }
                    required
                  />
                </Field>
              )}
              {errors.form && (
                <Alert variant='destructive'>
                  <AlertDescription>{errors.form}</AlertDescription>
                </Alert>
              )}
              <ActionButton
                className='w-full'
                type='submit'
                icon={setup ? ShieldCheck : LogIn}
                loading={busy}
              >
                {setup ? 'Complete setup' : 'Sign in'}
              </ActionButton>
            </form>
          </CardContent>
        </Card>
      </div>
    </main>
  )
}
