import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { MapPinned, Pencil, Plus, Search, Trash2 } from 'lucide-react'
import { useMemo, useRef, useState } from 'react'
import { Link } from 'react-router'

import { AddressDialog, NetworkDialog } from '@/components/address-dialogs'
import { Confirm } from '@/components/confirm'
import { EmptyState, QueryView } from '@/components/states'
import { AddressBadge } from '@/components/status'
import { Button } from '@/components/ui/button'
import { Card, CardContent } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { addressName, hosts, matches, STATES } from '@/lib/addresses'
import { api, type IpAddress, type IpNetwork } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { ago, number } from '@/lib/format'

type Editing =
  | { kind: 'network'; network?: IpNetwork }
  | { kind: 'delete-network'; network: IpNetwork }
  | { kind: 'address'; address: string; item?: IpAddress | undefined }
  | { kind: 'delete-address'; item: IpAddress }

export function AddressesPage() {
  const client = useQueryClient()
  const { admin } = usePermissions()
  const [chosen, setChosen] = useState<string>()
  const [editing, setEditing] = useState<Editing>()
  const close = () => setEditing(undefined)
  const query = useQuery({
    queryKey: ['ip', 'networks'],
    queryFn: async () => (await api.get<IpNetwork[]>('/ip-networks')).data,
  })
  const remove = useMutation({
    mutationFn: (url: string) => api.delete(url),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['ip'] })
      close()
    },
  })
  const edit = (next: Editing) => {
    remove.reset()
    setEditing(next)
  }
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">Alamat IP</h1>
        {admin && (
          <div className="flex flex-wrap gap-2">
            <Button variant="outline" onClick={() => edit({ kind: 'network' })}>
              <Plus aria-hidden /> Tambah jaringan
            </Button>
            {query.data && query.data.length > 0 && (
              <Button onClick={() => edit({ kind: 'address', address: '' })}>
                <Plus aria-hidden /> Catat perangkat
              </Button>
            )}
          </div>
        )}
      </div>
      <QueryView query={query}>
        {(networks) => {
          const network = networks.find((n) => n.id === chosen) ?? networks[0]
          if (!network) {
            return (
              <Card>
                <EmptyState icon={MapPinned} title="Belum ada jaringan">
                  {admin
                    ? 'Tambahkan jaringan, misalnya 192.168.10.0/24, untuk melihat IP yang terpakai dan yang kosong.'
                    : 'Admin belum menambahkan jaringan.'}
                </EmptyState>
              </Card>
            )
          }
          return (
            <>
              {networks.length > 1 && (
                <div role="group" aria-label="Jaringan" className="flex flex-wrap gap-2">
                  {networks.map((n) => (
                    <button
                      key={n.id}
                      type="button"
                      aria-pressed={n.id === network.id}
                      onClick={() => setChosen(n.id)}
                      className="max-w-full rounded-lg border bg-card px-3 py-2 text-left text-sm transition-colors hover:bg-muted aria-pressed:border-primary aria-pressed:bg-accent"
                    >
                      <span className="block font-medium tabular-nums">{n.cidr}</span>
                      <span className="block truncate text-xs text-muted-foreground">{n.name}</span>
                    </button>
                  ))}
                </div>
              )}
              <NetworkView key={network.id} network={network} onEdit={edit} />
            </>
          )
        }}
      </QueryView>
      {editing?.kind === 'network' && (
        <NetworkDialog network={editing.network} onSaved={(saved) => setChosen(saved.id)} onClose={close} />
      )}
      {editing?.kind === 'address' && (
        <AddressDialog address={editing.address} item={editing.item} onClose={close} />
      )}
      {editing?.kind === 'delete-network' && (
        <Confirm
          title={`Hapus ${editing.network.name}?`}
          action="Hapus jaringan"
          pending={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate(`/ip-networks/${editing.network.id}`)}
          onClose={close}
        >
          Jaringan yang masih berisi catatan tidak bisa dihapus. Perangkat yang dipantau NMS tidak ikut terhapus.
        </Confirm>
      )}
      {editing?.kind === 'delete-address' && (
        <Confirm
          title={`Hapus catatan ${editing.item.address}?`}
          action="Hapus catatan"
          pending={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate(`/ip-addresses/${editing.item.record_id}`)}
          onClose={close}
        >
          {addressName(editing.item)} tidak lagi tercatat. Ini tidak bisa dibatalkan.
        </Confirm>
      )}
    </>
  )
}

