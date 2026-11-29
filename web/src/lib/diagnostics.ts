export function diagnostic(message: string, level: 'debug' | 'warn' = 'debug') {
  // eslint-disable-next-line no-console -- Centralized browser diagnostics.
  console[level](`[Nodeye] ${message}`)
}
