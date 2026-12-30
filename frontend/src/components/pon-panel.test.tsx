import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen, waitFor, within } from '@testing-library/react'
import { AxiosHeaders } from 'axios'
import { afterEach, beforeEach, expect, it } from 'vitest'

import { PonPanel } from '@/components/pon-panel'
import { api, type Pon } from '@/lib/api'

const pon: Pon = {
  device_id: 'd1',
  device_name: 'OLT Pusat',
  device_status: 'up',
  name: 'EPON0/1',
  interface_id: 'i5',
  oper_status: 1,
  total: 16,
  online: 14,
  offline: [
    { number: 3, since: '2026-12-30T01:00:00Z' },
    { number: 9, since: null },
  ],
}
let pons: Pon[]
let asked: unknown

beforeEach(() => {
  api.defaults.adapter = async (config) => {
    asked = config.params
    return { data: pons, status: 200, statusText: '', headers: new AxiosHeaders(), config }
  }
})
afterEach(cleanup)

function show(deviceId?: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  return render(
    <QueryClientProvider client={client}>
      <PonPanel deviceId={deviceId} />
    </QueryClientProvider>,
  )
}

it('lists the ONUs that are offline for each PON', async () => {
  pons = [pon, { ...pon, name: 'EPON0/2', online: 16, offline: [] }]
  show()
  const items = await screen.findAllByRole('listitem')
  const cards = items.filter((item) => within(item).queryByText(/ONU online/)).map((item) => item.textContent)
  expect(cards).toHaveLength(2)
  const [first, second] = cards
  expect(first).toContain('OLT Pusat')
  expect(first).toContain('14 dari 16 ONU online')
  expect(first).toContain('2 ONU offline')
  expect(first).toMatch(/ONU 3sejak .*WIB/)
  expect(first).toContain('ONU 9sejak awal dipantau')
  expect(second).not.toContain('offline')
})

it('does not present old numbers as current', async () => {
  pons = [{ ...pon, device_status: 'down' }]
  show('d1')
  expect(await screen.findByText('OLT tidak terbaca. Ini keadaan terakhirnya.')).toBeTruthy()
  expect(screen.queryByText('Up')).toBeNull()
  expect(screen.queryByText('OLT Pusat')).toBeNull()
  expect(asked).toEqual({ device_id: 'd1' })
})

it('stays hidden when no device reports ONUs', async () => {
  pons = []
  const { container } = show()
  await waitFor(() => expect(container.textContent).toBe(''))
})
