import {
  test,
  expect,
  type BrowserContext,
  type Locator,
  type Page,
} from '@playwright/test'

let cookies: Awaited<ReturnType<BrowserContext['cookies']>> | undefined

async function signIn(page: Page) {
  if (cookies) {
    await page.context().addCookies(cookies)
    return
  }
  const password = process.env.NODEYE_LAYOUT_PASSWORD
  if (!password)
    throw new Error(
      'Set NODEYE_LAYOUT_PASSWORD for the local test installation.'
    )
  const response = await page.request.post('/api/v1/session', {
    headers: { 'x-nodeye-client': 'v1' },
    data: { password },
  })
  if (!response.ok())
    throw new Error(
      `Could not sign in to the layout server (${response.status()}).`
    )
  cookies = await page.context().cookies()
}

async function documentFits(page: Page) {
  await expect
    .poll(() =>
      page.evaluate(
        () => document.documentElement.scrollWidth <= window.innerWidth + 1
      )
    )
    .toBe(true)
}

async function rightDrawerFits(drawer: Locator, width: number, height: number) {
  await expect
    .poll(async () => {
      const bounds = await drawer.boundingBox()
      return (
        bounds !== null &&
        bounds.x >= 0 &&
        Math.abs(bounds.x + bounds.width - width) <= 1 &&
        Math.abs(bounds.y) <= 1 &&
        Math.abs(bounds.height - height) <= 1
      )
    })
    .toBe(true)
}

test('long container log lines scroll within the log viewer', async ({
  page,
}) => {
  await signIn(page)
  const agent = '979ed3da-13f4-448a-b11f-592327debc38'
  const container = 'a'.repeat(64)
  const stream = 'a989bc50-8141-4f42-a5f2-6c0a1344dda4'
  const longLine = 'unbroken-log-payload'.repeat(150)
  const messages = [longLine, 'Short log line', 'Untimestamped output']
  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((raw) => {
      const { id, op } = JSON.parse(String(raw))
      const data =
        op === 'open_logs'
          ? { stream }
          : {
              time_zone: 'Asia/Manila',
              containers: [
                {
                  id: container,
                  agent,
                  name: 'edge-log-source-'.repeat(9),
                  server_name: 'server-'.repeat(9),
                  fresh: true,
                },
              ],
            }
      socket.send(JSON.stringify({ id, type: 'reply', ok: true, data }))
      if (op === 'open_logs') {
        socket.send(
          JSON.stringify({
            type: 'log.chunk',
            stream,
            text: `2026-11-22T16:11:11.123456789Z ${messages[0]}\n2026-11-22T18:08:08Z ${messages[1]}\n${messages[2]}\n`,
            channel: 1,
          })
        )
      }
    })
  })
  await page.goto(`/containers/${container}/logs?agent=${agent}`)
  const output = page.getByLabel('Container log output')
  await expect(output).toContainText(longLine)
  await expect(output).toHaveCSS('white-space', 'pre')
  await expect(output).toHaveCSS('overflow-x', 'auto')
  await expect(output).toHaveCSS('font-variant-numeric', 'tabular-nums')
  await expect(output.locator('time').first().locator('..')).toHaveCSS(
    'border-inline-end-width',
    '1px'
  )

  for (const [width, height, fontSize] of [
    [1440, 900, 100],
    [844, 390, 100],
    [768, 1024, 100],
    [375, 740, 100],
    [320, 740, 200],
  ]) {
    await page.setViewportSize({ width, height })
    await page.evaluate((size) => {
      document.documentElement.style.fontSize = `${size}%`
    }, fontSize)
    await documentFits(page)
    expect(
      await output.evaluate((node) => node.scrollWidth > node.clientWidth)
    ).toBe(true)
    const [first, ...otherColumns] = await Promise.all(
      messages.map(async (message) =>
        output.getByText(message, { exact: true }).boundingBox()
      )
    )
    expect(first).not.toBeNull()
    for (const bounds of otherColumns) {
      expect(bounds?.x).toBe(first?.x)
      expect(bounds?.width).toBe(first?.width)
    }
    for (const control of [
      page.getByRole('searchbox', { name: 'Search logs' }),
      page.getByRole('switch', { name: 'Timestamps' }),
      page.getByRole('button', { name: 'Pause' }),
      page.getByRole('button', { name: 'Download' }),
    ]) {
      const bounds = (await control.boundingBox())!
      expect(bounds.x).toBeGreaterThanOrEqual(0)
      expect(bounds.x + bounds.width).toBeLessThanOrEqual(width + 1)
    }
  }
})

async function copyBlockFits(scope: Locator, title: string) {
  const code = scope
    .getByLabel(title, { exact: true })
    .and(scope.locator('pre'))
  const copy = scope.getByRole('button', { name: `Copy ${title}` })
  await copy.scrollIntoViewIfNeeded()
  await expect(copy).toBeInViewport()
  await expect(code).toHaveCSS('white-space', 'pre')
  await expect(code).toHaveCSS('overflow-x', 'auto')
  expect(
    await code.evaluate((node) => node.scrollWidth > node.clientWidth)
  ).toBe(true)
  const codeBox = (await code.boundingBox())!
  const copyBox = (await copy.boundingBox())!
  const blockBox = (await code.locator('xpath=..').boundingBox())!
  expect(Math.abs(codeBox.x - blockBox.x)).toBeLessThanOrEqual(1.5)
  expect(copyBox.x).toBeGreaterThanOrEqual(codeBox.x + codeBox.width - 1)
  expect(copyBox.x + copyBox.width).toBeLessThanOrEqual(
    blockBox.x + blockBox.width
  )
  expect(copyBox.y).toBeGreaterThanOrEqual(codeBox.y - 1)
  expect(copyBox.y + copyBox.height).toBeLessThan(codeBox.y + codeBox.height)
}

test('overview fits phone, tablet, landscape, and desktop widths', async ({
  page,
}) => {
  await signIn(page)
  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((raw) => {
      const { id } = JSON.parse(String(raw))
      socket.send(
        JSON.stringify({
          id,
          type: 'reply',
          ok: true,
          data: {
            counts: {
              servers: 4,
              online: 1,
              checks: 16,
              uptime: 12,
              checks_down: 2,
              checks_pending: 1,
              checks_paused: 1,
              alerts: 5,
              containers: 32,
            },
            unread_alerts: 3,
            servers: [
              {
                enabled: true,
                online: true,
                cpu: 42,
                memory: { used: 12e9, capacity: 32e9 },
              },
              { enabled: true, online: false, last_seen_at: '2026-11-24' },
              { enabled: true, online: false, last_seen_at: null },
              { enabled: false, online: false, last_seen_at: '2026-11-23' },
            ],
            alerts: [
              {
                id: 1,
                source: 'UPTIME',
                created_at: '2026-11-24T00:00:00Z',
                timestamp: '11/24/26, 8:00:00 AM',
                message: `Uptime check is down for ${'unbroken-monitor-name-'.repeat(10)}`,
              },
            ],
          },
        })
      )
    })
  })
  await page.goto('/overview')
  const health = page.getByRole('region', { name: 'Server health' })
  const alerts = page.getByRole('region', { name: 'Recent alerts' })
  await health.getByText('Enrolled servers').waitFor()
  for (const [width, height, fontSize = 100] of [
    [320, 740],
    [390, 844],
    [768, 1024],
    [1024, 768],
    [1440, 900],
    [844, 390],
    [320, 740, 200],
  ]) {
    await page.setViewportSize({ width, height })
    await page.evaluate((size) => {
      document.documentElement.style.fontSize = `${size}%`
    }, fontSize)
    await documentFits(page)
    await expect
      .poll(() =>
        page
          .locator('.monitoring-overview [data-slot="card"]')
          .evaluateAll((cards) =>
            cards.every((card) => card.scrollWidth <= card.clientWidth + 1)
          )
      )
      .toBe(true)
  }
  expect((await alerts.boundingBox())!.y).toBeGreaterThan(
    (await health.boundingBox())!.y
  )
  await page.evaluate(() => {
    document.documentElement.style.fontSize = ''
  })
  await page.setViewportSize({ width: 1440, height: 900 })
  await expect(page.getByRole('banner')).toHaveCSS('height', '68px')
  await expect
    .poll(async () => {
      const [alertsBounds, healthBounds] = await Promise.all([
        alerts.boundingBox(),
        health.boundingBox(),
      ])
      return alertsBounds!.y - healthBounds!.y
    })
    .toBeCloseTo(0, 0)
  expect((await alerts.boundingBox())!.x).toBeGreaterThan(
    (await health.boundingBox())!.x
  )
  const logo = page.locator('[data-sidebar="header"] img').first()
  await expect(logo).toBeVisible()
  const box = await logo.boundingBox()
  expect(box?.height).toBe(box?.width)
})

