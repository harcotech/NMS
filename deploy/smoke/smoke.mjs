// Uji menyeluruh lewat Nginx. Dijalankan oleh run.sh.
import assert from 'node:assert/strict'
import http from 'node:http'

const { BASE, HTTP_PORT, ADMIN_PASSWORD, SWITCH_IP } = process.env
const api = `${BASE}/api/v1`
let token = ''

async function call(method, path, body) {
  const response = await fetch(api + path, {
    method,
    headers: {
      ...(token && { authorization: `Bearer ${token}` }),
      ...(body && { 'content-type': 'application/json' }),
    },
    body: body && JSON.stringify(body),
  })
  const text = await response.text()
  return { status: response.status, headers: response.headers, body: text && JSON.parse(text) }
}

async function until(what, seconds, probe) {
  const end = Date.now() + seconds * 1000
  while (Date.now() < end) {
    const value = await probe()
    if (value) return value
    await new Promise((done) => setTimeout(done, 500))
  }
  throw new Error(`batas waktu: ${what}`)
}

async function step(name, run) {
  const start = Date.now()
  await run()
  console.log(`LOLOS ${name} (${Date.now() - start} ms)`)
}

await step('http dialihkan ke https', async () => {
  const response = await new Promise((done, fail) =>
    http.get(`http://localhost:${HTTP_PORT}/devices`, done).on('error', fail),
  )
  assert.equal(response.statusCode, 301)
  assert.equal(response.headers.location, 'https://localhost/devices')
})

await step('halaman, header keamanan, dan gzip', async () => {
  const page = await fetch(`${BASE}/devices`)
  const html = await page.text()
  assert.equal(page.status, 200)
  assert.match(html, /<title>NMS<\/title>/)
  const asset = await fetch(BASE + html.match(/src="(\/assets\/[^"]+\.js)"/)[1])
  assert.equal(asset.headers.get('content-encoding'), 'gzip')
  for (const response of [page, asset, await fetch(`${api}/health`)]) {
    assert.match(response.headers.get('content-security-policy'), /frame-ancestors 'none'/)
    assert.equal(response.headers.get('x-content-type-options'), 'nosniff')
    assert.ok(response.headers.get('strict-transport-security'))
  }
  assert.equal((await fetch(`${BASE}/assets/tidak-ada.js`)).status, 404)
})

await step('health dan penolakan tanpa login', async () => {
  assert.deepEqual(await (await fetch(`${api}/health`)).json(), { status: 'ok', database: 'up', worker: 'up' })
  assert.equal((await call('GET', '/devices')).status, 401)
  const origin = { headers: { origin: 'https://jahat.example' } }
  const foreign = await fetch(`${api}/health`, origin)
  assert.equal(foreign.headers.get('access-control-allow-origin'), null)
})

await step('login', async () => {
  const reply = await call('POST', '/auth/login', { username: 'smoke', password: ADMIN_PASSWORD })
  assert.equal(reply.status, 200)
  assert.match(reply.headers.get('set-cookie'), /HttpOnly; .*Secure/)
  token = reply.body.access_token
})

const events = []
/** Log dari syslog yang dikirim run.sh, dicari begitu ada pemberitahuan. */
let logFound = false
async function findLog() {
  const { items } = (await call('GET', '/logs?q=uji%20syslog&severity=6')).body
  if (logFound || items[0]?.device_name !== 'Simulator') return
  logFound = true
  console.log('LOG diterima')
}
/** Grafik dan pita waktu dashboard, diambil saat worker mengabari jumlah trafik baru. */
let dashboardFound = false
async function findDashboard() {
  const traffic = (await call('GET', '/dashboard/traffic')).body
  const history = (await call('GET', '/dashboard/link-history')).body
  const changes = history.links[0]?.changes.map((change) => change.status) ?? []
  if (dashboardFound || traffic.points.length === 0) return
  if (!changes.includes('down') || changes.at(-1) !== 'up') return
  dashboardFound = true
  console.log('DASHBOARD diterima')
}
/** Seperti browser: menyambung lagi bila diputus, misalnya karena database mati. */
async function connect() {
  const { ticket } = (await call('POST', '/auth/ws-ticket')).body
  const socket = new WebSocket(`${api.replace('http', 'ws')}/ws`, ['nms', `ticket.${ticket}`])
  socket.onmessage = (message) => {
    const event = JSON.parse(message.data)
    events.push(event)
    if (event.type === 'logs' && !logFound) void findLog()
    if (event.type === 'traffic' && !dashboardFound) void findDashboard()
    // Ditunggu oleh run.sh.
    if (event.type === 'link_status') console.log(`JALUR ${event.status} ${Date.now()}`)
    if (event.type === 'link_event' && event.interface_id) {
      console.log(`LINK ${event.state} ${event.source}`)
    }
  }
  await new Promise((done, fail) => {
    socket.onopen = done
    socket.onerror = () => fail(new Error('WebSocket gagal dibuka'))
  })
  socket.onclose = async () => {
    console.log('SOKET putus')
    await until('WebSocket tersambung lagi', 60, () => connect().then(() => true, () => false))
  }
  socket.send(JSON.stringify({ type: 'subscribe', topics: ['dashboard', 'links', 'alerts', 'logs'] }))
  console.log('SOKET tersambung')
}
await step('WebSocket lewat Nginx', async () => {
  await connect()
  await until('jawaban langganan', 5, () => events.some((e) => e.type === 'subscribed'))
})

