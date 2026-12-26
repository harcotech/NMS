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
