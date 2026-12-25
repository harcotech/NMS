import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { CircleAlert, Copy, KeyRound, Pencil, Plus, Router, ShieldCheck, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { Confirm } from '@/components/confirm'
import { TextField, Toggle } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { EmptyState, InlineError, LoadingRows, QueryView } from '@/components/states'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { api, fieldErrors, type Page, type VpnConfig, type VpnPeer, type VpnServer } from '@/lib/api'
import { ago, bytes, stamp } from '@/lib/format'

type Editing =
  | { kind: 'server'; server: VpnServer }
  | { kind: 'form'; peer?: VpnPeer }
  | { kind: 'config' | 'renew' | 'delete'; peer: VpnPeer }

/** WebSocket hanya mengabarkan perubahan status, bukan statistik. */
const REFRESH_MS = 15_000

export function VpnPage() {
  const client = useQueryClient()
  const [editing, setEditing] = useState<Editing>()
  const close = () => setEditing(undefined)
  const server = useQuery({
    queryKey: ['vpn', 'server'],
    refetchInterval: REFRESH_MS,
    queryFn: async () => (await api.get<VpnServer>('/vpn/server')).data,
  })
  const peers = useQuery({
    queryKey: ['vpn', 'peers'],
    refetchInterval: REFRESH_MS,
    queryFn: async () => (await api.get<Page<VpnPeer>>('/vpn/peers')).data,
  })
  const done = async () => {
    await client.invalidateQueries({ queryKey: ['vpn'] })
    close()
  }
  const remove = useMutation({ mutationFn: (id: string) => api.delete(`/vpn/peers/${id}`), onSuccess: done })
  const renew = useMutation({
    mutationFn: (id: string) => api.patch(`/vpn/peers/${id}`, { regenerate_keys: true }),
    onSuccess: done,
  })
  const ready = Boolean(server.data?.endpoint_host)
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">VPN / Site</h1>
        <Button onClick={() => setEditing({ kind: 'form' })}>
          <Plus aria-hidden /> Tambah site
        </Button>
      </div>
      <Card className="p-4">
        <QueryView query={server} loading={<LoadingRows rows={2} />}>
          {(data) => <ServerPanel server={data} onEdit={() => setEditing({ kind: 'server', server: data })} />}
        </QueryView>
      </Card>
      <QueryView query={peers}>
        {({ items }) =>
          items.length === 0 ? (
            <Card>
              <EmptyState icon={Router} title="Belum ada site">
                Tambahkan site, lalu pasang config-nya di router MikroTik atau Linux di lokasi switch.
              </EmptyState>
            </Card>
          ) : (
            <ul className="grid gap-4 md:grid-cols-2">
              {items.map((peer) => (
                <li key={peer.id}>
                  <PeerCard
                    peer={peer}
                    ready={ready}
                    onAction={(kind) => {
                      remove.reset()
                      renew.reset()
                      setEditing({ kind, peer })
                    }}
                  />
                </li>
              ))}
            </ul>
          )
        }
      </QueryView>
      {editing?.kind === 'server' && <ServerDialog server={editing.server} onClose={close} />}
      {editing?.kind === 'form' && <PeerDialog {...(editing.peer && { peer: editing.peer })} onClose={close} />}
      {editing?.kind === 'config' && <ConfigDialog peer={editing.peer} onClose={close} />}
      {editing?.kind === 'renew' && (
        <Confirm
          title={`Ganti kunci ${editing.peer.name}?`}
          action="Ganti kunci"
          pending={renew.isPending}
          error={renew.error}
          onConfirm={() => renew.mutate(editing.peer.id)}
          onClose={close}
        >
          Site ini langsung terputus sampai config yang baru dipasang di routernya.
        </Confirm>
      )}
      {editing?.kind === 'delete' && (
        <Confirm
          title={`Hapus ${editing.peer.name}?`}
          action="Hapus site"
          pending={remove.isPending}
          error={remove.error}
          onConfirm={() => remove.mutate(editing.peer.id)}
          onClose={close}
        >
          Perangkat di jaringan site ini tidak bisa dipantau lagi. Data perangkatnya tidak ikut terhapus.
        </Confirm>
      )}
    </>
  )
}

