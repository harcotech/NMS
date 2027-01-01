import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import { FormDialog } from '@/components/form-dialog'
import { QueryView } from '@/components/states'
import { api, type OpticsNormal } from '@/lib/api'
import { dbm } from '@/lib/format'
import { unsuggestedNote } from '@/lib/optics-limits'

/** Isi batas semua port yang belum diatur dari nilai normalnya. Batas yang sudah ada tidak diubah. */
export function AutoLimitsDialog({ onClose }: { onClose: () => void }) {
  const client = useQueryClient()
  // Yang dicatat hanya yang dikeluarkan, supaya port lain tetap terpilih saat daftarnya dimuat.
  const [skipped, setSkipped] = useState<string[]>([])
  const query = useQuery({
    queryKey: ['optics-normals'],
    gcTime: 0,
    queryFn: async () => (await api.get<OpticsNormal[]>('/optics/normals')).data,
  })
  const open = query.data?.filter((port) => !port.has_limits) ?? []
  const kept = (query.data?.length ?? 0) - open.length
  const chosen = open.filter((port) => port.suggestion && !skipped.includes(port.interface_id))
  const refresh = () =>
    Promise.all(
      [['optics'], ['optics-normals'], ['device']].map((queryKey) => client.invalidateQueries({ queryKey })),
    )
  const save = useMutation({
    mutationFn: async () => {
      for (const port of chosen) await api.patch(`/interfaces/${port.interface_id}/optics`, port.suggestion)
    },
    onSuccess: async () => {
      await refresh()
      onClose()
    },
    // Sebagian bisa sudah tersimpan; daftarnya harus menunjukkan yang tersisa saja.
    onError: refresh,
  })
  return (
    <FormDialog
      title="Isi batas otomatis"
      description="Dihitung dari RX normal tiap port, yaitu nilai tengah 7 hari terakhir: peringatan saat turun 3 dB, kritis saat turun 6 dB atau sudah di batas terima SFP biasa."
      save={save}
      action={chosen.length > 0 ? `Isi ${chosen.length} port` : 'Isi'}
      ready={chosen.length > 0}
      onClose={onClose}
    >
      <QueryView query={query}>
        {(ports) => (
          <>
            {open.length === 0 ? (
              <p className="text-sm">
                {ports.length === 0
                  ? 'Belum ada SFP yang melaporkan redaman.'
                  : 'Semua port sudah punya batas. Ubah satu per satu lewat Atur batas.'}
              </p>
            ) : (
              <fieldset className="space-y-2">
                <legend className="mb-1.5 text-sm font-medium">Port yang belum punya batas</legend>
                {open.map((port) => (
                  <Choice
                    key={port.interface_id}
                    port={port}
                    checked={chosen.includes(port)}
                    onChange={(checked) =>
                      setSkipped(
                        checked
                          ? skipped.filter((id) => id !== port.interface_id)
                          : [...skipped, port.interface_id],
                      )
                    }
                  />
                ))}
              </fieldset>
            )}
            {open.length > 0 && (
              <p className="text-xs text-muted-foreground">
                Pastikan jalurnya sedang normal. Port yang sudah lama redup akan dianggap normal.
                {kept > 0 && ` ${kept} port lain sudah punya batas dan tidak diubah.`}
              </p>
            )}
          </>
        )}
      </QueryView>
    </FormDialog>
  )
}

function Choice({
  port,
  checked,
  onChange,
}: {
  port: OpticsNormal
  checked: boolean
  onChange: (checked: boolean) => void
}) {
  const { suggestion } = port
  const alerts = suggestion && port.rx_power_dbm != null && port.rx_power_dbm <= suggestion.rx_warn_low_dbm
  return (
    <label
      className={`flex items-center gap-3 rounded-lg border p-3 text-sm ${suggestion ? 'cursor-pointer hover:bg-accent/50' : ''}`}
    >
      <input
        type="checkbox"
        className="size-4 shrink-0 accent-primary"
        checked={checked}
        disabled={!suggestion}
        onChange={(event) => onChange(event.target.checked)}
      />
      <span className="min-w-0 flex-1">
        <span className="block font-medium wrap-anywhere">
          {port.device_name} · {port.port}
          {port.if_alias && ` (${port.if_alias})`}
        </span>
        <span className="block text-xs text-muted-foreground tabular-nums">
          {suggestion
            ? `Normal ${dbm(port.normal_dbm)} · sekarang ${dbm(port.rx_power_dbm)}`
            : unsuggestedNote(port)}
        </span>
        {suggestion && (
          <span className="block text-xs tabular-nums">
            Peringatan {dbm(suggestion.rx_warn_low_dbm)} · Kritis {dbm(suggestion.rx_crit_low_dbm)}
          </span>
        )}
        {alerts && (
          <span className="block text-xs text-amber-700 dark:text-amber-400">
            Sekarang sudah di bawah batas ini, jadi alert dibuat pada pembacaan berikutnya.
          </span>
        )}
      </span>
    </label>
  )
}
