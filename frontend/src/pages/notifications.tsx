import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { MessageCircle, Pencil, Plus, RotateCw, Send, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { ChannelDialog } from '@/components/channel-dialog'
import { Confirm } from '@/components/confirm'
import { Pagination, SelectField } from '@/components/fields'
import { EmptyState, InlineError, QueryView } from '@/components/states'
import { DeliveryBadge, GOOD, HealthBadge } from '@/components/status'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, type Channel, type Delivery, type OutboxMessage, type Page } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { ago, stamp } from '@/lib/format'

const LIMIT = 25
const PROVIDER: Record<Channel['provider'], string> = { waha: 'WhatsApp', telegram: 'Telegram', shelly: 'Sirine' }
const STATUSES: { value: Delivery | 'all'; label: string }[] = [
  { value: 'all', label: 'Semua pesan' },
  { value: 'pending', label: 'Antre' },
  { value: 'sent', label: 'Terkirim' },
  { value: 'failed', label: 'Akan diulang' },
  { value: 'dead', label: 'Tidak terkirim' },
  { value: 'skipped', label: 'Dilewati' },
]

type Editing = { kind: 'form'; channel?: Channel } | { kind: 'delete' | 'test'; channel: Channel }

export function NotificationsPage() {
  const { admin } = usePermissions()
  const [adding, setAdding] = useState(false)
  return (
    <>
      <div className="flex items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">Notifikasi</h1>
        {admin && (
          <Button onClick={() => setAdding(true)}>
            <Plus aria-hidden /> Tambah kanal
          </Button>
        )}
      </div>
      <Channels />
      <History />
      {adding && <ChannelDialog onClose={() => setAdding(false)} />}
    </>
  )
}