test('add server overlay fits narrow screens and enlarged text', async ({
  page,
}) => {
  await signIn(page)
  await page.setViewportSize({ width: 320, height: 740 })
  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((raw) => {
      const { id, op } = JSON.parse(String(raw))
      socket.send(
        JSON.stringify({
          id,
          type: 'reply',
          ok: true,
          data:
            op === 'prepare_server'
              ? {
                  agent: id,
                  token: `${id}.${'a'.repeat(43)}`,
                  origin: 'http://127.0.0.1:44100',
                }
              : { servers: [] },
        })
      )
    })
  })
  await page.goto('/servers')
  await page.getByRole('button', { name: 'Add server' }).click()
  await page.addStyleTag({ content: 'html { font-size: 200%; }' })
  const dialog = page.getByRole('dialog', { name: 'Add server' })
  await dialog.getByLabel('Server name').fill('Edge ingestion host')
  const save = dialog.getByRole('button', { name: 'Save', exact: true })
  await expect(save).toBeInViewport()
  await documentFits(page)
  await copyBlockFits(dialog, 'Enrollment token')
  for (const method of ['Docker Compose', 'Docker run']) {
    await dialog.getByRole('tab', { name: method }).click()
    await copyBlockFits(dialog.getByRole('tabpanel', { name: method }), method)
    await expect(save).toBeInViewport()
  }
  const bounds = await dialog.boundingBox()
  expect(bounds?.x).toBeGreaterThanOrEqual(0)
  expect((bounds?.x || 0) + (bounds?.width || 0)).toBeLessThanOrEqual(321)
  expect(bounds?.y).toBeGreaterThanOrEqual(0)
  expect((bounds?.y || 0) + (bounds?.height || 0)).toBeLessThanOrEqual(741)
})

test('server metrics fit in table and grid layouts', async ({ page }) => {
  await signIn(page)
  const ip = '2001:db8:ed00:1234:fe12:beef:9876:abcd'
  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((raw) => {
      const { id } = JSON.parse(String(raw))
      socket.send(
        JSON.stringify({
          id,
          type: 'reply',
          ok: true,
          data: {
            servers: [
              {
                id: '979ed3da-13f4-448a-b11f-592327debc38',
                name: 'nodeye-edge-ingestion-hostname-'.repeat(3),
                enabled: true,
                online: true,
                ip_address: ip,
                storage: {
                  path: '/',
                  used: 202_371_776_512,
                  capacity: 500_107_862_016,
                },
                cpu: 18.4,
                memory: { used: 4_660_000_000, capacity: 8_590_000_000 },
                network_rates: { receive_rate: 5242880, transmit_rate: 786432 },
                uptime_seconds: 12_345 * 86_400 + 23 * 3_600,
              },
              {
                id: '7b4ee038-c171-4693-8b15-08f7092be730',
                name: 'Backup host',
                enabled: true,
                online: false,
              },
              {
                id: 'a989bc50-8141-4f42-a5f2-6c0a1344dda4',
                name: 'NAS host',
                enabled: true,
                online: false,
              },
            ],
          },
        })
      )
    })
  })

  await page.goto('/servers')
  await expect(page.getByRole('region', { name: 'Servers grid' })).toBeVisible()
  await page.getByRole('button', { name: 'View', exact: true }).click()
  await page.getByRole('menuitemradio', { name: 'Table' }).click()
  const row = page.getByRole('row', { name: /nodeye-edge-ingestion-hostname/ })
  await row.waitFor()
  const table = page.getByRole('region', { name: 'Servers table' })
  const nameHeader = table.getByRole('columnheader', {
    name: 'Server',
    exact: true,
  })
  const storageHeader = table.getByRole('columnheader', {
    name: 'Storage used',
  })
  const netHeader = table.getByRole('columnheader', {
    name: 'Net',
    exact: true,
  })
  const cpuHeader = table.getByRole('columnheader', { name: 'CPU' })
  await page.setViewportSize({ width: 1440, height: 900 })
  const nameWidth = (await nameHeader.boundingBox())?.width ?? 0
  const netWidth = (await netHeader.boundingBox())?.width ?? 0
  const cpuWidth = (await cpuHeader.boundingBox())?.width ?? 0
  await page.setViewportSize({ width: 1920, height: 900 })
  await expect
    .poll(async () => (await cpuHeader.boundingBox())?.width)
    .toBeGreaterThan(cpuWidth)
  expect((await nameHeader.boundingBox())?.width).toBeCloseTo(nameWidth, 0)
  expect((await netHeader.boundingBox())?.width).toBeCloseTo(netWidth, 0)
  expect((await storageHeader.boundingBox())?.width).toBeCloseTo(
    (await cpuHeader.boundingBox())!.width,
    0
  )
  await expect(cpuHeader).toHaveCSS('text-align', 'start')
  await expect(storageHeader).toHaveCSS('text-align', 'start')
  await expect(netHeader).toHaveCSS('text-align', 'end')
  await expect(table.getByRole('columnheader', { name: 'Uptime' })).toHaveCSS(
    'text-align',
    'end'
  )
  expect((await netHeader.boundingBox())!.x).toBeGreaterThan(
    (await storageHeader.boundingBox())!.x
  )
  const lastAction = row.getByRole('button', { name: 'Delete server' })
  for (const [width, height] of [
    [1440, 900],
    [1024, 768],
    [768, 1024],
    [844, 390],
    [390, 844],
    [320, 740],
  ]) {
    await page.setViewportSize({ width, height })
    await documentFits(page)
    await expect(
      row.getByText(ip, { exact: true }).filter({ visible: true })
    ).toBeVisible()
    await lastAction.scrollIntoViewIfNeeded()
    await expect(lastAction).toBeInViewport()
  }
  const enlargedText = await page.addStyleTag({
    content: 'html { font-size: 200%; }',
  })
  await documentFits(page)
  expect(
    await table.evaluate((region) => region.scrollWidth > region.clientWidth)
  ).toBe(true)
  await lastAction.scrollIntoViewIfNeeded()
  await expect(lastAction).toBeInViewport()
  await expect(
    row.getByRole('button', { name: 'View server alerts' })
  ).toBeInViewport()
  const dot = row.getByRole('img', { name: 'Online' })
  expect(
    await dot.evaluate((item) => {
      const link = item.nextElementSibling
      return (
        link?.tagName === 'A' &&
        item.getBoundingClientRect().right <= link.getBoundingClientRect().left
      )
    })
  ).toBe(true)
  const rateIcons = row
    .getByRole('cell', { name: /Receive.*Transmit/ })
    .locator('svg')
  expect(
    await rateIcons.evaluateAll(([receive, transmit]) => {
      const upper = receive.parentElement?.getBoundingClientRect()
      const lower = transmit.parentElement?.getBoundingClientRect()
      return (
        !!upper &&
        !!lower &&
        Math.abs(upper.right - lower.right) < 1 &&
        upper.bottom <= lower.top &&
        [receive, transmit].every((icon) => {
          const rate = icon.nextElementSibling?.getBoundingClientRect()
          return !!rate && rate.right <= icon.getBoundingClientRect().left
        })
      )
    })
  ).toBe(true)
  const bars = row.locator('.utilization-fill')
  await expect(bars).toHaveCount(3)
  const [cpuWidths, ...otherWidths] = await bars.evaluateAll((fills) =>
    fills.map((fill) => [
      fill.closest('td')!.getBoundingClientRect().width,
      fill.parentElement!.getBoundingClientRect().width,
    ])
  )
  for (const [columnWidth, barWidth] of otherWidths) {
    expect(columnWidth).toBeCloseTo(cpuWidths[0], 1)
    expect(barWidth).toBeCloseTo(cpuWidths[1], 1)
  }
  const uptime = row.getByText('12345d 23h', { exact: true })
  await expect(uptime).toHaveCSS('text-align', 'end')
  expect(
    await uptime.evaluate(
      (value) =>
        value.scrollWidth <= value.clientWidth &&
        value.getBoundingClientRect().height <=
          parseFloat(getComputedStyle(value).lineHeight) + 1
    )
  ).toBe(true)
  expect(
    await bars.evaluateAll((fills) =>
      fills.every((fill) => {
        const track = fill.parentElement
        const value = track?.previousElementSibling
        const detail = track?.nextElementSibling
        if (
          !track ||
          !value ||
          value.previousElementSibling ||
          detail?.nextElementSibling
        )
          return false
        const trackBounds = track.getBoundingClientRect()
        const valueBounds = value.getBoundingClientRect()
        return (
          trackBounds.width > 0 &&
          valueBounds.bottom <= trackBounds.top &&
          (!detail ||
            detail.getBoundingClientRect().top >= trackBounds.bottom) &&
          [value, ...(detail ? [detail] : [])].every(
            (line) =>
              line.getBoundingClientRect().height <=
              parseFloat(getComputedStyle(line).lineHeight) + 1
          )
        )
      })
    )
  ).toBe(true)
  expect(
    await row
      .locator('td:visible')
      .evaluateAll((cells) =>
        cells.every((cell) => cell.scrollWidth <= cell.clientWidth + 1)
      )
  ).toBe(true)

  await page.getByRole('button', { name: 'View', exact: true }).click()
  await page.getByRole('menuitemradio', { name: 'Grid' }).click()
  const grid = page.getByRole('region', { name: 'Servers grid' })
  const cards = grid.getByRole('article')
  await expect(cards).toHaveCount(3)
  await documentFits(page)
  expect(
    await cards.evaluateAll((items) =>
      items.every((item) => item.scrollWidth <= item.clientWidth + 1)
    )
  ).toBe(true)
  const cardPositions = () =>
    cards.evaluateAll((items) =>
      items.map((item) => {
        const { x, y } = item.getBoundingClientRect()
        return { x, y }
      })
    )
  const [firstCard, secondCard] = await cardPositions()
  expect(secondCard.y).toBeGreaterThan(firstCard.y)

  await enlargedText.evaluate((style) => style.remove())
  await page.setViewportSize({ width: 1024, height: 768 })
  await documentFits(page)
  await expect
    .poll(async () => {
      const [first, second, third] = await cardPositions()
      return (
        second.x > first.x &&
        Math.abs(second.y - first.y) < 1 &&
        third.y > second.y
      )
    })
    .toBe(true)

  await page.setViewportSize({ width: 1440, height: 900 })
  await documentFits(page)
  await expect
    .poll(async () => {
      const [first, second, third] = await cardPositions()
      return (
        second.x > first.x &&
        third.x > second.x &&
        Math.abs(second.y - first.y) < 1 &&
        Math.abs(third.y - first.y) < 1
      )
    })
    .toBe(true)
})

