import { cleanup, render, screen } from '@testing-library/react'
import { afterEach, expect, it } from 'vitest'

import { SystemStatus } from '@/components/noc'
import type { Summary } from '@/lib/api'

afterEach(cleanup)

const row = (gateways: number, gateways_down: number, gateways_unchecked: number) => {
  const notifications = { failed: 0, dead: 0, gateways, gateways_down, gateways_unchecked }
  render(<SystemStatus data={{ system: [], notifications } as unknown as Summary} />)
  return screen.getByRole('listitem').textContent
}

it.each([
  [0, 0, 0, 'Gateway notifikasi: belum ada kanalgangguan tidak dikirim ke WhatsApp/Telegram'],
  [1, 0, 1, 'Gateway notifikasi: belum diperiksa'],
  [2, 1, 1, 'Gateway notifikasi: bermasalah1 tidak siap'],
  [1, 0, 0, 'Gateway notifikasi: berjalan'],
])('menyebut gateway berjalan hanya bila ada kanal yang siap (%i aktif, %i mati, %i belum diperiksa)', (all, down, unchecked, text) => {
  expect(row(all, down, unchecked)).toBe(text)
})

it.each([
  [1, 0, 'Sirine: siap'],
  [0, 1, 'Sirine: belum diperiksa'],
  [0, 0, 'Sirine: relay tidak menjawabsirine tidak akan berbunyi'],
])('menampilkan sirine terpisah dari gateway pesan (%i siap, %i belum diperiksa)', (ready, unchecked, text) => {
  const sirens = { sirens: 1, sirens_down: 1 - ready - unchecked, sirens_unchecked: unchecked }
  const notifications = { failed: 0, dead: 0, gateways: 0, gateways_down: 0, gateways_unchecked: 0, ...sirens }
  render(<SystemStatus data={{ system: [], notifications } as unknown as Summary} />)
  const [gateway, siren] = screen.getAllByRole('listitem').map((item) => item.textContent)
  expect(gateway).toContain('belum ada kanal')
  expect(siren).toBe(text)
})

const GIB = 1024 ** 3
const hourAgo = () => new Date(Date.now() - 3_600_000).toISOString()

it.each([
  [{ component: 'disk', status: 'ok', free_bytes: 23 * GIB, total_bytes: 40 * GIB }, 'Disk server: cukupsisa 23 GB dari 40 GB'],
  [{ component: 'disk', status: 'degraded', free_bytes: 9 * GIB, total_bytes: 40 * GIB }, 'Disk server: mulai penuhsisa 9 GB dari 40 GB'],
  [{ component: 'disk', status: 'down', free_bytes: 5.5 * GIB, total_bytes: 40 * GIB }, 'Disk server: hampir penuhsisa 5,5 GB dari 40 GB'],
  [{ component: 'backup', status: 'ok' }, 'Backup database: berhasilterakhir berhasil sekitar 1 jam yang lalu'],
  [{ component: 'backup', status: 'down', last_heartbeat_at: null }, 'Backup database: gagal atau tidak berjalanbelum pernah berhasil'],
  [
    { component: 'syslog_collector', status: 'degraded', logs_full: true },
    'Penerima syslog: dibatasiukuran log mencapai batas; hanya error dan status port yang disimpan',
  ],
  [{ component: 'syslog_collector', status: 'degraded', logs_full: false }, 'Penerima syslog: bermasalahtanda terakhir sekitar 1 jam yang lalu'],
])('menyebut keadaan server sendiri: %o', (part, text) => {
  const system = [{ last_heartbeat_at: hourAgo(), ...part }]
  const notifications = { failed: 0, dead: 0, gateways: 1, gateways_down: 0, gateways_unchecked: 0 }
  render(<SystemStatus data={{ system, notifications } as unknown as Summary} />)
  expect(screen.getAllByRole('listitem')[0]?.textContent).toBe(text)
})