await step('polling simulator lewat SNMPv3 dan event langsung', async () => {
  const network = { cidr: SWITCH_IP.replace(/\d+$/, '0/24'), name: 'Jaringan uji' }
  assert.equal((await call('POST', '/ip-networks', network)).status, 201)
  const reply = await call('POST', '/devices', {
    name: 'Simulator',
    hostname_or_ip: 'snmpd',
    poll_interval_sec: 10,
    snmp: {
      version: 'v3',
      username: 'sha256-aes128',
      auth: { protocol: 'sha256', password: 'spike-auth-pass' },
      privacy: { protocol: 'aes128', password: 'spike-priv-pass' },
    },
  })
  assert.equal(reply.status, 201, JSON.stringify(reply.body))
  const { id } = reply.body
  assert.ok((await call('POST', `/devices/${id}/test-snmp`)).body.success)
  const device = await until('perangkat up', 30, async () => {
    const { body } = await call('GET', `/devices/${id}`)
    return body.status === 'up' && body
  })
  assert.equal(device.sys_name, 'SW-NETSNMP')
  await until('event WebSocket', 10, () =>
    events.some((e) => e.type === 'device_status' && e.device_id === id && e.status === 'up'),
  )
  const traffic = await until('laju trafik', 40, async () => {
    const { items } = (await call('GET', `/devices/${id}/interfaces`)).body
    return items.find((i) => i.latest.rx_bps > 0)
  })
  const { points } = (await call('GET', `/interfaces/${traffic.id}/metrics?bucket=1m`)).body
  assert.ok(points.some((p) => p.rx_bps > 0))
  const { system } = (await call('GET', '/dashboard/summary')).body
  // Statusnya bergantung pada komputer yang menjalankan uji ini; yang diperiksa adalah angkanya terbaca dari dalam container.
  const disk = system.find((c) => c.component === 'disk')
  assert.ok(disk?.free_bytes > 0 && disk.free_bytes < disk.total_bytes, JSON.stringify(system))
  const parts = system.filter((c) => c !== disk)
  assert.ok(parts.length === 3 && parts.every((c) => c.status === 'ok'), JSON.stringify(system))
})

await step('CPU dan RAM terbaca, dan batasnya memicu alert', async () => {
  const simulator = async () => (await call('GET', '/devices')).body.items.find((d) => d.name === 'Simulator')
  const { id, health } = await simulator()
  assert.ok(health.memory_percent > 0, JSON.stringify(health))
  const { points } = (await call('GET', `/devices/${id}/metrics?bucket=1m`)).body
  assert.ok(points.some((p) => p.memory_percent > 0))
  const limit = async (memory_limit) =>
    assert.equal((await call('PATCH', `/devices/${id}/health`, { memory_limit })).status, 200)
  const active = async () =>
    (await call('GET', '/alerts?status=active')).body.items.some((a) => a.rule_type === 'high_memory')
  await limit(1)
  await until('alert RAM', 30, active)
  await limit(null)
  await until('alert RAM selesai', 30, async () => !(await active()))
  // net-snmp baru melaporkan CPU sekitar satu menit setelah menyala.
  await until('CPU terbaca', 90, async () => (await simulator()).health.cpu_percent !== null)
})