function NetworkView({ network, onEdit }: { network: IpNetwork; onEdit: (next: Editing) => void }) {
  const { admin } = usePermissions()
  const [search, setSearch] = useState('')
  const [selected, setSelected] = useState<string>()
  const detail = useRef<HTMLDivElement>(null)
  const query = useQuery({
    queryKey: ['ip', 'addresses', network.id],
    queryFn: async () => (await api.get<IpAddress[]>(`/ip-networks/${network.id}/addresses`)).data,
    refetchInterval: 60_000,
  })
  const all = useMemo(() => hosts(network.cidr), [network.cidr])
  const used = useMemo(() => new Map(query.data?.map((item) => [item.address, item])), [query.data])
  return (
    <QueryView query={query}>
      {(items) => {
        const fresh = items.filter((item) => item.state === 'unrecorded').length
        const address = selected ?? items[0]?.address ?? all[1] ?? ''
        const found = items.filter((item) => matches(item, search))
        return (
          <>
            <Card>
              <CardContent className="space-y-4">
                <div className="flex flex-wrap items-start justify-between gap-x-6 gap-y-2">
                  <div className="min-w-0">
                    <h2 className="flex flex-wrap items-center gap-x-2 font-medium">
                      {network.name} <span className="text-muted-foreground tabular-nums">{network.cidr}</span>
                      {admin && (
                        <span>
                          <Button
                            size="icon-sm"
                            variant="ghost"
                            aria-label={`Ubah jaringan ${network.name}`}
                            onClick={() => onEdit({ kind: 'network', network })}
                          >
                            <Pencil aria-hidden />
                          </Button>
                          <Button
                            size="icon-sm"
                            variant="ghost"
                            aria-label={`Hapus jaringan ${network.name}`}
                            onClick={() => onEdit({ kind: 'delete-network', network })}
                          >
                            <Trash2 aria-hidden />
                          </Button>
                        </span>
                      )}
                    </h2>
                    {network.notes && <p className="text-sm text-muted-foreground">{network.notes}</p>}
                  </div>
                  <p className="text-sm tabular-nums">
                    <b className="font-semibold">{number(items.length)}</b> terpakai,{' '}
                    <b className="font-semibold">{number(all.length - 2 - items.length)}</b> kosong
                    {fresh > 0 && (
                      <>
                        , <b className="font-semibold">{number(fresh)}</b> belum dicatat
                      </>
                    )}
                  </p>
                </div>
                <AddressMap all={all} used={used} selected={address} onSelect={setSelected} />
                <ul className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">
                  {Object.values(STATES).map(({ label, dot }) => (
                    <li key={label} className="flex items-center gap-1.5">
                      <span className={`size-2.5 rounded-[3px] ${dot}`} aria-hidden /> {label}
                    </li>
                  ))}
                  <li className="flex items-center gap-1.5">
                    <span className="size-2.5 rounded-[3px] bg-muted-foreground/20" aria-hidden /> Kosong
                  </li>
                </ul>
                <div ref={detail} aria-live="polite" className="min-h-20 scroll-mt-4 border-t pt-3">
                  <Detail
                    address={address}
                    item={used.get(address)}
                    edge={address === all[0] || address === all.at(-1)}
                    onEdit={onEdit}
                  />
                </div>
              </CardContent>
            </Card>
            <Card className="gap-0 py-0">
              <div className="relative p-3">
                <Search
                  className="pointer-events-none absolute top-1/2 left-5.5 size-4 -translate-y-1/2 text-muted-foreground"
                  aria-hidden
                />
                <Input
                  type="search"
                  aria-label="Cari IP, nama, atau lokasi"
                  placeholder="Cari IP, nama, atau lokasi"
                  className="pl-8"
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                />
              </div>
              {found.length === 0 ? (
                <EmptyState title={items.length === 0 ? 'Belum ada IP yang terpakai' : 'Tidak ada yang cocok'} />
              ) : (
                <AddressTable
                  items={found}
                  onSelect={(next) => {
                    setSelected(next)
                    detail.current?.scrollIntoView({ block: 'nearest', behavior: 'smooth' })
                  }}
                />
              )}
            </Card>
          </>
        )
      }}
    </QueryView>
  )
}