const GATEWAY: Record<string, { label: string; tone: string }> = {
  ok: { label: 'Berjalan', tone: 'bg-green-700 text-white' },
  degraded: { label: 'Bermasalah', tone: 'bg-amber-700 text-white' },
  down: { label: 'Mati', tone: 'bg-red-700 text-white' },
}

function ServerPanel({ server, onEdit }: { server: VpnServer; onEdit: () => void }) {
  const gateway = server.gateway_status ? GATEWAY[server.gateway_status] : undefined
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-3">
        <span className="rounded-lg bg-accent p-2 text-primary dark:text-blue-300">
          <ShieldCheck className="size-5" aria-hidden />
        </span>
        <h2 className="font-medium">Server VPN</h2>
        {gateway ? (
          <Badge className={gateway.tone}>{gateway.label}</Badge>
        ) : (
          <Badge variant="outline">Belum diaktifkan</Badge>
        )}
        <Button size="sm" variant="outline" className="ml-auto" onClick={onEdit}>
          <Pencil aria-hidden /> Alamat publik
        </Button>
      </div>
      <dl className="grid grid-cols-1 gap-x-4 gap-y-3 sm:grid-cols-3">
        <Fact label="Alamat publik">
          {server.endpoint_host ? `${server.endpoint_host}:${server.listen_port}/udp` : 'Belum diisi'}
        </Fact>
        <Fact label="Alamat NMS di VPN">{server.server_ip}</Fact>
        <Fact label="Jaringan terowongan">{server.tunnel_cidr}</Fact>
        <div className="min-w-0 sm:col-span-3">
          <dt className="text-xs text-muted-foreground">Public key</dt>
          <dd className="flex items-center gap-1">
            <code className="text-xs wrap-anywhere">{server.public_key}</code>
            <CopyButton text={server.public_key} label="Salin public key" icon />
          </dd>
        </div>
      </dl>
      {!server.endpoint_host && <Notice>Isi alamat publik server dulu, supaya config site bisa dibuat.</Notice>}
      {!gateway && (
        <Notice>
          Gateway VPN belum pernah berjalan. Aktifkan di server dengan{' '}
          <code className="wrap-anywhere">sudo bash /opt/nms/deploy.sh vpn</code>.
        </Notice>
      )}
      {server.gateway_status === 'down' && (
        <Notice>Gateway tidak memberi tanda sejak {stamp(server.gateway_seen_at)}. Status site bisa sudah usang.</Notice>
      )}
      {server.problems.map((problem) => (
        <Notice key={problem}>{problem}</Notice>
      ))}
    </div>
  )
}

function PeerCard({
  peer,
  ready,
  onAction,
}: {
  peer: VpnPeer
  ready: boolean
  onAction: (kind: 'form' | 'config' | 'renew' | 'delete') => void
}) {
  const accent = peer.connected
    ? 'border-l-green-600 dark:border-l-green-500'
    : peer.enabled && peer.last_handshake_at
      ? 'border-l-red-600 dark:border-l-red-500'
      : 'border-l-muted-foreground/40'
  return (
    <Card className={`h-full gap-0 border-l-3 py-0 ${accent}`}>
      <div className="flex items-start gap-3 p-4">
        <span className="rounded-lg bg-accent p-2 text-primary dark:text-blue-300">
          <Router className="size-5" aria-hidden />
        </span>
        <div className="min-w-0 flex-1 space-y-2">
          <h2 className="font-medium wrap-anywhere">{peer.name}</h2>
          <PeerBadge peer={peer} />
        </div>
        <Button size="icon-sm" variant="ghost" aria-label={`Ubah ${peer.name}`} onClick={() => onAction('form')}>
          <Pencil aria-hidden />
        </Button>
        <Button size="icon-sm" variant="ghost" aria-label={`Hapus ${peer.name}`} onClick={() => onAction('delete')}>
          <Trash2 aria-hidden />
        </Button>
      </div>
      <dl className="grid flex-1 grid-cols-2 content-start gap-x-4 gap-y-3 px-4 pb-4">
        <Fact label="IP terowongan">{peer.tunnel_ip}</Fact>
        <Fact label="Handshake terakhir">{ago(peer.last_handshake_at)}</Fact>
        <Fact label="Jaringan site">{peer.allowed_subnets.join(', ') || '-'}</Fact>
        <Fact label="RX / TX server">
          {bytes(peer.rx_bytes)} / {bytes(peer.tx_bytes)}
        </Fact>
      </dl>
      <div className="flex flex-wrap items-center gap-2 border-t bg-muted/50 px-4 py-2.5 text-xs">
        <span className="min-w-0 flex-1 text-muted-foreground">
          {peer.config_exported_at
            ? `Config diambil ${peer.config_exported_by ?? 'pengguna terhapus'}, ${stamp(peer.config_exported_at)}`
            : 'Config belum pernah diambil'}
        </span>
        <Button size="sm" variant="outline" onClick={() => onAction('renew')}>
          <KeyRound aria-hidden /> Ganti kunci
        </Button>
        <Button size="sm" disabled={!ready} onClick={() => onAction('config')}>
          Config
        </Button>
      </div>
    </Card>
  )
}

