import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { Globe, type LucideIcon, Plug, Plus, Radar, Router } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { Link } from 'react-router'

import { Pagination } from '@/components/fields'
import { Heartbeat } from '@/components/heartbeat'
import { NetwatchDialog } from '@/components/netwatch-dialog'
import { ServiceDialog } from '@/components/service-dialog'
import { EmptyState, QueryView } from '@/components/states'
import { CertificateBadge, ServiceBadge } from '@/components/status'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { api, type Page, type Service, type ServiceKind } from '@/lib/api'
import { usePermissions } from '@/lib/auth'
import { ago, latency } from '@/lib/format'
import { endpoint, loss, percent } from '@/lib/services'

const LIMIT = 24
const ICON: Record<ServiceKind, LucideIcon> = { http: Globe, tcp: Plug, ping: Radar, netwatch: Router }

export function ServicesPage() {
  const { admin } = usePermissions()
  const [offset, setOffset] = useState(0)
  const [adding, setAdding] = useState<'service' | 'netwatch'>()
  const query = useQuery({
    queryKey: ['services', 'list', offset],
    placeholderData: keepPreviousData,
    queryFn: async () => (await api.get<Page<Service>>('/services', { params: { limit: LIMIT, offset } })).data,
  })
  return (
    <>
      <div className="flex items-center justify-between gap-2">
        <h1 className="text-2xl font-semibold tracking-tight">Layanan</h1>
        {admin && (
          <div className="flex flex-wrap justify-end gap-2">
            <Button variant="outline" onClick={() => setAdding('netwatch')}>
              <Router aria-hidden /> Dari MikroTik
            </Button>
            <Button onClick={() => setAdding('service')}>
              <Plus aria-hidden /> Tambah layanan
            </Button>
          </div>
        )}
      </div>
      <QueryView query={query}>
        {({ items, total }) =>
          items.length === 0 ? (
            <Card>
              <EmptyState icon={Globe} title="Belum ada layanan yang dipantau">
                {admin
                  ? 'Tambahkan website, port, atau alamat ping. Gangguannya dikirim ke grup WhatsApp yang sama.'
                  : 'Minta admin menambahkan layanan pertama.'}
              </EmptyState>
            </Card>
          ) : (
            <>
              <ul className="grid grid-cols-1 gap-4 lg:grid-cols-2">
                {items.map((service) => (
                  <li key={service.id}>
                    <ServiceCard service={service} />
                  </li>
                ))}
              </ul>
              <Pagination offset={offset} limit={LIMIT} total={total} onChange={setOffset} />
            </>
          )
        }
      </QueryView>
      {adding === 'service' && <ServiceDialog onClose={() => setAdding(undefined)} />}
      {adding === 'netwatch' && <NetwatchDialog onClose={() => setAdding(undefined)} />}
    </>
  )
}

function accent({ enabled, status }: Service): string {
  if (!enabled || status === 'unknown') return 'border-l-muted-foreground/40'
  return status === 'up' ? 'border-l-green-600 dark:border-l-green-500' : 'border-l-red-600 dark:border-l-red-500'
}

function ServiceCard({ service }: { service: Service }) {
  const Icon = ICON[service.kind]
  return (
    <Card className={`h-full gap-4 border-l-3 p-4 ${accent(service)}`}>
      <div className="flex items-start gap-3">
        <span className="rounded-lg bg-accent p-2 text-primary dark:text-blue-300">
          <Icon className="size-5" aria-hidden />
        </span>
        <div className="min-w-0 flex-1">
          <h2 className="font-medium wrap-anywhere">
            <Link to={`/services/${service.id}`} className="hover:underline">
              {service.name}
            </Link>
          </h2>
          <p className="truncate text-xs text-muted-foreground" title={endpoint(service)}>
            {endpoint(service)}
          </p>
        </div>
        <ServiceBadge service={service} />
      </div>
      <Heartbeat beats={service.recent} slots={30} />
      {service.enabled && service.last_error && (
        <p className="text-sm wrap-anywhere text-red-700 dark:text-red-300">
          {service.last_error}
          {service.status === 'down' && <span className="text-muted-foreground"> ({ago(service.status_since)})</span>}
        </p>
      )}
      <dl className="mt-auto grid grid-cols-3 gap-3 text-sm">
        <Fact label="24 jam">{percent(service.uptime_24h)}</Fact>
        {service.last_loss_percent == null ? (
          <Fact label="30 hari">{percent(service.uptime_30d)}</Fact>
        ) : (
          <Fact label="Packet loss">{loss(service.last_loss_percent)}</Fact>
        )}
        <Fact label="Respons">{latency(service.last_latency_ms)}</Fact>
      </dl>
      <CertificateBadge service={service} />
    </Card>
  )
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div>
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className="font-medium tabular-nums">{children}</dd>
    </div>
  )
}
