import { SeriesCard } from '@/components/series-card'
import type { Interface, InterfacePoint, Series } from '@/lib/api'
import { bps, number } from '@/lib/format'
import type { Look } from '@/lib/series-option'
import type { TimeControl } from '@/lib/time-range'

const LOOK: Look = { names: { rx: 'Masuk (RX)', tx: 'Keluar (TX)' }, format: bps }
const pick = (p: InterfacePoint) => ({ rx: p.rx_bps, tx: p.tx_bps })

export function TrafficChart({
  iface,
  pollIntervalSec,
  time,
}: {
  iface: Interface
  pollIntervalSec: number
  time: TimeControl
}) {
  return (
    <SeriesCard<InterfacePoint, Series<InterfacePoint>>
      title={`Trafik ${iface.if_name ?? iface.if_descr ?? `#${iface.if_index}`}`}
      url={`/interfaces/${iface.id}/metrics`}
      queryKey={['device', iface.device_id, 'traffic', iface.id]}
      pollIntervalSec={pollIntervalSec}
      pick={pick}
      look={LOOK}
      time={time}
      mirrorable
      columns={[
        { label: 'RX', value: (p) => bps(p.rx_bps) },
        { label: 'TX', value: (p) => bps(p.tx_bps) },
        { label: 'Error', value: (p) => number(p.errors ?? 0) },
        { label: 'Discard', value: (p) => number(p.discards ?? 0) },
      ]}
      empty="Laju dihitung dari dua polling berturut-turut."
    />
  )
}