test('server details fit long names, addresses, charts, and the time range on narrow screens', async ({
  page,
}) => {
  await signIn(page)
  const agent = '979ed3da-13f4-448a-b11f-592327debc38'
  const name = 'edge-server-with-a-long-unbroken-inventory-name-'.repeat(2)
  const primaryIp = '2001:db8:ffff:ffff:ffff:ffff:ffff:ffff'
  const addresses = [
    { interface: 'eth0', address: primaryIp },
    { interface: 'docker0', address: '172.17.0.1' },
  ]
  const observed = '2026-08-20T01:00:00Z'
  const storagePath = '/mnt/' + 'long-storage-volume-'.repeat(9)
  const filesystems = [
    { path: '/', capacity: 1e12, used: 380e9, available: 600e9 },
    { path: storagePath, capacity: 4e12, used: 2e12, available: 2e12 },
  ]
  const memory = { used: 1024, capacity: 2048 }
  const gpuName = 'accelerator-with-a-long-unbroken-model-name-'.repeat(4)
  const gpus = [
    {
      id: 'gpu:0',
      name: gpuName,
      supported: ['utilization', 'memory', 'temperature', 'power'],
      utilization_percent: 36,
      memory: { used: 2 ** 30, capacity: 4 * 2 ** 30 },
      temperature_celsius: 63,
      power_watts: 120.5,
    },
  ]
  const load = { one_minute: 0.78, five_minutes: 1.03, fifteen_minutes: 0.65 }
  const processName = 'long-process-name-'.repeat(7)
  const processCommand =
    '/usr/bin/worker --config=' + 'long-config-path-'.repeat(10)
  const containerName = 'worker-'.repeat(14)
  const cpuSensor = 'CPU-package-temperature-'.repeat(4) + 'sensor'
  const image = 'registry.example.com/' + 'image'.repeat(20)
  const volume = 'nodeye-data-'.repeat(14)
  const mountpoint = `/var/lib/docker/volumes/${volume}/_data`
  const network = 'nodeye-network-'.repeat(14)
  const networkIpV6 = '2001:db8:aaaa:bbbb:cccc:dddd:eeee:ffff'
  const pools = [
    { subnet: '172.22.0.0/16', gateway: '172.22.0.1' },
    {
      subnet: '2001:db8:aaaa:bbbb:cccc:dddd:eeee:0/112',
      gateway: '2001:db8:aaaa:bbbb:cccc:dddd:eeee:1',
    },
  ]
  const id = '7'.repeat(64)
  const chart = {
    time: observed,
    cpu: 24,
    memory,
    swap: { used: 256, capacity: 1024 },
    gpus,
    load,
    bandwidth: { receive_rate: 2048, transmit_rate: 1024 },
    temperatures: [
      { id: 'cpu', name: cpuSensor, celsius: 56 },
      { id: 'nvme', name: 'nvme (nvme0) · Composite', celsius: 38 },
    ],
    disk_io: { read_rate: 0, write_rate: 512_000 },
    containers: [
      [id, containerName, 0.02, 1_000_000, 2048, 1024, 2048, 8192],
      ...Array.from({ length: 32 }, (_, index) => [
        `worker-${index}`,
        `worker-${index}-with-a-long-unbroken-name`,
        (index + 3) / 100,
        1_000_000,
        2048,
        1024,
      ]),
    ],
    docker_available: true,
  }

  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((raw) => {
      const request = JSON.parse(String(raw))
      const replyId = request.id
      if (request.op === 'host_processes') {
        socket.send(
          JSON.stringify({
            type: 'reply',
            id: replyId,
            ok: true,
            data: {
              page: 1,
              page_count: 12,
              processes: [
                {
                  pid: 12345,
                  name: processName,
                  command_line: processCommand,
                  cpu_percent: 97.9,
                  memory_bytes: 50e9,
                  uptime_seconds: 98_000,
                },
              ],
            },
          })
        )
        return
      }
      if (request.op === 'docker_inventory') {
        const names: Record<string, string> = {
          images: image,
          volumes: volume,
          networks: network,
        }
        socket.send(
          JSON.stringify({
            id: replyId,
            type: 'reply',
            ok: true,
            data: {
              limited: request.kind === 'volumes',
              items: [
                {
                  id: `sha256:${id}`,
                  name: names[request.kind],
                  driver: 'local',
                  scope: 'local',
                  size: 123_456_789,
                  unused: request.kind === 'images',
                  containers: [containerName, 'another-container'],
                  mountpoint,
                  pools: request.kind === 'networks' ? pools : undefined,
                },
                ...Array.from(
                  {
                    length:
                      request.kind === 'images'
                        ? 110
                        : request.kind === 'volumes'
                          ? 10
                          : 0,
                  },
                  (_, index) => ({
                    id: String(index),
                    name: `resource-${index}`,
                    driver: 'local',
                    scope: 'local',
                    size: 1024,
                    update_available: request.kind === 'images' && index === 0,
                  })
                ),
              ],
            },
          })
        )
        return
      }
      socket.send(
        JSON.stringify({
          id: replyId,
          type: 'reply',
          ok: true,
          data:
            request.op === 'chart_history'
              ? {
                  start: Date.parse(observed) - 60_000,
                  end: Date.parse(observed),
                  step: 1,
                  frames: [
                    ...[3, 2, 1].map((seconds) => ({
                      ...chart,
                      cpu: chart.cpu - seconds,
                      time: new Date(
                        Date.parse(observed) - seconds * 1000
                      ).toISOString(),
                    })),
                    chart,
                  ],
                }
              : {
                  servers: [
                    {
                      id: agent,
                      name,
                      enabled: true,
                      online: true,
                      last_seen_at: observed,
                      host: { name, os: 'Linux', engine: '29.0', cpus: 4 },
                      agent_version: '1.0.0',
                      containers: 11,
                    },
                  ],
                  server_options:
                    request.view?.page === 'docker'
                      ? [{ id: agent, name }]
                      : undefined,
                  docker_agent:
                    request.view?.page === 'docker' ? agent : undefined,
                  detail: {
                    metrics: { cpu: 24, memory, addresses, load, filesystems },
                    observed_at: observed,
                  },
                  grpc_traffic: {
                    received_bytes: 4567890,
                    sent_bytes: 123456789,
                  },
                  chart,
                  chart_history_concurrency:
                    request.view?.page === 'docker' ? 1 : 10,
                  chart_history_end: Date.parse(observed),
                  time_zone: 'Asia/Manila',
                  docker_summary: {
                    running: 10,
                    total: 11,
                    unhealthy: 1,
                    images: {
                      unused: 22,
                      reclaimable_bytes: 2_600_000_000,
                      reclaimable_max_bytes: 2_700_000_000,
                    },
                    volumes: { unused: 3, reclaimable_bytes: 0 },
                    updates: 0,
                    updates_checked_at: '2026-08-19T23:58:12Z',
                  },
                  auto_updates: {
                    enabled: true,
                    scheduled_at: '03:00',
                    containers: [containerName],
                  },
                  origin: 'http://127.0.0.1:44100',
                  controls: true,
                  recreate: true,
                  recreate_local: true,
                  prune: true,
                  containers: [
                    {
                      id,
                      agent,
                      name: containerName,
                      addresses: [
                        { ip: '172.22.0.2', network: 'bridge' },
                        { ip: networkIpV6, network },
                      ],
                      ports: [
                        { ip: '0.0.0.0', port: 443 },
                        { ip: '0.0.0.0', port: 8080 },
                        { ip: '10.5.0.59', port: 4000 },
                      ],
                      image,
                      image_update: true,
                      state: 'running',
                      health: 'healthy',
                      fresh: true,
                    },
                    ...Array.from({ length: 10 }, (_, index) => ({
                      id: String(index),
                      agent,
                      name: `container-${index}`,
                      image: `image-${index}`,
                      state: 'running',
                      fresh: true,
                    })),
                  ],
                },
        })
      )
    })
  })

  await page.goto(`/servers/${agent}?range=1h`)
  const heading = page.getByRole('heading', { name, exact: true })
  await heading.waitFor()
  const tabs = page.getByRole('tablist', { name: 'Server details' })
  const dockerResource = page.getByRole('combobox', { name: 'Server' })
  const favorite = page.getByRole('button', { name: 'Favorite server' })
  const dockerTabs = page.getByRole('tablist', { name: 'Docker resources' })
  async function selectDockerResource(name: string) {
    await dockerTabs.getByRole('tab', { name, exact: true }).click()
  }
  async function dockerControlsFit() {
    const selector = (await dockerResource.boundingBox())!
    const star = (await favorite.boundingBox())!
    expect(selector.x + selector.width).toBeLessThanOrEqual(
      await page.evaluate(() => innerWidth)
    )
    expect(star.x + star.width).toBeLessThanOrEqual(
      await page.evaluate(() => innerWidth)
    )
    expect(
      await dockerResource.evaluate(
        (node) => node.scrollWidth <= node.clientWidth + 1
      )
    ).toBe(true)
  }

  async function focusAfterScrolling(label: Locator) {
    await label.scrollIntoViewIfNeeded()
    await label.evaluate(
      (node) =>
        new Promise<void>((resolve) => {
          requestAnimationFrame(() => {
            node.focus({ preventScroll: true })
            resolve()
          })
        })
    )
  }
  async function tabsFit() {
    await expect
      .poll(() =>
        tabs.evaluate((list) => {
          const bounds = list.getBoundingClientRect()
          return [...list.querySelectorAll('[role=tab]')].every((tab) => {
            const box = tab.getBoundingClientRect()
            return (
              box.left >= bounds.left &&
              box.right <= bounds.right + 1 &&
              tab.scrollWidth <= tab.clientWidth + 1
            )
          })
        })
      )
      .toBe(true)
  }
  const chartCard = (title: string) =>
    page.locator('[data-slot=card]').filter({
      has: page.getByRole('heading', { name: title, exact: true }),
    })
  const loadChart = chartCard('Load average')
  const storageChart = chartCard('Storage')
  const gpu = page.getByRole('region', { name: gpuName })
  const gpuUtilization = chartCard('GPU utilization')
  const gpuMemory = chartCard('VRAM')
  await gpu.getByRole('heading', { name: gpuName }).waitFor()
  await gpuUtilization.locator('.recharts-surface').waitFor()
  await gpuMemory.locator('.recharts-surface').waitFor()
  await loadChart.locator('.recharts-surface').waitFor()
  await storageChart.locator('.recharts-pie-sector').first().waitFor()
  for (const [width, height] of [
    [320, 740],
    [390, 844],
    [768, 1024],
    [1024, 768],
    [1440, 900],
    [844, 390],
  ]) {
    await page.setViewportSize({ width, height })
    await documentFits(page)
    await tabsFit()
  }

  async function imageIdFits(label: Locator) {
    await expect(label).toHaveCSS('white-space', 'nowrap')
    await expect(label).toHaveCSS('text-overflow', 'ellipsis')
    expect(
      await label.evaluate((node) => node.scrollWidth > node.clientWidth)
    ).toBe(true)
    await focusAfterScrolling(label)
    const tooltip = page.getByRole('tooltip', { name: `sha256:${id}` })
    await expect(tooltip).toBeInViewport()
    await documentFits(page)
    await page.keyboard.press('Escape')
  }

  await page.setViewportSize({ width: 1440, height: 900 })
  const storageBox = (await storageChart.boundingBox())!
  const loadBox = (await loadChart.boundingBox())!
  expect(storageBox.x + storageBox.width).toBeLessThan(loadBox.x)
  expect(Math.abs(storageBox.y - loadBox.y)).toBeLessThan(1)
  expect(Math.abs(storageBox.width - loadBox.width)).toBeLessThan(1)
  const utilizationBox = (await gpuUtilization.boundingBox())!
  const vramBox = (await gpuMemory.boundingBox())!
  expect(utilizationBox.x + utilizationBox.width).toBeLessThan(vramBox.x)
  expect(Math.abs(utilizationBox.y - vramBox.y)).toBeLessThan(1)

  async function hoverMetric(title: string) {
    const plot = chartCard(title).locator('.recharts-cartesian-grid')
    await plot.scrollIntoViewIfNeeded()
    const box = (await plot.boundingBox())!
    await page.mouse.move(box.x + box.width - 12, box.y + box.height / 2)
    return box
  }

  for (const title of [
    'CPU usage',
    'Memory usage',
    'Load average',
    'Bandwidth',
    'Root disk I/O',
    'Temperature',
  ]) {
    await hoverMetric(title)
    await expect(page.getByRole('dialog', { name: title })).toBeInViewport({
      ratio: 0.99,
    })
    await page.mouse.move(0, 0)
  }

  await tabs.getByRole('tab', { name: 'Temperatures' }).click()
  await chartCard(cpuSensor).locator('.recharts-surface').waitFor()
  for (const width of [320, 390, 768, 1440]) {
    await page.setViewportSize({ width, height: 840 })
    await documentFits(page)
    await expect
      .poll(() =>
        chartCard(cpuSensor).evaluate(
          (card) => card.scrollWidth <= card.clientWidth + 1
        )
      )
      .toBe(true)
  }

  await page.goto('/docker?range=1h')
  const dockerStats = page.getByRole('region', {
    name: 'Docker statistics',
  })
  await dockerStats.getByText('Unhealthy', { exact: true }).waitFor()
  await chartCard('Docker disk I/O').locator('.recharts-surface').waitFor()
  const metrics = page.getByRole('dialog', { name: 'Docker CPU usage' })
  await chartCard('Docker CPU usage').locator('.recharts-surface').waitFor()
  for (const [width, height] of [
    [1440, 900],
    [390, 740],
  ]) {
    await page.setViewportSize({ width, height })
    const box = await hoverMetric('Docker CPU usage')
    await expect(metrics).toBeVisible()
    await expect(metrics).toBeInViewport({ ratio: 0.99 })
    const popoverBox = (await metrics.boundingBox())!
    const cardBox = (await chartCard('Docker CPU usage').boundingBox())!
    expect(popoverBox.height).toBeGreaterThan(box.height)
    expect(
      popoverBox.y < cardBox.y ||
        popoverBox.y + popoverBox.height > cardBox.y + cardBox.height
    ).toBe(true)
    await page.mouse.move(
      popoverBox.x + popoverBox.width / 2,
      popoverBox.y + popoverBox.height / 2
    )
    await page.mouse.wheel(0, 1500)
    await expect(
      metrics.getByText(containerName, { exact: true })
    ).toBeInViewport()
    await documentFits(page)
    await page.keyboard.press('Escape')
    await expect(metrics).toBeHidden()
    await page.mouse.move(0, 0)
  }
  await page.setViewportSize({ width: 1440, height: 900 })

  for (const width of [1440, 1024, 768, 390]) {
    await page.setViewportSize({ width, height: 900 })
    expect(
      await dockerStats.evaluate((node) => node.scrollWidth <= node.clientWidth)
    ).toBe(true)
    const cpuCard = chartCard('Docker CPU usage')
    const memoryCard = chartCard('Docker memory usage')
    const networkCard = chartCard('Docker network I/O')
    const diskCard = chartCard('Docker disk I/O')
    await expect
      .poll(async () => {
        const [cpu, memory, network, disk] = await Promise.all(
          [cpuCard, memoryCard, networkCard, diskCard].map((card) =>
            card.boundingBox()
          )
        )
        if (!cpu || !memory || !network || !disk) return false
        if (width <= 768) {
          return (
            Math.abs(disk.x - cpu.x) < 1 && disk.y >= network.y + network.height
          )
        }
        return (
          Math.abs(network.x - cpu.x) < 1 &&
          Math.abs(disk.x - memory.x) < 1 &&
          Math.abs(network.y - disk.y) < 1 &&
          network.y >= memory.y + memory.height
        )
      })
      .toBe(true)
    await documentFits(page)
  }
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/docker?tab=containers')
  const desktopContainers = page.getByRole('region', {
    name: 'Docker container inventory',
  })
  await expect(desktopContainers).toBeVisible()
  expect(
    await desktopContainers.evaluate(
      (node) => node.scrollWidth <= node.clientWidth + 1
    )
  ).toBe(true)

  await page.goto(`/servers/${agent}?tab=storage`)
  const desktopStorage = page.getByRole('table', {
    name: 'Mounted storage metrics',
  })
  await expect(desktopStorage).toBeVisible()
  await documentFits(page)
  await page.goto('/docker?tab=volumes')
  const volumeTable = page.getByRole('table', { name: 'Docker volumes' })
  await expect(volumeTable.getByText(volume, { exact: true })).toBeVisible()
  await dockerControlsFit()
  const nameAndPathWidth = await volumeTable
    .getByRole('columnheader', { name: /^(Name|Path)$/ })
    .evaluateAll((columns) =>
      columns.reduce(
        (width, column) => width + column.getBoundingClientRect().width,
        0
      )
    )
  expect(nameAndPathWidth).toBeGreaterThan(
    (await volumeTable.boundingBox())!.width / 2
  )
  await documentFits(page)

  await selectDockerResource('Images')
  const imageTable = page.getByRole('table', { name: 'Docker images' })
  await expect(
    imageTable.getByRole('columnheader', { name: 'Image ID' })
  ).toBeVisible()
  await imageIdFits(
    imageTable
      .getByRole('cell', { name: `sha256:${id}`, exact: true })
      .getByText(`sha256:${id}`, { exact: true })
  )

  await page.setViewportSize({ width: 320, height: 740 })
  await page.goto(`/servers/${agent}`)
  const enlargedText = () =>
    page.addStyleTag({ content: 'html { font-size: 200%; }' })
  await enlargedText()
  await storageChart.waitFor()
  const stackedStorageBox = (await storageChart.boundingBox())!
  const stackedLoadBox = (await loadChart.boundingBox())!
  expect(stackedStorageBox.y + stackedStorageBox.height).toBeLessThan(
    stackedLoadBox.y
  )
  await tabs.getByRole('tab', { name: 'Storage', exact: true }).click()
  const storageRegion = page.getByRole('region', {
    name: 'Mounted storage metrics',
  })
  const storageTable = page.getByRole('table', {
    name: 'Mounted storage metrics',
  })
  const storageRegionBox = (await storageRegion.boundingBox())!
  expect(storageRegionBox.x + storageRegionBox.width).toBeLessThanOrEqual(321)
  expect(
    await storageRegion.evaluate(
      (node) => node.scrollWidth > node.clientWidth + 1
    )
  ).toBe(true)
  const storageMount = storageTable.getByText(storagePath, { exact: true })
  expect(
    await storageMount.evaluate(
      (node) => node.scrollWidth <= node.clientWidth + 1
    )
  ).toBe(true)
  await documentFits(page)
  await tabsFit()
  expect(
    await heading.evaluate(
      (element) => element.scrollWidth <= element.clientWidth + 1
    )
  ).toBe(true)
  await page.goto('/docker?tab=containers')
  await enlargedText()
  await dockerControlsFit()
  const table = page.getByRole('region', { name: 'Docker container inventory' })
  const tableBox = await table.boundingBox()
  expect((tableBox?.x || 0) + (tableBox?.width || 0)).toBeLessThanOrEqual(321)
  const containerIp = table.getByText(networkIpV6, { exact: true })
  await containerIp.scrollIntoViewIfNeeded()
  expect(
    await containerIp.evaluate(
      (node) => node.scrollWidth <= node.clientWidth + 1
    )
  ).toBe(true)
  await documentFits(page)
  const wrappedBadges = await table
    .locator('[data-slot="badge"]')
    .evaluateAll((badges) =>
      badges.flatMap((badge) => {
        const label = badge.lastElementChild
        const text = label?.textContent?.trim() ?? ''
        if (!label || !text || /\s/.test(text)) return []
        const range = document.createRange()
        range.selectNodeContents(label)
        return range.getClientRects().length > 1 ? [text] : []
      })
    )
  expect(wrappedBadges).toEqual([])
  const updateIcon = table.getByRole('img', { name: 'Image update available' })
  await updateIcon.scrollIntoViewIfNeeded()
  await expect(updateIcon).toBeInViewport()
  const imageLabel = table.getByText(image, { exact: true })
  await expect(imageLabel).toHaveCSS('white-space', 'nowrap')
  await expect(imageLabel).toHaveCSS('text-overflow', 'ellipsis')
  expect(
    await imageLabel.evaluate(
      (element) => element.scrollWidth > element.clientWidth
    )
  ).toBe(true)
  await focusAfterScrolling(imageLabel)
  const imageTooltip = page.getByRole('tooltip', { name: image })
  await expect(imageTooltip).toBeInViewport()
  await page.keyboard.press('Escape')

  await table
    .getByRole('button', { name: `Actions for ${containerName}` })
    .click()
  const menu = await page.getByRole('menu').boundingBox()
  expect(menu?.x).toBeGreaterThanOrEqual(0)
  expect((menu?.x || 0) + (menu?.width || 0)).toBeLessThanOrEqual(321)
  await page.getByRole('menuitem', { name: 'Recreate' }).click()
  const recreate = page.getByRole('alertdialog')
  const repull = recreate.getByRole('switch', { name: 'Re-pull image' })
  await repull.scrollIntoViewIfNeeded()
  await expect(repull).toBeInViewport()
  expect(
    await recreate.evaluate(
      (element) => element.scrollWidth <= element.clientWidth + 1
    )
  ).toBe(true)
  await documentFits(page)
  await repull.click()
  await expect(repull).toBeInViewport()
  expect(
    await recreate.evaluate(
      (element) => element.scrollWidth <= element.clientWidth + 1
    )
  ).toBe(true)
  await recreate.getByRole('button', { name: 'Cancel' }).click()

  async function paginationFits(
    label: string,
    tableRegion: Locator,
    pageCount: number
  ) {
    const pagination = page.getByRole('navigation', {
      name: label,
    })
    await expect(pagination.getByText(`Page 1 of ${pageCount}`)).toBeVisible()
    await expect(
      pagination.getByRole('button', { name: 'Previous page' })
    ).toBeVisible()
    await expect(
      pagination.getByRole('button', { name: 'Next page' })
    ).toBeVisible()
    const [tableBox, paginationBox] = await Promise.all([
      tableRegion.locator('..').boundingBox(),
      pagination.boundingBox(),
    ])
    expect(paginationBox!.y).toBeGreaterThan(tableBox!.y + tableBox!.height)
    expect(paginationBox!.x).toBeCloseTo(tableBox!.x)
    await expect
      .poll(() =>
        pagination.evaluate((nav) =>
          Array.from(nav.querySelectorAll('span, button')).every((node) => {
            const bounds = node.getBoundingClientRect()
            return (
              bounds.left >= 0 &&
              bounds.right <= innerWidth + 1 &&
              node.scrollWidth <= node.clientWidth + 1
            )
          })
        )
      )
      .toBe(true)
  }
  await paginationFits('Docker container pages', table, 2)

  for (const [tab, inventoryType, text, pageCount] of [
    ['Volumes', 'volumes', volume, 2],
    ['Images', 'images', image, 12],
    ['Networks', 'networks', network, 1],
  ] as const) {
    await selectDockerResource(tab)
    const inventory = page.getByRole('table', {
      name: `Docker ${inventoryType}`,
    })
    const value = inventory.getByText(text, { exact: true })
    await expect(value).toBeVisible()
    await dockerControlsFit()
    await documentFits(page)
    expect(
      await value.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)
    ).toBe(true)
    const metadata = tab === 'Images' ? 'Image ID' : 'Driver'
    await expect(
      inventory.getByRole('columnheader', { name: metadata, exact: true })
    ).toBeVisible()
    await paginationFits(
      `Docker ${inventoryType} pages`,
      page.getByRole('region', { name: `Docker ${inventoryType} table` }),
      pageCount
    )
    if (tab === 'Networks') {
      const networkTable = page.getByRole('table', { name: 'Docker networks' })
      for (const { subnet } of pools) {
        const cell = networkTable.getByText(subnet, { exact: true })
        expect(
          await cell.evaluate(
            (node) => node.scrollWidth <= node.clientWidth + 1
          )
        ).toBe(true)
      }
    }
    if (tab !== 'Networks') {
      const row = page.getByRole('row').filter({
        has: page.getByText(text, { exact: true }),
      })
      const size = row.getByRole('cell', { name: '123.5 MB', exact: true })
      await expect(size).toBeVisible()
      expect(
        await size.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)
      ).toBe(true)
      if (tab === 'Images') {
        const update = page.getByRole('button', {
          name: 'Pull update for resource-0',
        })
        await update.scrollIntoViewIfNeeded()
        await expect(update).toBeInViewport()
        await imageIdFits(
          row
            .getByText(`sha256:${id}`, { exact: true })
            .filter({ visible: true })
        )
        const badge = row.getByText('Unused', { exact: true })
        await badge.scrollIntoViewIfNeeded()
        await expect(badge).toBeInViewport()
        expect(
          await badge.evaluate(
            (node) => node.scrollWidth <= node.clientWidth + 1
          )
        ).toBe(true)
      }
    }
    if (tab === 'Volumes') {
      const names = page
        .getByRole('table', { name: 'Docker volumes' })
        .getByRole('listitem')
      const first = (await names.first().boundingBox())!
      const second = (await names.last().boundingBox())!
      expect(second.y).toBeGreaterThanOrEqual(first.y + first.height - 1)
      expect(
        await names
          .first()
          .evaluate((node) => node.scrollWidth <= node.clientWidth + 1)
      ).toBe(true)
      const path = page.getByRole('cell', { name: mountpoint, exact: true })
      expect(
        await path.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)
      ).toBe(true)
    }
  }

  await page.goto(`/servers/${agent}?tab=processes`)
  await enlargedText()
  const processTable = page.getByRole('table', { name: 'Host processes' })
  await expect(
    processTable.getByText(processName, { exact: true })
  ).toBeVisible()
  await expect(
    processTable.getByText(processCommand, { exact: true })
  ).toBeVisible()
  const uptimeHeader = processTable.getByRole('columnheader', {
    name: 'Uptime',
  })
  await uptimeHeader.evaluate((header) => {
    header.scrollIntoView({ block: 'nearest', inline: 'end' })
  })
  await expect(uptimeHeader).toBeInViewport()
  const ramHeader = processTable.getByRole('columnheader', { name: 'RAM' })
  expect((await uptimeHeader.boundingBox())!.width).toBeGreaterThan(
    (await ramHeader.boundingBox())!.width
  )
  expect(
    await processTable
      .locator('td:visible')
      .evaluateAll((cells) =>
        cells.every((cell) => cell.scrollWidth <= cell.clientWidth + 1)
      )
  ).toBe(true)
  expect(
    await page
      .getByRole('region', { name: 'Host process inventory' })
      .evaluate((node) => node.scrollWidth > node.clientWidth + 1)
  ).toBe(true)
  await documentFits(page)
  await paginationFits(
    'Host process pages',
    page.getByRole('region', { name: 'Host process inventory' }),
    12
  )
  await tabs.getByRole('tab', { name: 'Settings' }).click()
  const installation = page.getByRole('tabpanel', { name: 'Settings' })
  for (const method of ['Docker run', 'Docker Compose']) {
    await copyBlockFits(installation, method)
    await documentFits(page)
  }

  await tabs.getByRole('tab', { name: 'Dashboard' }).click()
  await page.getByRole('combobox', { name: 'Chart range' }).click()
  const ranges = await page.getByRole('listbox').boundingBox()
  expect(ranges?.x).toBeGreaterThanOrEqual(0)
  expect((ranges?.x || 0) + (ranges?.width || 0)).toBeLessThanOrEqual(321)
  await page.keyboard.press('Escape')

  const ip = await page.getByText(primaryIp, { exact: true }).boundingBox()
  expect(ip?.x).toBeGreaterThanOrEqual(0)
  expect((ip?.x || 0) + (ip?.width || 0)).toBeLessThanOrEqual(321)

  await page.goto('/docker')
  await enlargedText()
  await dockerTabs.getByRole('tab', { name: 'Settings' }).click()
  const dockerSettings = page.getByRole('tabpanel', { name: 'Settings' })
  const saveSettings = dockerSettings.getByRole('button', {
    name: 'Save settings',
  })
  await saveSettings.scrollIntoViewIfNeeded()
  await expect(saveSettings).toBeInViewport()
  const containerChoice = dockerSettings.getByRole('checkbox', {
    name: containerName,
  })
  const choiceLabel = containerChoice.locator('..')
  expect(
    await choiceLabel.evaluate(
      (node) => node.scrollWidth <= node.clientWidth + 1
    )
  ).toBe(true)
  await documentFits(page)
  const pruneCard = dockerSettings
    .locator('[data-slot=card]')
    .filter({ has: page.getByRole('heading', { name: 'Prune Docker' }) })
  const choices = pruneCard.getByRole('checkbox')
  await expect(choices).toHaveCount(6)
  for (const choice of await choices.all()) {
    await choice.scrollIntoViewIfNeeded()
    const label = choice.locator('..')
    await expect(label).toBeInViewport()
    expect(
      await label.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)
    ).toBe(true)
  }
  await documentFits(page)
  await pruneCard.getByRole('button', { name: 'Prune Docker' }).click()
  const prune = page.getByRole('alertdialog', { name: 'Prune Docker?' })
  await expect(prune).toBeVisible()
  const pruneBox = (await prune.boundingBox())!
  expect(pruneBox.x).toBeGreaterThanOrEqual(0)
  expect(pruneBox.x + pruneBox.width).toBeLessThanOrEqual(321)
  const pruneButton = prune.getByRole('button', {
    name: 'Prune Docker',
    exact: true,
  })
  await pruneButton.scrollIntoViewIfNeeded()
  await expect(pruneButton).toBeInViewport()
  await documentFits(page)
  await prune.getByRole('button', { name: 'Cancel' }).click()

  await page.goto(`/servers/${agent}`)
  await enlargedText()
  await page.getByRole('button', { name: 'Server actions' }).click()
  const serverMenu = await page.getByRole('menu').boundingBox()
  expect(serverMenu?.x).toBeGreaterThanOrEqual(0)
  expect((serverMenu?.x || 0) + (serverMenu?.width || 0)).toBeLessThanOrEqual(
    321
  )
  await page.getByRole('menuitem', { name: 'Edit server' }).click()
  const edit = page.getByRole('dialog', { name: 'Edit server' })
  await edit.waitFor()
  await documentFits(page)
  const editBox = await edit.boundingBox()
  expect(editBox?.x).toBeGreaterThanOrEqual(0)
  expect((editBox?.x || 0) + (editBox?.width || 0)).toBeLessThanOrEqual(321)
})

