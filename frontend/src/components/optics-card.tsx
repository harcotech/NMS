import { useMutation, useQueryClient } from '@tanstack/react-query'
import { SlidersHorizontal, WandSparkles } from 'lucide-react'
import { useState } from 'react'

import { TextField } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { SeriesCard } from '@/components/series-card'
import { InlineError } from '@/components/states'
import { OpticalBadge } from '@/components/status'
import { Button } from '@/components/ui/button'
import {
  api,
  fieldErrors,
  type InterfaceOptics,
  type OpticsNormal,
  type OpticsPoint,
  type OpticsSnapshot,
} from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { ago, dbm, number } from '@/lib/format'
import { unsuggestedNote } from '@/lib/optics-limits'
import type { Limit, Look } from '@/lib/series-option'
import type { TimeControl } from '@/lib/time-range'

/** Redaman dibaca worker tiap 5 menit, atau tiap polling bila polling-nya lebih jarang. */
const OPTICS_INTERVAL_SEC = 300

const LOOK: Look = { names: { rx: 'Diterima (RX)', tx: 'Dikirim (TX)' }, format: dbm, floating: true }
const pick = (p: OpticsPoint) => ({ rx: p.rx_power_dbm, tx: p.tx_power_dbm, rxMin: p.rx_power_dbm_min })
const limits = ({ snapshot }: InterfaceOptics): Limit[] => [
  ...(snapshot?.rx_warn_low_dbm != null
    ? [{ value: snapshot.rx_warn_low_dbm, label: 'Batas peringatan RX', color: '#b7791f' }]
    : []),
  ...(snapshot?.rx_crit_low_dbm != null
    ? [{ value: snapshot.rx_crit_low_dbm, label: 'Batas kritis RX', color: '#d03b3b', shade: true }]
    : []),
]

export function OpticsCard({
  interfaceId,
  deviceId,
  title,
  pollIntervalSec,
  time,
}: {
  interfaceId: string
  deviceId: string
  title: string
  pollIntervalSec: number
  time: TimeControl
}) {
  return (
    <SeriesCard<OpticsPoint, InterfaceOptics>
      title={`Redaman SFP ${title}`}
      url={`/interfaces/${interfaceId}/optics`}
      queryKey={['device', deviceId, 'optics', interfaceId]}
      pollIntervalSec={Math.max(OPTICS_INTERVAL_SEC, pollIntervalSec)}
      pick={pick}
      look={LOOK}
      time={time}
      columns={[
        { label: 'RX', value: (p) => dbm(p.rx_power_dbm) },
        { label: 'RX terlemah', value: (p) => dbm(p.rx_power_dbm_min) },
        { label: 'TX', value: (p) => dbm(p.tx_power_dbm) },
        { label: 'Suhu', value: (p) => unit(p.temperature_c, '°C') },
      ]}
      empty="Redaman dibaca setiap 5 menit dari SFP yang mendukung DOM/DDM."
      limits={limits}
    >
      {({ snapshot }) => snapshot && <Snapshot data={snapshot} interfaceId={interfaceId} title={title} />}
    </SeriesCard>
  )
}

function unit(value: number | null, suffix: string, digits = 1): string {
  return value == null ? '-' : `${number(value, digits)} ${suffix}`
}

