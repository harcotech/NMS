import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { CircleAlert, Power, PowerOff, TimerReset } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { Confirm } from '@/components/confirm'
import { CopyButton } from '@/components/copy-button'
import { InlineError, QueryView } from '@/components/states'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { api, type LinkSide, type NetworkLink, type OtdrAnswer, type OtdrSettings } from '@/lib/api'

interface Port {
  interface_id: string
  name: string
  device: string
}

function useRefresh() {
  const client = useQueryClient()
  return () =>
    Promise.all([['device'], ['links'], ['summary']].map((queryKey) => client.invalidateQueries({ queryKey })))
}

/** Tombol untuk satu port: matikan, atau bila sudah mati, nyalakan dan perpanjang. */
export function OtdrSwitch({ port, until }: { port: Port; until: string | null }) {
  const refresh = useRefresh()
  const [asking, setAsking] = useState(false)
  const path = `/interfaces/${port.interface_id}/otdr`
  const off = useMutation({
    mutationFn: async () => (await api.post<OtdrAnswer>(path)).data,
    // Gagal pun statusnya bisa berubah, misalnya bila worker menjawab terlambat.
    onSettled: refresh,
    onSuccess: (answer) => {
      if (answer.success) setAsking(false)
    },
  })
  const on = useMutation({
    mutationFn: async () => (await api.delete<OtdrAnswer>(path)).data,
    onSettled: refresh,
  })
  const busy = off.isPending || on.isPending
  const last = on.data ?? off.data
  return (
    <div className="space-y-1">
      <div className="flex flex-wrap gap-2">
        {until ? (
          <>
            <Button size="sm" disabled={busy} onClick={() => on.mutate()}>
              <Power aria-hidden /> {on.isPending ? 'Menyalakan...' : 'Nyalakan sekarang'}
            </Button>
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              title="Hitung ulang 60 menit dari sekarang"
              onClick={() => off.mutate()}
            >
              <TimerReset aria-hidden /> {off.isPending ? 'Memperpanjang...' : 'Perpanjang'}
            </Button>
          </>
        ) : (
          <Button
            size="sm"
            variant="outline"
            disabled={busy}
            onClick={() => {
              off.reset()
              on.reset()
              setAsking(true)
            }}
          >
            <PowerOff aria-hidden /> Matikan untuk OTDR
          </Button>
        )}
      </div>
      <InlineError error={on.error ?? (asking ? null : off.error)} />
      {last?.message && !asking && !busy && (
        <p className={`max-w-sm text-xs whitespace-normal ${last.success ? 'text-muted-foreground' : 'text-destructive'}`}>
          {last.message}
        </p>
      )}
      {asking && (
        <Confirm
          title={`Matikan ${port.name} di ${port.device}?`}
          action={off.isPending ? 'Mematikan...' : 'Matikan 60 menit'}
          pending={off.isPending}
          error={off.error}
          onConfirm={() => off.mutate()}
          onClose={() => setAsking(false)}
        >
          Semua trafik lewat port ini putus sampai dinyalakan lagi. MikroTik menyalakannya sendiri setelah 60 menit, juga
          bila NMS mati. Grup WhatsApp dikabari, dan notifikasi jalurnya ditahan selama itu.
          {off.data?.message && !off.isPending && (
            <span role="alert" className="mt-2 block text-destructive">
              {off.data.message}
            </span>
          )}
        </Confirm>
      )}
    </div>
  )
}

const place = (side: LinkSide) => side.pop_name ?? side.device_name
const portName = (side: LinkSide) => side.if_name ?? `#${side.if_index}`

