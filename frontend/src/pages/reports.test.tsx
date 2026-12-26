import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, expect, it, vi } from 'vitest'

import { api } from '@/lib/api'
import { setTimeZone } from '@/lib/format'
import { ReportsPage } from '@/pages/reports'

const files = vi.hoisted(() => [] as { name: string; csv: string }[])
vi.mock('@/lib/csv', async (original) => ({
  ...(await original<typeof import('@/lib/csv')>()),
  download: (name: string, csv: string) => files.push({ name, csv }),
}))

afterEach(() => {
  cleanup()
  setTimeZone('Asia/Jakarta')
})

it('menunggu zona waktu server, lalu memakainya untuk periode dan CSV', async () => {
  const calls: string[] = []
  api.defaults.adapter = async (config) => {
    await Promise.resolve()
    calls.push(config.url ?? '')
    const { from } = (config.params ?? {}) as { from?: string }
    // Tengah malam di Jayapura (UTC+9) adalah 15.00 UTC.
    if (from) expect(from).toMatch(/T15:00:00\.000Z$/)
    const item = {
      device_id: 'd1',
      device_name: 'sw-pamah',
      hostname_or_ip: '192.168.10.2',
      availability_percent: 99.5,
      samples: 10,
      first_sample_at: '2026-11-30T15:05:00Z',
      outages: 1,
      rtt_ms: 2,
    }
    const data = from
      ? { from: '2026-11-30T15:00:00Z', to: '2026-12-31T14:00:00Z', items: [item] }
      : { timezone: 'Asia/Jayapura' }
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data }
  }
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <MemoryRouter>
        <ReportsPage />
      </MemoryRouter>
    </QueryClientProvider>,
  )
  expect(await screen.findByText('1 Des 2026 00:05')).toBeTruthy()
  expect(calls).toEqual(['/dashboard/summary', '/reports/availability'])

  await userEvent.click(screen.getByRole('button', { name: 'Unduh CSV' }))
  expect(files[0]?.name).toBe('ketersediaan-20261201-20261231.csv')
  expect(files[0]?.csv).toContain('Data sejak (WIT)')
  expect(files[0]?.csv).toContain('2026-12-01 00:05')
})
