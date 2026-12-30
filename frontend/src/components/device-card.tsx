import { ArrowRight, MapPin, Network } from 'lucide-react'
import type { ReactNode } from 'react'
import { Link } from 'react-router'

import { HealthFigures } from '@/components/health-figures'
import { DeviceBadge, MaintenanceBadge } from '@/components/status'
import { Badge } from '@/components/ui/badge'
import { Card } from '@/components/ui/card'
import type { Device } from '@/lib/api'
import { address, ago, uptime } from '@/lib/format'
import { readings } from '@/lib/health'

function accent(device: Device): string {
  if (!device.enabled) return 'border-l-muted-foreground/40'
  if (device.maintenance_until) return 'border-l-amber-500'
  if (device.status === 'up') return 'border-l-green-600 dark:border-l-green-500'
  if (device.status === 'down') return 'border-l-red-600 dark:border-l-red-500'
  return 'border-l-muted-foreground/40'
}

export function DeviceCard({ device }: { device: Device }) {
  const url = `/devices/${device.id}`
  const type = [device.vendor, device.model].filter(Boolean).join(' ')
  return (
    <Card className={`h-full gap-0 border-l-3 py-0 ${accent(device)}`}>
      <div className="flex items-start gap-3 p-4">
        <span className="rounded-lg bg-accent p-2 text-primary dark:text-blue-300">
          <Network className="size-5" aria-hidden />
        </span>
        <div className="min-w-0 flex-1 space-y-2">
          <div>
            <h2 className="font-medium wrap-anywhere">
              <Link to={url} className="hover:underline">
                {device.name}
              </Link>
            </h2>
            <p className="text-xs text-muted-foreground wrap-anywhere">{type || 'Vendor belum diisi'}</p>
          </div>
          <div className="flex flex-wrap gap-1.5">
            <DeviceBadge device={device} />
            {device.pop_name && (
              <Badge variant="outline" className="max-w-full">
                <MapPin aria-hidden />
                <span className="sr-only">POP</span>
                <span className="truncate">{device.pop_name}</span>
              </Badge>
            )}
          </div>
        </div>
      </div>
      <dl className="grid flex-1 grid-cols-2 content-start gap-x-4 gap-y-3 px-4 pb-4">
        <Fact label="Alamat">{address(device)}</Fact>
        <Fact label="SNMP">{device.snmp.version}</Fact>
        <Fact label="Uptime">{uptime(device.sys_uptime_cs)}</Fact>
        <Fact label="Terakhir terlihat">{ago(device.last_seen_at)}</Fact>
      </dl>
      {readings(device.health).length > 0 && (
        <div className="border-t px-4 py-2.5">
          <HealthFigures health={device.health} />
        </div>
      )}
      <div className="flex flex-wrap items-center gap-2 border-t bg-muted/50 px-4 py-2.5 text-xs">
        <span className="text-muted-foreground">Polling tiap {device.poll_interval_sec} detik</span>
        <Link
          to={url}
          aria-label={`Detail ${device.name}`}
          className="ml-auto inline-flex items-center gap-1 py-1 font-medium text-primary hover:underline dark:text-blue-300"
        >
          Detail <ArrowRight className="size-3.5" aria-hidden />
        </Link>
        {device.maintenance_until && (
          <div className="w-full">
            <MaintenanceBadge until={device.maintenance_until} />
          </div>
        )}
      </div>
    </Card>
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