function PeerBadge({ peer }: { peer: VpnPeer }) {
  if (!peer.enabled) return <Badge variant="outline">Nonaktif</Badge>
  if (peer.connected) return <Badge className="bg-green-700 text-white">Terhubung</Badge>
  if (!peer.last_handshake_at) return <Badge variant="outline">Belum pernah terhubung</Badge>
  return <Badge className="bg-red-700 text-white">Terputus</Badge>
}

function ServerDialog({ server, onClose }: { server: VpnServer; onClose: () => void }) {
  const client = useQueryClient()
  const [host, setHost] = useState(server.endpoint_host ?? window.location.hostname)
  const save = useMutation({
    mutationFn: () => api.patch('/vpn/server', { endpoint_host: host.trim() }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['vpn'] })
      onClose()
    },
  })
  return (
    <FormDialog
      title="Alamat publik server"
      description="Alamat yang dihubungi router di setiap site. Site yang sudah terpasang tidak ikut berubah."
      save={save}
      onClose={onClose}
    >
      <TextField
        label="IP publik atau nama domain"
        required
        maxLength={253}
        value={host}
        error={fieldErrors(save.error).endpoint_host}
        hint={`Router menghubungi UDP ${server.listen_port}. Domain harus mengarah langsung ke server, tanpa proxy.`}
        onChange={(e) => setHost(e.target.value)}
      />
    </FormDialog>
  )
}

function PeerDialog({ peer, onClose }: { peer?: VpnPeer; onClose: () => void }) {
  const client = useQueryClient()
  const [name, setName] = useState(peer?.name ?? '')
  const [subnets, setSubnets] = useState(peer?.allowed_subnets.join(', ') ?? '')
  const [enabled, setEnabled] = useState(peer?.enabled ?? true)
  const [publicKey, setPublicKey] = useState('')
  const save = useMutation({
    mutationFn: () => {
      const key = publicKey.trim()
      const body = {
        name: name.trim(),
        allowed_subnets: subnets.split(/[\s,]+/).filter(Boolean),
        enabled,
        ...(key && { public_key: key }),
      }
      return peer ? api.patch(`/vpn/peers/${peer.id}`, body) : api.post('/vpn/peers', body)
    },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: ['vpn'] })
      onClose()
    },
  })
  const errors = fieldErrors(save.error)
  return (
    <FormDialog
      title={peer ? `Ubah ${peer.name}` : 'Tambah site'}
      description="Satu site adalah satu router di lokasi switch."
      save={save}
      onClose={onClose}
    >
      <TextField
        label="Nama site"
        required
        maxLength={64}
        placeholder="POP Pamah"
        value={name}
        error={errors.name}
        onChange={(e) => setName(e.target.value)}
      />
      <TextField
        label="Jaringan switch"
        placeholder="192.168.10.0/24"
        value={subnets}
        error={errors.allowed_subnets}
        hint="Pisahkan dengan koma. Bila diubah, ambil config lagi dan sesuaikan aturan di routernya."
        onChange={(e) => setSubnets(e.target.value)}
      />
      <TextField
        label="Public key site (opsional)"
        value={publicKey}
        error={errors.public_key}
        hint={
          peer
            ? 'Isi hanya untuk mengganti kunci. Site terputus sampai kuncinya cocok.'
            : 'Kosongkan supaya NMS membuat kuncinya. Isi bila router membuat kuncinya sendiri.'
        }
        onChange={(e) => setPublicKey(e.target.value)}
      />
      <Toggle label="Aktif" checked={enabled} onChange={setEnabled} />
    </FormDialog>
  )
}

