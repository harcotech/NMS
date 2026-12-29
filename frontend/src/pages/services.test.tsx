import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { api, type Service } from '@/lib/api'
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
  last_error: 'HTTP 502',
  cert_expires_at: null,
  uptime_24h: 99.996,
  uptime_7d: 99,
  uptime_30d: null,
  recent: [
    { at: '2026-12-26T00:00:00Z', ok: true, latency_ms: 20 },
    { at: '2026-12-26T00:01:00Z', ok: false, latency_ms: null },
  ],
}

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
    const data = { items: [service], total: 1 }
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

it('kartu menampilkan status, sebab, dan riwayat', async () => {
  signIn('viewer')
  open()
  const name = await screen.findByRole('link', { name: 'Website utama' })
  expect(name.getAttribute('href')).toBe('/services/s1')
  for (const text of ['https://contoh.id', 'Down', 'HTTP 502', '99,99%']) {
    expect(screen.getByText(text)).toBeTruthy()
  }
  expect(screen.getByRole('img', { name: '2 pemeriksaan terakhir, 1 gagal' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Tambah layanan' })).toBeNull()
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
