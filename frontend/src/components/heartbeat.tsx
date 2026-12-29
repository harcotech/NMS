import type { Beat } from '@/lib/api'
import { latency, stamp } from '@/lib/format'

/** Satu batang per pemeriksaan, terbaru di kanan. Yang gagal lebih tinggi, jadi tidak hanya dibedakan warna. */
export function Heartbeat({ beats, slots }: { beats: Beat[]; slots: number }) {
  const shown = beats.slice(-slots)
  const failed = shown.filter((beat) => !beat.ok).length
  const label = shown.length === 0 ? 'Belum ada pemeriksaan' : `${shown.length} pemeriksaan terakhir, ${failed} gagal`
  return (
    <div role="img" aria-label={label} className="flex h-7 items-center gap-0.5">
      {Array.from({ length: slots - shown.length }, (_, index) => (
        <span key={`kosong-${index}`} className="h-4 min-w-0 flex-1 rounded-xs bg-muted" />
      ))}
      {shown.map((beat) => (
        <span
          key={beat.at}
          title={`${stamp(beat.at)}: ${beat.ok ? latency(beat.latency_ms) : 'gagal'}`}
          className={`min-w-0 flex-1 rounded-xs ${beat.ok ? 'h-4 bg-[#0ca30c]' : 'h-7 bg-[#d03b3b]'}`}
        />
      ))}
    </div>
  )
}
