import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { useMemo } from 'react'
import { Link } from 'react-router'

import { type StateLabels, StateTimeline } from '@/components/state-timeline'
import { QueryView } from '@/components/states'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { api, type LinkHistory } from '@/lib/api'
import type { TimeRange } from '@/lib/time-range'
import { mostTroubled, spans, trouble } from '@/lib/timeline'

const MAX_ROWS = 15

const LABELS: StateLabels = {
  up: 'Up',
  degraded: 'Satu sisi down',
  down: 'Down',
  unknown: 'Belum diketahui',
}

export function LinkTimeline({ range }: { range: TimeRange }) {
  const query = useQuery({
    queryKey: ['links', 'history', range.hours],
    placeholderData: keepPreviousData,
    // Perubahan status memuat ulang lewat WebSocket; ini hanya menggeser ujung kanannya.
    refetchInterval: 60_000,
    queryFn: async () => {
      const params = { minutes: range.hours * 60 }
      return (await api.get<LinkHistory>('/dashboard/link-history', { params })).data
    },
  })
  // Tanpa jalur, `LinkBoard` sudah menjelaskan cara membuatnya.
  if (query.data?.links.length === 0) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Riwayat jalur</h2>
        </CardTitle>
      </CardHeader>
      <CardContent className={`flex flex-1 flex-col ${query.isPlaceholderData ? 'opacity-50' : ''}`}>
        <QueryView query={query}>{(data) => <Rows data={data} />}</QueryView>
      </CardContent>
    </Card>
  )
}

function Rows({ data }: { data: LinkHistory }) {
  const from = Date.parse(data.from)
  const to = Date.parse(data.to)
  const rows = useMemo(
    () =>
      mostTroubled(data.links.map(({ id, name, changes }) => ({ id, name, list: spans(changes, from, to) }))).map(
        ({ id, name, list }) => {
          const note = trouble(list)
          return { id, name, to: `/links/${id}`, list, label: note, aside: note }
        },
      ),
    [data, from, to],
  )
  return (
    <StateTimeline
      rows={rows.slice(0, MAX_ROWS)}
      from={from}
      to={to}
      labels={LABELS}
      more={
        rows.length > MAX_ROWS && (
          <Link to="/links" className="hover:underline">
            Lihat semua {rows.length} jalur
          </Link>
        )
      }
    />
  )
}
