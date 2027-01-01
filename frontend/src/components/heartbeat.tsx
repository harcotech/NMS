import type { Beat } from '@/lib/api'
import { latency, stamp } from '@/lib/format'

/** Satu batang per pemeriksaan, terbaru di kanan. Yang gagal lebih tinggi, jadi tidak hanya dibedakan warna. */
export function Heartbeat({ beats, slots }: { beats: Beat[]; slots: number }) {
  const shown = beats.slice(-slots)
  const failed = shown.filter((beat) => !beat.ok).length
  const label = shown.length === 0 ? 'Belum ada pemeriksaan' : `${shown.length} pemeriksaan terakhir, ${failed} gagal`
  return (
    <div role="img" aria-label={label} className="flex h-6 items-center gap-px sm:gap-0.5">
      {Array.from({ length: slots - shown.length }, (_, index) => (
        <span key={`kosong-${index}`} className="h-1 min-w-0 flex-1 rounded-full bg-muted-foreground/30" />
      ))}
      {shown.map((beat) => (
        <span
          key={beat.at}
          title={`${stamp(beat.at)}: ${beat.ok ? latency(beat.latency_ms) : 'gagal'}`}
          className={`min-w-0 flex-1 rounded-full ${beat.ok ? 'h-3.5 bg-[#0ca30c]/75' : 'h-6 bg-[#d03b3b]'}`}
        />
      ))}
    </div>
  )
}
