import { expect, it } from 'vitest'

import type { BoardDevice, DeviceHealth } from '@/lib/api'
import { celsius, heaviest, level, percent, readings } from '@/lib/health'

export const health = (change: Partial<DeviceHealth> = {}): DeviceHealth => ({
  reports_load: true,
  reports_temperature: true,
  cpu_percent: 10,
  memory_percent: 20,
  temperature_c: 40,
  cpu_limit: 90,
  memory_limit: 90,
  temperature_limit: 80,
  ...change,
})

it('tingkat mengikuti batas, dan daerah mendekati batas sama dengan alert yang belum selesai', () => {
  expect(level(80.9, 90)).toBe('ok')
  expect(level(81, 90)).toBe('near')
  expect(level(90, 90)).toBe('high')
  expect(level(null, 90)).toBe('ok')
  expect(level(100, null)).toBe('ok')
})

it('nilai yang tidak ada ditulis tanda hubung, bukan nol', () => {
  expect([percent(null), celsius(undefined), percent(0), celsius(51.4)]).toEqual(['-', '-', '0%', '51 °C'])
})

it('hanya bagian yang dilaporkan perangkat yang tampil', () => {
  const labels = (change: Partial<DeviceHealth>) => readings(health(change)).map(({ label }) => label)
  expect(labels({})).toEqual(['CPU', 'RAM', 'Suhu'])
  expect(labels({ reports_temperature: false })).toEqual(['CPU', 'RAM'])
  expect(labels({ reports_load: false, reports_temperature: false })).toEqual([])
})

it('yang paling dekat ke batasnya lebih dulu', () => {
  const device = (name: string, change: Partial<DeviceHealth>) => ({ name, health: health(change) }) as BoardDevice
  const names = heaviest([
    device('tenang', {}),
    device('tanpa-data', { reports_load: false, reports_temperature: false }),
    device('panas', { temperature_c: 78 }),
    device('sibuk', { cpu_percent: 85 }),
    device('longgar', { cpu_percent: 85, cpu_limit: null, memory_percent: 1, temperature_c: 1 }),
  ]).map(({ name }) => name)
  expect(names).toEqual(['panas', 'sibuk', 'longgar', 'tenang'])
})
