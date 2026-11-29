import { useEffect, useState, type ComponentProps, type ReactNode } from 'react'
import { RotateCw } from 'lucide-react'
import { cn } from '@/lib/utils'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { ActionButton } from '@/components/action-button'
import type { LiveClient } from './api'
import { endpoint, portTypes, type MonitorSettings } from './uptime-model'

export function Field({
  label,
  name,
  error,
  ...props
}: Omit<ComponentProps<typeof Input>, 'name' | 'id'> & {
  label: string
  name: string
  error?: string
}) {
  return (
    <FieldLayout label={label} name={name} error={error}>
      <Input
        id={`monitor-${name}`}
        name={name}
        {...props}
        aria-invalid={!!error}
        aria-describedby={error ? `monitor-${name}-error` : undefined}
      />
    </FieldLayout>
  )
}

function FieldLayout({
  label,
  name,
  error,
  children,
}: {
  label: string
  name: string
  error?: string
  children: ReactNode
}) {
  return (
    <div className='grid min-w-0 content-start gap-2'>
      <Label htmlFor={`monitor-${name}`} className='leading-normal'>
        {label}
      </Label>
      {children}
      {error && (
        <p
          id={`monitor-${name}-error`}
          role='alert'
          className='text-sm text-destructive'
        >
          {error}
        </p>
      )}
    </div>
  )
}

