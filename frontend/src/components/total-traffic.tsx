import { SeriesCard } from '@/components/series-card'
import { TimeBar } from '@/components/time-bar'
import type { Series, TrafficPoint } from '@/lib/api'
import { bps } from '@/lib/format'
import { TRAFFIC_LOOK } from '@/lib/series-option'
import { useTimeRange } from '@/lib/time-range'

const QUERY_KEY = ['traffic']
/** Worker mencatat jumlahnya sekali per menit, berapa pun interval polling perangkatnya. */
const RECORD_SEC = 60
const pick = (p: TrafficPoint) => ({ rx: p.rx_bps, tx: p.tx_bps })

export function TotalTraffic() {
  const time = useTimeRange()
  return (
    <div className="space-y-3">
      <TimeBar time={time} />
      <SeriesCard<TrafficPoint, Series<TrafficPoint>>
        title="Trafik total"
        url="/dashboard/traffic"
        queryKey={QUERY_KEY}
        pollIntervalSec={RECORD_SEC}
        pick={pick}
        look={TRAFFIC_LOOK}
        time={time}
        mirrorable
        columns={[
          { label: 'RX', value: (p) => bps(p.rx_bps) },
          { label: 'RX tertinggi', value: (p) => bps(p.rx_bps_max) },
          { label: 'TX', value: (p) => bps(p.tx_bps) },
          { label: 'TX tertinggi', value: (p) => bps(p.tx_bps_max) },
        ]}
        empty="Terisi sekali per menit setelah ada interface yang dipantau dan sudah dipoll dua kali."
      >
        {() => (
          <p className="text-xs text-muted-foreground">
            Jumlah semua interface yang dipantau. Data yang lewat beberapa interface dihitung di masing-masing.
          </p>
        )}
      </SeriesCard>
    </div>
  )
}