test('account forms and the profile menu fit at enlarged text sizes', async ({
  page,
}) => {
  await signIn(page)
  await page.goto('/account')
  const buttons = ['Save display name', 'Change password']

  for (const [width, height, fontSize] of [
    [1440, 900, 100],
    [1024, 768, 100],
    [768, 1024, 100],
    [844, 390, 200],
    [390, 740, 100],
    [320, 740, 200],
  ]) {
    await page.setViewportSize({ width, height })
    await page.evaluate((size) => {
      document.documentElement.style.fontSize = `${size}%`
    }, fontSize)
    for (const name of buttons) {
      const button = page.getByRole('button', { name, exact: true })
      await button.scrollIntoViewIfNeeded()
      const bounds = (await button.boundingBox())!
      expect(bounds.x).toBeGreaterThanOrEqual(0)
      expect(bounds.x + bounds.width).toBeLessThanOrEqual(width + 1)
      expect(
        await button.evaluate(
          (node) => node.scrollWidth <= node.clientWidth + 1
        )
      ).toBe(true)
    }
    await documentFits(page)
  }

  await page
    .locator('header')
    .getByRole('button', { name: /Profile menu for/ })
    .click()
  const menu = page.getByRole('menu')
  const bounds = (await menu.boundingBox())!
  expect(bounds.x).toBeGreaterThanOrEqual(0)
  expect(bounds.x + bounds.width).toBeLessThanOrEqual(321)
  await expect(menu.getByRole('menuitem', { name: 'Account' })).toBeInViewport()
})