export function Choice({
  label,
  name,
  error,
  placeholder,
  options,
  ...props
}: ComponentProps<typeof Select> & {
  label: string
  name: string
  error?: string
  placeholder?: string
  options: readonly (readonly [string, string])[]
}) {
  const selected = options.find(([value]) => value === props.value)?.[1]
  return (
    <FieldLayout label={label} name={name} error={error}>
      <Select name={name} {...props}>
        <SelectTrigger
          id={`monitor-${name}`}
          className='w-full min-w-0'
          aria-invalid={!!error}
          aria-describedby={error ? `monitor-${name}-error` : undefined}
        >
          <SelectValue placeholder={placeholder} className='min-w-0'>
            {selected && (
              <span className='block min-w-0 truncate' title={selected}>
                {selected}
              </span>
            )}
          </SelectValue>
        </SelectTrigger>
        <SelectContent className='max-w-[calc(100vw-2rem)]'>
          {options.map(([value, label]) => (
            <SelectItem key={value} value={value} className='wrap-anywhere'>
              {label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </FieldLayout>
  )
}

export function Toggle({
  label,
  description,
  name,
  defaultChecked,
  value,
}: {
  label: string
  description?: string
  name: string
  defaultChecked?: boolean
  value?: string
}) {
  const id = value ? `monitor-${name}-${value}` : `monitor-${name}`
  const descriptionId = description ? `${id}-description` : undefined
  return (
    <div className='flex min-w-0 items-start gap-2'>
      <Switch
        id={id}
        name={name}
        value={value}
        defaultChecked={defaultChecked}
        aria-describedby={descriptionId}
      />
      <div className='grid min-w-0 gap-1'>
        <Label className='leading-normal wrap-anywhere' htmlFor={id}>
          {label}
        </Label>
        {description && (
          <p
            id={descriptionId}
            className='text-sm wrap-anywhere text-muted-foreground'
          >
            {description}
          </p>
        )}
      </div>
    </div>
  )
}

export function TextField({
  label,
  name,
  error,
  defaultValue,
  placeholder,
}: {
  label: string
  name: string
  error?: string
  defaultValue?: string
  placeholder?: string
}) {
  return (
    <FieldLayout label={label} name={name} error={error}>
      <textarea
        id={`monitor-${name}`}
        name={name}
        defaultValue={defaultValue}
        placeholder={placeholder}
        rows={3}
        maxLength={1600}
        aria-invalid={!!error}
        aria-describedby={error ? `monitor-${name}-error` : undefined}
        className={cn(
          'w-full min-w-0 rounded-md border border-input bg-transparent px-3 py-2 text-base shadow-xs outline-none placeholder:text-muted-foreground md:text-sm dark:bg-input/30',
          'focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 aria-invalid:border-destructive'
        )}
      />
    </FieldLayout>
  )
}

const dnsRecordExamples: Record<string, string> = {
  A: '192.0.2.10',
  AAAA: '2001:db8::10',
  CAA: '0 issue "ca.example.com"',
  CNAME: 'app.example.com.',
  MX: '10 mail.example.com.',
  NS: 'ns.example.com.',
  PTR: 'host.example.com.',
  SOA: 'ns.example. ops.example. 1 3600 600 86400 300',
  SRV: '0 5 443 app.example.com.',
  TXT: 'v=spf1 -all',
  HTTPS: '0 app.example.com.',
  SVCB: '0 app.example.com.',
}

export function DnsFields({ saved }: { saved?: MonitorSettings | null }) {
  const [record, setRecord] = useState(saved?.dns_record ?? 'A')
  return (
    <>
      <div className='grid gap-4 sm:grid-cols-2'>
        <Choice
          label='Record type'
          name='dns_record'
          value={record}
          onValueChange={setRecord}
          options={Object.keys(dnsRecordExamples).map((value) => [
            value,
            value,
          ])}
        />
        <Field
          label='Resolver IP (optional)'
          name='dns_resolver'
          defaultValue={saved?.dns_resolver}
          placeholder='192.0.2.53'
          maxLength={128}
        />
      </div>
      <Field
        label='Expected record (optional)'
        name='expected'
        defaultValue={saved?.expected}
        placeholder={dnsRecordExamples[record]}
        maxLength={512}
      />
    </>
  )
}

export function SnmpFields({ saved }: { saved?: MonitorSettings | null }) {
  const [version, setVersion] = useState(saved?.snmp_version ?? '2c')
  const [authentication, setAuthentication] = useState(
    saved?.snmp_auth ?? 'sha1'
  )
  const [privacy, setPrivacy] = useState(saved?.snmp_privacy ?? 'none')
  return (
    <>
      <div className='grid min-w-0 gap-4 sm:grid-cols-[2fr_1fr]'>
        <Field
          label='Object identifier (OID)'
          name='oid'
          defaultValue={saved?.oid ?? '1.3.6.1.2.1.1.3.0'}
          placeholder='1.3.6.1.2.1.1.5.0'
          maxLength={256}
          required
        />
        <Choice
          label='SNMP version'
          name='snmp_version'
          value={version}
          onValueChange={setVersion}
          options={[
            ['1', 'SNMPv1'],
            ['2c', 'SNMPv2c'],
            ['3', 'SNMPv3'],
          ]}
        />
      </div>
      {version === '3' ? (
        <>
          <Field
            label='Username'
            name='username'
            defaultValue={saved?.username}
            required
            autoComplete='off'
          />
          <Choice
            label='Authentication'
            name='snmp_auth'
            value={authentication}
            onValueChange={setAuthentication}
            options={[
              ['none', 'None'],
              ['md5', 'MD5'],
              ['sha1', 'SHA-1'],
              ['sha224', 'SHA-224'],
              ['sha256', 'SHA-256'],
              ['sha384', 'SHA-384'],
              ['sha512', 'SHA-512'],
            ]}
          />
          {authentication !== 'none' && (
            <>
              <Field
                label='Authentication password'
                name='password'
                type='password'
                defaultValue={saved?.password}
                minLength={8}
                required
                autoComplete='new-password'
              />
              <Choice
                label='Privacy'
                name='snmp_privacy'
                value={privacy}
                onValueChange={setPrivacy}
                options={[
                  ['none', 'None'],
                  ['aes128', 'AES-128'],
                  ['des', 'DES'],
                ]}
              />
              {privacy !== 'none' && (
                <Field
                  label='Privacy password'
                  name='privacy_password'
                  type='password'
                  defaultValue={saved?.privacy_password}
                  minLength={8}
                  required
                  autoComplete='new-password'
                />
              )}
            </>
          )}
        </>
      ) : (
        <Field
          label='Community'
          name='secret'
          type='password'
          defaultValue={saved?.secret}
          required
          autoComplete='new-password'
        />
      )}
      <Field
        label='Expected value (optional)'
        name='expected'
        defaultValue={saved?.expected}
        maxLength={512}
      />
    </>
  )
}

export function PortFields({
  kind,
  target,
  error,
}: {
  kind: keyof typeof portTypes
  target?: string
  error?: string
}) {
  const url = endpoint(target)
  return (
    <>
      <div className='grid min-w-0 gap-4 sm:grid-cols-[2fr_1fr]'>
        <Field
          label='Hostname or IP address'
          name='target'
          defaultValue={url?.hostname}
          placeholder='192.0.2.10'
          error={error}
          maxLength={254}
          required
        />
        <Field
          label='Port'
          name='port'
          type='number'
          min={1}
          max={65535}
          defaultValue={url?.port || portTypes[kind]}
          required
        />
      </div>
      {kind === 'smtp' && (
        <>
          <Choice
            label='Encryption'
            name='smtp_scheme'
            defaultValue={url?.protocol.slice(0, -1) ?? 'smtp'}
            options={[
              ['smtp', 'None'],
              ['smtp+starttls', 'STARTTLS'],
              ['smtps', 'TLS'],
            ]}
          />
          <div className='grid gap-4 sm:grid-cols-2'>
            <Field
              label='Username (optional)'
              name='smtp_username'
              defaultValue={decodeCredentials(url?.username)}
              autoComplete='off'
            />
            <Field
              label='Password (optional)'
              name='smtp_password'
              type='password'
              defaultValue={decodeCredentials(url?.password)}
              autoComplete='new-password'
            />
          </div>
        </>
      )}
    </>
  )
}

function decodeCredentials(value?: string) {
  if (!value) return undefined
  try {
    return decodeURIComponent(value)
  } catch {
    return value
  }
}

type DockerTarget = { name: string }

export function DockerField({
  agent,
  live,
  value,
  onChange,
  validation,
}: {
  agent: string
  live?: LiveClient
  value: string
  onChange: (value: string) => void
  validation?: string
}) {
  const [inventory, setInventory] = useState<DockerTarget[]>()
  const [failure, setFailure] = useState<string>()
  const [retry, setRetry] = useState(0)
  useEffect(() => {
    if (!agent || !live) return
    let active = true
    void live
      .request<DockerTarget[]>({ op: 'uptime_docker_targets', agent })
      .then((result) => {
        if (active) setInventory(result)
      })
      .catch((error: Error) => {
        if (active) setFailure(error.message)
      })
    return () => {
      active = false
    }
  }, [agent, live, retry])
  const options = (inventory ?? []).map(({ name }) => [name, name] as const)
  if (value && !options.some(([name]) => name === value))
    options.unshift([value, value])
  return (
    <div className='grid min-w-0 gap-2'>
      <Choice
        label='Docker container'
        name='container'
        value={value}
        onValueChange={onChange}
        placeholder={
          agent && live && !inventory && !failure
            ? 'Loading containers…'
            : 'Select container'
        }
        options={options}
        disabled={!inventory?.length}
        error={
          validation ||
          failure ||
          (inventory?.length === 0
            ? 'This agent has no known Docker containers.'
            : undefined)
        }
      />
      {!!agent && !!live && (failure || inventory?.length === 0) && (
        <ActionButton
          icon={RotateCw}
          variant='outline'
          type='button'
          size='sm'
          className='justify-self-start'
          onClick={() => {
            setFailure(undefined)
            setInventory(undefined)
            setRetry((value) => value + 1)
          }}
        >
          Refresh containers
        </ActionButton>
      )}
    </div>
  )
}