function AddressMap({
  all,
  used,
  selected,
  onSelect,
}: {
  all: string[]
  used: Map<string, IpAddress>
  selected: string
  onSelect: (address: string) => void
}) {
  return (
    <div
      role="group"
      aria-label="Peta alamat"
      className="grid grid-cols-[repeat(16,minmax(0,1fr))] gap-1 sm:grid-cols-[repeat(32,minmax(0,1fr))]"
    >
      {all.map((address, n) => {
        const item = used.get(address)
        const edge = n === 0 || n === all.length - 1
        const note = item ? addressName(item) : edge ? 'tidak bisa dipakai' : 'kosong'
        const look = item ? STATES[item.state].dot : edge ? 'border border-dashed' : 'bg-muted-foreground/20'
        return (
          <button
            key={address}
            type="button"
            title={`${address} ${note}`}
            aria-label={`${address}, ${note}${item ? `, ${STATES[item.state].label}` : ''}`}
            aria-pressed={address === selected}
            // Dengan keyboard cukup melompati yang terpakai; alamat kosong diketik di "Catat perangkat".
            tabIndex={item || address === selected ? 0 : -1}
            onClick={() => onSelect(address)}
            className={`aspect-square max-h-7 w-full cursor-pointer rounded-[4px] outline-offset-1 transition-opacity hover:opacity-70 focus-visible:outline-2 focus-visible:outline-ring aria-pressed:outline-2 aria-pressed:outline-foreground ${look}`}
          />
        )
      })}
    </div>
  )
}

function Detail({
  address,
  item,
  edge,
  onEdit,
}: {
  address: string
  item: IpAddress | undefined
  edge: boolean
  onEdit: (next: Editing) => void
}) {
  const { admin } = usePermissions()
  const write = (label: string) => (
    <Button size="sm" variant="outline" onClick={() => onEdit({ kind: 'address', address, item })}>
      <Pencil aria-hidden /> {label}
    </Button>
  )
  if (!item) {
    return (
      <div className="flex flex-wrap items-center justify-between gap-2 text-sm">
        <p>
          <span className="font-medium tabular-nums">{address}</span>{' '}
          <span className="text-muted-foreground">
            {edge ? 'adalah alamat jaringan atau broadcast, jadi tidak bisa dipakai' : 'belum tercatat dan tidak terlihat aktif'}
          </span>
        </p>
        {admin && !edge && write('Catat perangkat')}
      </div>
    )
  }
  const facts = [
    item.kind,
    item.pop_name,
    item.mac && `MAC ${item.mac}`,
    item.seen_at && `terlihat ${ago(item.seen_at)}`,
  ].filter(Boolean)
  return (
    <div className="flex flex-wrap items-start justify-between gap-2 text-sm">
      <div className="min-w-0 space-y-1">
        <p className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <span className="font-medium tabular-nums">{address}</span>
          {item.device_id ? (
            <Link to={`/devices/${item.device_id}`} className="break-words hover:underline">
              {addressName(item)}
            </Link>
          ) : (
            <span className="break-words">{addressName(item)}</span>
          )}
          <AddressBadge item={item} />
        </p>
        {facts.length > 0 && <p className="text-xs text-muted-foreground">{facts.join(', ')}</p>}
        {item.notes && <p className="break-words">{item.notes}</p>}
      </div>
      {admin && (
        <div className="flex gap-2">
          {item.state === 'monitored' && write('Catatan')}
          {item.state === 'recorded' && write('Ubah')}
          {item.state === 'unrecorded' && write('Catat perangkat')}
          {item.state === 'recorded' && (
            <Button size="sm" variant="outline" onClick={() => onEdit({ kind: 'delete-address', item })}>
              <Trash2 aria-hidden /> Hapus
            </Button>
          )}
        </div>
      )}
    </div>
  )
}

function AddressTable({ items, onSelect }: { items: IpAddress[]; onSelect: (address: string) => void }) {
  return (
    <Table>
      <TableHeader>
        <TableRow>
          <TableHead>IP</TableHead>
          <TableHead>Perangkat</TableHead>
          <TableHead>Jenis</TableHead>
          <TableHead>Lokasi</TableHead>
          <TableHead>Status</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {items.map((item) => (
          <TableRow key={item.address}>
            <TableCell>
              <button
                type="button"
                className="cursor-pointer font-medium tabular-nums hover:underline"
                onClick={() => onSelect(item.address)}
              >
                {item.address}
              </button>
            </TableCell>
            <TableCell className="max-w-80 whitespace-normal">
              <span className={item.name ? undefined : 'text-muted-foreground'}>{addressName(item)}</span>
              {(item.notes ?? (!item.name && item.mac)) && (
                <span className="block text-xs break-words text-muted-foreground">{item.notes ?? item.mac}</span>
              )}
            </TableCell>
            <TableCell>{item.kind ?? '-'}</TableCell>
            <TableCell>{item.pop_name ?? '-'}</TableCell>
            <TableCell>
              <AddressBadge item={item} />
            </TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  )
}
