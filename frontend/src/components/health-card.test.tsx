import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, beforeEach, expect, it } from 'vitest'

import { HealthCards } from '@/components/health-card'
import { HealthPanel } from '@/components/health-panel'
import { api, type Device, type DeviceHealth } from '@/lib/api'
import { useAuth } from '@/lib/auth'
import { RANGES, type TimeControl } from '@/lib/time-range'

const health: DeviceHealth = {
  reports_load: true,
  reports_temperature: true,
  cpu_percent: 12,
  memory_percent: 40,
  temperature_c: 78,
  cpu_limit: 90,
  memory_limit: 90,
  temperature_limit: 80,
}
const device = { id: 'd1', name: 'Router Pusat', poll_interval_sec: 60, health } as Device
const time = { range: RANGES[1], resets: 0 } as TimeControl

let calls: { method?: string; url?: string; data?: unknown }[]
let board: unknown[]

beforeEach(() => {
  calls = []
  board = [device]
  useAuth.setState({ user: { id: 'u', username: 'o', email: 'o@example.com', role: 'operator' } } as never)
  api.defaults.adapter = async ({ method, url, data, ...config }) => {
    calls.push({ method, url, data })
    await Promise.resolve()
    const series = { from: '2026-12-30T00:00:00Z', to: '2026-12-30T01:00:00Z', bucket: '1m', points: [] }
    const reply = url === '/dashboard/devices' ? board : series
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config: { ...config, headers: new AxiosHeaders() }, data: reply }
  }
})
afterEach(cleanup)

const open = (page: React.ReactNode) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>{page}</MemoryRouter>
    </QueryClientProvider>,
  )

it('kedua grafik berbagi satu permintaan', async () => {
  open(<HealthCards device={device} time={time} />)
  expect(await screen.findAllByText('Belum ada data di rentang ini')).toHaveLength(2)
  expect(calls.map(({ url }) => url)).toEqual(['/devices/d1/metrics'])
  expect(screen.getByText('Mendekati batas 80 °C')).toBeTruthy()
})

it('perangkat yang tidak melaporkannya tidak punya kartu ini', () => {
  const silent = { ...device, health: { ...health, reports_load: false, reports_temperature: false } }
  open(<HealthCards device={silent} time={time} />)
  expect(screen.queryByRole('heading')).toBeNull()
  expect(calls).toEqual([])
})

it('batas yang dikosongkan dikirim sebagai null', async () => {
  const user = userEvent.setup()
  const silent = { ...device, health: { ...health, reports_temperature: false } }
  open(<HealthCards device={silent} time={time} />)
  await user.click(screen.getByRole('button', { name: 'Atur batas' }))
  // Perangkat tanpa sensor suhu tidak ditawari batas suhu.
  expect(screen.queryByLabelText(/Suhu/)).toBeNull()
  const cpu = screen.getByLabelText(/CPU/)
  await user.clear(cpu)
  await user.type(cpu, '75')
  await user.clear(screen.getByLabelText(/RAM/))
  await user.click(screen.getByRole('button', { name: 'Simpan' }))
  const patch = calls.find(({ method }) => method === 'patch')
  expect(patch?.url).toBe('/devices/d1/health')
  expect(JSON.parse(String(patch?.data))).toEqual({ cpu_limit: 75, memory_limit: null })
})

it('panel dashboard hilang bila tidak ada perangkat yang melaporkannya', async () => {
  const { container } = open(<HealthPanel />)
  expect(await screen.findByRole('link', { name: 'Router Pusat' })).toBeTruthy()
  cleanup()
  board = [{ ...device, health: { ...health, reports_load: false, reports_temperature: false } }]
  open(<HealthPanel />)
  await expect.poll(() => screen.queryByRole('heading')).toBeNull()
  expect(container.textContent).toBe('')
})
