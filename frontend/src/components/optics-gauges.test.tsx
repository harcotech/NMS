import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { cleanup, render, screen, within } from '@testing-library/react'
import { AxiosHeaders } from 'axios'
import { MemoryRouter } from 'react-router'
import { afterEach, expect, it } from 'vitest'

import { OpticsGauges } from '@/components/optics-gauges'
import { api, type OpticalStatus } from '@/lib/api'
import { onArc, zones } from '@/lib/gauge'

afterEach(cleanup)

const port = (
  name: string,
  status: OpticalStatus,
  rx: number | null,
  warn: number | null = -20,
  { oper = 1, minutes = 1, active = true, alias = null as string | null } = {},
) => ({
  interface_id: name,
  if_index: 1,
  if_name: name,
  if_alias: alias,
  oper_status: oper,
  is_active: active,
  device_id: 'd',
  device_name: 'sw',
  poll_interval_sec: 60,
  pop_name: null,
  snapshot: {
    status,
    updated_at: new Date(Date.now() - minutes * 60_000).toISOString(),
    rx_power_dbm: rx,
    rx_warn_low_dbm: warn,
    rx_crit_low_dbm: warn == null ? null : warn - 4,
  },
})

it('daerah meter mengikuti batas port, dan tidak dinilai bila batasnya belum diisi', () => {
  const tones = (warn: number | null, crit: number | null) =>
    zones({ rx_warn_low_dbm: warn, rx_crit_low_dbm: crit }).map(({ tone, from, to }) => [tone, from, to])
  expect(tones(-20, -24)).toEqual([
    ['bad', -40, -24],
    ['warn', -24, -20],
    ['good', -20, 0],
  ])
  expect(tones(null, -24)).toEqual([
    ['bad', -40, -24],
    ['good', -24, 0],
  ])
  expect(tones(-20, null)).toEqual([
    ['warn', -40, -20],
    ['good', -20, 0],
  ])
  expect(tones(null, null)).toEqual([['none', -40, 0]])
})

it('jarum tidak keluar dari skala', () => {
  expect(onArc(-60, 10)[0]).toBeCloseTo(90)
  expect(onArc(-20, 10)[1]).toBeCloseTo(90)
  expect(onArc(5, 10)[0]).toBeCloseTo(110)
})

function show(...items: ReturnType<typeof port>[]) {
  api.defaults.adapter = async (config) => {
    await Promise.resolve()
    const data = { items, total: items.length }
    return { status: 200, statusText: '', headers: new AxiosHeaders(), config, data }
  }
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <OpticsGauges />
      </MemoryRouter>
    </QueryClientProvider>,
  )
}

it('port yang tidak aktif disembunyikan, tetapi jumlahnya disebut', async () => {
  const off = (name: string) => port(name, 'critical', -40, -20, { oper: 2, active: false })
  show(port('dipakai', 'ok', -5), off('kosong 1'), off('kosong 2'))
  expect(await screen.findAllByRole('listitem')).toHaveLength(1)
  expect(screen.getByText(/2 port tidak aktif disembunyikan/)).toBeTruthy()
  cleanup()
  show(off('kosong 1'))
  expect(await screen.findByText('Semua 1 port SFP sedang tidak aktif')).toBeTruthy()
  expect(screen.queryByRole('listitem')).toBeNull()
})

it('menampilkan keterangan port dari perangkatnya', async () => {
  show(port('sfp1', 'ok', -19, -20, { alias: 'Arah POP A' }), port('sfp2', 'ok', -5))
  const cards = await screen.findAllByRole('listitem')
  expect(within(cards[0]!).getByText('Arah POP A')).toBeTruthy()
  expect(within(cards[1]!).getByRole('link').textContent).toBe('sw sfp2')
})

it('mendahulukan port aktif yang bermasalah, lalu yang paling dekat ke batasnya', async () => {
  show(
    port('jauh', 'ok', -5),
    port('dekat', 'ok', -19),
    port('putus', 'critical', -40, -20, { oper: 2 }),
    port('lemah', 'critical', -30, -20, { minutes: 120 }),
    port('kosong', 'unknown', null, null),
  )
  const cards = await screen.findAllByRole('listitem')
  expect(cards.map((card) => within(card).getByRole('link').textContent)).toEqual([
    'sw lemah',
    'sw dekat',
    'sw jauh',
    'sw kosong',
    // Port jalur yang putus selalu kritis, jadi tidak boleh menutupi port yang masih tersambung.
    'sw putus',
  ])
  expect(cards[0]?.textContent).toContain('Kritis')
  // Perangkat yang tidak menjawab: nilainya lama, dan itu harus terlihat.
  expect(cards[0]?.textContent).toContain('Dibaca sekitar 2 jam yang lalu')
  expect(cards[1]?.textContent).not.toContain('Dibaca')
  expect(cards[3]?.textContent).toContain('RX tidak dilaporkan')
})
