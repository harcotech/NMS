import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router'

import { HealthMeter } from '@/components/health-figures'
import { QueryView } from '@/components/states'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { api, type BoardDevice } from '@/lib/api'
import { number } from '@/lib/format'
import { heaviest, readings } from '@/lib/health'

const SHOWN = 6

/** Perangkat yang paling dekat ke batasnya. Tidak tampil bila tidak ada yang melaporkan CPU, RAM, atau suhu. */
export function HealthPanel() {
  const query = useQuery({
    queryKey: ['devices', 'board'],
    refetchInterval: 30_000,
    queryFn: async () => (await api.get<BoardDevice[]>('/dashboard/devices')).data,
  })
  const devices = heaviest(query.data ?? [])
  if (query.data && devices.length === 0) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>CPU, RAM, dan suhu</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        <QueryView query={query}>
          {() => (
            <>
              <ul className="divide-y">
                {devices.slice(0, SHOWN).map((device) => (
                  <li key={device.id} className="grid items-center gap-x-6 gap-y-2 py-2.5 first:pt-0 md:grid-cols-[1fr_3fr]">
                    <Link to={`/devices/${device.id}`} className="text-sm font-medium wrap-anywhere hover:underline">
                      {device.name}
                    </Link>
                    <div className="grid grid-cols-3 gap-4">
                      {readings(device.health).map((reading) => (
                        <HealthMeter key={reading.label} reading={reading} compact />
                      ))}
                    </div>
                  </li>
                ))}
              </ul>
              <p className="mt-3 flex flex-wrap justify-between gap-2 text-xs text-muted-foreground">
                Yang paling dekat ke batasnya lebih dulu.
                {devices.length > SHOWN && (
                  <Link to="/devices" className="hover:underline">
                    Lihat semua {number(devices.length)} perangkat
                  </Link>
                )}
              </p>
            </>
          )}
        </QueryView>
      </CardContent>
    </Card>
  )
}
