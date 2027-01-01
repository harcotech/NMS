import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { CircleAlert, CircleCheck, CircleX, Power, PowerOff } from 'lucide-react'
import { type FormEvent, type ReactNode, useState } from 'react'

import { Confirm } from '@/components/confirm'
import { CopyButton } from '@/components/copy-button'
import { TextField } from '@/components/fields'
import { InlineError, QueryView } from '@/components/states'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { api, fieldErrors, type LinkSide, type NetworkLink, type PortAnswer, type PortControlSettings } from '@/lib/api'
import { stamp } from '@/lib/format'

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

/** Satu tombol untuk satu port: Disable, atau Enable bila sedang dimatikan dari NMS. */
export function PortSwitch({ port, offUntil }: { port: Port; offUntil: string | null }) {
  const refresh = useRefresh()
  const [asking, setAsking] = useState(false)
  const send = (action: 'disable' | 'enable') => ({
    mutationFn: async () => (await api.post<PortAnswer>(`/interfaces/${port.interface_id}/${action}`)).data,
    // Gagal pun statusnya bisa berubah, misalnya bila worker menjawab terlambat.
    onSettled: refresh,
  })
  const disable = useMutation({
    ...send('disable'),
    onSuccess: (answer) => {
      if (answer.success) setAsking(false)
    },
  })
  const enable = useMutation(send('enable'))
  const last = offUntil ? (enable.data ?? disable.data) : enable.data
  return (
    <div className="space-y-1">
      {offUntil ? (
        <Button size="sm" disabled={enable.isPending} onClick={() => enable.mutate()}>
          <Power aria-hidden /> {enable.isPending ? 'Menyalakan...' : 'Enable'}
        </Button>
      ) : (
        <Button
          size="sm"
          variant="outline"
          onClick={() => {
            disable.reset()
            enable.reset()
            setAsking(true)
          }}
        >
          <PowerOff aria-hidden /> Disable
        </Button>
      )}
      <InlineError error={enable.error} />
      {last?.message && !asking && !enable.isPending && (
        <p className={`max-w-sm text-xs whitespace-normal ${last.success ? 'text-muted-foreground' : 'text-destructive'}`}>
          {last.message}
        </p>
      )}
      {asking && (
        <Confirm
          title={`Matikan ${port.name} di ${port.device}?`}
          action={disable.isPending ? 'Mematikan...' : 'Disable'}
          pending={disable.isPending}
          error={disable.error}
          onConfirm={() => disable.mutate()}
          onClose={() => setAsking(false)}
        >
          Semua trafik lewat port ini putus sampai Anda menekan Enable. Bila lupa, perangkatnya menyalakan sendiri setelah 60
          menit. Grup WhatsApp dikabari, dan notifikasi jalurnya ditahan selama itu.
          {disable.data?.message && !disable.isPending && (
            <span role="alert" className="mt-2 block text-destructive">
              {disable.data.message}
            </span>
          )}
        </Confirm>
      )}
    </div>
  )
}

const controlled = (side: LinkSide) => side.controllable || side.off_until !== null

