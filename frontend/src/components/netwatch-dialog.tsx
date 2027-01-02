import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Check, CircleCheck, Plus } from 'lucide-react'
import { useState } from 'react'

import { CopyButton } from '@/components/copy-button'
import { SelectField } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { InlineError, QueryView } from '@/components/states'
import { ServiceBadge } from '@/components/status'
import { Button } from '@/components/ui/button'
import { api, errorMessage, fieldErrors, type NetwatchProbe, type NetwatchRouter } from '@/lib/api'
import { probeTarget } from '@/lib/services'

/**
 * Bukan ping: di router yang internetnya putus lalu tersambung lagi, Netwatch jenis `icmp` pernah tetap down sampai
 * dinyalakan ulang, padahal ping manualnya lancar. Cek port membuat koneksi baru tiap kali.
 * `https-get` juga tidak dipakai: ada laporan CPU router naik terus karenanya.
 */
const PORT = 'type=tcp-conn port=443 interval=10s'

/** Cek port di RouterOS 7.25.3 hanya menerima alamat IP, jadi domainnya dicari dulu. */
const TARGETS: { name: string; former?: string; probe: string }[] = [
  { name: 'TikTok', probe: `host=[:resolve www.tiktok.com] ${PORT}` },
  { name: 'YouTube', probe: `host=[:resolve www.youtube.com] ${PORT}` },
  { name: 'Instagram', probe: `host=[:resolve www.instagram.com] ${PORT}` },
  // Namanya dulu "Meta" di contoh perintah.
  { name: 'Facebook', former: 'Meta', probe: `host=[:resolve facebook.com] ${PORT}` },
  { name: 'WhatsApp', probe: `host=[:resolve web.whatsapp.com] ${PORT}` },
  { name: 'Google DNS', probe: `host=8.8.8.8 ${PORT}` },
  { name: 'Cloudflare DNS', probe: `host=1.1.1.1 ${PORT}` },
  { name: 'Cari nama di DNS', probe: 'host=google.com type=dns dns-server=8.8.8.8 interval=10s' },
]

/** Pilih Netwatch yang sudah ada di MikroTik untuk dipantau. */
export function NetwatchDialog({ onClose }: { onClose: () => void }) {
  const client = useQueryClient()
  const [chosen, setChosen] = useState<string>()
  const [keys, setKeys] = useState<string[]>([])
  const query = useQuery({
    queryKey: ['netwatch'],
    // Netwatch yang baru dibuat di MikroTik muncul tanpa menutup jendela ini.
    refetchInterval: 5000,
    queryFn: async () => (await api.get<NetwatchRouter[]>('/netwatch')).data,
  })
  const router = query.data?.find((r) => r.id === chosen) ?? query.data?.[0]
  const picked = router?.probes.filter((p) => keys.includes(p.key) && available(p)).map((p) => p.key) ?? []
  const waiting = router?.probes.filter(({ service_id }) => service_id === null) ?? []
  const save = useMutation({
    mutationFn: () => api.post('/services/netwatch', { device_id: router?.id, keys: picked }),
    onSuccess: async () => {
      await Promise.all(
        [['services'], ['summary'], ['netwatch']].map((queryKey) => client.invalidateQueries({ queryKey })),
      )
      onClose()
    },
  })
  return (
    <FormDialog
      title="Pantau dari MikroTik"
      description="Tujuan ini diperiksa MikroTik lewat Netwatch, jadi yang terlihat adalah internet di router itu, bukan di server NMS."
      save={save}
      action={picked.length > 1 ? `Pantau ${picked.length} tujuan` : 'Pantau'}
      ready={picked.length > 0}
      onClose={onClose}
    >
      <QueryView query={query}>
        {(routers) =>
          !router ? (
            <p className="text-sm text-muted-foreground">
              Belum ada MikroTik. Tambahkan routernya di menu Perangkat, lalu tunggu statusnya Up.
            </p>
          ) : (
            <>
              <SelectField
                label="MikroTik"
                value={router.id}
                options={routers.map(({ id, name }) => ({ value: id, label: name }))}
                onChange={(id) => {
                  setChosen(id)
                  setKeys([])
                }}
              />
              {router.probes.length === 0 ? (
                <p className="text-sm">
                  Belum ada Netwatch yang terbaca di router ini. RouterOS harus 7.25 ke atas.
                </p>
              ) : (
                <Watched probes={router.probes.filter(({ service_id }) => service_id !== null)} />
              )}
              {waiting.length > 0 && (
                <fieldset className="space-y-2">
                  <legend className="mb-1.5 text-sm font-medium">Pilih yang mau dipantau</legend>
                  {waiting.map((probe) => (
                    <Choice
                      key={probe.key}
                      probe={probe}
                      checked={picked.includes(probe.key)}
                      onChange={(checked) =>
                        setKeys(checked ? [...keys, probe.key] : keys.filter((key) => key !== probe.key))
                      }
                    />
                  ))}
                </fieldset>
              )}
              <AddTargets key={router.id} router={router} />
            </>
          )
        }
      </QueryView>
      {Object.keys(fieldErrors(save.error)).length > 0 && (
        <InlineError error={new Error(Object.values(fieldErrors(save.error))[0] ?? errorMessage(save.error))} />
      )}
    </FormDialog>
  )
}

