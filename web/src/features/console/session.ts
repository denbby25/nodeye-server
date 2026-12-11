import { monitoring } from '@/config/monitoring'
import { diagnostic } from '@/lib/diagnostics'
import { ApiError, type LiveSession } from '@/features/monitoring/api'

export type Session = LiveSession & { setup_required: boolean }

export async function sessionRequest<T>(
  endpoint: 'session' | 'setup' | 'account' | 'account/password',
  method = 'GET',
  body?: object
): Promise<T> {
  const headers = new Headers({ 'x-nodeye-client': 'v1' })
  if (method !== 'GET') {
    const session = await sessionRequest<Session>('session')
    if (session.request_proof)
      headers.set('x-nodeye-request-proof', session.request_proof)
  }
  if (body) headers.set('Content-Type', 'application/json')
  const operation = `HTTP ${method} /api/v1/${endpoint}`
  const started = performance.now()
  const response = await fetch(`${monitoring.api}/${endpoint}`, {
    method,
    mode: 'same-origin',
    headers,
    body: body ? JSON.stringify(body) : undefined,
    signal: AbortSignal.timeout(10_000),
  }).catch((error: unknown) => {
    diagnostic(`${operation} failed to connect or timed out`, 'warn')
    throw error
  })
  diagnostic(
    `${operation} -> ${response.status} in ${Math.round(performance.now() - started)} ms`,
    response.status >= 500 ? 'warn' : 'debug'
  )
  if (response.status === 204) return undefined as T
  const payload = await response.json().catch((error: unknown) => {
    diagnostic(`${operation} returned an unreadable response`, 'warn')
    throw error
  })
  if (!response.ok) {
    throw new ApiError(payload.message || 'The request failed.', payload.code)
  }
  return payload
}