test('general settings and the timezone picker fit at enlarged text sizes', async ({
  page,
}) => {
  await signIn(page)
  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((raw) => {
      const { id, op } = JSON.parse(String(raw))
      const data =
        op === 'time_zones'
          ? ['UTC', 'America/Argentina/ComodRivadavia']
          : {
              general: {
                time_zone: 'UTC',
                audit_retention_days: 90,
                alert_retention_days: 90,
              },
            }
      socket.send(JSON.stringify({ id, type: 'reply', ok: true, data }))
    })
  })
  await page.goto('/settings')
  const trigger = page.getByRole('button', { name: 'Timezone' })
  for (const [width, height] of [
    [320, 740],
    [844, 390],
    [1440, 900],
  ]) {
    await page.setViewportSize({ width, height })
    await page.evaluate(() => {
      document.documentElement.style.fontSize = '200%'
    })
    await trigger.click()
    const dialog = page.getByRole('dialog', { name: 'Choose a timezone' })
    const option = dialog.getByRole('button', {
      name: 'America/Argentina/ComodRivadavia',
    })
    await option.scrollIntoViewIfNeeded()
    await expect(option).toBeInViewport()
    const bounds = (await dialog.boundingBox())!
    expect(bounds.x).toBeGreaterThanOrEqual(0)
    expect(bounds.x + bounds.width).toBeLessThanOrEqual(width + 1)
    expect(bounds.y).toBeGreaterThanOrEqual(0)
    expect(bounds.y + bounds.height).toBeLessThanOrEqual(height + 1)
    expect(
      await option.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)
    ).toBe(true)
    await page.keyboard.press('Escape')
    await documentFits(page)
  }
})