/** Pengguna memilih tempat alatnya, bukan portnya: yang harus mati justru sumber cahaya di ujung lain. */
export function LinkOtdr({ link }: { link: NetworkLink }) {
  const off = [link.a, link.b].filter((side) => side.otdr_until)
  const [at, setAt] = useState<'a' | 'b'>()
  const far = at && (at === 'a' ? link.b : link.a)
  const shown = off.length > 0 ? off : far ? [far] : []
  return (
    <div className="space-y-4">
      {off.length === 0 && (
        <fieldset>
          <legend className="mb-2 text-sm">Alat OTDR dipasang di mana?</legend>
          <div className="flex flex-wrap gap-2">
            {(['a', 'b'] as const).map((side) => (
              <Button
                key={side}
                size="sm"
                variant={at === side ? 'default' : 'outline'}
                aria-pressed={at === side}
                onClick={() => setAt(side)}
              >
                {place(link[side])} ({link[side].device_name})
              </Button>
            ))}
          </div>
        </fieldset>
      )}
      {shown.map((side) => (
        <div key={side.interface_id} className="space-y-2 rounded-lg border p-3 text-sm">
          <p>
            {side.otdr_until ? 'Sedang dimatikan: ' : 'Yang dimatikan ujung seberangnya: '}
            <strong>
              {side.device_name} {portName(side)}
            </strong>{' '}
            di {place(side)}.
          </p>
          {side.otdr_allowed || side.otdr_until ? (
            <OtdrSwitch
              port={{ interface_id: side.interface_id, name: portName(side), device: side.device_name }}
              until={side.otdr_until}
            />
          ) : (
            <p className="text-muted-foreground">
              Port ini belum diizinkan. Admin mengaturnya di halaman {side.device_name}, tombol <strong>Atur OTDR</strong>.
            </p>
          )}
        </div>
      ))}
      {shown.length > 0 && <Safety />}
    </div>
  )
}

