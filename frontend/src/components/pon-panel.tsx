import { useQuery } from '@tanstack/react-query'

import { QueryView } from '@/components/states'
import { LinkBadge } from '@/components/status'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { api, type Pon } from '@/lib/api'
import { duration, number, stamp } from '@/lib/format'
import { useNow } from '@/lib/now'

/** ONU per port PON, untuk satu OLT atau semuanya. Tidak tampil bila tidak ada perangkat yang melaporkan ONU. */
export function PonPanel({ deviceId }: { deviceId?: string }) {
  const query = useQuery({
    queryKey: ['device', deviceId, 'pons'],
    refetchInterval: 30_000,
    queryFn: async () => (await api.get<Pon[]>('/pons', { params: { device_id: deviceId } })).data,
  })
  if (query.data?.length === 0) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>ONU per PON</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        <QueryView query={query}>
          {(pons) => (
            <ul className="grid items-start gap-3 md:grid-cols-2 lg:grid-cols-3">
              {pons.map((pon) => (
                <PonItem key={`${pon.device_id} ${pon.name}`} pon={pon} named={!deviceId} />
              ))}
            </ul>
          )}
        </QueryView>
      </CardContent>
    </Card>
  )
}

function PonItem({ pon, named }: { pon: Pon; named: boolean }) {
  const now = useNow()
  const { online, total, offline } = pon
  const stale = pon.device_status !== 'up'
  return (
    <li className="space-y-2 rounded-lg border p-3 text-sm">
      <div className="flex items-start justify-between gap-2">
        <p className="min-w-0 font-medium wrap-anywhere">
          {named && <span className="block text-xs font-normal text-muted-foreground">{pon.device_name}</span>}
          {pon.name}
        </p>
        {!stale && pon.interface_id && <LinkBadge admin={null} oper={pon.oper_status} />}
      </div>
      <div>
        <p className="tabular-nums">
          <span className="text-lg font-semibold">{number(online)}</span> dari {number(total)} ONU online
        </p>
        <div className="mt-1 h-2 overflow-hidden rounded-full bg-muted" aria-hidden>
          <div className="h-full rounded-full bg-chart-1" style={{ width: `${(online / total) * 100}%` }} />
        </div>
      </div>
      {stale && <p className="text-xs text-muted-foreground">OLT tidak terbaca. Ini keadaan terakhirnya.</p>}
      {offline.length > 0 && (
        <details>
          <summary className="cursor-pointer text-muted-foreground">{number(offline.length)} ONU offline</summary>
          <ul className="mt-2 max-h-60 divide-y overflow-y-auto pr-3 tabular-nums">
            {offline.map((onu) => (
              <li key={onu.number} className="flex flex-wrap justify-between gap-x-3 py-1">
                <span>ONU {onu.number}</span>
                <span className="text-xs text-muted-foreground">
                  {onu.since
                    ? `sejak ${stamp(onu.since)}, ${duration(now - Date.parse(onu.since))}`
                    : 'sejak awal dipantau'}
                </span>
              </li>
            ))}
          </ul>
        </details>
      )}
    </li>
  )
}
