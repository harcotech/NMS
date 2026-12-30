import { useQuery } from '@tanstack/react-query'
import { Zap } from 'lucide-react'
import { Link } from 'react-router'

import { EmptyState, QueryView } from '@/components/states'
import { OpticalBadge } from '@/components/status'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { fetchAll, type OpticsPort } from '@/lib/api'
import { ago, dbm, number } from '@/lib/format'
import { closestToLimit, GAUGE_MAX, GAUGE_MIN, isStale, onArc, type Zone, zones } from '@/lib/gauge'

const SHOWN = 6

export function OpticsGauges() {
  const query = useQuery({
    queryKey: ['optics', 'dashboard'],
    // Redaman dibaca worker tiap 5 menit.
    refetchInterval: 60_000,
    queryFn: () => fetchAll<OpticsPort>('/optics'),
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Redaman SFP (RX)</h2>
        </CardTitle>
      </CardHeader>
      <CardContent className="@container">
        <QueryView query={query}>
          {(items) =>
            items.length === 0 ? (
              <EmptyState icon={Zap} title="Belum ada data SFP">
                Terisi otomatis dari switch yang melaporkan DOM/DDM lewat SNMP.
              </EmptyState>
            ) : (
              <>
                <ul className="grid grid-cols-2 gap-3 @md:grid-cols-3 @4xl:grid-cols-6">
                  {closestToLimit(items)
                    .slice(0, SHOWN)
                    .map((port) => (
                      <Gauge key={port.interface_id} port={port} />
                    ))}
                </ul>
                <p className="mt-3 flex flex-wrap justify-between gap-2 text-xs text-muted-foreground">
                  Yang bermasalah atau paling dekat ke batasnya lebih dulu.
                  {items.length > SHOWN && (
                    <Link to="/optics" className="hover:underline">
                      Lihat semua {number(items.length)} port
                    </Link>
                  )}
                </p>
              </>
            )
          }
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

function Gauge({ port }: { port: OpticsPort }) {
  const { snapshot, device_id, device_name, if_name, if_index, if_alias } = port
  const rx = snapshot.rx_power_dbm
  const name = `${device_name} ${if_name ?? `#${if_index}`}`
  const limits = [
    ['Peringatan', snapshot.rx_warn_low_dbm] as const,
    ['Kritis', snapshot.rx_crit_low_dbm] as const,
  ].filter(([, limit]) => limit != null)
  const [x, y] = onArc(rx ?? GAUGE_MIN, 62)
  return (
    <li className="flex min-w-0 flex-col items-center gap-1 rounded-lg border p-3 text-center">
      <Link
        to={`/devices/${device_id}`}
        className="w-full truncate font-medium hover:underline"
        title={if_alias ? `${name} (${if_alias})` : name}
      >
        {name}
      </Link>
      <svg viewBox="0 0 200 124" className="w-full max-w-44" role="img" aria-label={`RX ${name}: ${dbm(rx)}`}>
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
      {limits.map(([label, limit]) => (
        <p key={label} className="text-xs text-muted-foreground tabular-nums">
          {label} {dbm(limit)}
        </p>
      ))}
      {isStale(port) && <p className="text-xs text-muted-foreground">Dibaca {ago(snapshot.updated_at)}</p>}
    </li>
  )
}
