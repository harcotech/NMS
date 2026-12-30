import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import { AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, expect, it } from 'vitest'

import { api, type Summary } from '@/lib/api'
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

it('status layanan tampil walau belum ada perangkat', async () => {
  api.defaults.adapter = async (config) => {
    await Promise.resolve()
    const data = config.url === '/dashboard/summary' ? summary : { items: [], total: 0 }
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data }
  }
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <DashboardPage />
      </MemoryRouter>
    </QueryClientProvider>,
  )
  expect(await screen.findByRole('heading', { name: 'Status layanan' })).toBeTruthy()
  expect(screen.getByText('Belum ada perangkat yang dipantau')).toBeTruthy()
})
