import type { BoardDevice, DeviceHealth } from '@/lib/api'
import { number } from '@/lib/format'

export type Level = 'ok' | 'near' | 'high'

/** Sama dengan worker: alert baru selesai di bawah 90% dari batasnya, jadi daerah itu ditandai mendekati batas. */
const NEAR = 0.9

export function level(value: number | null, limit: number | null): Level {
  if (value == null || limit == null || value < limit * NEAR) return 'ok'
  return value < limit ? 'near' : 'high'
}

export const percent = (value: number | null | undefined) => (value == null ? '-' : `${number(value)}%`)
export const celsius = (value: number | null | undefined) => (value == null ? '-' : `${number(value)} °C`)

export interface Reading {
  label: string
  value: number | null
  limit: number | null
  format: (value: number | null | undefined) => string
}

/** Hanya yang memang dilaporkan perangkat. */
export function readings(health: DeviceHealth): Reading[] {
  const load = health.reports_load
    ? [
        { label: 'CPU', value: health.cpu_percent, limit: health.cpu_limit, format: percent },
        { label: 'RAM', value: health.memory_percent, limit: health.memory_limit, format: percent },
      ]
    : []
  const heat = health.reports_temperature
    ? [{ label: 'Suhu', value: health.temperature_c, limit: health.temperature_limit, format: celsius }]
    : []
  return [...load, ...heat]
}

/** Yang paling dekat ke salah satu batasnya lebih dulu. Perangkat yang tidak melaporkan apa pun dilewati. */
export function heaviest(devices: BoardDevice[]): BoardDevice[] {
  const share = ({ health }: BoardDevice) =>
    Math.max(...readings(health).map(({ value, limit }) => (value ?? 0) / (limit ?? 100)))
  return devices
    .filter(({ health }) => health.reports_load || health.reports_temperature)
    .toSorted((a, b) => share(b) - share(a) || a.name.localeCompare(b.name))
}
