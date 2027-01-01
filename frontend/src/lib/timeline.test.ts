import { describe, expect, it } from 'vitest'

import { cells, mostTroubled, spans, trouble } from '@/lib/timeline'

const HOUR = 3_600_000
const at = (hour: number) => new Date(hour * HOUR).toISOString()
const FROM = 100 * HOUR
const TO = 124 * HOUR
const short = (list: ReturnType<typeof spans>) =>
  list.map(({ status, from, to }) => [status, from / HOUR, to / HOUR])

describe('spans', () => {
  it('meneruskan keadaan sebelum rentang dan menutup sampai sekarang', () => {
    const list = spans(
      [
        { at: at(90), status: 'up' },
        { at: at(110), status: 'down' },
        { at: at(112), status: 'up' },
      ],
      FROM,
      TO,
    )
    expect(short(list)).toEqual([
      ['up', 100, 110],
      ['down', 110, 112],
      ['up', 112, 124],
    ])
    expect(list[0]?.since).toBe(90 * HOUR)
    expect(trouble(list)).toBe('Down 1 kali, 2 jam')
  })

  it('tidak menebak keadaan sebelum catatan pertama', () => {
    expect(short(spans([{ at: at(120), status: 'up' }], FROM, TO))).toEqual([
      ['unknown', 100, 120],
      ['up', 120, 124],
    ])
    expect(short(spans([], FROM, TO))).toEqual([['unknown', 100, 124]])
  })

  it('menggabungkan status sama yang berurutan', () => {
    const list = spans(
      [
        { at: at(90), status: 'up' },
        { at: at(105), status: 'up' },
      ],
      FROM,
      TO,
    )
    expect(short(list)).toEqual([['up', 100, 124]])
    expect(trouble(list)).toBe('Tidak ada gangguan')
  })
})

it('gangguan beberapa detik tetap mewarnai satu balok penuh', () => {
  const list = spans(
    [
      { at: at(90), status: 'up' },
      { at: at(110), status: 'down' },
      { at: at(110.001), status: 'up' },
    ],
    FROM,
    TO,
  )
  const row = cells(list, FROM, TO, 24)
  expect(row.map(({ status }) => status)).toEqual([...Array(10).fill('up'), 'down', ...Array(13).fill('up')])
  // Keterangannya tetap waktu gangguan yang sebenarnya, bukan lebar baloknya.
  expect(row[10]).toMatchObject({ since: 110 * HOUR, to: 110.001 * HOUR })
})

it('balok memilih yang terparah, lalu yang paling lama', () => {
  const list = spans(
    [
      { at: at(105), status: 'up' },
      { at: at(113), status: 'degraded' },
      { at: at(115), status: 'down' },
      { at: at(116), status: 'up' },
    ],
    FROM,
    TO,
  )
  const status = (count: number) => cells(list, FROM, TO, count).map((cell) => cell.status)
  expect(status(3)).toEqual(['unknown', 'down', 'up'])
  expect(status(6)).toEqual(['unknown', 'up', 'up', 'down', 'up', 'up'])
  expect(status(1)).toEqual(['down'])
  expect(cells([], FROM, TO, 2).map((cell) => cell.status)).toEqual(['unknown', 'unknown'])
})

it('jalur yang paling lama down tampil lebih dulu', () => {
  const row = (id: string, status: 'up' | 'down' | 'degraded', since: number) => ({
    id,
    list: spans([{ at: at(90), status: 'up' }, { at: at(since), status }], FROM, TO),
  })
  const rows = [row('aman', 'up', 100), row('sebentar', 'down', 123), row('lama', 'down', 110), row('satu sisi', 'degraded', 101)]
  expect(mostTroubled(rows).map(({ id }) => id)).toEqual(['lama', 'sebentar', 'satu sisi', 'aman'])
})