/** Tombol port di kedua ujung jalur. Kosong bila tidak ada yang diizinkan. */
export function LinkPorts({ link }: { link: NetworkLink }) {
  const sides = [link.a, link.b].filter(controlled)
  if (sides.length === 0) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2>Kontrol port</h2>
        </CardTitle>
      </CardHeader>
      <CardContent>
        <ul className="grid gap-3 sm:grid-cols-2">
          {sides.map((side) => {
            const name = side.if_name ?? `#${side.if_index}`
            return (
              <li key={side.interface_id} className="space-y-2 rounded-lg border p-3 text-sm">
                <p className="font-medium wrap-anywhere">
                  {side.device_name} {name}
                  {side.pop_name && <span className="block text-xs font-normal text-muted-foreground">{side.pop_name}</span>}
                </p>
                <PortSwitch
                  port={{ interface_id: side.interface_id, name, device: side.device_name }}
                  offUntil={side.off_until}
                />
              </li>
            )
          })}
        </ul>
      </CardContent>
    </Card>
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

const BLOCKED: Record<NonNullable<PortControlSettings['blocked']>, string> = {
  unsupported:
    'Baru MikroTik yang didukung, dan perangkat ini belum dikenali sebagai MikroTik lewat SNMP. Cisco, Huawei, dan Zyxel menyusul.',
  not_vpn:
    'Hanya untuk perangkat yang alamat IP-nya ada di jaringan site VPN, supaya password-nya tidak pernah lewat internet.',
}

/** Admin menyiapkan jalur, menyimpan login, lalu memilih port yang boleh dimatikan. */
export function PortControlDialog({ device, onClose }: { device: { id: string; name: string }; onClose: () => void }) {
  const query = useQuery({
    queryKey: ['device', device.id, 'port-control'],
    queryFn: async () => (await api.get<PortControlSettings>(`/devices/${device.id}/port-control`)).data,
    // Isian yang sedang diketik tidak boleh terganggu pembaruan berkala.
    refetchInterval: false,
  })
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[90svh] grid-cols-[minmax(0,1fr)] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>Kontrol port {device.name}</DialogTitle>
          <DialogDescription>
            NMS masuk ke perangkat ini lewat SSH, melalui MikroTik site, untuk menjalankan Disable dan Enable.
          </DialogDescription>
        </DialogHeader>
        <QueryView query={query}>
          {(settings) =>
            settings.blocked ? (
              <Notice>{BLOCKED[settings.blocked]}</Notice>
            ) : (
              <Steps device={device} settings={settings} />
            )
          }
        </QueryView>
      </DialogContent>
    </Dialog>
  )
}

function Steps({ device, settings }: { device: { id: string; name: string }; settings: PortControlSettings }) {
  const verified = settings.login?.verified ?? false
  return (
    <div className="space-y-5">
      <details open={!verified} className="group space-y-5">
        <summary className="cursor-pointer text-sm text-muted-foreground group-open:mb-4">
          Persiapan di MikroTik, cukup sekali
        </summary>
        <Step number={1} title="Buka jalur SSH di MikroTik site">
          <p>
            Tempel di terminal MikroTik yang tersambung ke VPN NMS. Cukup sekali untuk semua perangkat di site itu, dan hanya
            NMS yang bisa lewat.
          </p>
          <Script text={settings.site_commands ?? ''} label="Salin perintah site" />
        </Step>
        <Step number={2} title={`Buat user di ${device.name}`}>
          <p>
            Tempel di terminal {device.name}. Sesudahnya MikroTik meminta <strong>password</strong>: ketik password baru, lalu
            Enter.
          </p>
          <Script text={settings.user_commands ?? ''} label="Salin perintah user" />
        </Step>
      </details>
      <Step number={3} title="Simpan login di NMS">
        <LoginForm deviceId={device.id} login={settings.login} />
      </Step>
      <Step number={4} title="Pilih port yang boleh dimatikan">
        {verified ? (
          // Pilihan mulai dari yang tersimpan, juga setelah disimpan ulang.
          <Ports key={JSON.stringify(settings.ports)} deviceId={device.id} settings={settings} />
        ) : (
          <p className="text-muted-foreground">Muncul setelah login berhasil.</p>
        )}
      </Step>
    </div>
  )
}

function Step({ number, title, children }: { number: number; title: string; children: ReactNode }) {
  return (
    <section className="space-y-2 text-sm [&+&]:mt-5">
      <h3 className="font-medium">
        {number}. {title}
      </h3>
      {children}
    </section>
  )
}

function Script({ text, label }: { text: string; label: string }) {
  return (
    <div className="space-y-2">
      <pre className="max-h-40 overflow-auto rounded-lg border bg-muted/50 p-3 text-xs whitespace-pre">{text}</pre>
      <CopyButton text={text} label={label} />
    </div>
  )
}

