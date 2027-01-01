import { BookText, ChevronDown, Globe, type LucideIcon, Plug, Radar, Router, Server } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { Link } from 'react-router'

import { Heartbeat } from '@/components/heartbeat'
import { CertificateBadge, ServiceBadge } from '@/components/status'
import { Card } from '@/components/ui/card'
import type { ProbeKind, Service, ServiceKind } from '@/lib/api'
import { ago, latency } from '@/lib/format'
import { loss, percent, serviceTarget } from '@/lib/services'

const ICON: Record<Exclude<ServiceKind, 'netwatch'> | ProbeKind, LucideIcon> = {
  http: Globe,
  https: Globe,
  tcp: Plug,
  ping: Radar,
  simple: Radar,
  icmp: Radar,
  dns: BookText,
  other: Router,
}
/** Judul kolom dan barisnya harus memakai susunan yang sama. */
const COLUMNS = '@4xl:grid-cols-[minmax(0,14rem)_minmax(0,1fr)_4.5rem_4rem_4.5rem_4.5rem_9rem]'
const CLOSED_KEY = 'nms-services-closed:'

interface Origin {
  id: string
  name: string
  router: boolean
  services: Service[]
}

const isDown = ({ enabled, status }: Service) => enabled && status === 'down'

/** Dikelompokkan menurut tempat pemeriksaannya. Yang sedang terganggu lebih dulu, lalu server NMS, lalu tiap router. */
function origins(services: Service[]): Origin[] {
  const found = new Map<string, Origin>()
  for (const service of services) {
    const id = service.device_id ?? 'nms'
    const origin = found.get(id)
    if (origin) origin.services.push(service)
    else found.set(id, { id, name: service.device_name ?? 'server NMS', router: id !== 'nms', services: [service] })
  }
  const down = (origin: Origin) => Number(origin.services.some(isDown))
  return [...found.values()].sort(
    (a, b) => down(b) - down(a) || Number(a.router) - Number(b.router) || a.name.localeCompare(b.name, 'id'),
  )
}

/** Satu baris per layanan, supaya puluhan tujuan tetap terbaca sekali lihat. */
export function ServiceList({ services }: { services: Service[] }) {
  return (
    <div className="space-y-4">
      {origins(services).map((origin) => (
        <OriginPanel key={origin.id} origin={origin} />
      ))}
    </div>
  )
}

function OriginPanel({ origin: { id, name, router, services } }: { origin: Origin }) {
  const [open, setOpen] = useState(() => localStorage.getItem(CLOSED_KEY + id) === null)
  const Icon = router ? Router : Server
  const active = services.filter((service) => service.enabled)
  const down = active.filter(isDown).length
  const up = active.filter((service) => service.status === 'up').length
  const paused = services.length - active.length
  const toggle = () => {
    if (open) localStorage.setItem(CLOSED_KEY + id, '1')
    else localStorage.removeItem(CLOSED_KEY + id)
    setOpen(!open)
  }
  return (
    <Card className="@container gap-0 py-0">
      <h2>
        <button
          type="button"
          aria-expanded={open}
          onClick={toggle}
          className="flex w-full cursor-pointer items-center gap-3 px-4 py-3 text-left outline-none hover:bg-accent/40 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
        >
          <Icon className="size-4 shrink-0 text-primary dark:text-blue-300" aria-hidden />
          <span className="min-w-0 flex-1 font-medium wrap-anywhere">Dicek dari {name}</span>
          <span className="flex shrink-0 gap-3 text-xs tabular-nums">
            {down > 0 && <span className="font-medium text-red-700 dark:text-red-300">{down} down</span>}
            {paused > 0 && <span className="text-muted-foreground">{paused} dijeda</span>}
            <span className="text-muted-foreground">
              {up} dari {active.length} up
            </span>
          </span>
          <ChevronDown
            className={`size-4 shrink-0 text-muted-foreground transition-transform ${open ? '' : '-rotate-90'}`}
            aria-hidden
          />
        </button>
      </h2>
      {open && (
        <>
          <div
            className={`hidden gap-x-4 border-t bg-muted/30 px-4 py-1.5 text-xs text-muted-foreground @4xl:grid ${COLUMNS}`}
            aria-hidden
          >
            <span>Layanan</span>
            <span>Pemeriksaan terakhir</span>
            <span className="text-right">Respons</span>
            <span className="text-right">{router && 'Loss'}</span>
            <span className="text-right">24 jam</span>
            <span className="text-right">30 hari</span>
            <span className="text-right">Status</span>
          </div>
          <ul className="divide-y border-t">
            {services.map((service) => (
              <Row key={service.id} service={service} />
            ))}
          </ul>
        </>
      )}
    </Card>
  )
}

