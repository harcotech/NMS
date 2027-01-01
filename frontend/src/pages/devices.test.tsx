import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, beforeEach, expect, it } from 'vitest'

import { api, type Device } from '@/lib/api'
import { DevicesPage } from '@/pages/devices'

const device: Device = {
  id: 'd1',
  name: 'SW-PAMAH',
  hostname_or_ip: '192.0.2.1',
  vendor: 'MikroTik',
  model: 'CRS326',
  snmp_port: 1161,
  poll_interval_sec: 60,
  enabled: true,
  status: 'up',
  pop_id: 'p1',
  pop_name: 'POP Pamah',
  maintenance_until: '2026-12-25T03:00:00Z',
  sys_descr: null,
  sys_object_id: null,
  sys_uptime_cs: 8_640_000,
  sys_name: null,
  sys_location: null,
  sys_contact: null,
  last_polled_at: null,
  last_seen_at: null,
  created_at: '2026-12-25T00:00:00Z',
  updated_at: '2026-12-25T00:00:00Z',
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
  snmp: { version: 'v2c' } as Device['snmp'],
}

let calls: { url: string | undefined; params: unknown }[]
let shown: Device

beforeEach(() => {
  localStorage.clear()
  calls = []
  shown = device
  api.defaults.adapter = async (config) => {
    calls.push({ url: config.url, params: config.params })
    await Promise.resolve()
    const items = config.url === '/devices' ? [shown] : [{ id: 'p1', name: 'POP Pamah' }]
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data: { items, total: 1 } }
  }
})
afterEach(cleanup)

const open = () =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <DevicesPage />
      </MemoryRouter>
    </QueryClientProvider>,
  )

it('menampilkan kartu dari satu permintaan perangkat', async () => {
  open()
  const link = await screen.findByRole('link', { name: 'SW-PAMAH' })
  expect(link.getAttribute('href')).toBe('/devices/d1')
  for (const text of ['192.0.2.1:1161 · MikroTik CRS326', 'POP Pamah', 'Menyala 1 hari 0 menit', '12%', '40%', '78 °C']) {
    expect(screen.getByText(text)).toBeTruthy()
  }
  // Suhu 78 dari batas 80 ditandai, CPU dan RAM tidak.
  expect(screen.getAllByText('mendekati batas')).toHaveLength(1)
  expect(screen.getByText('Maintenance sampai 25 Des 10:00:00 WIB')).toBeTruthy()
  expect(calls.map((c) => c.url).toSorted()).toEqual(['/devices', '/pops'])
})

it('perangkat down menampilkan kapan terakhir terlihat', async () => {
  const last_seen_at = new Date(Date.now() - 300_000).toISOString()
  shown = { ...device, status: 'down', last_seen_at }
  open()
  expect(await screen.findByText('Terlihat 5 menit yang lalu')).toBeTruthy()
  expect(screen.queryByText(/^Menyala/)).toBeNull()
})

it('mengingat pilihan tabel', async () => {
  const first = open()
  await screen.findByRole('link', { name: 'SW-PAMAH' })
  await userEvent.click(screen.getByRole('button', { name: 'Tabel' }))
  expect(screen.getByRole('table')).toBeTruthy()
  first.unmount()
  open()
  expect(await screen.findByRole('table')).toBeTruthy()
})