const FORMATS = [
  { value: 'mikrotik', label: 'MikroTik v7' },
  { value: 'wg', label: 'Linux / .conf' },
] as const

function ConfigDialog({ peer, onClose }: { peer: VpnPeer; onClose: () => void }) {
  const [format, setFormat] = useState<VpnConfig['format']>('mikrotik')
  const query = useQuery({
    queryKey: ['vpn-config', peer.id, format],
    // Berisi kunci: tidak disimpan setelah ditutup, dan tidak diambil ulang sendiri.
    gcTime: 0,
    staleTime: Infinity,
    refetchInterval: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    queryFn: async () =>
      (await api.get<VpnConfig>(`/vpn/peers/${peer.id}/config`, { params: { format } })).data,
  })
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[90svh] grid-cols-[minmax(0,1fr)] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>Config {peer.name}</DialogTitle>
          <DialogDescription>
            Rahasia: berisi kunci VPN. Jangan dikirim lewat chat. Setiap pengambilan dicatat.
          </DialogDescription>
        </DialogHeader>
        <div role="tablist" aria-label="Format config" className="flex gap-1 rounded-lg bg-muted p-1">
          {FORMATS.map(({ value, label }) => (
            <button
              key={value}
              type="button"
              role="tab"
              id={`tab-${value}`}
              aria-selected={format === value}
              aria-controls="vpn-config"
              onClick={() => setFormat(value)}
              className="flex-1 rounded-md px-3 py-1.5 text-sm text-muted-foreground aria-selected:bg-background aria-selected:font-medium aria-selected:text-foreground aria-selected:shadow-sm"
            >
              {label}
            </button>
          ))}
        </div>
        <div role="tabpanel" id="vpn-config" aria-labelledby={`tab-${format}`} className="space-y-3">
          <QueryView query={query}>
            {(config) => (
              <>
                {!config.has_private_key && (
                  <Notice>
                    NMS tidak menyimpan kunci privat site ini. Kunci yang dibuat NMS dihapus setelah site tersambung.
                    Untuk router baru, pakai <strong>Ganti kunci</strong>.
                  </Notice>
                )}
                <pre className="max-h-80 overflow-auto rounded-lg border bg-muted/50 p-3 text-xs whitespace-pre">
                  {config.content}
                </pre>
                <CopyButton text={config.content} label="Salin config" />
              </>
            )}
          </QueryView>
        </div>
      </DialogContent>
    </Dialog>
  )
}

function CopyButton({ text, label, icon = false }: { text: string; label: string; icon?: boolean }) {
  const copy = useMutation({
    mutationFn: async () => {
      // Tidak ada di halaman tanpa HTTPS.
      if (!navigator.clipboard) throw new Error('Browser menolak menyalin. Pilih teksnya lalu tekan Ctrl+C.')
      await navigator.clipboard.writeText(text)
    },
  })
  const status = copy.isSuccess ? 'Tersalin' : label
  return (
    <>
      <Button
        type="button"
        size={icon ? 'icon-sm' : 'default'}
        variant={icon ? 'ghost' : 'default'}
        aria-label={status}
        title={status}
        onClick={() => copy.mutate()}
      >
        <Copy aria-hidden />
        {!icon && status}
      </Button>
      <InlineError error={copy.error} />
    </>
  )
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="min-w-0">
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className="wrap-anywhere tabular-nums">{children}</dd>
    </div>
  )
}

function Notice({ children }: { children: ReactNode }) {
  return (
    <p className="flex items-start gap-2 rounded-lg border border-amber-600/40 bg-amber-500/10 p-3 text-sm">
      <CircleAlert className="mt-0.5 size-4 shrink-0 text-amber-700 dark:text-amber-400" aria-hidden />
      <span className="min-w-0">{children}</span>
    </p>
  )
}
