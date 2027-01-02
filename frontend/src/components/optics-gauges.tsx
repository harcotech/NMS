import { Zap } from 'lucide-react'
import { Link } from 'react-router'

import { QueryView, Quiet } from '@/components/states'
import { OpticalBadge } from '@/components/status'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import type { OpticsPort } from '@/lib/api'
import { ago, dbm, number } from '@/lib/format'
import { closestToLimit, GAUGE_MAX, GAUGE_MIN, isStale, onArc, type Zone, zones } from '@/lib/gauge'
import { inactiveNote, useOptics } from '@/lib/optics'

const SHOWN = 6

/** Hanya port yang aktif. Tidak tampil bila belum ada SFP yang terbaca. */
export function OpticsGauges() {
  const query = useOptics()
  if (query.data?.length === 0) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Redaman SFP (RX)</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        <QueryView query={query}>
          {(all) => {
            const items = all.filter((port) => port.is_active)
            const note = inactiveNote(all)
            if (items.length === 0) return <Quiet icon={Zap}>{note}</Quiet>
            const shown = closestToLimit(items).slice(0, SHOWN)
            // Bila ada yang berketerangan, yang lain diberi baris kosong supaya meternya tetap sejajar.
            const tagged = shown.some((port) => port.if_alias)
            return (
              <>
                <ul className="grid grid-cols-[repeat(auto-fit,minmax(9rem,1fr))] gap-3">
                  {shown.map((port) => (
                    <Gauge key={port.interface_id} port={port} tagged={tagged} />
                  ))}
                </ul>
                <p className="mt-3 flex flex-wrap justify-between gap-2 text-xs text-muted-foreground">
                  <span>
                    Yang bermasalah atau paling dekat ke batasnya lebih dulu.
                    {note && ` ${note}.`}
                  </span>
                  {items.length > SHOWN && (
                    <Link to="/optics" className="hover:underline">
                      Lihat semua {number(items.length)} port
                    </Link>
                  )}
                </p>
              </>
            )
          }}
        </QueryView>
      </CardContent>
    </Card>
  )
}

const STROKE: Record<Zone['tone'], string> = {
  bad: 'stroke-[#d03b3b]',
  warn: 'stroke-[#d99a00]',
  good: 'stroke-[#0ca30c]',
  none: 'stroke-slate-400',
}
/** Celah antar-daerah, dalam dBm di skala meter. */
const GAP = 0.25

function Gauge({ port, tagged }: { port: OpticsPort; tagged: boolean }) {
  const { snapshot, device_id, device_name, if_name, if_index, if_alias } = port
  const rx = snapshot.rx_power_dbm
  const port_name = if_name ?? `#${if_index}`
  const name = `${device_name} ${port_name}`
  const limits = [
    ['Peringatan', snapshot.rx_warn_low_dbm] as const,
    ['Kritis', snapshot.rx_crit_low_dbm] as const,
  ].filter(([, limit]) => limit != null)
  const [x, y] = onArc(rx ?? GAUGE_MIN, 62)
  return (
    <li className="flex min-w-0 flex-col items-center gap-1 rounded-lg border p-3 text-center">
      <Link
        to={`/devices/${device_id}`}
        className="w-full hover:underline"
        title={if_alias ? `${name} (${if_alias})` : name}
      >
        {/* Nama port di baris sendiri, supaya tidak terpotong oleh nama perangkat yang panjang. */}
        <span className="block truncate text-xs text-muted-foreground">{device_name}</span>{' '}
        <span className="block truncate font-medium">{port_name}</span>
        {tagged && <span className="block h-4 truncate text-xs text-muted-foreground">{if_alias}</span>}
      </Link>
      <svg viewBox="0 0 200 124" className="w-full max-w-36" role="img" aria-label={`RX ${name}: ${dbm(rx)}`}>
        {zones(snapshot).map(({ tone, from, to }) => {
          const [ax, ay] = onArc(from === GAUGE_MIN ? from : from + GAP, 82)
          const [bx, by] = onArc(to === GAUGE_MAX ? to : to - GAP, 82)
          return (
            <path
              key={tone}
              d={`M ${ax} ${ay} A 82 82 0 0 1 ${bx} ${by}`}
              className={`fill-none ${STROKE[tone]}`}
              strokeWidth={16}
            />
          )
        })}
        {rx != null && (
          <>
            <line x1={100} y1={100} x2={x} y2={y} className="stroke-foreground" strokeWidth={4} strokeLinecap="round" />
            <circle cx={100} cy={100} r={6} className="fill-foreground" />
          </>
        )}
        <text x={20} y={121} textAnchor="middle" className="fill-muted-foreground text-[20px]">
          {GAUGE_MIN}
        </text>
        <text x={182} y={121} textAnchor="middle" className="fill-muted-foreground text-[20px]">
          {GAUGE_MAX}
        </text>
      </svg>
      <p className="text-lg font-semibold tabular-nums">{dbm(rx)}</p>
      <OpticalBadge status={snapshot.status} rx={rx} />
      {limits.length > 0 && (
        <p className="text-xs text-muted-foreground tabular-nums">
          {limits.map(([label, limit]) => `${label} ${dbm(limit)}`).join(', ')}
        </p>
      )}
      {isStale(port) && <p className="text-xs text-muted-foreground">Dibaca {ago(snapshot.updated_at)}</p>}
    </li>
  )
}