test('audit records and the date filter fit narrow screens and enlarged text', async ({
  page,
}) => {
  await signIn(page)
  const action = `${'Administrator'.repeat(6)} updated the installation`
  const address = '2001:db8:1234:5678:aaaa:bbbb:cccc:dddd'
  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((message) => {
      const { id, op } = JSON.parse(String(message))
      const data =
        op === 'audit_log'
          ? {
              entries: [
                {
                  id: '1',
                  created_at: '2026-11-24T01:02:03Z',
                  timestamp: '2026-11-24 09:02:03',
                  action,
                  module: 'AUTHENTICATION',
                  ip_address: address,
                },
              ],
              modules: ['AUTHENTICATION', 'SETTINGS'],
              next_cursor: 'next',
              time_zone: 'Asia/Manila',
              local_date: '2026-11-24',
            }
          : {}
      socket.send(JSON.stringify({ type: 'reply', id, ok: true, data }))
    })
  })
  await page.goto('/audit-logs')
  const table = page.getByRole('table')
  await expect(table.getByText(action)).toBeVisible()

  for (const [width, height, fontSize] of [
    [1440, 900, 100],
    [1024, 768, 100],
    [768, 1024, 100],
    [844, 390, 100],
    [390, 844, 100],
    [320, 740, 100],
    [320, 740, 200],
  ]) {
    await page.setViewportSize({ width, height })
    await page.evaluate((size) => {
      document.documentElement.style.fontSize = `${size}%`
    }, fontSize)
    await documentFits(page)
    const actionHeader = table.getByRole('columnheader', { name: 'Action' })
    await expect
      .poll(
        () =>
          actionHeader.evaluate((header) => {
            const timestamp = header.previousElementSibling!
            return (
              header.getBoundingClientRect().width -
              timestamp.getBoundingClientRect().width
            )
          }),
        {
          message: `Action is wider than Timestamp at ${width}px with ${fontSize}% text`,
        }
      )
      .toBeGreaterThan(0)
    if (width >= 1024) {
      await page.evaluate(() => document.fonts.ready.then(() => undefined))
      const module = table.getByRole('cell', {
        name: 'AUTHENTICATION',
        exact: true,
      })
      await expect
        .poll(() =>
          module.locator('[data-slot="badge"]').evaluate((badge) => {
            const label = document.createRange()
            label.selectNodeContents(badge)
            return label.getClientRects().length
          })
        )
        .toBe(1)
    }
    if (width === 1440) {
      const timestamp = await table.locator('time').boundingBox()
      const actionColumn = await actionHeader.boundingBox()
      expect(actionColumn!.x - (timestamp!.x + timestamp!.width)).toBeLessThan(
        32
      )
    }
    await expect(
      table.getByText(address).filter({ visible: true })
    ).toBeVisible()
    expect(
      await table.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)
    ).toBe(true)

    if (width <= 390) {
      const region = page.getByRole('region', { name: 'Audit log table' })
      await expect(table.getByRole('columnheader')).toHaveText([
        'Timestamp',
        'Action',
        'Module',
        'IP address',
      ])
      await expect(
        table.getByRole('cell', { name: address, exact: true })
      ).toBeVisible()
      const ipHeader = table.getByRole('columnheader', { name: 'IP address' })
      await region.evaluate((node) => {
        node.scrollLeft = 0
      })
      await ipHeader.scrollIntoViewIfNeeded()
      await expect
        .poll(() => region.evaluate((node) => node.scrollLeft))
        .toBeGreaterThan(0)
    }

    const from = page.getByRole('button', { name: 'Date and time from' })
    await from.click()
    const picker = page.getByRole('dialog', { name: 'Date and time from' })
    await expect(picker.getByRole('grid')).toBeVisible()
    const bounds = (await picker.boundingBox())!
    expect(bounds.x).toBeGreaterThanOrEqual(0)
    expect(bounds.x + bounds.width).toBeLessThanOrEqual(width + 1)
    expect(
      await picker.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)
    ).toBe(true)
    await page.keyboard.press('Escape')
    await expect(picker).toBeHidden()
  }
})

