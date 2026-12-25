import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosHeaders } from 'axios'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { api, type VpnPeer, type VpnServer } from '@/lib/api'
import { VpnPage } from '@/pages/vpn'

const server: VpnServer = {
  public_key: 'PUBLIK=',
  endpoint_host: 'vpn.example.com',
  listen_port: 51820,
  tunnel_cidr: '10.99.10.0/24',
  server_ip: '10.99.10.1',
  gateway_status: 'ok',
  gateway_seen_at: '2026-12-25T00:00:00Z',
  problems: [],
}
const peer: VpnPeer = {
  id: 'p1',
  name: 'POP Pamah',
  public_key: 'SITE=',
  has_private_key: true,
  tunnel_ip: '10.99.10.2',
  allowed_subnets: ['192.168.10.0/24'],
  enabled: true,
  connected: true,
  last_handshake_at: '2026-12-25T00:00:00Z',
  rx_bytes: 1536,
  tx_bytes: 0,
  config_exported_at: null,
  config_exported_by: null,
  created_at: '2026-12-25T00:00:00Z',
  updated_at: '2026-12-25T00:00:00Z',
}

let calls: { method: string | undefined; url: string | undefined; params: unknown; data: unknown }[]
let current: VpnServer

// Tidak ada di jsdom; dipakai saklar di formulir.
vi.stubGlobal(
  'ResizeObserver',
  class {
    observe() {}
    unobserve() {}
    disconnect() {}
  },
)

beforeEach(() => {
  calls = []
  current = server
  api.defaults.adapter = async (config) => {
    const data: unknown = typeof config.data === 'string' ? JSON.parse(config.data) : undefined
    calls.push({ method: config.method, url: config.url, params: config.params, data })
    await Promise.resolve()
    const format = (config.params as { format?: string } | undefined)?.format
    const body = config.url?.endsWith('/config')
      ? { format, sensitive: true, has_private_key: true, content: `isi ${format}` }
      : config.url === '/vpn/server'
        ? current
        : { items: [peer], total: 1 }
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data: body }
  }
})
afterEach(cleanup)

const open = () =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <VpnPage />
    </QueryClientProvider>,
  )

it('menampilkan site dan config kedua format', async () => {
  open()
  for (const text of ['POP Pamah', 'Terhubung', '10.99.10.2', '192.168.10.0/24', '1,5 kB / 0 B']) {
    expect(await screen.findByText(text)).toBeTruthy()
  }
  expect(calls.some((c) => c.url?.endsWith('/config'))).toBe(false)
  await userEvent.click(screen.getByRole('button', { name: 'Config' }))
  expect(await screen.findByText('isi mikrotik')).toBeTruthy()
  await userEvent.click(screen.getByRole('tab', { name: 'Linux / .conf' }))
  expect(await screen.findByText('isi wg')).toBeTruthy()
})

it('mengirim beberapa jaringan sebagai daftar', async () => {
  open()
  await userEvent.click(await screen.findByRole('button', { name: 'Tambah site' }))
  await userEvent.type(screen.getByLabelText('Nama site'), 'Mahadir')
  await userEvent.type(screen.getByLabelText('Jaringan switch'), '10.1.0.0/16, 10.2.0.0/16')
  await userEvent.click(screen.getByRole('button', { name: 'Simpan' }))
  expect(calls.find((c) => c.method === 'post')?.data).toEqual({
    name: 'Mahadir',
    allowed_subnets: ['10.1.0.0/16', '10.2.0.0/16'],
    enabled: true,
  })
})

it('menahan config sampai alamat publik diisi', async () => {
  current = { ...server, endpoint_host: null, gateway_status: null }
  open()
  expect(await screen.findByText(/Isi alamat publik server dulu/)).toBeTruthy()
  expect(screen.getByText(/deploy.sh vpn/)).toBeTruthy()
  expect((await screen.findByRole<HTMLButtonElement>('button', { name: 'Config' })).disabled).toBe(true)
})