function Snapshot({ data, interfaceId, title }: { data: OpticsSnapshot; interfaceId: string; title: string }) {
  const { operate } = usePermissions()
  const [editing, setEditing] = useState(false)
  const rows: [string, string | null][] = [
    ['RX (diterima)', dbm(data.rx_power_dbm)],
    ['TX (dikirim)', dbm(data.tx_power_dbm)],
    ['Batas peringatan', dbm(data.rx_warn_low_dbm)],
    ['Batas kritis', dbm(data.rx_crit_low_dbm)],
    ['Suhu', unit(data.temperature_c, '°C')],
    ['Tegangan', unit(data.voltage_v, 'V', 2)],
    ['Arus laser', unit(data.tx_bias_ma, 'mA')],
    ['Panjang gelombang', unit(data.wavelength_nm, 'nm', 0)],
    ['Vendor SFP', data.sfp_vendor],
    ['Tipe', data.sfp_part_number],
    ['Nomor seri', data.sfp_serial],
    ['Terakhir dibaca', ago(data.updated_at)],
  ]
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <OpticalBadge status={data.status} rx={data.rx_power_dbm} />
        {operate && (
          <Button size="sm" variant="outline" onClick={() => setEditing(true)}>
            <SlidersHorizontal aria-hidden /> Atur batas
          </Button>
        )}
      </div>
      <dl className="grid grid-cols-2 gap-x-6 gap-y-3 text-sm sm:grid-cols-4">
        {rows.map(([label, value]) => (
          <div key={label}>
            <dt className="text-muted-foreground">{label}</dt>
            <dd className="break-words tabular-nums">{value || '-'}</dd>
          </div>
        ))}
      </dl>
      {editing && (
        <LimitsDialog data={data} interfaceId={interfaceId} title={title} onClose={() => setEditing(false)} />
      )}
    </>
  )
}

function LimitsDialog({
  data,
  interfaceId,
  title,
  onClose,
}: {
  data: OpticsSnapshot
  interfaceId: string
  title: string
  onClose: () => void
}) {
  const client = useQueryClient()
  const [warn, setWarn] = useState(String(data.rx_warn_low_dbm ?? ''))
  const [critical, setCritical] = useState(String(data.rx_crit_low_dbm ?? ''))
  const parse = (text: string) => (text.trim() === '' ? null : Number(text))
  const save = useMutation({
    mutationFn: () =>
      api.patch(`/interfaces/${interfaceId}/optics`, {
        rx_warn_low_dbm: parse(warn),
        rx_crit_low_dbm: parse(critical),
      }),
    onSuccess: async () => {
      await Promise.all(
        [['device'], ['optics']].map((queryKey) => client.invalidateQueries({ queryKey })),
      )
      onClose()
    },
  })
  const fill = useMutation({
    mutationFn: async () => {
      const params = { interface_id: interfaceId }
      return (await api.get<OpticsNormal[]>('/optics/normals', { params })).data[0]
    },
    onSuccess: (normal) => {
      if (!normal?.suggestion) return
      setWarn(String(normal.suggestion.rx_warn_low_dbm))
      setCritical(String(normal.suggestion.rx_crit_low_dbm))
    },
  })
  const errors = fieldErrors(save.error)
  const field = { type: 'number', step: 0.1, min: -60, max: 10 } as const
  return (
    <FormDialog
      title={`Batas redaman ${title}`}
      description={`RX sekarang ${dbm(data.rx_power_dbm)}. Pakai angka sensitivitas dari datasheet SFP, dan beri jarak beberapa dB.`}
      save={save}
      onClose={onClose}
    >
      <div className="space-y-2">
        <Button type="button" size="sm" variant="outline" disabled={fill.isPending} onClick={() => fill.mutate()}>
          <WandSparkles aria-hidden /> {fill.isPending ? 'Menghitung...' : 'Isi dari nilai normal'}
        </Button>
        {fill.isSuccess && (
          <p role="status" className="text-xs text-muted-foreground">
            {normalNote(fill.data)}
          </p>
        )}
        {fill.isError && <InlineError error={fill.error} />}
      </div>
      <TextField
        label="Peringatan bila RX di bawah atau sama dengan (dBm)"
        {...field}
        value={warn}
        error={errors.rx_warn_low_dbm}
        onChange={(e) => setWarn(e.target.value)}
      />
      <TextField
        label="Kritis bila RX di bawah atau sama dengan (dBm)"
        {...field}
        value={critical}
        error={errors.rx_crit_low_dbm}
        hint="Harus lebih rendah dari batas peringatan. Kosongkan bila tidak diperiksa."
        onChange={(e) => setCritical(e.target.value)}
      />
    </FormDialog>
  )
}

function normalNote(normal: OpticsNormal | undefined): string {
  if (!normal) return 'Port ini tidak dipantau atau SFP-nya tidak melaporkan redaman.'
  return (
    unsuggestedNote(normal) ??
    `RX normal ${dbm(normal.normal_dbm)}, dari ${number(normal.readings)} pembacaan. Periksa angkanya, lalu simpan.`
  )
}