function Channels() {
  const { admin } = usePermissions()
  const client = useQueryClient()
  const [editing, setEditing] = useState<Editing>()
  const close = () => setEditing(undefined)
  const query = useQuery({
    queryKey: ['notifications', 'channels'],
    queryFn: async () => (await api.get<Page<Channel>>('/notifications/channels')).data,
  })
  const refresh = () => client.invalidateQueries({ queryKey: ['notifications'] })
  const remove = useMutation({
    mutationFn: (id: string) => api.delete(`/notifications/channels/${id}`),
    onSuccess: async () => {
      await refresh()
      close()
    },
  })
  const test = useMutation({
    mutationFn: (channel: Channel) => api.post('/notifications/test', { channel_id: channel.id }),
    onSuccess: async () => {
      await refresh()
      close()
    },
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Kanal</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        {test.isSuccess && (
          <p role="status" className={`mb-3 rounded-lg border p-3 text-sm ${GOOD}`}>
            Uji masuk antrean. Hasilnya tampil di riwayat di bawah.
          </p>
        )}
        <QueryView query={query}>
          {({ items }) =>
            items.length === 0 ? (
              <EmptyState icon={MessageCircle} title="Belum ada kanal notifikasi">
                Tanpa kanal, gangguan hanya terlihat di halaman ini dan tidak dikirim ke grup.
              </EmptyState>
            ) : (
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Kanal</TableHead>
                    <TableHead>Tujuan</TableHead>
                    <TableHead>Gateway</TableHead>
                    {admin && <TableHead className="text-right">Tindakan</TableHead>}
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {items.map((channel) => (
                    <TableRow key={channel.id}>
                      <TableCell>
                        <span className="font-medium">{channel.name}</span>
                        <span className="block text-xs text-muted-foreground">
                          {[
                            PROVIDER[channel.provider],
                            channel.is_fallback && 'cadangan',
                            channel.from_env && 'diatur lewat .env',
                            channel.siren && `berbunyi ${channel.siren.seconds} detik`,
                            channel.siren?.quiet_from &&
                              `tenang ${channel.siren.quiet_from}-${channel.siren.quiet_to}`,
                          ]
                            .filter(Boolean)
                            .join(', ')}
                        </span>
                      </TableCell>
                      <TableCell>{channel.target}</TableCell>
                      <TableCell className="whitespace-normal">
                        {channel.enabled ? <HealthBadge ok={channel.healthy} /> : 'Nonaktif'}
                        <span className="block text-xs text-muted-foreground">
                          {channel.healthy === false && channel.health_detail}
                          {channel.healthy && `diperiksa ${ago(channel.health_checked_at)}`}
                        </span>
                      </TableCell>
                      {admin && (
                        <TableCell className="space-x-1 text-right">
                          <Button
                            size="sm"
                            variant="outline"
                            disabled={!channel.enabled}
                            onClick={() => {
                              test.reset()
                              setEditing({ kind: 'test', channel })
                            }}
                          >
                            <Send aria-hidden /> Uji
                          </Button>
                          {!channel.from_env && (
                            <>
                              <Button
                                size="icon-sm"
                                variant="ghost"
                                aria-label={`Ubah ${channel.name}`}
                                onClick={() => setEditing({ kind: 'form', channel })}
                              >
                                <Pencil aria-hidden />
                              </Button>
                              <Button
                                size="icon-sm"
                                variant="ghost"
                                aria-label={`Hapus ${channel.name}`}
                                onClick={() => {
                                  remove.reset()
                                  setEditing({ kind: 'delete', channel })
                                }}
                              >
                                <Trash2 aria-hidden />
                              </Button>
                            </>
                          )}
                        </TableCell>
                      )}
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            )
          }
        </QueryView>
      </CardContent>
      {editing?.kind === 'form' && editing.channel && (
        <ChannelDialog channel={editing.channel} onClose={close} />
      )}
      {editing?.kind === 'test' && (
        <Confirm
          title={editing.channel.siren ? `Bunyikan ${editing.channel.name}?` : `Kirim pesan uji ke ${editing.channel.name}?`}
          action={editing.channel.siren ? 'Bunyikan' : 'Kirim pesan uji'}
          pending={test.isPending}
          error={test.error}
          onConfirm={() => test.mutate(editing.channel)}
          onClose={close}
        >
          {editing.channel.siren
            ? 'Sirine benar-benar berbunyi sekitar 3 detik, juga di jam tenang.'
            : `Pesan ini benar-benar masuk ke ${editing.channel.target} dan terlihat semua anggotanya.`}
        </Confirm>
      )}
      {editing?.kind === 'delete' && (
        <Confirm
          title={`Hapus ${editing.channel.name}?`}
          action="Hapus kanal"
          pending={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate(editing.channel.id)}
          onClose={close}
        >
          Riwayat pesan kanal ini ikut terhapus, dan pesan yang masih antre tidak dikirim.
        </Confirm>
      )}
    </Card>
  )
}

function History() {
  const client = useQueryClient()
  const [status, setStatus] = useState<Delivery | 'all'>('all')
  const [offset, setOffset] = useState(0)
  const query = useQuery({
    queryKey: ['notifications', 'outbox', status, offset],
    placeholderData: keepPreviousData,
    queryFn: async () => {
      const params = { limit: LIMIT, offset, ...(status !== 'all' && { status }) }
      return (await api.get<Page<OutboxMessage>>('/notifications/outbox', { params })).data
    },
  })
  const retry = useMutation({
    mutationFn: (id: number) => api.post(`/notifications/outbox/${id}/retry`),
    onSettled: () => client.invalidateQueries({ queryKey: ['notifications'] }),
  })
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Riwayat pengiriman</h2>
        </CardTitle>
      </CardHeader>
      <CardContent className="space-y-3">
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
        <InlineError error={retry.error} />
        <QueryView query={query}>
          {({ items, total }) =>
            items.length === 0 ? (
              <EmptyState title="Tidak ada pesan" />
            ) : (
              <>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Dibuat</TableHead>
                      <TableHead>Pesan</TableHead>
                      <TableHead>Status</TableHead>
                      <TableHead className="text-right">Tindakan</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {items.map((message) => (
                      <TableRow key={message.id}>
                        <TableCell className="align-top tabular-nums">
                          {stamp(message.created_at)}
                          <span className="block text-xs text-muted-foreground">{message.channel_name}</span>
                        </TableCell>
                        <TableCell className="max-w-md align-top break-words whitespace-pre-wrap">
                          {message.text ?? '-'}
                        </TableCell>
                        <TableCell className="max-w-56 align-top whitespace-normal">
                          <DeliveryBadge status={message.status} />
                          <span className="block text-xs break-words text-muted-foreground">
                            {message.status === 'sent' ? stamp(message.sent_at) : message.last_error}
                          </span>
                        </TableCell>
                        <TableCell className="text-right align-top">
                          {(message.status === 'failed' || message.status === 'dead') && (
                            <Button
                              size="sm"
                              variant="outline"
                              disabled={retry.isPending}
                              onClick={() => retry.mutate(message.id)}
                            >
                              <RotateCw aria-hidden /> Kirim ulang
                            </Button>
                          )}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
                <Pagination offset={offset} limit={LIMIT} total={total} onChange={setOffset} />
              </>
            )
          }
        </QueryView>
      </CardContent>
    </Card>
  )
}
