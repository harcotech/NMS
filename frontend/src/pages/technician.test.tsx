import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosHeaders } from 'axios'
import { afterEach, beforeEach, expect, it } from 'vitest'

import App from '@/App'
import { api } from '@/lib/api'
import { useAuth } from '@/lib/auth'

/** Sama dengan `technician_may` di server. */
const ALLOWED = [
  /^get \/dashboard\/(summary|devices)$/,
  /^get \/(links|alerts|optics|pons)$/,
  /^get \/devices\/[^/]+\/interfaces$/,
  /^post \/auth\/(ws-ticket|refresh)$/,
]
const side = { pop_id: null, pop_name: 'POP Pamah', device_id: 'd1', device_name: 'sw-pamah', interface_id: 'i1' }
const port = { if_index: 2, if_name: 'sfp2', if_alias: null, oper_status: 2 }
const sfp = (name: string, is_active: boolean) => ({
  interface_id: name,
  if_index: 1,
  if_name: name,
  if_alias: null,
  oper_status: is_active ? 1 : 2,
  is_active,
  device_id: 'd1',
  device_name: 'sw-pamah',
  poll_interval_sec: 60,
  pop_name: null,
  snapshot: { status: 'ok', rx_power_dbm: -9, tx_power_dbm: null, temperature_c: null, updated_at: '2026-12-26T00:00:00Z' },
})
const DATA: Record<string, unknown> = {
  '/optics': { items: [sfp('sfp-dipakai', true), sfp('sfp-kosong', false)], total: 2, hidden: 0 },
  '/auth/refresh': {
    access_token: 'x',
    expires_in: 900,
    user: { id: 'u', username: 'teknisi', email: 't@example.com', role: 'technician' },
  },
  '/dashboard/summary': {
    timezone: 'Asia/Jakarta',
    pops: { total: 0, items: [] },
    links: { total: 1, up: 0, down: 1, degraded: 0, unknown: 0, disabled: 0 },
    optical_warnings: { critical: 0, warning: 0 },
    system: [],
    devices: { total: 1, up: 1, down: 0, unknown: 0, disabled: 0 },
    services: { total: 0, up: 0, down: 0, unknown: 0, disabled: 0 },
    active_alerts: { critical: 0, warning: 0, info: 0 },
    notifications: { failed: 0, dead: 0, gateways: 1, gateways_down: 0, gateways_unchecked: 0, sirens: 0, sirens_down: 0, sirens_unchecked: 0 },
    traffic: { rx_bps: 0, tx_bps: 0 },
    top_interfaces: [],
  },
  '/dashboard/devices': [
    {
      id: 'd1',
      name: 'sw-pamah',
      pop_name: 'POP Pamah',
      status: 'up',
      last_seen_at: null,
      maintenance_until: null,
      health: {
        reports_load: true,
        reports_temperature: true,
        cpu_percent: 12,
        memory_percent: 40,
        temperature_c: 78,
        cpu_limit: 90,
        memory_limit: 90,
        temperature_limit: 80,
      },
    },
  ],
  '/pons': [
    {
      device_id: 'd2',
      device_name: 'olt-pusat',
      device_status: 'up',
      name: 'EPON0/1',
      interface_id: null,
      oper_status: null,
      total: 16,
      online: 15,
      offline: [{ number: 7, since: null }],
    },
  ],
  '/links': {
    items: [
      {
        id: 'l1',
        name: 'Pamah - Mahadir',
        a: { ...side, ...port },
        b: { ...side, ...port, interface_id: 'i2' },
        status: 'down',
        enabled: true,
        down_since: '2026-12-26T00:00:00Z',
        last_state_change_at: null,
        maintenance_until: null,
      },
    ],
    total: 1,
  },
  '/devices/d1/interfaces': {
    items: [
      {
        ...port,
        id: 'i1',
        if_name: 'ether7',
        admin_status: 1,
        last_state_change_at: null,
        optics: { rx_power_dbm: -21.5, tx_power_dbm: null, optical_status: 'warning' },
        latest: { rx_bps: null, tx_bps: null },
      },
    ],
    total: 1,
  },
}
let calls: string[]

beforeEach(() => {
  calls = []
  // Alamat yang disimpan dari akun lain tidak boleh membuka halaman lain.
  window.history.replaceState(null, '', '/users')
  api.defaults.adapter = async (config) => {
    await Promise.resolve()
    calls.push(`${config.method} ${config.url}`)
    if (config.url === '/auth/ws-ticket') throw new Error('tanpa WebSocket di test')
    const data = DATA[config.url ?? ''] ?? { items: [], total: 0 }
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data }
  }
})
afterEach(() => {
  cleanup()
  useAuth.setState({ status: 'loading', token: null, user: null })
})

it('teknisi hanya mendapat dashboard, tanpa menu atau tombol pengaturan', async () => {
  render(<App />)
  expect(await screen.findByRole('heading', { name: 'Dashboard teknisi' })).toBeTruthy()
  await userEvent.click(await screen.findByRole('button', { name: /sw-pamah/ }))
  expect(await screen.findByText('ether7')).toBeTruthy()
  expect(await screen.findByText('Pamah - Mahadir')).toBeTruthy()
  expect(await screen.findByText('1 ONU offline')).toBeTruthy()
  expect(await screen.findByText('sw-pamah sfp-dipakai')).toBeTruthy()
  expect(screen.queryByText('sw-pamah sfp-kosong')).toBeNull()
  expect(screen.getByText('1 port tidak aktif disembunyikan')).toBeTruthy()

  expect(screen.queryAllByRole('link')).toEqual([])
  expect(screen.queryByRole('navigation')).toBeNull()
  const buttons = screen.getAllByRole('button').map((b) => b.getAttribute('aria-label') ?? b.textContent)
  expect(buttons).toHaveLength(3)
  expect(buttons).toContain('Keluar')
  expect(calls.filter((call) => !ALLOWED.some((allowed) => allowed.test(call)))).toEqual([])
})
