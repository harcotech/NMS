import { MapPin, Network } from 'lucide-react'
import { Link } from 'react-router'

import { HealthMeter } from '@/components/health-figures'
import { DeviceBadge, MaintenanceBadge } from '@/components/status'
import { Card } from '@/components/ui/card'
import type { Device } from '@/lib/api'
import { address, ago, uptime } from '@/lib/format'
import { readings } from '@/lib/health'

/** Yang normal dibuat tenang, supaya perangkat yang terganggu menonjol. */
function tone({ enabled, maintenance_until, status }: Device): { card: string; icon: string } {
  if (enabled && maintenance_until) {
    return { card: 'from-amber-500/10', icon: 'bg-amber-500/15 text-amber-700 dark:text-amber-300' }
  }
  if (enabled && status === 'down') {
    return { card: 'from-red-500/15 ring-red-500/30', icon: 'bg-red-500/15 text-red-700 dark:text-red-300' }
  }
  if (enabled && status === 'up') {
    return { card: 'from-transparent', icon: 'bg-green-500/15 text-green-700 dark:text-green-400' }
  }
  return { card: 'from-transparent', icon: 'bg-muted text-muted-foreground' }
}

/** Selama up yang penting lama menyalanya; selain itu, kapan terakhir terlihat. */
function since({ enabled, status, sys_uptime_cs, last_seen_at }: Device): string {
  // Dua satuan terbesar sudah cukup di sini, misalnya "9 hari 17 jam".
  if (enabled && status === 'up') return `Menyala ${uptime(sys_uptime_cs).split(' ').slice(0, 4).join(' ')}`
  return last_seen_at ? `Terlihat ${ago(last_seen_at)}` : 'Belum pernah terlihat'
}

export function DeviceCard({ device }: { device: Device }) {
  const type = [device.vendor, device.model].filter(Boolean).join(' ')
  const meters = readings(device.health)
  const { card, icon } = tone(device)
  return (
    <Card
      className={`relative h-full gap-4 bg-linear-to-br to-transparent to-60% px-4 transition-shadow hover:ring-foreground/25 ${card}`}
    >
      <div className="flex items-start gap-3">
        <span className={`rounded-lg p-2 ${icon}`}>
          <Network className="size-5" aria-hidden />
        </span>
        <div className="min-w-0 flex-1">
          <h2 className="font-medium wrap-anywhere">
            {/* Seluruh kartu bisa diklik lewat tautan ini. */}
            <Link
              to={`/devices/${device.id}`}
              className="outline-none after:absolute after:inset-0 after:rounded-xl focus-visible:after:ring-2 focus-visible:after:ring-ring"
            >
              {device.name}
            </Link>
          </h2>
          <p className="text-xs wrap-anywhere text-muted-foreground tabular-nums">
            {[address(device), type].filter(Boolean).join(' · ')}
          </p>
        </div>
        <DeviceBadge device={device} />
      </div>
      {meters.length > 0 && (
        <div className="grid auto-cols-fr grid-flow-col gap-3 sm:gap-4">
          {meters.map((reading) => (
            <HealthMeter key={reading.label} reading={reading} compact />
          ))}
        </div>
      )}
      {device.maintenance_until && <MaintenanceBadge until={device.maintenance_until} />}
      <div className="mt-auto flex items-center justify-between gap-3 text-xs text-muted-foreground">
        {device.pop_name && (
          <span className="flex min-w-0 items-center gap-1">
            <MapPin className="size-3.5 shrink-0" aria-hidden />
            <span className="sr-only">POP</span>
            <span className="truncate">{device.pop_name}</span>
          </span>
        )}
        <span className="ml-auto shrink-0 tabular-nums">{since(device)}</span>
      </div>
    </Card>
  )
}
