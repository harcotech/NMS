import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import { AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, expect, it } from 'vitest'

import { api, type ServiceBoard, type Summary } from '@/lib/api'
import { DashboardPage } from '@/pages/dashboard'

const none = { total: 0, up: 0, down: 0, unknown: 0, disabled: 0 }
const summary: Summary = {
  timezone: 'Asia/Jakarta',
  pops: { total: 0, items: [] },
  links: { ...none, degraded: 0 },
  optical_warnings: { critical: 0, warning: 0 },
  system: [],
  devices: none,
  services: { ...none, total: 3, up: 2, down: 1 },
  active_alerts: { critical: 1, warning: 0, info: 0 },
  notifications: { failed: 0, dead: 0, gateways: 1, gateways_down: 0, gateways_unchecked: 0, sirens: 0, sirens_down: 0, sirens_unchecked: 0 },
  traffic: { rx_bps: 0, tx_bps: 0 },
  top_interfaces: [],
}

afterEach(cleanup)

const board: ServiceBoard = {
  from: '2026-12-30T00:00:00Z',
  to: '2026-12-31T00:00:00Z',
  bucket: '5m',
  total: 3,
  services: [
    {
      id: '1',
      name: 'Situs pelanggan',
      status: 'down',
      status_since: '2026-12-30T23:00:00Z',
      last_latency_ms: null,
      last_error: 'HTTP 502',
      interval_sec: 60,
      timed: false,
      points: [{ at: '2026-12-30T23:55:00Z', latency_ms: null, checks: 4, failures: 3 }],
    },
  ],
}

function open(extra: Record<string, unknown>) {
  api.defaults.adapter = async (config) => {
    await Promise.resolve()
    const replies: Record<string, unknown> = { '/dashboard/services': board, ...extra }
    const data = replies[config.url ?? ''] ?? { items: [], total: 0 }
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data }
  }
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <DashboardPage />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

it('panel tanpa data cukup disebut di satu baris', async () => {
  open({
    '/dashboard/summary': { ...summary, devices: { ...none, total: 1, up: 1 } },
    '/dashboard/devices': [],
    '/dashboard/link-history': { from: board.from, to: board.to, links: [] },
    '/dashboard/traffic': { from: board.from, to: board.to, bucket: '5m', points: [] },
  })
  // Dicari lewat teks: pencarian lewat role di halaman sebesar ini bisa melewati batas 1 detik di komputer yang sibuk.
  const link = (name: string) => screen.findByText(name, { selector: 'a' }, { timeout: 4000 })
  expect((await link('Redaman SFP')).getAttribute('href')).toBe('/optics')
  expect((await link('Jalur')).getAttribute('href')).toBe('/links')
  const titles = screen.getAllByRole('heading', { level: 2 }).map((heading) => heading.textContent)
  expect(titles).toEqual([
    'Status layanan',
    'Alert aktif terbaru',
    'Kejadian langsung',
    'Keadaan NMS',
    'Waktu respons layanan',
    'Trafik total',
    'Interface paling sibuk',
  ])
})

it('status layanan tampil walau belum ada perangkat', async () => {
  open({ '/dashboard/summary': summary })
  expect((await screen.findByRole('link', { name: 'Situs pelanggan' })).getAttribute('href')).toBe('/services/1')
  expect(screen.getByRole('img', { name: 'Situs pelanggan: 3 dari 4 pemeriksaan gagal' })).toBeTruthy()
  expect(screen.getByText('25%')).toBeTruthy()
  expect(screen.getByText('HTTP 502')).toBeTruthy()
  expect(screen.getByText('Layanan up').closest('div')?.textContent).toContain('2 / 3')
  expect(screen.getByText('Belum ada jalur')).toBeTruthy()
  expect(screen.getByText('Belum ada perangkat yang dipantau')).toBeTruthy()
})
