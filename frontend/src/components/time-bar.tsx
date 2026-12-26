import { RotateCcw } from 'lucide-react'

import { Button } from '@/components/ui/button'
import { LIVE, useLive } from '@/lib/live'
import { RANGES, type TimeControl } from '@/lib/time-range'

/** Pemilih waktu untuk semua grafik di bawahnya. */
export function TimeBar({ time }: { time: TimeControl }) {
  const live = useLive((s) => s.status)
  return (
    <div className="flex flex-wrap items-center gap-2">
      <div role="group" aria-label="Rentang waktu grafik" className="flex flex-wrap gap-1 rounded-lg border bg-card p-1">
        {RANGES.map((range) => (
          <Button
            key={range.label}
            size="sm"
            variant={range === time.range ? 'secondary' : 'ghost'}
            aria-pressed={range === time.range}
            onClick={() => time.setRange(range)}
          >
            {range.label}
          </Button>
        ))}
      </div>
      <Button size="sm" variant="outline" onClick={time.resetZoom}>
        <RotateCcw aria-hidden /> Reset zoom
      </Button>
      <span className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground" title="Grafik diperbarui otomatis selama tersambung">
        <span className={`size-2 rounded-full ${live === 'open' ? 'bg-[#0ca30c]' : 'bg-slate-400'}`} aria-hidden />
        {live === 'open' ? 'LIVE' : LIVE[live]}
      </span>
    </div>
  )
}
