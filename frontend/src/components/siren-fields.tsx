import { TextField, Toggle } from '@/components/fields'
import type { Siren, SirenTrigger } from '@/lib/api'

const TRIGGERS: { value: SirenTrigger; label: string }[] = [
  { value: 'link_down', label: 'Jalur antar-switch putus' },
  { value: 'device_down', label: 'Perangkat mati' },
  { value: 'service_down', label: 'Layanan mati (website, port, ping, Netwatch)' },
  { value: 'interface_down', label: 'Interface yang dipantau down' },
]

/** Pengaturan yang hanya dimiliki kanal sirine. */
export function SirenFields({
  value,
  errors,
  onChange,
}: {
  value: Siren
  errors: Record<string, string>
  onChange: (value: Siren) => void
}) {
  const set = (change: Partial<Siren>) => onChange({ ...value, ...change })
  const quiet = value.quiet_from !== null
  return (
    <>
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField
          label="Lama bunyi (detik)"
          type="number"
          required
          min={5}
          max={120}
          value={value.seconds || ''}
          error={errors['siren.seconds']}
          onChange={(e) => set({ seconds: Number(e.target.value) })}
        />
        <TextField
          label="Nomor keluaran relay"
          type="number"
          required
          min={0}
          max={7}
          hint="0 untuk relay satu saluran"
          value={value.output}
          error={errors['siren.output']}
          onChange={(e) => set({ output: Number(e.target.value) })}
        />
      </div>
      <fieldset className="space-y-2">
        <legend className="mb-2 text-sm font-medium">Berbunyi saat</legend>
        {TRIGGERS.map((trigger) => (
          <Toggle
            key={trigger.value}
            label={trigger.label}
            checked={value.triggers.includes(trigger.value)}
            onChange={(on) =>
              set({
                triggers: on
                  ? [...value.triggers, trigger.value]
                  : value.triggers.filter((other) => other !== trigger.value),
              })
            }
          />
        ))}
        <p className="text-xs text-muted-foreground">
          Port milik jalur mengikuti pilihan jalur. Sirine tidak berbunyi saat pulih atau selama maintenance.
        </p>
      </fieldset>
      <Toggle
        label="Jam tenang"
        checked={quiet}
        onChange={(on) => set(on ? { quiet_from: '22:00', quiet_to: '06:00' } : { quiet_from: null, quiet_to: null })}
      />
      {quiet && (
        <div className="grid grid-cols-2 gap-4">
          <TextField
            label="Mulai"
            type="time"
            required
            value={value.quiet_from ?? ''}
            onChange={(e) => set({ quiet_from: e.target.value })}
          />
          <TextField
            label="Selesai"
            type="time"
            required
            value={value.quiet_to ?? ''}
            error={errors['siren.quiet_to']}
            onChange={(e) => set({ quiet_to: e.target.value })}
          />
        </div>
      )}
    </>
  )
}
