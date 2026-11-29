import { cn } from '@/lib/utils'

const semanticVersion =
  /^v?((?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*))(?:-([\da-z-]+(?:\.[\da-z-]+)*))?(?:\+[\da-z-]+(?:\.[\da-z-]+)*)?$/i
const numericIdentifier = /^\d+$/

function compareIdentifiers(first: string[], second: string[]) {
  for (const [index, identifier] of first.entries()) {
    const other = second[index]
    if (other === undefined) return 1
    if (identifier === other) continue

    const numeric = numericIdentifier.test(identifier)
    const otherNumeric = numericIdentifier.test(other)
    if (numeric !== otherNumeric) return numeric ? -1 : 1
    if (numeric) {
      const left = BigInt(identifier)
      const right = BigInt(other)
      if (left !== right) return left < right ? -1 : 1
    } else {
      return identifier < other ? -1 : 1
    }
  }
  return first.length < second.length ? -1 : 0
}

function compareVersions(first: string, second: string) {
  const left = semanticVersion.exec(first)
  const right = semanticVersion.exec(second)
  if (!left || !right) return 0

  const coreOrder = compareIdentifiers(left[1].split('.'), right[1].split('.'))
  if (coreOrder || left[2] === right[2]) return coreOrder

  // A release has higher precedence than a prerelease of the same version.
  if (!left[2]) return 1
  if (!right[2]) return -1
  return compareIdentifiers(left[2].split('.'), right[2].split('.'))
}

export function AgentVersion({
  version,
  serverVersion,
}: {
  version?: string | null
  serverVersion?: string
}) {
  if (!version) return '—'

  const order = serverVersion ? compareVersions(version, serverVersion) : 0
  const difference = order < 0 ? 'older' : order > 0 ? 'newer' : undefined
  const description =
    difference && `${difference} than server version ${serverVersion}`

  return (
    <span
      className={cn(
        order < 0 && 'text-(--monitoring-danger-text)',
        order > 0 && 'text-(--monitoring-warning-text)'
      )}
      title={description}
    >
      {version}
      {description && <span className='sr-only'> {description}</span>}
    </span>
  )
}
