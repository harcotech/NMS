import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { Network, Plus } from 'lucide-react'
import { useState } from 'react'
import { Link } from 'react-router'

import { DeviceDialog } from '@/components/device-dialog'
import { Pagination, SelectField } from '@/components/fields'
import { EmptyState, QueryView } from '@/components/states'
import { DeviceBadge } from '@/components/status'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, type Device, type DeviceStatus, type Page } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { useDebounced } from '@/lib/debounce'
import { ago } from '@/lib/format'

const LIMIT = 25
const STATUSES: { value: DeviceStatus | 'all'; label: string }[] = [
  { value: 'all', label: 'Semua status' },
  { value: 'up', label: 'Up' },
  { value: 'down', label: 'Down' },
  { value: 'unknown', label: 'Belum diketahui' },
]

export function DevicesPage() {
  const { admin } = usePermissions()
  const [search, setSearch] = useState('')
  const [status, setStatus] = useState<DeviceStatus | 'all'>('all')
  const [offset, setOffset] = useState(0)
  const [adding, setAdding] = useState(false)
  const term = useDebounced(search.trim())
  const query = useQuery({
    queryKey: ['devices', term, status, offset],
    placeholderData: keepPreviousData,
    queryFn: async () => {
      const params = {
        limit: LIMIT,
        offset,
        ...(term && { search: term }),
        ...(status !== 'all' && { status }),
      }
      return (await api.get<Page<Device>>('/devices', { params })).data
    },
  })
  const filtered = term !== '' || status !== 'all'

  return (
    <>
      <div className="flex items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">Perangkat</h1>
        {admin && (
          <Button onClick={() => setAdding(true)}>
            <Plus aria-hidden /> Tambah perangkat
          </Button>
        )}
      </div>
      <div className="flex flex-wrap gap-2">
        <Input
          type="search"
          aria-label="Cari nama atau alamat"
          placeholder="Cari nama atau alamat"
          className="max-w-64 bg-background"
          maxLength={128}
          value={search}
          onChange={(event) => {
            setSearch(event.target.value)
            setOffset(0)
          }}
        />
        <SelectField
          label="Status"
          hideLabel
          value={status}
          options={STATUSES}
          onChange={(next) => {
            setStatus(next)
            setOffset(0)
          }}
        />
      </div>
      <Card className="py-0">
        <QueryView query={query}>
          {({ items, total }) =>
            items.length === 0 ? (
              <EmptyState
                icon={filtered ? undefined : Network}
                title={filtered ? 'Tidak ada perangkat yang cocok' : 'Belum ada perangkat'}
              >
                {!filtered && admin && 'Tambahkan switch pertama untuk mulai memantau.'}
              </EmptyState>
            ) : (
              <>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Nama</TableHead>
                      <TableHead>Status</TableHead>
                      <TableHead>Alamat</TableHead>
                      <TableHead>SNMP</TableHead>
                      <TableHead>Terakhir terlihat</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {items.map((device) => (
                      <TableRow key={device.id}>
                        <TableCell>
                          <Link to={`/devices/${device.id}`} className="font-medium hover:underline">
                            {device.name}
                          </Link>
                          <span className="block text-xs text-muted-foreground">
                            {[device.vendor, device.model].filter(Boolean).join(' ')}
                          </span>
                        </TableCell>
                        <TableCell>
                          <DeviceBadge device={device} />
                        </TableCell>
                        <TableCell>
                          {device.hostname_or_ip}
                          {device.snmp_port !== 161 && `:${device.snmp_port}`}
                        </TableCell>
                        <TableCell>{device.snmp.version}</TableCell>
                        <TableCell>{ago(device.last_seen_at)}</TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
                <Pagination offset={offset} limit={LIMIT} total={total} onChange={setOffset} />
              </>
            )
          }
        </QueryView>
      </Card>
      {adding && <DeviceDialog onClose={() => setAdding(false)} />}
    </>
  )
}