/** Nama kembar diberi nama router saat dibuat; di dalam kelompok router itu sendiri tidak perlu diulang. */
function shortName({ name, device_name }: Service): string {
  const suffix = ` (${device_name})`
  return name.endsWith(suffix) ? name.slice(0, -suffix.length) : name
}

/** Di layar sempit: nama dan status di atas, riwayat dan dua angka terpenting di bawahnya. */
function Row({ service }: { service: Service }) {
  const Icon = ICON[service.kind === 'netwatch' ? (service.probe_kind ?? 'other') : service.kind]
  const target = serviceTarget(service)
  const href = `/services/${service.id}`
  return (
    <li
      className={`relative grid grid-cols-[minmax(0,1fr)_auto_auto] items-center gap-x-4 gap-y-1 px-4 py-2 hover:bg-accent/40 ${COLUMNS} ${isDown(service) ? 'bg-red-500/5' : ''}`}
    >
      <div className="order-1 col-span-2 flex min-w-0 items-center gap-3 @4xl:col-span-1">
        <Icon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
        <div className="min-w-0">
          {/* Seluruh baris bisa diklik lewat tautan ini. */}
          <Link
            to={href}
            className="font-medium wrap-anywhere outline-none after:absolute after:inset-0 focus-visible:after:ring-2 focus-visible:after:ring-ring focus-visible:after:ring-inset"
          >
            {shortName(service)}
          </Link>
          <p className="truncate text-xs text-muted-foreground" title={target}>
            {target}
          </p>
          <CertificateBadge service={service} />
        </div>
      </div>
      {/* Di atas tautan baris, supaya keterangan tiap balok tetap muncul saat ditunjuk. */}
      <Link to={href} tabIndex={-1} className="relative order-3 block @4xl:order-1">
        <Heartbeat beats={service.recent} slots={50} />
      </Link>
      <Value label="Respons" className="order-4 min-w-14 font-medium @4xl:order-1">
        {latency(service.last_latency_ms)}
      </Value>
      <Value label="Packet loss" className="order-1 hidden @4xl:block">
        {service.kind === 'netwatch' && loss(service.last_loss_percent)}
      </Value>
      <Value label="24 jam" className="order-5 text-muted-foreground @4xl:order-1">
        {percent(service.uptime_24h)}
      </Value>
      <Value label="30 hari" className="order-1 hidden text-muted-foreground @4xl:block">
        {percent(service.uptime_30d)}
      </Value>
      <div className="order-2 flex min-w-17 justify-end @4xl:order-1">
        <ServiceBadge service={service} />
      </div>
      {service.enabled && service.last_error && (
        <p className="order-6 col-span-full text-xs wrap-anywhere text-red-700 dark:text-red-300">
          {service.last_error}
          {service.status === 'down' && <span className="text-muted-foreground"> ({ago(service.status_since)})</span>}
        </p>
      )}
    </li>
  )
}

function Value({ label, className, children }: { label: string; className: string; children: ReactNode }) {
  return (
    <div className={`text-right text-sm tabular-nums ${className}`} title={label}>
      {children && <span className="sr-only">{label} </span>}
      {children}
    </div>
  )
}
