import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { CopyButton } from '@/components/copy-button'
import { SelectField } from '@/components/fields'
import { FormDialog } from '@/components/form-dialog'
import { InlineError, QueryView } from '@/components/states'
import { ServiceBadge } from '@/components/status'
import { api, errorMessage, fieldErrors, type NetwatchProbe, type NetwatchRouter } from '@/lib/api'
import { probeTarget } from '@/lib/services'

/** Diuji di RouterOS 7.25.3. Ping dan port di sana hanya menerima alamat IP, jadi domainnya dicari dulu. */
const COMMANDS = `/tool netwatch add name="Google DNS" host=8.8.8.8 type=icmp interval=10s thr-avg=150ms thr-loss-percent=30
/tool netwatch add name="Cloudflare DNS" host=1.1.1.1 type=icmp interval=10s thr-avg=150ms thr-loss-percent=30
/tool netwatch add name="Cari nama di DNS" host=google.com type=dns dns-server=8.8.8.8 interval=10s
/tool netwatch add name="Meta" host=[:resolve facebook.com] type=icmp interval=10s thr-avg=150ms thr-loss-percent=30
/tool netwatch add name="WhatsApp" host=[:resolve web.whatsapp.com] type=tcp-conn port=443 interval=10s`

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
                  Belum ada Netwatch yang terbaca di router ini. Jalankan perintah di bawah, lalu tunggu sekitar 15 detik.
                  RouterOS harus 7.25 ke atas.
                </p>
              ) : (
                <fieldset className="space-y-2">
                  <legend className="mb-1.5 text-sm font-medium">Netwatch di router ini</legend>
                  {router.probes.map((probe) => (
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
              <details open={router.probes.length === 0} className="text-sm">
                <summary className="cursor-pointer font-medium">Contoh perintah untuk terminal MikroTik</summary>
                <div className="mt-2 space-y-2">
                  <pre className="max-h-48 overflow-auto rounded-lg border bg-muted/50 p-3 text-xs whitespace-pre">
                    {COMMANDS}
                  </pre>
                  <CopyButton text={COMMANDS} label="Salin perintah" />
                </div>
              </details>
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

const available = (probe: NetwatchProbe) => !probe.ambiguous && probe.service_id === null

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
  const note = probe.ambiguous
    ? 'Ada beberapa Netwatch dengan nama ini. Beri nama berbeda di MikroTik.'
    : probe.service_id && 'Sudah dipantau'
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
