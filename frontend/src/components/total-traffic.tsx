import { keepPreviousData, useQuery } from '@tanstack/react-query'

import { SeriesCard } from '@/components/series-card'
import { Sparkline } from '@/components/sparkline'
import type { Series, TrafficPoint } from '@/lib/api'
import { bps } from '@/lib/format'
import { TRAFFIC_LOOK } from '@/lib/series-option'
import { seriesQuery } from '@/lib/series-query'
import type { TimeControl, TimeRange } from '@/lib/time-range'

const URL = '/dashboard/traffic'
const QUERY_KEY = ['traffic']
/** Worker mencatat jumlahnya sekali per menit, berapa pun interval polling perangkatnya. */
const RECORD_SEC = 60
const pick = (p: TrafficPoint) => ({ rx: p.rx_bps, tx: p.tx_bps })

export function TotalTraffic({ time }: { time: TimeControl }) {
  return (
    <SeriesCard<TrafficPoint, Series<TrafficPoint>>
      title="Trafik total"
      url={URL}
      queryKey={QUERY_KEY}
      pollIntervalSec={RECORD_SEC}
      pick={pick}
      look={TRAFFIC_LOOK}
      time={time}
      mirrorable
      compact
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
  )
}

/** Trafik masuk di rentang yang sama dengan `TotalTraffic`. */
export function TrafficSpark({ range }: { range: TimeRange }) {
  const { data } = useQuery({
    ...seriesQuery<Series<TrafficPoint>>(URL, QUERY_KEY, range),
    placeholderData: keepPreviousData,
  })
  return <Sparkline values={data?.points.map((point) => point.rx_bps) ?? []} />
}