/** Tujuan siap pakai yang belum ada di router ini. NMS tidak menulis ke MikroTik, jadi perintahnya ditempel pengguna. */
function AddTargets({ router }: { router: NetwatchRouter }) {
  const [skipped, setSkipped] = useState<string[]>([])
  const missing = TARGETS.filter(({ name, former }) => !router.probes.some(({ key }) => key === name || key === former))
  const wanted = missing.filter(({ name }) => !skipped.includes(name))
  const commands = wanted.map(({ name, probe }) => `/tool netwatch add name="${name}" ${probe}`).join('\n')
  if (missing.length === 0) return null
  return (
    <section className="space-y-3 rounded-lg border bg-muted/30 p-3 text-sm">
      <div>
        <h3 className="font-medium">Tambah tujuan di {router.name}</h3>
        <p className="text-xs text-muted-foreground">
          Salin perintahnya ke terminal {router.name}. Sekitar 15 detik kemudian tujuannya muncul di daftar untuk dipilih.
        </p>
      </div>
      <div className="flex flex-wrap gap-2">
        {missing.map(({ name }) => {
          const on = !skipped.includes(name)
          return (
            <Button
              key={name}
              type="button"
              size="sm"
              variant={on ? 'secondary' : 'outline'}
              aria-pressed={on}
              className={on ? '' : 'text-muted-foreground'}
              onClick={() => setSkipped(on ? [...skipped, name] : skipped.filter((other) => other !== name))}
            >
              {on ? <Check aria-hidden /> : <Plus aria-hidden />} {name}
            </Button>
          )
        })}
      </div>
      {wanted.length > 0 && (
        <>
          <details>
            <summary className="cursor-pointer text-xs text-muted-foreground">Lihat perintahnya</summary>
            <pre className="mt-2 max-h-48 overflow-auto rounded-lg border bg-muted/50 p-3 text-xs whitespace-pre">
              {commands}
            </pre>
          </details>
          {/* `key`: tulisan "Tersalin" tidak boleh bertahan setelah pilihannya berubah. */}
          <CopyButton key={commands} text={commands} label={`Salin perintah (${wanted.length} tujuan)`} />
        </>
      )}
    </section>
  )
}

const available = (probe: NetwatchProbe) => !probe.ambiguous && probe.service_id === null

function Watched({ probes }: { probes: NetwatchProbe[] }) {
  if (probes.length === 0) return null
  return (
    <p className="flex items-start gap-2 text-sm text-muted-foreground">
      <CircleCheck className="mt-0.5 size-4 shrink-0 text-green-700 dark:text-green-400" aria-hidden />
      <span className="wrap-anywhere">Sudah dipantau: {probes.map(({ key }) => key).join(', ')}</span>
    </p>
  )
}

function Choice({
  probe,
  checked,
  onChange,
}: {
  probe: NetwatchProbe
  checked: boolean
  onChange: (checked: boolean) => void
}) {
  const enabled = available(probe)
  const note = probe.ambiguous && 'Ada beberapa Netwatch dengan nama ini. Beri nama berbeda di MikroTik.'
  return (
    <label
      className={`flex items-center gap-3 rounded-lg border p-3 text-sm ${enabled ? 'cursor-pointer hover:bg-accent/50' : 'opacity-60'}`}
    >
      <input
        type="checkbox"
        className="size-4 shrink-0 accent-primary"
        checked={checked}
        disabled={!enabled}
        onChange={(event) => onChange(event.target.checked)}
      />
      <span className="min-w-0 flex-1">
        <span className="block font-medium wrap-anywhere">{probe.key}</span>
        <span className="block text-xs wrap-anywhere text-muted-foreground">
          {probeTarget(probe.kind, probe.host)}
          {note && ` · ${note}`}
        </span>
      </span>
      <ServiceBadge service={{ status: probe.status, enabled: true, last_error: null }} />
    </label>
  )
}