test('alert messages, pagination, and settings fit narrow and enlarged layouts', async ({
  page,
}) => {
  await signIn(page)
  const message = `Storage on ${'mount-point'.repeat(12)} reached 95.0%`
  const serverName = 'Primary production monitoring server'
  const highUsage = { enabled: true, threshold: 95 }
  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((messageReceived) => {
      const { id, op } = JSON.parse(String(messageReceived))
      const data =
        op === 'alert_settings'
          ? {
              enabled: true,
              server_offline: true,
              cpu: highUsage,
              memory: { enabled: true, threshold: 90 },
              storage: highUsage,
              swap: highUsage,
              container_unhealthy: true,
              container_restart: true,
              container_updates: true,
              container_prune_reminder: true,
            }
          : {
              alerts: [
                {
                  id: 1,
                  created_at: '2026-11-24T01:02:03Z',
                  timestamp: '2026-11-24 09:02:03',
                  message,
                  source: 'SERVER',
                },
              ],
              server_options: [
                {
                  id: '159cb024-0ce0-4e46-b5fb-989b66f9b696',
                  name: serverName,
                },
              ],
              next_cursor: null,
              time_zone: 'Asia/Manila',
            }
      socket.send(JSON.stringify({ type: 'reply', id, ok: true, data }))
    })
  })
  await page.goto('/alerts')
  const table = page.getByRole('table')
  const messageCell = table.getByRole('cell').filter({ hasText: message })
  const pagination = page.getByRole('navigation', { name: 'Table pagination' })
  for (const [width, height, fontSize] of [
    [1440, 900, 100],
    [768, 1024, 100],
    [844, 390, 100],
    [390, 844, 100],
    [320, 740, 200],
  ]) {
    await page.setViewportSize({ width, height })
    await page.evaluate((size) => {
      document.documentElement.style.fontSize = `${size}%`
    }, fontSize)
    await expect(
      table.getByRole('cell', { name: 'SERVER', exact: true })
    ).toBeVisible()
    await expect(messageCell).toBeVisible()
    await documentFits(page)
    await page.getByRole('combobox', { name: 'Filter by server' }).click()
    const server = page.getByRole('option', { name: serverName })
    await expect(server).toBeInViewport()
    expect(
      await server.evaluate((item) => item.scrollWidth)
    ).toBeLessThanOrEqual((await server.boundingBox())!.width + 1)
    await page.keyboard.press('Escape')
    await expect
      .poll(() =>
        messageCell.evaluate((cell) => cell.scrollWidth <= cell.clientWidth + 1)
      )
      .toBe(true)
    await expect
      .poll(() =>
        pagination.evaluate((nav) => nav.scrollWidth <= nav.clientWidth + 1)
      )
      .toBe(true)
    await page.getByRole('button', { name: 'Settings', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: 'Alert settings' })
    await rightDrawerFits(dialog, width, height)
    const docker = dialog.getByRole('group', { name: 'Docker' })
    for (const name of ['Container updates', 'Container prune reminder']) {
      const label = docker.getByText(name, { exact: true })
      await label.scrollIntoViewIfNeeded()
      await expect(label).toBeInViewport({ ratio: 1 })
    }
    const save = dialog.getByRole('button', { name: 'Save settings' })
    await save.scrollIntoViewIfNeeded()
    await expect(save).toBeInViewport()
    await expect
      .poll(() =>
        dialog.evaluate((modal) => modal.scrollWidth <= modal.clientWidth + 1)
      )
      .toBe(true)
    await dialog.getByRole('button', { name: 'Cancel' }).click()
  }
})

test('the notification badge and popover fit at enlarged text sizes', async ({
  page,
}) => {
  await signIn(page)
  const message = 'long-alert-message-'.repeat(12)
  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((raw) => {
      const { id, op } = JSON.parse(String(raw))
      const data =
        op === 'alert_notifications'
          ? {
              alerts: Array.from({ length: 8 }, (_, index) => ({
                id: 25 - index,
                message: index === 0 ? message : 'Server is offline.',
                created_at: '2026-08-20T01:00:00Z',
                source: 'SERVER',
              })),
              next_cursor: null,
              previously_seen_through: 22,
              seen_through: 25,
            }
          : {
              unread_alerts: 12345,
              latest_alert_id: 25,
              time_zone: 'Asia/Manila',
            }
      socket.send(JSON.stringify({ type: 'reply', id, ok: true, data }))
    })
  })
  for (const [width, height] of [
    [1440, 900],
    [390, 740],
    [320, 740],
    [740, 390],
  ]) {
    await page.setViewportSize({ width, height })
    await page.goto('/overview')
    await page.addStyleTag({ content: 'html { font-size: 200%; }' })
    const bell = page.getByRole('button', { name: /^Notifications/ })
    await expect(bell.getByText('99+')).toBeInViewport()
    await bell.click()
    const popup = page.getByRole('dialog', { name: 'Notifications' })
    await expect(popup.getByRole('link', { name: 'View all' })).toBeInViewport()
    const bounds = (await popup.boundingBox())!
    expect(bounds.x).toBeGreaterThanOrEqual(0)
    expect(bounds.x + bounds.width).toBeLessThanOrEqual(width + 1)
    expect(bounds.y + bounds.height).toBeLessThanOrEqual(height + 1)
    expect(
      await popup
        .getByText(message)
        .evaluate((node) => node.scrollWidth <= node.clientWidth + 1)
    ).toBe(true)
    await documentFits(page)
  }
})

test('empty uptime cards share a height when side by side', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await signIn(page)
  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((message) => {
      const { id } = JSON.parse(String(message))
      socket.send(
        JSON.stringify({
          type: 'reply',
          id,
          ok: true,
          data: { probes: [], uptime_events: [], time_zone: 'UTC' },
        })
      )
    })
  })
  await page.goto('/uptime')
  const cards = page.locator('[data-slot="card"]')
  const monitors = cards.filter({ hasText: 'No uptime monitors configured.' })
  const events = cards.filter({ hasText: 'No events recorded yet.' })
  await expect(monitors).toBeVisible()
  await expect(events).toBeVisible()
  const left = (await monitors.boundingBox())!
  const right = (await events.boundingBox())!
  expect(right.x).toBeGreaterThan(left.x + left.width)
  expect(Math.abs(left.y - right.y)).toBeLessThan(1)
  expect(Math.abs(left.height - right.height)).toBeLessThan(1)

  await page.setViewportSize({ width: 390, height: 740 })
  await expect
    .poll(async () => {
      const stackedLeft = (await monitors.boundingBox())!
      const stackedRight = (await events.boundingBox())!
      return stackedRight.y - (stackedLeft.y + stackedLeft.height)
    })
    .toBeGreaterThan(0)
  await documentFits(page)
})

