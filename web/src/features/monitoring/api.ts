import { diagnostic } from '@/lib/diagnostics'

export function createRequestId() {
  if (typeof crypto.randomUUID === 'function') return crypto.randomUUID()

  const bytes = crypto.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6] & 0x0f) | 0x40
  bytes[8] = (bytes[8] & 0x3f) | 0x80
  const hex = Array.from(bytes, (byte) =>
    byte.toString(16).padStart(2, '0')
  ).join('')
  return [
    hex.slice(0, 8),
    hex.slice(8, 12),
    hex.slice(12, 16),
    hex.slice(16, 20),
    hex.slice(20),
  ].join('-')
}

export type Operator = { name: string; expires_at: string }
export type LiveSession = {
  session: Operator | null
  request_proof: string | null
}

export class ApiError extends Error {
  constructor(
    message: string,
    readonly code: string
  ) {
    super(message)
  }
}

type Pending = {
  operation: string
  started: number
  timeout: ReturnType<typeof setTimeout>
  resolve: (value: unknown) => void
  reject: (reason: Error) => void
  onChunk?: (data: unknown) => void
}

type LiveEvent =
  | { type: 'snapshot'; subscription: string; data: unknown }
  | { type: 'snapshot.error'; subscription: string; message: string }
  | { type: 'log.chunk'; stream: string; text: string; channel: number }
  | { type: 'log.end'; stream: string; error?: string | null }
  | {
      type: 'operation.snapshot'
      operation: string
      text: string
      progress?: string | null
      state?: string | null
      ended: boolean
    }
  | { type: 'operation.chunk'; operation: string; text: string }
  | { type: 'operation.progress'; operation: string; message: string }
  | {
      type: 'operation.end'
      operation: string
      state: string
      message?: string | null
    }

export class LiveClient {
  private socket: WebSocket
  private pending = new Map<string, Pending>()
  readonly events = new EventTarget()

  constructor(
    endpoint: string,
    proof: string | null,
    onOpen: () => void,
    onClose: (code: number) => void
  ) {
    const url = new URL(endpoint, location.origin)
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:'
    this.socket = new WebSocket(
      url,
      proof ? ['nodeye.v1', `proof.${proof}`] : []
    )
    this.socket.onopen = () => {
      diagnostic('Live connection opened')
      onOpen()
    }
    this.socket.onerror = () => diagnostic('Live connection error', 'warn')
    this.socket.onclose = ({ code }) => {
      diagnostic(
        `Live connection closed (code ${code}, ${this.pending.size} pending)`
      )
      for (const request of this.pending.values()) {
        clearTimeout(request.timeout)
        request.reject(new Error('The live connection closed.'))
      }
      this.pending.clear()
      onClose(code)
    }
    this.socket.onmessage = ({ data }) => {
      let event
      try {
        event = JSON.parse(data)
      } catch (error) {
        diagnostic('Live connection received an unreadable message', 'warn')
        throw error
      }
      if (event.type === 'reply') {
        const request = this.pending.get(event.id)
        if (!request) return
        this.pending.delete(event.id)
        clearTimeout(request.timeout)
        diagnostic(
          `${request.operation} ${event.ok ? 'completed' : 'failed'} in ${Math.round(performance.now() - request.started)} ms`,
          event.ok ? 'debug' : 'warn'
        )
        if (event.ok) request.resolve(event.data)
        else request.reject(new ApiError(event.message, event.code))
      } else if (event.type === 'storage.chunk') {
        this.pending.get(event.id)?.onChunk?.(event.data)
      } else {
        this.events.dispatchEvent(
          new CustomEvent<LiveEvent>('live', { detail: event })
        )
      }
    }
  }

  request<T>(
    command: object,
    id = createRequestId(),
    timeoutMs = 10_000,
    onChunk?: (data: unknown) => void
  ): Promise<T> {
    const name =
      'op' in command &&
      typeof command.op === 'string' &&
      /^[a-z_]{1,40}$/.test(command.op)
        ? command.op
        : '<unknown>'
    const requestId = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(id)
      ? ` ${id}`
      : ''
    const operation = `WebSocket ${name}${requestId}`
    if (this.socket.readyState !== WebSocket.OPEN) {
      diagnostic(`${operation} could not be sent while disconnected`, 'warn')
      return Promise.reject(new Error('The live connection is unavailable.'))
    }
    return new Promise((resolve, reject) => {
      const timeout = () =>
        setTimeout(() => {
          this.pending.delete(id)
          diagnostic(`${operation} timed out after ${timeoutMs} ms`, 'warn')
          reject(new Error('The server did not reply.'))
        }, timeoutMs)
      const pending: Pending = {
        operation,
        started: performance.now(),
        timeout: timeout(),
        resolve: resolve as Pending['resolve'],
        reject,
        onChunk:
          onChunk &&
          ((data) => {
            clearTimeout(pending.timeout)
            pending.timeout = timeout()
            onChunk(data)
          }),
      }
      this.pending.set(id, pending)
      this.socket.send(JSON.stringify({ id, ...command }))
    })
  }

  cancelStorage(id: string) {
    const pending = this.pending.get(id)
    if (pending) {
      this.pending.delete(id)
      clearTimeout(pending.timeout)
      pending.reject(new Error('Storage read cancelled.'))
    }
    return this.request({ op: 'cancel_storage', request: id })
  }

  listen(listener: (event: LiveEvent) => void) {
    const handle = (event: Event) =>
      listener((event as CustomEvent<LiveEvent>).detail)
    this.events.addEventListener('live', handle)
    return () => this.events.removeEventListener('live', handle)
  }

  close() {
    this.socket.close()
  }
}
