import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { api, type NetwatchRouter, type Service } from '@/lib/api'
import { useAuth } from '@/lib/auth'
import { ServicesPage } from '@/pages/services'

const service: Service = {
  id: 's1',
  name: 'Website utama',
  kind: 'http',
  target: 'https://contoh.id',
  port: null,
  keyword: null,
  expected_status: null,
  ignore_tls: false,
  interval_sec: 60,
  timeout_sec: 10,
  retries: 1,
  enabled: true,
  status: 'down',
  status_since: '2026-12-26T00:00:00Z',
  last_checked_at: '2026-12-26T00:01:00Z',
  last_latency_ms: null,
  last_loss_percent: null,
  last_error: 'HTTP 502',
  cert_expires_at: null,
  device_id: null,
  device_name: null,
  probe_kind: null,
  probe_host: null,
  uptime_24h: 99.996,
  uptime_7d: 99,
  uptime_30d: null,
  recent: [
    { at: '2026-12-26T00:00:00Z', ok: true, latency_ms: 20 },
    { at: '2026-12-26T00:01:00Z', ok: false, latency_ms: null },
  ],
}

const upstream: Service = {
  ...service,
  id: 's2',
  // Nama kembar; akhirannya tidak diulang di dalam kelompok routernya.
  name: 'Google DNS (MikroTik Pusat)',
  kind: 'netwatch',
  target: 'Google DNS',
  status: 'up',
  last_error: null,
  last_latency_ms: 18.03,
  last_loss_percent: 10,
  device_id: 'd1',
  device_name: 'MikroTik Pusat',
  probe_kind: 'icmp',
  probe_host: '8.8.8.8',
}

const routers: NetwatchRouter[] = [
  {
    id: 'd1',
    name: 'MikroTik Pusat',
    probes: [
      { key: 'Ganda', kind: 'icmp', host: '1.1.1.1', status: 'up', ambiguous: true, service_id: null },
      { key: 'Google DNS', kind: 'icmp', host: '8.8.8.8', status: 'up', ambiguous: false, service_id: 's2' },
      { key: 'Meta', kind: 'icmp', host: '57.144.144.1', status: 'up', ambiguous: false, service_id: null },
      { key: 'WhatsApp', kind: 'tcp', host: '57.144.145.32', status: 'down', ambiguous: false, service_id: null },
    ],
  },
  { id: 'd2', name: 'MikroTik Cabang', probes: [] },
]

let sent: { method: string | undefined; url: string | undefined; body: unknown }[]

function signIn(role: 'admin' | 'viewer') {
  useAuth.setState({ status: 'in', user: { id: 'u', username: 'uji', email: 'uji@example.com', role } } as never)
}

beforeEach(() => {
  sent = []
  // Dipakai sakelar Radix, tetapi tidak ada di jsdom.
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    unobserve() {}
    disconnect() {}
  })
  api.defaults.adapter = async (config) => {
    if (config.method !== 'get') {
      sent.push({ method: config.method, url: config.url, body: JSON.parse(String(config.data)) })
    }
    await Promise.resolve()
    const data = config.url === '/netwatch' ? routers : { items: [service, upstream], total: 2 }
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data }
  }
})
afterEach(cleanup)

const open = () =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <ServicesPage />
      </MemoryRouter>
    </QueryClientProvider>,
  )

it('tiap baris menampilkan status, sebab, dan riwayat', async () => {
  signIn('viewer')
  open()
  const name = await screen.findByRole('link', { name: 'Website utama' })
  expect(name.getAttribute('href')).toBe('/services/s1')
  for (const text of ['https://contoh.id', 'Down', 'HTTP 502', '99,99%']) {
    expect(screen.getAllByText(text).length).toBeGreaterThan(0)
  }
  expect(screen.getAllByRole('img', { name: '2 pemeriksaan terakhir, 1 gagal' })).toHaveLength(2)
  for (const text of ['Ping 8.8.8.8', '10%', '18 ms']) {
    expect(screen.getByText(text)).toBeTruthy()
  }
  expect(screen.queryByRole('button', { name: 'Tambah layanan' })).toBeNull()
  expect(screen.queryByRole('button', { name: 'Dari MikroTik' })).toBeNull()
})

it('dikelompokkan per tempat pemeriksaan, dan kelompok yang ditutup tetap tertutup', async () => {
  signIn('viewer')
  const user = userEvent.setup()
  const page = open()
  const groups = async () => (await screen.findAllByRole('button', { name: /^Dicek dari/ })).map((b) => b.textContent)
  // Yang sedang terganggu di atas.
  expect(await groups()).toEqual(['Dicek dari server NMS1 down0 dari 1 up', 'Dicek dari MikroTik Pusat1 dari 1 up'])
  await user.click(screen.getByRole('button', { name: /MikroTik Pusat/ }))
  expect(screen.queryByRole('link', { name: 'Google DNS' })).toBeNull()
  page.unmount()
  open()
  expect(await groups()).toHaveLength(2)
  expect(screen.queryByRole('link', { name: 'Google DNS' })).toBeNull()
  await user.click(screen.getByRole('button', { name: /MikroTik Pusat/ }))
  expect(screen.getByRole('link', { name: 'Google DNS' }).getAttribute('href')).toBe('/services/s2')
})

it('admin menambah website tanpa mengirim isian jenis lain', async () => {
  signIn('admin')
  const user = userEvent.setup()
  open()
  await user.click(await screen.findByRole('button', { name: 'Tambah layanan' }))
  expect(screen.queryByLabelText('Port')).toBeNull()
  await user.type(screen.getByLabelText('Nama'), 'Toko')
  await user.type(screen.getByLabelText('Alamat (URL)'), 'https://toko.contoh.id')
  await user.click(screen.getByRole('button', { name: 'Simpan' }))
  expect(sent).toEqual([
    {
      method: 'post',
      url: '/services',
      body: {
        kind: 'http',
        name: 'Toko',
        target: 'https://toko.contoh.id',
        port: null,
        keyword: null,
        expected_status: null,
        ignore_tls: false,
        interval_sec: 60,
        timeout_sec: 10,
        retries: 1,
        enabled: true,
      },
    },
  ])
})

it('admin memilih Netwatch yang belum dipantau', async () => {
  signIn('admin')
  const user = userEvent.setup()
  open()
  await user.click(await screen.findByRole('button', { name: 'Dari MikroTik' }))
  const box = async (name: RegExp) => (await screen.findByRole('checkbox', { name })) as HTMLInputElement
  expect((await box(/Ganda.*Beri nama berbeda/)).disabled).toBe(true)
  // Yang sudah dipantau cukup disebut, tidak bisa dipilih lagi.
  expect(screen.getByText('Sudah dipantau: Google DNS')).toBeTruthy()
  expect(screen.queryByRole('checkbox', { name: /Google DNS/ })).toBeNull()
  const button = () => screen.getByRole('button', { name: /^Pantau/ }) as HTMLButtonElement
  expect(button().disabled).toBe(true)
  await user.click(await box(/Meta/))
  await user.click(await box(/WhatsApp/))
  expect(button().textContent).toBe('Pantau 2 tujuan')
  await user.click(button())
  expect(sent).toEqual([
    { method: 'post', url: '/services/netwatch', body: { device_id: 'd1', keys: ['Meta', 'WhatsApp'] } },
  ])
})
