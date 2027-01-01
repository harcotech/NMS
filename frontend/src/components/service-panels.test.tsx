import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { ServiceLatency, ServiceStatus } from '@/components/service-panels'
import { api, type BoardService, type ServiceBoard } from '@/lib/api'
import { useTimeRange } from '@/lib/time-range'

// Kanvas tidak ada di jsdom; opsi grafiknya diuji terpisah.
vi.mock('@/components/echart', () => ({ default: () => null }))

const service = (name: string, more: Partial<BoardService> = {}): BoardService => ({
  id: name,
  name,
  status: 'up',
  status_since: null,
  last_latency_ms: 10,
  last_error: null,
  interval_sec: 60,
  timed: true,
  points: [10, 30].map((latency_ms, n) => ({ at: `2026-12-30T23:5${n}:00Z`, latency_ms, checks: 1, failures: 0 })),
  ...more,
})

let asked: unknown[]
beforeEach(() => {
  asked = []
  localStorage.clear()
})
afterEach(cleanup)

function Panels() {
  const time = useTimeRange('uji', '24 jam')
  return (
    <>
      <button type="button" onClick={() => time.setRange({ label: '7 hari', hours: 168, bucket: '1h' })}>
        Tujuh hari
      </button>
      <ServiceStatus range={time.range} />
      <ServiceLatency time={time} />
    </>
  )
}

const show = (services: BoardService[], total = services.length) => {
  const data: ServiceBoard = { from: '2026-12-30T00:00:00Z', to: '2026-12-31T00:00:00Z', bucket: '5m', total, services }
  api.defaults.adapter = async (config) => {
    await Promise.resolve()
    asked.push((config.params as { bucket: string }).bucket)
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data }
  }
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <Panels />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}
const chosen = () => screen.getAllByRole('button', { pressed: true }).map((button) => button.textContent)

it('klik nama menampilkan satu layanan saja, dan Netwatch tanpa waktu respons tidak ikut di grafik', async () => {
  show([service('Situs'), service('DNS', { timed: false }), service('Basis data')])
  const only = await screen.findByTitle('Tampilkan Situs saja')
  expect(screen.queryByTitle('Tampilkan DNS saja')).toBeNull()
  expect(screen.getByRole('link', { name: 'DNS' })).toBeTruthy()
  expect(only.closest('tr')?.textContent).toBe('Situs10 ms20 ms30 ms30 ms')
  fireEvent.click(only)
  expect(chosen()).toEqual(['Situs'])
  fireEvent.click(screen.getByRole('button', { name: 'Tampilkan semua' }))
  expect(screen.queryAllByRole('button', { pressed: true })).toEqual([])
})

it('warna garis tetap milik layanan yang sama walau urutannya berubah karena ada yang down', async () => {
  const color = (name: string) =>
    screen.getByTitle(`Tampilkan ${name} saja`).querySelector('span')?.getAttribute('style')
  show([service('A'), service('B')])
  await screen.findByTitle('Tampilkan B saja')
  const before = [color('A'), color('B')]
  cleanup()
  show([service('B', { status: 'down', last_error: 'HTTP 502' }), service('A')])
  await screen.findByTitle('Tampilkan B saja')
  expect([color('A'), color('B')]).toEqual(before)
  expect(new Set(before).size).toBe(2)
})

it('mengikuti rentang waktu dashboard dan mengingat pilihannya', async () => {
  show([service('Situs')])
  await screen.findByTitle('Tampilkan Situs saja')
  fireEvent.click(screen.getByRole('button', { name: 'Tujuh hari' }))
  await vi.waitFor(() => expect(asked).toEqual(['5m', '1h']))
  expect(localStorage.getItem('uji')).toBe('7 hari')
})

it('menunjukkan jalan ke halaman Layanan bila belum ada yang dipantau', async () => {
  show([])
  expect(await screen.findByText('Belum ada layanan yang dipantau')).toBeTruthy()
  expect(screen.getByRole('link', { name: 'Layanan' }).getAttribute('href')).toBe('/services')
})