function LoginForm({ deviceId, login }: { deviceId: string; login: PortControlSettings['login'] }) {
  const client = useQueryClient()
  const [editing, setEditing] = useState(false)
  const [username, setUsername] = useState(login?.username ?? 'nms')
  const [password, setPassword] = useState('')
  const path = `/devices/${deviceId}/port-control`
  const done = (settings: PortControlSettings) => {
    client.setQueryData(['device', deviceId, 'port-control'], settings)
  }
  const save = useMutation({
    mutationFn: async () => (await api.put<PortControlSettings>(`${path}/login`, { username, password })).data,
    onSuccess: (settings) => {
      done(settings)
      setPassword('')
      setEditing(false)
    },
  })
  const test = useMutation({
    mutationFn: async () => (await api.post<PortControlSettings>(`${path}/login/test`)).data,
    onSuccess: done,
  })
  const errors = fieldErrors(save.error)
  const busy = save.isPending || test.isPending
  const submit = (event: FormEvent) => {
    event.preventDefault()
    save.mutate()
  }
  return (
    <div className="space-y-3">
      {login?.tested_at && !busy && (
        <p
          role="status"
          className={`flex items-start gap-2 ${login.test_error ? 'text-destructive' : 'text-emerald-700 dark:text-emerald-400'}`}
        >
          {login.test_error ? (
            <CircleX className="mt-0.5 size-4 shrink-0" aria-hidden />
          ) : (
            <CircleCheck className="mt-0.5 size-4 shrink-0" aria-hidden />
          )}
          <span className="min-w-0 wrap-anywhere">
            {login.test_error ? `Gagal masuk: ${login.test_error}` : `Berhasil masuk sebagai ${login.username}`} (
            {stamp(login.tested_at)})
          </span>
        </p>
      )}
      {login?.verified && !editing ? (
        <div className="flex flex-wrap gap-2">
          <Button size="sm" variant="outline" disabled={busy} onClick={() => test.mutate()}>
            {test.isPending ? 'Menguji...' : 'Uji login'}
          </Button>
          <Button size="sm" variant="outline" disabled={busy} onClick={() => setEditing(true)}>
            Ganti login
          </Button>
        </div>
      ) : (
        <form onSubmit={submit} className="space-y-3">
          <div className="grid gap-3 sm:grid-cols-2">
            <TextField
              label="Username"
              value={username}
              error={errors.username}
              autoComplete="off"
              required
              onChange={(event) => setUsername(event.target.value)}
            />
            <TextField
              label="Password"
              type="password"
              value={password}
              error={errors.password}
              hint="Disimpan terenkripsi dan tidak pernah ditampilkan lagi."
              autoComplete="new-password"
              required
              onChange={(event) => setPassword(event.target.value)}
            />
          </div>
          <Button type="submit" disabled={busy}>
            {save.isPending ? 'Mencoba masuk...' : 'Simpan dan uji'}
          </Button>
        </form>
      )}
      <InlineError error={save.error ?? test.error} />
    </div>
  )
}

function Ports({ deviceId, settings }: { deviceId: string; settings: PortControlSettings }) {
  const client = useQueryClient()
  const refresh = useRefresh()
  const [sure, setSure] = useState(false)
  const [chosen, setChosen] = useState(
    () => new Set(settings.ports.filter((port) => port.controllable).map((port) => port.interface_id)),
  )
  const path = `/devices/${deviceId}/port-control`
  const save = useMutation({
    mutationFn: async () =>
      (await api.put<PortControlSettings>(`${path}/ports`, { interface_ids: [...chosen] })).data,
    onSuccess: async (saved) => {
      client.setQueryData(['device', deviceId, 'port-control'], saved)
      await refresh()
    },
  })
  const remove = useMutation({ mutationFn: () => api.delete(path), onSuccess: refresh })
  const toggle = (id: string, on: boolean) => {
    const next = new Set(chosen)
    if (on) next.add(id)
    else next.delete(id)
    setChosen(next)
  }
  const same = settings.ports.every((port) => port.controllable === chosen.has(port.interface_id))
  return (
    <div className="space-y-3">
      <ul className="max-h-64 divide-y overflow-y-auto rounded-lg border">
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
        Jangan pilih port yang menjadi jalan NMS ke perangkat ini, misalnya port ke MikroTik site. Bila port itu dimatikan,
        Enable dari NMS tidak sampai, dan semuanya putus sampai port menyala sendiri setelah {settings.minutes} menit.
      </Notice>
      <InlineError error={save.error ?? remove.error} />
      <div className="flex flex-wrap justify-between gap-2">
        <Button
          variant="ghost"
          className="text-destructive"
          disabled={remove.isPending}
          onClick={() => (sure ? remove.mutate() : setSure(true))}
        >
          {sure ? 'Ya, hapus login dan pilihan port' : 'Hapus login'}
        </Button>
        <Button disabled={same || save.isPending} onClick={() => save.mutate()}>
          {save.isPending ? 'Menyimpan...' : same ? 'Port tersimpan' : 'Simpan port'}
        </Button>
      </div>
    </div>
  )
}