function Safety() {
  return (
    <Notice>
      <strong>Sebelum menyambung OTDR:</strong> lepas kabel dari SFP di tempat alat, lalu ukur kabelnya dengan power meter.
      Sambungkan hanya bila tidak ada cahaya. Lepas juga kabel di ujung seberang bila ada orang di sana, karena pulsa OTDR
      bisa merusak penerima SFP.
    </Notice>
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

const BLOCKED: Record<NonNullable<OtdrSettings['blocked']>, string> = {
  not_mikrotik: 'Hanya untuk MikroTik. Perangkat ini belum dikenali sebagai MikroTik lewat SNMP.',
  not_vpn:
    'Hanya untuk perangkat yang alamat IP-nya ada di jaringan site VPN, supaya perintahnya tidak pernah lewat internet.',
}

/** Admin memilih port yang boleh dimatikan, lalu menempel perintahnya di MikroTik. */
export function OtdrDialog({ device, onClose }: { device: { id: string; name: string }; onClose: () => void }) {
  const [step, setStep] = useState<'ports' | 'commands' | 'removed'>('ports')
  const query = useQuery({
    queryKey: ['device', device.id, 'otdr'],
    queryFn: async () => (await api.get<OtdrSettings>(`/devices/${device.id}/otdr`)).data,
  })
  const remove = useMutation({
    mutationFn: async () => (await api.delete<{ content: string }>(`/devices/${device.id}/otdr`)).data.content,
    // Hasilnya hanya untuk ditampilkan sekali.
    gcTime: 0,
    onSuccess: () => setStep('removed'),
  })
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[90svh] grid-cols-[minmax(0,1fr)] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>OTDR di {device.name}</DialogTitle>
          <DialogDescription>
            {step === 'ports'
              ? 'Pilih port yang boleh dimatikan sementara dari NMS. Port lain tetap tidak bisa disentuh.'
              : `Tempel di terminal MikroTik ${device.name}.`}
          </DialogDescription>
        </DialogHeader>
        {step === 'ports' && (
          <QueryView query={query}>
            {(settings) =>
              settings.blocked ? (
                <Notice>{BLOCKED[settings.blocked]}</Notice>
              ) : (
                <Ports
                  deviceId={device.id}
                  settings={settings}
                  onSaved={() => setStep('commands')}
                  removing={remove.isPending}
                  onRemove={() => remove.mutate()}
                />
              )
            }
          </QueryView>
        )}
        {step === 'commands' && <Commands deviceId={device.id} />}
        {step === 'removed' && remove.data && (
          <Script text={remove.data}>
            Izinnya sudah dicabut di NMS. Perintah ini menghapus akun dan skripnya dari MikroTik.
          </Script>
        )}
        <InlineError error={remove.error} />
      </DialogContent>
    </Dialog>
  )
}

function Ports({
  deviceId,
  settings,
  onSaved,
  removing,
  onRemove,
}: {
  deviceId: string
  settings: OtdrSettings
  onSaved: () => void
  removing: boolean
  onRemove: () => void
}) {
  const refresh = useRefresh()
  const [sure, setSure] = useState(false)
  const [chosen, setChosen] = useState(
    () => new Set(settings.ports.filter((port) => port.allowed).map((port) => port.interface_id)),
  )
  const save = useMutation({
    mutationFn: () => api.put(`/devices/${deviceId}/otdr`, { interface_ids: [...chosen] }),
    onSuccess: async () => {
      await refresh()
      onSaved()
    },
  })
  const toggle = (id: string, on: boolean) => {
    const next = new Set(chosen)
    if (on) next.add(id)
    else next.delete(id)
    setChosen(next)
  }
  const same = settings.ports.every((port) => port.allowed === chosen.has(port.interface_id))
  return (
    <>
      <ul className="max-h-72 divide-y overflow-y-auto rounded-lg border text-sm">
        {settings.ports.map((port) => (
          <li key={port.interface_id}>
            <label className="flex items-center gap-3 px-3 py-2">
              <input
                type="checkbox"
                className="size-4 shrink-0 accent-primary"
                checked={chosen.has(port.interface_id)}
                onChange={(event) => toggle(port.interface_id, event.target.checked)}
              />
              <span className="min-w-0">
                <span className="font-medium">{port.name}</span>
                {port.is_sfp && <span className="text-muted-foreground"> SFP</span>}
                {(port.link_name ?? port.alias) && (
                  <span className="block text-xs wrap-anywhere text-muted-foreground">
                    {port.link_name ? `Jalur ${port.link_name}` : port.alias}
                  </span>
                )}
              </span>
            </label>
          </li>
        ))}
      </ul>
      <Notice>
        Jangan pilih port menuju pelanggan atau server yang tidak boleh putus. Bila NMS menjangkau perangkat ini lewat port
        yang dimatikan, pemantauannya ikut hilang sampai port menyala lagi sendiri.
      </Notice>
      <InlineError error={save.error} />
      <DialogFooter>
        {settings.ready && (
          <Button
            variant="ghost"
            className="text-destructive sm:mr-auto"
            disabled={removing}
            onClick={() => (sure ? onRemove() : setSure(true))}
          >
            {sure ? 'Ya, cabut izin semua port' : 'Cabut izin'}
          </Button>
        )}
        {settings.ready && same && (
          <Button variant="outline" onClick={onSaved}>
            Lihat perintah
          </Button>
        )}
        <Button disabled={chosen.size === 0 || same || save.isPending} onClick={() => save.mutate()}>
          {save.isPending ? 'Menyimpan...' : 'Simpan, lalu lihat perintah'}
        </Button>
      </DialogFooter>
    </>
  )
}

function Commands({ deviceId }: { deviceId: string }) {
  const query = useQuery({
    queryKey: ['otdr-commands', deviceId],
    // Berisi kata sandi: tidak disimpan setelah ditutup, dan tidak diambil ulang sendiri.
    gcTime: 0,
    staleTime: Infinity,
    refetchInterval: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    queryFn: async () => (await api.get<{ content: string }>(`/devices/${deviceId}/otdr/commands`)).data.content,
  })
  return (
    <QueryView query={query}>
      {(content) => (
        <Script text={content}>
          Rahasia: berisi kata sandi, jangan dikirim lewat chat. Port baru bisa dimatikan setelah perintah ini ditempel.
          Tempel ulang setiap kali pilihan port diubah.
        </Script>
      )}
    </QueryView>
  )
}

function Script({ text, children }: { text: string; children: ReactNode }) {
  return (
    <div className="space-y-3">
      <Notice>{children}</Notice>
      <pre className="max-h-80 overflow-auto rounded-lg border bg-muted/50 p-3 text-xs whitespace-pre">{text}</pre>
      <CopyButton text={text} label="Salin perintah" />
    </div>
  )
}
