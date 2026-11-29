import { useRef, useState } from 'react'
import { monitoring } from '@/config/monitoring'
import { KeyRound, Terminal } from 'lucide-react'
import { notify } from '@/lib/notifications'
import { Skeleton } from '@/components/ui/skeleton'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { ActionButton } from '@/components/action-button'
import { ConfirmDialog } from '@/components/confirm-dialog'
import type { LiveClient } from './api'
import { SectionHeading } from './components'
import { CopyBlock } from './copy-block'

export type Enrollment = { agent: string; token: string; origin: string }

const agentMounts = [
  '/var/run/docker.sock:/var/run/docker.sock:ro',
  '/:/host:ro,rslave',
  '/proc:/host/proc:ro',
  '/sys:/host/sys:ro',
  'nodeye-agent-data:/var/lib/nodeye',
]

function shellQuote(text: string) {
  return "'" + text.replaceAll("'", "'\"'\"'") + "'"
}

export function EnrollmentCommands({
  enrollment: { origin, token },
  tabbed = false,
}: {
  enrollment: { origin: string; token?: string }
  tabbed?: boolean
}) {
  const environment = Object.entries({
    ...(!monitoring.hosted ? { NODEYE_AGENT_SERVER_URL: origin } : {}),
    NODEYE_AGENT_SERVER_KEY: token ?? 'TOKEN_HERE',
    ...(!monitoring.hosted && origin.toLowerCase().startsWith('http:')
      ? { NODEYE_AGENT_ALLOW_INSECURE_SERVER: 'true' }
      : {}),
  })
  const compose = [
    'services:',
    '  agent:',
    `    image: ${monitoring.agentImage}`,
    '    container_name: nodeye-agent',
    '    restart: unless-stopped',
    '    network_mode: host',
    '    environment:',
    ...environment.map(
      ([key, value]) =>
        `      ${key}: ${JSON.stringify(value.replaceAll('$', () => '$$'))}`
    ),
    '    volumes:',
    ...agentMounts.map((mount) => `      - ${mount}`),
    '',
    'volumes:',
    '  nodeye-agent-data:',
    '    name: nodeye-agent-data',
  ].join('\n')
  const run = [
    'docker run -d --name nodeye-agent --restart unless-stopped --network host',
    ...environment.map(([key, value]) => `  -e ${key}=${shellQuote(value)}`),
    ...agentMounts.map((mount) => `  -v ${mount}`),
    `  ${shellQuote(monitoring.agentImage)}`,
  ].join(' \\\n')

  const runSection = (
    <section aria-label='Docker run' className='grid min-w-0 gap-2'>
      <CopyBlock title='Docker run' text={run} code />
      <p className='text-sm text-muted-foreground'>
        Run this command on the monitored host.
      </p>
    </section>
  )
  const composeSection = (
    <section aria-label='Docker Compose' className='grid min-w-0 gap-2'>
      <CopyBlock title='Docker Compose' text={compose} code />
      <p className='text-sm text-muted-foreground'>
        Save as <code>compose.yaml</code> and run{' '}
        <code>docker compose up -d</code> on the monitored host.
      </p>
    </section>
  )
  return (
    <div className='grid min-w-0 gap-4'>
      {token && <CopyBlock title='Enrollment token' text={token} code />}
      {tabbed ? (
        <Tabs defaultValue='compose' className='min-w-0'>
          <TabsList
            aria-label='Installation method'
            className='h-auto max-w-full flex-wrap'
          >
            <TabsTrigger
              value='compose'
              className='h-auto min-w-0 flex-auto whitespace-normal'
            >
              Docker Compose
            </TabsTrigger>
            <TabsTrigger
              value='run'
              className='h-auto min-w-0 flex-auto whitespace-normal'
            >
              Docker run
            </TabsTrigger>
          </TabsList>
          <TabsContent value='compose' className='min-w-0'>
            {composeSection}
          </TabsContent>
          <TabsContent value='run' className='min-w-0'>
            {runSection}
          </TabsContent>
        </Tabs>
      ) : (
        <>
          {runSection}
          {composeSection}
        </>
      )}
    </div>
  )
}

export function ServerInstallation({
  agent,
  origin,
  live,
}: {
  agent: string
  origin?: string
  live?: LiveClient
}) {
  const trigger = useRef<HTMLButtonElement>(null)
  const [enrollment, setEnrollment] = useState<Enrollment>()
  const [confirm, setConfirm] = useState(false)
  const [busy, setBusy] = useState(false)
  const installationOrigin = enrollment?.origin ?? origin

  async function replaceToken() {
    if (!live || busy) return
    setBusy(true)
    try {
      const replacement = await notify.promise(
        live.request<Enrollment>({ op: 'replace_enrollment_token', agent }),
        {
          loading: 'Replacing enrollment token…',
          success: 'Enrollment token replaced.',
        }
      )
      setEnrollment(replacement)
      setConfirm(false)
    } catch {
      // The notification reports the failure.
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <section
        aria-labelledby='agent-installation'
        className='grid min-w-0 gap-3'
      >
        <SectionHeading id='agent-installation' icon={Terminal}>
          Install the agent
        </SectionHeading>
        <div className='flex min-w-0 flex-wrap items-center justify-between gap-2'>
          {enrollment && (
            <p className='min-w-0 text-sm wrap-anywhere text-muted-foreground'>
              Copy the new token or command before leaving this server page.
            </p>
          )}
          <ActionButton
            ref={trigger}
            type='button'
            icon={KeyRound}
            variant='outline'
            className='h-auto min-h-9 max-w-full whitespace-normal'
            disabled={!live}
            onClick={() => setConfirm(true)}
          >
            Replace enrollment token
          </ActionButton>
        </div>
        {installationOrigin ? (
          <EnrollmentCommands
            enrollment={{
              origin: installationOrigin,
              token: enrollment?.token,
            }}
          />
        ) : (
          <Skeleton
            className='h-40'
            aria-label='Loading installation commands'
          />
        )}
      </section>
      <ConfirmDialog
        open={confirm}
        onOpenChange={setConfirm}
        onCloseAutoFocus={(event) => {
          if (trigger.current) {
            event.preventDefault()
            trigger.current.focus()
          }
        }}
        title='Replace enrollment token?'
        description='This revokes the current token and disconnects the agent. Update the agent configuration with the new token to reconnect.'
        confirmText='Replace token'
        icon={KeyRound}
        busy={busy}
        confirmDisabled={!live}
        onConfirm={() => void replaceToken()}
      />
    </>
  )
}
