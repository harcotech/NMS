import { useMutation, useQueryClient } from '@tanstack/react-query'
import { SlidersHorizontal } from 'lucide-react'
import { useMemo, useState } from 'react'

import { TextField } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { HealthMeter } from '@/components/health-figures'
import { SeriesCard } from '@/components/series-card'
import { Button } from '@/components/ui/button'
import { Card, CardAction, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { api, type Device, type DevicePoint, fieldErrors, type Series } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { celsius, percent, readings } from '@/lib/health'
import type { Limit, Look } from '@/lib/series-option'
import type { TimeControl } from '@/lib/time-range'
import { cn } from '@/lib/utils'

const LOAD: Look = { names: { rx: 'CPU', tx: 'RAM' }, format: percent, max: 100 }
const HEAT: Look = { names: { rx: 'Suhu' }, format: celsius, floating: true }
const pickLoad = (p: DevicePoint) => ({ rx: p.cpu_percent, tx: p.memory_percent })
const pickHeat = (p: DevicePoint) => ({ rx: p.temperature_c, tx: null })
const RED = '#d03b3b'

/** CPU, RAM, dan suhu satu perangkat. Hanya bagian yang dilaporkan perangkatnya yang tampil. */
export function HealthCards({ device, time }: { device: Device; time: TimeControl }) {
  const { operate } = usePermissions()
  const [editing, setEditing] = useState(false)
  const { health } = device
  const { cpu_limit: cpu, memory_limit: memory, temperature_limit: heat } = health
  const loadLimits = useMemo(() => {
    const lines: Limit[] =
      cpu != null && cpu === memory
        ? [{ value: cpu, label: 'Batas CPU dan RAM', color: RED }]
        : [
            ...(cpu == null ? [] : [{ value: cpu, label: 'Batas CPU', color: RED }]),
            ...(memory == null ? [] : [{ value: memory, label: 'Batas RAM', color: RED, start: true }]),
          ]
    return () => lines
  }, [cpu, memory])
  const heatLimits = useMemo(() => {
    const lines: Limit[] = heat == null ? [] : [{ value: heat, label: 'Batas suhu', color: RED }]
    return () => lines
  }, [heat])
  const items = readings(health)
  if (items.length === 0) return null
  // Kedua grafik memakai data yang sama, jadi kuncinya sama dan hanya diambil sekali.
  const shared = {
    url: `/devices/${device.id}/metrics`,
    queryKey: ['device', device.id, 'metrics'],
    pollIntervalSec: device.poll_interval_sec,
    time,
  }
  return (
    <>
      <Card>
        <CardHeader>
          <CardTitle>
            <h2>CPU, RAM, dan suhu</h2>
          </CardTitle>
          {operate && (
            <CardAction>
              <Button size="sm" variant="outline" onClick={() => setEditing(true)}>
                <SlidersHorizontal aria-hidden /> Atur batas
              </Button>
            </CardAction>
          )}
        </CardHeader>
        <CardContent className="grid gap-6 sm:grid-cols-3">
          {items.map((reading) => (
            <HealthMeter key={reading.label} reading={reading} />
          ))}
        </CardContent>
      </Card>
      <div className={cn('grid gap-5', health.reports_load && health.reports_temperature && 'xl:grid-cols-2')}>
        {health.reports_load && (
          <SeriesCard<DevicePoint, Series<DevicePoint>>
            title="Pemakaian CPU dan RAM"
            {...shared}
            pick={pickLoad}
            look={LOAD}
            limits={loadLimits}
            columns={[
              { label: 'CPU', value: (p) => percent(p.cpu_percent) },
              { label: 'CPU tertinggi', value: (p) => percent(p.cpu_percent_max) },
              { label: 'RAM', value: (p) => percent(p.memory_percent) },
              { label: 'RAM tertinggi', value: (p) => percent(p.memory_percent_max) },
            ]}
            empty="Dibaca di setiap polling selama perangkatnya menjawab."
          />
        )}
        {health.reports_temperature && (
          <SeriesCard<DevicePoint, Series<DevicePoint>>
            title="Suhu perangkat"
            {...shared}
            pick={pickHeat}
            look={HEAT}
            limits={heatLimits}
            columns={[
              { label: 'Suhu', value: (p) => celsius(p.temperature_c) },
              { label: 'Suhu tertinggi', value: (p) => celsius(p.temperature_c_max) },
            ]}
            empty="Dibaca dari sensor terpanas selama perangkatnya menjawab."
          />
        )}
      </div>
      {editing && <LimitsDialog device={device} onClose={() => setEditing(false)} />}
    </>
  )
}

const FIELDS = [
  { key: 'cpu_limit', label: 'CPU, rata-rata 5 menit (%)', load: true, min: 1, max: 100 },
  { key: 'memory_limit', label: 'RAM (%)', load: true, min: 1, max: 100 },
  { key: 'temperature_limit', label: 'Suhu (°C)', load: false, min: 20, max: 125 },
] as const

function LimitsDialog({ device, onClose }: { device: Device; onClose: () => void }) {
  const client = useQueryClient()
  const { health } = device
  const shown = FIELDS.filter(({ load }) => (load ? health.reports_load : health.reports_temperature))
  const [values, setValues] = useState<Record<string, string>>(() =>
    Object.fromEntries(shown.map(({ key }) => [key, String(health[key] ?? '')])),
  )
  const save = useMutation({
    mutationFn: () => {
      const body = shown.map(({ key }) => [key, values[key]?.trim() ? Number(values[key]) : null])
      return api.patch(`/devices/${device.id}/health`, Object.fromEntries(body))
    },
    onSuccess: async () => {
      await Promise.all([['device', device.id], ['devices']].map((queryKey) => client.invalidateQueries({ queryKey })))
      onClose()
    },
  })
  const errors = fieldErrors(save.error)
  return (
    <FormDialog
      title={`Batas ${device.name}`}
      description="Alert dikirim ke grup saat nilainya mencapai batas, dan selesai setelah turun ke bawah 90% dari batas itu. Kosongkan bila tidak perlu diperiksa."
      save={save}
      onClose={onClose}
    >
      {shown.map(({ key, label, min, max }) => (
        <TextField
          key={key}
          label={label}
          type="number"
          step={1}
          min={min}
          max={max}
          value={values[key] ?? ''}
          error={errors[key]}
          onChange={(e) => setValues({ ...values, [key]: e.target.value })}
        />
      ))}
    </FormDialog>
  )
}
