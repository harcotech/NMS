import { cleanup, render, screen, within } from '@testing-library/react'
import { MemoryRouter } from 'react-router'
import { afterEach, expect, it } from 'vitest'

import { LogList } from '@/components/log-list'
import type { DeviceLog } from '@/lib/api'

afterEach(cleanup)

let id = 0
const log = (at: string, message: string, rest: Partial<DeviceLog> = {}): DeviceLog => ({
  id: (id += 1),
  device_id: 'd',
  device_name: 'CRS',
  pop_name: null,
  source_ip: '192.0.2.1',
  severity: 6,
  app_name: null,
  message,
  event: null,
  source_timestamp: null,
  received_at: at,
  ...rest,
})

it('mengelompokkan per tanggal di zona server dan memberi label tingkat', () => {
  render(
    <MemoryRouter>
      <LogList
        logs={[
          log('2026-12-31T16:59:59Z', 'system,error,critical login failure', { severity: 2 }),
          log('2026-12-31T17:00:01Z', 'interface,info sfp1 link down', { event: 'link_down' }),
          log('2026-12-31T17:00:02Z', 'pesan biasa', { severity: null, device_id: null, device_name: null }),
        ]}
      />
    </MemoryRouter>,
  )
  const [old, today] = screen.getAllByRole('region')
  expect([old, today].map((day) => day?.getAttribute('aria-label'))).toEqual(['31 Des 2026', '1 Jan 2027'])
  expect(within(old!).getByText('Kritis')).toBeTruthy()
  expect(within(old!).getByText('23:59:59 WIB')).toBeTruthy()
  // Tingkatnya sudah jadi label, jadi tidak diulang sebagai topik.
  expect(within(old!).getByText('system')).toBeTruthy()
  expect(within(old!).queryByText('critical')).toBeNull()
  expect(within(today!).getByText('Port down')).toBeTruthy()
  expect(within(today!).getByText('Port sfp1 putus')).toBeTruthy()
  expect(screen.queryByText(/Teks asli/)).toBeNull()
  expect(within(today!).getByText('Tanpa tingkat')).toBeTruthy()
  expect(within(today!).getByText('192.0.2.1 (belum terdaftar)')).toBeTruthy()
})

it('menampilkan teks asli hanya untuk pesan yang diubah menjadi kalimat', () => {
  render(
    <MemoryRouter>
      <LogList
        original
        logs={[
          log('2026-12-31T16:59:59Z', 'interface,info sfp1 link down', { event: 'link_down' }),
          log('2026-12-31T17:00:01Z', 'pesan biasa'),
        ]}
      />
    </MemoryRouter>,
  )
  expect(screen.getAllByText(/Teks asli/).map((p) => p.textContent)).toEqual(['Teks asli: interface,info sfp1 link down'])
  expect(screen.getByText('pesan biasa')).toBeTruthy()
})