await step('alamat perangkat dan tetangganya dibaca dari net-snmp', async () => {
  const [{ id }] = (await call('GET', '/ip-networks')).body
  const addresses = await until('alamat terbaca', 40, async () => {
    const { body } = await call('GET', `/ip-networks/${id}/addresses`)
    return body.length > 1 && body
  })
  // Perangkatnya didaftarkan dengan nama host, jadi alamatnya hanya bisa diketahui dari perangkatnya sendiri.
  const own = addresses.find((a) => a.address === SWITCH_IP)
  assert.deepEqual([own?.state, own?.name], ['monitored', 'Simulator'], JSON.stringify(addresses))
  const seen = addresses.find((a) => a.state === 'unrecorded')
  assert.match(seen?.mac ?? '', /^([0-9A-F]{2}:){5}[0-9A-F]{2}$/, JSON.stringify(addresses))
})

await step('perangkat biasa tidak dianggap OLT', async () => {
  const { status, body } = await call('GET', '/pons')
  assert.equal(status, 200)
  assert.deepEqual(body, [])
})

await step('jalur antar dua switch terpantau', async () => {
  const added = async (path, body) => {
    const reply = await call('POST', path, body)
    assert.equal(reply.status, 201, JSON.stringify(reply.body))
    return reply.body.id
  }
  const second = await added('/devices', {
    name: 'Simulator 2',
    hostname_or_ip: 'snmpd2',
    poll_interval_sec: 10,
    snmp: { version: 'v2c', community: 'public' },
  })
  const { items } = (await call('GET', '/devices')).body
  const ports = []
  for (const [id, pop] of [
    [items.find((d) => d.name === 'Simulator').id, 'POP Pamah'],
    [second, 'POP Mahadir'],
  ]) {
    const pop_id = await added('/pops', { name: pop })
    assert.equal((await call('PATCH', `/devices/${id}`, { pop_id })).status, 200)
    const port = await until('port ditemukan', 30, async () =>
      (await call('GET', `/devices/${id}/interfaces`)).body.items.find((i) => i.if_index === 1),
    )
    ports.push(port.id)
  }
  const [a_interface_id, b_interface_id] = ports
  const link = await added('/links', { name: 'POP Pamah -> POP Mahadir', a_interface_id, b_interface_id })
  await until('jalur up', 30, async () => (await call('GET', `/links/${link}`)).body.status === 'up')
})

await step('relay sirine terhubung dari container worker', async () => {
  const siren = { seconds: 20, triggers: ['link_down'] }
  const channel = { name: 'Sirine', provider: 'shelly', target: 'waha:3000', siren }
  const reply = await call('POST', '/notifications/channels', channel)
  assert.equal(reply.status, 201, JSON.stringify(reply.body))
  await until('sirine siap', 90, async () => {
    const { sirens, sirens_down, sirens_unchecked } = (await call('GET', '/dashboard/summary')).body.notifications
    return sirens === 1 && sirens_down + sirens_unchecked === 0
  })
})

await step('website, port, dan ping diperiksa dari container worker', async () => {
  const common = { interval_sec: 20, timeout_sec: 5 }
  for (const service of [
    { name: 'Website WAHA', kind: 'http', target: 'http://waha:3000/', keyword: 'WORKING' },
    { name: 'Port WAHA', kind: 'tcp', target: 'waha', port: 3000 },
    // run.sh mematikan switch ini.
    { name: 'Ping Simulator 2', kind: 'ping', target: 'snmpd2' },
  ]) {
    const reply = await call('POST', '/services', { ...common, ...service })
    assert.equal(reply.status, 201, JSON.stringify(reply.body))
  }
  await until('semua layanan up', 30, async () => {
    const { items } = (await call('GET', '/services')).body
    return items.length === 3 && items.every((s) => s.status === 'up' && s.last_latency_ms > 0)
  })
})

await step('banjir permintaan ditahan Nginx, lalu pulih', async () => {
  const replies = await Promise.all(Array.from({ length: 400 }, () => fetch(`${api}/health`)))
  const count = (status) => replies.filter((r) => r.status === status).length
  assert.ok(count(200) >= 150 && count(429) > 0 && count(200) + count(429) === 400)
  await new Promise((done) => setTimeout(done, 6000))
  assert.equal((await call('GET', '/health')).status, 200)
})

await step('percobaan login dibatasi walau alamat dipalsukan', async () => {
  const statuses = []
  for (let i = 0; i < 11; i++) {
    const reply = await fetch(`${api}/auth/login`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'x-real-ip': `198.51.100.${i}` },
      body: JSON.stringify({ username: 'smoke', password: 'salah' }),
    })
    statuses.push(reply.status)
  }
  assert.equal(statuses[0], 401)
  assert.equal(statuses.at(-1), 429)
})

// Biarkan WebSocket terbuka: run.sh menguji penghentian saat masih ada koneksi.
console.log('SIAP')
await new Promise(() => setInterval(() => {}, 1000))
