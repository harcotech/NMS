import { TriangleAlert } from 'lucide-react'

import type { DeviceHealth } from '@/lib/api'
import { type Level, level, type Reading, readings } from '@/lib/health'

const TEXT: Record<Level, string> = {
  ok: '',
  near: 'text-amber-700 dark:text-amber-300',
  high: 'font-medium text-red-700 dark:text-red-300',
}
const BAR: Record<Level, string> = { ok: 'bg-chart-1', near: 'bg-[#d99a00]', high: 'bg-[#d03b3b]' }
const NOTE: Record<Level, string> = { ok: '', near: 'mendekati batas', high: 'di atas batas' }

/** Satu baris ringkas. Kosong bila perangkat tidak melaporkan apa pun. */
export function HealthFigures({ health }: { health: DeviceHealth }) {
  const items = readings(health)
  if (items.length === 0) return null
  return (
    <ul className="flex flex-wrap gap-x-4 gap-y-1 text-sm tabular-nums">
      {items.map(({ label, value, limit, format }) => {
        const state = level(value, limit)
        return (
          <li key={label} className="inline-flex items-center gap-1">
            <span className="text-xs text-muted-foreground">{label}</span>
            <span className={TEXT[state]}>{format(value)}</span>
            {state !== 'ok' && (
              <>
                <TriangleAlert className={`size-3.5 ${TEXT[state]}`} aria-hidden />
                <span className="sr-only">{NOTE[state]}</span>
              </>
            )}
          </li>
        )
      })}
    </ul>
  )
}

/** Panjang batang dari 0 sampai 100, baik untuk persen maupun derajat. `compact` tanpa baris batasnya. */
export function HealthMeter({ reading, compact = false }: { reading: Reading; compact?: boolean }) {
  const { label, value, limit, format } = reading
  const state = level(value, limit)
  return (
    <div className="min-w-0">
      <div className="flex flex-wrap items-center justify-between gap-x-1 text-sm">
        <span className={`text-muted-foreground ${compact ? 'text-xs' : ''}`}>{label}</span>
        <span className={`inline-flex items-center gap-1 tabular-nums ${TEXT[state]}`}>
          {compact && state !== 'ok' && (
            <>
              <TriangleAlert className="size-3.5" aria-hidden />
              <span className="sr-only">{NOTE[state]}</span>
            </>
          )}
          {format(value)}
        </span>
      </div>
      <div className={`mt-1 overflow-hidden rounded-full bg-muted ${compact ? 'h-1.5' : 'h-2'}`} aria-hidden>
        <div
          className={`h-full rounded-full ${BAR[state]}`}
          style={{ width: `${Math.min(Math.max(value ?? 0, 0), 100)}%` }}
        />
      </div>
      {!compact && (
        <p className={`mt-1 text-xs ${state === 'ok' ? 'text-muted-foreground' : TEXT[state]}`}>
          {limit == null ? 'Tidak diperiksa' : `${NOTE[state] || 'Batas'} ${format(limit)}`.replace(/^./, (c) => c.toUpperCase())}
        </p>
      )}
    </div>
  )
}
