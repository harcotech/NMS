import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { WandSparkles, Zap } from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router'

import { AutoLimitsDialog } from '@/components/auto-limits-dialog'
import { Pagination, SelectField } from '@/components/fields'
import { OpticsCard } from '@/components/optics-card'
import { ALL, PopFilter } from '@/components/pop-filter'
import { EmptyState, QueryView } from '@/components/states'
import { LinkBadge, OpticalBadge } from '@/components/status'
import { TimeBar } from '@/components/time-bar'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, type OpticalStatus, type OpticsPort, type Page } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { useDebounced } from '@/lib/debounce'
import { dbm, number } from '@/lib/format'
import { useTimeRange } from '@/lib/time-range'

const LIMIT = 25
const STATUSES: { value: OpticalStatus | 'all'; label: string }[] = [
  { value: 'all', label: 'Semua keadaan' },
  { value: 'critical', label: 'Kritis' },
  { value: 'warning', label: 'Peringatan' },
  { value: 'ok', label: 'Aman' },
  { value: 'unknown', label: 'Belum dinilai' },
]

export function OpticsPage() {
  const [search, setSearch] = useState('')
  const [status, setStatus] = useState<OpticalStatus | 'all'>('all')
  const [pop, setPop] = useState(ALL)
  const [inactive, setInactive] = useState(false)
  const [offset, setOffset] = useState(0)
  const [selected, setSelected] = useState<string>()
  const [filling, setFilling] = useState(false)
  const { operate } = usePermissions()
  const time = useTimeRange()
  const term = useDebounced(search.trim())
  const query = useQuery({
    queryKey: ['optics', term, status, pop, inactive, offset],
    placeholderData: keepPreviousData,
    // Event polling tidak memuat redaman ulang di halaman ini, dan nilainya hanya berubah tiap 5 menit.
    refetchInterval: 60_000,
    queryFn: async () => {
      const params = {
        limit: LIMIT,
        offset,
        ...(term && { search: term }),
        ...(status !== 'all' && { status }),
        ...(pop !== ALL && { pop_id: pop }),
        ...(inactive && { include_inactive: true }),
      }
      return (await api.get<Page<OpticsPort> & { hidden: number }>('/optics', { params })).data
    },
  })
  // Urutannya berubah saat keadaan port berubah; port yang sedang dilihat tidak boleh ikut berganti.
  const first = query.data?.items[0]
  if (selected === undefined && first) setSelected(first.interface_id)
  const filtered = term !== '' || status !== 'all' || pop !== ALL
  const hidden = query.data?.hidden ?? 0
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">Redaman SFP</h1>
        {operate && (
          <Button variant="outline" onClick={() => setFilling(true)}>
            <WandSparkles aria-hidden /> Isi batas otomatis
          </Button>
        )}
      </div>
      {filling && <AutoLimitsDialog onClose={() => setFilling(false)} />}
      <div className="flex flex-wrap gap-2">
        <Input
          type="search"
          aria-label="Cari switch atau port"
          placeholder="Cari switch atau port"
          className="max-w-64 bg-background"
          maxLength={128}
          value={search}
          onChange={(event) => {
            setSearch(event.target.value)
            setOffset(0)
          }}
        />
        <SelectField
          label="Keadaan"
          hideLabel
          value={status}
          options={STATUSES}
          onChange={(next) => {
            setStatus(next)
            setOffset(0)
          }}
        />
        <PopFilter
          value={pop}
          onChange={(next) => {
            setPop(next)
            setOffset(0)
          }}
        />
        {(hidden > 0 || inactive) && (
          <label
            className="flex items-center gap-2 text-sm text-muted-foreground"
            title="Port SFP yang tidak tersambung. Port milik jalur selalu tampil."
          >
            <Switch
              checked={inactive}
              onCheckedChange={(on) => {
                setInactive(on)
                setOffset(0)
              }}
            />
            Tampilkan port tidak aktif{!inactive && ` (${number(hidden)})`}
          </label>
        )}
      </div>
      <QueryView query={query}>
        {({ items, total }) => {
          if (items.length === 0) {
            return (
              <Card className="py-0">
                {hidden > 0 ? (
                  <EmptyState icon={Zap} title="Tidak ada port aktif">
                    {`${number(hidden)} port SFP sedang tidak aktif.`}
                  </EmptyState>
                ) : (
                  <EmptyState icon={Zap} title={filtered ? 'Tidak ada SFP yang cocok' : 'Belum ada data SFP'}>
                    {!filtered && 'Terisi otomatis dari switch yang melaporkan DOM/DDM lewat SNMP.'}
                  </EmptyState>
                )}
              </Card>
            )
          }
          const current = items.find((p) => p.interface_id === selected) ?? items[0]!
          return (
            <>
              <TimeBar time={time} />
              <OpticsCard
                key={current.interface_id}
                interfaceId={current.interface_id}
                deviceId={current.device_id}
                title={`${current.device_name} ${portName(current)}`}
                pollIntervalSec={current.poll_interval_sec}
                time={time}
              />
              <Card className="py-0">
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Port</TableHead>
                      <TableHead>Switch</TableHead>
                      <TableHead>Status port</TableHead>
                      <TableHead className="text-right">RX</TableHead>
                      <TableHead className="text-right">TX</TableHead>
                      <TableHead className="text-right">Suhu</TableHead>
                      <TableHead>Redaman</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody className="tabular-nums">
                    {items.map((port) => (
                      <TableRow
                        key={port.interface_id}
                        data-state={port === current ? 'selected' : undefined}
                      >
                        <TableCell>
                          <button
                            type="button"
                            className="font-medium hover:underline"
                            title="Tampilkan grafik"
                            aria-pressed={port === current}
                            onClick={() => setSelected(port.interface_id)}
                          >
                            {portName(port)}
                          </button>
                          <span className="block text-xs text-muted-foreground">{port.if_alias}</span>
                        </TableCell>
                        <TableCell>
                          <Link to={`/devices/${port.device_id}`} className="hover:underline">
                            {port.device_name}
                          </Link>
                          <span className="block text-xs text-muted-foreground">{port.pop_name}</span>
                        </TableCell>
                        <TableCell>
                          <LinkBadge admin={null} oper={port.oper_status} />
                        </TableCell>
                        <TableCell className="text-right">{dbm(port.snapshot.rx_power_dbm)}</TableCell>
                        <TableCell className="text-right">{dbm(port.snapshot.tx_power_dbm)}</TableCell>
                        <TableCell className="text-right">
                          {port.snapshot.temperature_c == null
                            ? '-'
                            : `${number(port.snapshot.temperature_c, 1)} °C`}
                        </TableCell>
                        <TableCell>
                          <OpticalBadge status={port.snapshot.status} rx={port.snapshot.rx_power_dbm} />
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
                <Pagination offset={offset} limit={LIMIT} total={total} onChange={setOffset} />
              </Card>
            </>
          )
        }}
      </QueryView>
    </>
  )
}

function portName(port: OpticsPort): string {
  return port.if_name ?? `#${port.if_index}`
}
