import { Bug, CircleAlert, CircleCheck, CircleX, Info, type LucideIcon, TriangleAlert } from 'lucide-react'
import { Link } from 'react-router'

import { BAD, GOOD, PLAIN, WARN } from '@/components/status'
import { Badge } from '@/components/ui/badge'
import type { DeviceLog } from '@/lib/api'
import { clock, date, stamp } from '@/lib/format'
import { splitLog } from '@/lib/log-text'

interface Level {
  label: string
  icon?: LucideIcon
  badge: string
  /** Garis di tepi kiri baris. */
  edge: string
}

const ALARM = { icon: CircleAlert, badge: BAD, edge: 'border-l-red-500' }
/** Tingkat syslog, RFC 5424. */
const LEVELS: Level[] = [
  { label: 'Darurat', ...ALARM },
  { label: 'Siaga', ...ALARM },
  { label: 'Kritis', ...ALARM },
  { label: 'Error', ...ALARM, icon: CircleX },
  { label: 'Peringatan', icon: TriangleAlert, badge: WARN, edge: 'border-l-amber-500' },
  { label: 'Pemberitahuan', icon: Info, badge: PLAIN, edge: 'border-l-blue-500' },
  { label: 'Info', icon: Info, badge: PLAIN, edge: 'border-l-blue-500' },
  { label: 'Debug', icon: Bug, badge: PLAIN, edge: 'border-l-border' },
]
/** Banyak perangkat mencatat port putus hanya sebagai info, padahal itu yang dicari. */
const EVENTS: Record<NonNullable<DeviceLog['event']>, Level> = {
  link_down: { label: 'Port down', icon: CircleX, badge: BAD, edge: 'border-l-red-500' },
  link_up: { label: 'Port up', icon: CircleCheck, badge: GOOD, edge: 'border-l-green-500' },
}
/** Perintah sependek ini muat di samping kalimatnya. */
const INLINE = 60
const UNKNOWN: Level = { label: 'Tanpa tingkat', badge: PLAIN, edge: 'border-l-border' }

function level({ event, severity }: DeviceLog): Level {
  if (event) return EVENTS[event]
  return (severity != null && LEVELS[severity]) || UNKNOWN
}

/** `logs` dari yang paling lama, dikelompokkan per tanggal. `original` ikut menampilkan tulisan asli perangkat. */
export function LogList({ logs, original = false }: { logs: DeviceLog[]; original?: boolean }) {
  const days: { day: string; rows: DeviceLog[] }[] = []
  for (const log of logs) {
    const day = date(log.received_at)
    const last = days.at(-1)
    if (last?.day === day) last.rows.push(log)
    else days.push({ day, rows: [log] })
  }
  return days.map(({ day, rows }) => (
    <section key={day} aria-label={day}>
      <h2 className="sticky top-0 z-10 border-b bg-muted px-3 py-1 text-xs font-medium text-muted-foreground">{day}</h2>
      <ul className="divide-y">
        {rows.map((log) => (
          <Row key={log.id} log={log} original={original} />
        ))}
      </ul>
    </section>
  ))
}

function Row({ log, original }: { log: DeviceLog; original: boolean }) {
  const { label, icon: Icon, badge, edge } = level(log)
  const { topics, text, command, explained } = splitLog(log.message)
  const short = command && command.length <= INLINE ? command : null
  const tags = new Set(log.app_name ? [...topics, log.app_name] : topics)
  const place = [log.pop_name, log.source_ip].filter(Boolean).join(', ')
  return (
    <li
      className={`grid grid-cols-[auto_1fr] items-start gap-x-3 gap-y-1 border-l-4 px-3 py-2 text-sm hover:bg-accent/40 md:grid-cols-[6.5rem_9rem_11rem_1fr] ${edge}`}
    >
      <time
        dateTime={log.received_at}
        className="leading-5 text-muted-foreground tabular-nums"
        title={log.source_timestamp ? `Jam perangkat: ${stamp(log.source_timestamp)}` : undefined}
      >
        {clock(log.received_at)}
      </time>
      <span className="max-md:justify-self-end">
        <Badge variant="outline" className={badge}>
          {Icon && <Icon aria-hidden />}
          {label}
        </Badge>
      </span>
      <span className="min-w-0 leading-5 font-medium wrap-anywhere max-md:col-span-2" title={place}>
        {log.device_id ? (
          <Link to={`/devices/${log.device_id}`} className="hover:underline">
            {log.device_name}
          </Link>
        ) : (
          `${log.source_ip} (belum terdaftar)`
        )}
      </span>
      <div className="min-w-0 space-y-1 leading-5 max-md:col-span-2">
        <p className="wrap-anywhere whitespace-pre-wrap">
          {[...tags].map((tag) => (
            <span
              key={tag}
              className="mr-1.5 rounded bg-muted px-1.5 py-0.5 text-xs font-medium text-muted-foreground"
            >
              {tag}
            </span>
          ))}
          {text}
          {short && <code className="ml-1.5 rounded bg-muted/60 px-1.5 py-0.5 text-xs text-muted-foreground">{short}</code>}
        </p>
        {command && !short && (
          <code className="block rounded bg-muted/60 px-2 py-1 text-xs wrap-anywhere text-muted-foreground">
            {command}
          </code>
        )}
        {original && explained && (
          <p className="text-xs wrap-anywhere text-muted-foreground">Teks asli: {log.message}</p>
        )}
      </div>
    </li>
  )
}