test('uptime list, detail, and monitor drawers fit narrow viewports', async ({
  page,
}) => {
  await signIn(page)
  const agent = '979ed3da-13f4-448a-b11f-592327debc38'
  const name = 'private-service-'.repeat(12)
  const serverName = 'monitoring-agent-'.repeat(6)
  const probeId = '599cb39a-13c5-408a-b798-fde22875e72c'
  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((raw) => {
      const { id, op } = JSON.parse(String(raw))
      const data =
        op === 'uptime_docker_targets'
          ? [{ name, state: 'exited' }]
          : {
              server_options: [{ id: agent, name: serverName }],
              uptime_events: [
                {
                  probe: probeId,
                  name,
                  status: 'down',
                  observed_at: '2026-11-24T09:11:22Z',
                  timestamp: '2026-11-24 17:11:22',
                  message: 'ContainerHealthCheckTimedOut'.repeat(8),
                },
              ],
              uptime_summary: { average_ms: 10, month: 67, year: 89 },
              history: [
                {
                  observed_at: '2026-11-24T09:11:22Z',
                  timestamp: '2026-11-24 17:11:22',
                  success: true,
                  latency_ms: 10,
                },
              ],
              heartbeat_slots: Array.from({ length: 60 }, (_, index) => {
                const status = (['up', 'down', 'pending', null] as const)[
                  index % 4
                ]
                return {
                  status,
                  observed_at:
                    status === null
                      ? null
                      : new Date(
                          Date.parse('2026-11-24T09:11:22Z') - index * 30_000
                        ).toISOString(),
                }
              }),
              probes: [
                {
                  id: probeId,
                  name,
                  target: name,
                  kind: 'docker',
                  agent_id: agent,
                  agent_name: serverName,
                  interval_seconds: 30,
                  enabled: true,
                  status: 'maintenance',
                  maintenance: true,
                  latency_ms: 10,
                  availability: 100,
                  heartbeats: ['up', null, 'down'],
                },
                {
                  id: '28338249-3c75-48bf-a314-381a53c456d7',
                  name: 'Agent',
                  target: 'nodeye-agent',
                  kind: 'docker',
                  agent_id: agent,
                  agent_name: serverName,
                  interval_seconds: 30,
                  enabled: true,
                  status: 'maintenance',
                  maintenance: true,
                  availability: 0,
                  heartbeats: Array(24).fill('down'),
                },
              ],
            }
      socket.send(JSON.stringify({ id, type: 'reply', ok: true, data }))
    })
  })
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/uptime')
  const list = page.getByRole('navigation', { name: 'Uptime monitors' })
  const monitor = list.getByRole('link').filter({ hasText: name })
  await expect(monitor).toBeVisible()
  await list
    .getByRole('checkbox', { name: `Select ${name}`, exact: true })
    .check()
  const stats = page.getByLabel('Monitor status counts')
  const filters = page.getByRole('group', { name: 'Monitor filters' })
  const search = filters.getByRole('searchbox', { name: 'Search monitors' })
  const status = filters.getByRole('combobox', {
    name: 'Filter monitors by status',
  })
  await status.click()
  await page.getByRole('option', { name: 'Silenced' }).click()
  const pauseSelected = page.getByRole('button', { name: 'Pause selected' })
  const desktopCards = await Promise.all(
    (await stats.locator('dt').all()).map((card) => card.boundingBox())
  )
  expect(desktopCards).toHaveLength(5)
  expect(new Set(desktopCards.map((card) => card!.y)).size).toBe(1)
  const statusBounds = (await status.boundingBox())!
  const bulkBounds = (await pauseSelected.boundingBox())!
  const searchBounds = (await search.boundingBox())!
  const listBounds = (await list.boundingBox())!
  const eventsBounds = (await page.getByRole('table').boundingBox())!
  const filtersBounds = (await filters.boundingBox())!
  expect(searchBounds.x).toBeLessThan(listBounds.x)
  expect(bulkBounds.x).toBeGreaterThan(eventsBounds.x)
  expect(filtersBounds.y + filtersBounds.height).toBeLessThan(eventsBounds.y)
  expect(bulkBounds.y + bulkBounds.height / 2).toBeCloseTo(
    searchBounds.y + searchBounds.height / 2
  )
  expect(bulkBounds.x).toBeGreaterThan(statusBounds.x + statusBounds.width)
  expect(bulkBounds.y + bulkBounds.height / 2).toBeCloseTo(
    statusBounds.y + statusBounds.height / 2
  )

  const viewports = [
    [1440, 900, 100],
    [844, 390, 100],
    [768, 1024, 100],
    [390, 740, 100],
    [320, 740, 200],
  ]
  for (const [width, height, fontSize] of viewports) {
    await page.setViewportSize({ width, height })
    await page.evaluate((size) => {
      document.documentElement.style.fontSize = `${size}%`
    }, fontSize)
    await documentFits(page)
    const pauseButton = await pauseSelected.elementHandle()
    expect(
      await list.evaluate(
        (nav, button) =>
          button.getBoundingClientRect().bottom <
          nav.getBoundingClientRect().top,
        pauseButton
      )
    ).toBe(true)
    await expect
      .poll(() =>
        list.locator('[data-slot="badge"]').evaluateAll((badges) => {
          const positions = badges.map((badge) => {
            const { width } = badge.getBoundingClientRect()
            const { x } = badge.nextElementSibling!.getBoundingClientRect()
            return `${width}:${x}`
          })
          return badges.length === 2 && new Set(positions).size === 1
        })
      )
      .toBe(true)
    const [full, sparse] = await list
      .getByRole('img', { name: /Recent checks/ })
      .evaluateAll((strips) =>
        strips.map((strip) =>
          Array.from(strip.children, (bar) => {
            const { x, width, height } = bar.getBoundingClientRect()
            return { x, width, height }
          })
        )
      )
    expect(full).toHaveLength(24)
    expect(sparse).toEqual(full)
    expect(full.every((bar) => bar.width > 0 && bar.height > 0)).toBe(true)
    const paintedWidths = full.map(
      ({ x, width }) => Math.round(x + width) - Math.round(x)
    )
    expect(new Set(paintedWidths).size).toBe(1)
  }
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.evaluate(() => {
    document.documentElement.style.fontSize = '100%'
  })
  await monitor.click()
  const detail = page.getByRole('region', { name, exact: true })
  await expect(detail.getByRole('img', { name: /Recent checks/ })).toBeVisible()
  const heading = (await detail.getByRole('heading', { name }).boundingBox())!
  const statsBounds = (await stats.boundingBox())!
  expect(statsBounds.y + statsBounds.height).toBeLessThan(heading.y)
  const edit = (await detail
    .getByRole('button', { name: 'Edit' })
    .boundingBox())!
  expect(edit.x).toBeGreaterThan(heading.x + heading.width)
  expect(edit.y + edit.height / 2).toBeCloseTo(heading.y + heading.height / 2)
  for (const [width, height, fontSize] of viewports) {
    await page.setViewportSize({ width, height })
    await page.evaluate((size) => {
      document.documentElement.style.fontSize = `${size}%`
    }, fontSize)
    await documentFits(page)
  }

  await detail.getByRole('button', { name: 'Edit' }).click()
  const editor = page.getByRole('dialog', { name: 'Edit monitor' })
  for (const [width, height, fontSize] of [...viewports, [320, 360, 200]]) {
    await page.setViewportSize({ width, height })
    await page.evaluate((size) => {
      document.documentElement.style.fontSize = `${size}%`
    }, fontSize)
    await rightDrawerFits(editor, width, height)
    await documentFits(page)
    const footer = editor.locator('[data-slot=sheet-footer]')
    const nameInput = editor.getByRole('textbox', { name: 'Name', exact: true })
    const muteLabel = editor.getByText('Mute alerts and events', {
      exact: true,
    })
    await nameInput.scrollIntoViewIfNeeded()
    const footerBounds = (await footer.boundingBox())!
    expect(footerBounds.y + footerBounds.height).toBeCloseTo(height)
    await muteLabel.scrollIntoViewIfNeeded()
    await expect(muteLabel).toBeInViewport()
    expect(await footer.boundingBox()).toEqual(footerBounds)
    for (const label of ['Cancel', 'Save monitor']) {
      await expect(editor.getByRole('button', { name: label })).toBeInViewport({
        ratio: 1,
      })
    }
  }
  await editor.getByRole('button', { name: 'Cancel' }).click()
  await page.getByRole('button', { name: 'Back to monitors' }).click()
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.evaluate(() => {
    document.documentElement.style.fontSize = '100%'
  })
  await page.getByRole('button', { name: 'Add monitor' }).click()
  const dialog = page.getByRole('dialog', { name: 'Add monitor' })
  await dialog.getByRole('combobox', { name: 'Monitor type' }).click()
  await page.getByRole('option', { name: 'Docker container' }).click()

  for (const [width, height, fontSize] of [
    [1440, 900, 100],
    [768, 1024, 100],
    [390, 740, 100],
    [320, 740, 200],
  ]) {
    await page.setViewportSize({ width, height })
    await page.evaluate((size) => {
      document.documentElement.style.fontSize = `${size}%`
    }, fontSize)
    await documentFits(page)
    await rightDrawerFits(dialog, width, height)
    const select = dialog.getByRole('combobox', { name: 'Docker container' })
    await select.scrollIntoViewIfNeeded()
    await expect(select).toBeInViewport()
    await select.click()
    const option = page.getByRole('option', { name, exact: true })
    await expect(option).toBeInViewport()
    expect(
      await option.evaluate(
        (element) => element.scrollWidth <= element.clientWidth + 1
      )
    ).toBe(true)
    await option.click()
    await expect(
      dialog.getByRole('button', { name: 'Save monitor' })
    ).toBeInViewport()
  }
})

test('streamed storage rows and breadcrumbs fit narrow enlarged layouts', async ({
  page,
}, testInfo) => {
  const agent = '979ed3da-13f4-448a-b11f-592327debc38'
  const mount = '/mnt/' + 'long-storage-volume-'.repeat(9)
  const folder = 'long-folder-name-'.repeat(12)
  let completeStorage: (() => void) | undefined
  await page.routeWebSocket('**/api/v1/live', (socket) => {
    socket.onMessage((raw) => {
      const { id, op } = JSON.parse(String(raw))
      if (op === 'read_storage') {
        const chunk = (rows: object[]) =>
          socket.send(
            JSON.stringify({
              type: 'storage.chunk',
              id,
              data: { rows, partial: false },
            })
          )
        chunk([
          { name: folder, bytes: null, directory: true },
          { name: 'small.txt', bytes: 512, directory: false },
        ])
        completeStorage = () => {
          chunk([{ name: folder, bytes: 4096, directory: true }])
          socket.send(
            JSON.stringify({
              type: 'reply',
              id,
              ok: true,
              data: { partial: false },
            })
          )
        }
        return
      }
      socket.send(
        JSON.stringify({
          type: 'reply',
          id,
          ok: true,
          data: {
            servers: [
              {
                id: agent,
                name: 'Edge host',
                enabled: true,
                online: true,
                last_seen_at: new Date().toISOString(),
                containers: 0,
              },
            ],
            detail: {
              metrics: {
                filesystems: [
                  {
                    path: mount,
                    capacity: 1e12,
                    used: 380e9,
                    available: 600e9,
                  },
                ],
              },
            },
            time_zone: 'UTC',
          },
        })
      )
    })
  })
  await page.setViewportSize({ width: 320, height: 740 })
  await signIn(page)
  await page.goto(`/servers/${agent}?tab=storage`)
  await page.addStyleTag({ content: 'html { font-size: 200% !important; }' })
  await page
    .getByRole('row')
    .filter({ hasText: mount })
    .getByRole('cell')
    .nth(1)
    .click()
  const browser = page.getByRole('region', { name: 'Storage details' })
  await expect(browser.getByText(folder, { exact: true })).toBeVisible()
  const spinner = browser.getByRole('status', {
    name: 'Loading storage entries',
  })
  await expect(spinner).toBeVisible()
  await documentFits(page)
  expect(
    (await spinner.boundingBox())!.x + (await spinner.boundingBox())!.width
  ).toBeLessThanOrEqual(321)
  await browser.screenshot({
    path: testInfo.outputPath('storage-browser-mobile.png'),
  })
  completeStorage?.()
  await expect(browser.getByText('4.1 KB', { exact: true })).toBeVisible()
  await documentFits(page)
  expect(
    await browser.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)
  ).toBe(true)
})
