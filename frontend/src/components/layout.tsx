import { useMutation, useQueryClient } from '@tanstack/react-query'
import {
  Bell,
  Cable,
  ChartNoAxesColumn,
  Download,
  Globe,
  LayoutDashboard,
  LogOut,
  type LucideIcon,
  MapPin,
  MapPinned,
  MessageCircle,
  Network,
  ScrollText,
  ShieldCheck,
  Users,
  Wifi,
  WifiOff,
  Zap,
} from 'lucide-react'
import { Suspense } from 'react'
import { NavLink, Outlet } from 'react-router'

import { Brand, ThemeToggle } from '@/components/brand'
import { InlineError, LoadingRows } from '@/components/states'
import { Button } from '@/components/ui/button'
import { api } from '@/lib/api'
import { useAuth, usePermissions } from '@/lib/auth'
import { useSummary } from '@/lib/summary'
import { useUpdate } from '@/lib/update'
import { LIVE, useLive, useLiveUpdates } from '@/lib/live'

const LINKS = [
  { to: '/', label: 'Dashboard', icon: LayoutDashboard },
  { to: '/links', label: 'Jalur', icon: Cable },
  { to: '/devices', label: 'Perangkat', icon: Network },
  { to: '/services', label: 'Layanan', icon: Globe },
  { to: '/optics', label: 'Redaman', icon: Zap },
  { to: '/logs', label: 'Log', icon: ScrollText },
  { to: '/alerts', label: 'Alert', icon: Bell },
  { to: '/notifications', label: 'Notifikasi', icon: MessageCircle, needs: 'operate' },
  { to: '/reports', label: 'Laporan', icon: ChartNoAxesColumn },
  { to: '/pops', label: 'POP', icon: MapPin, needs: 'admin' },
  { to: '/addresses', label: 'Alamat IP', icon: MapPinned, needs: 'operate' },
  { to: '/vpn', label: 'VPN / Site', icon: ShieldCheck, needs: 'admin' },
  { to: '/users', label: 'Pengguna', icon: Users, needs: 'admin' },
  { to: '/update', label: 'Pembaruan', icon: Download, needs: 'admin' },
] as const satisfies readonly { to: string; label: string; icon: LucideIcon; needs?: 'admin' | 'operate' }[]

export function Layout() {
  useLiveUpdates(useQueryClient())
  const live = useLive((s) => s.status)
  const permissions = usePermissions()
  const user = useAuth((s) => s.user)
  const signOut = useAuth((s) => s.signOut)
  // Bila server tidak terjangkau, cookie belum dihapus, jadi jangan berpura-pura sudah keluar.
  const logout = useMutation({ mutationFn: () => api.post('/auth/logout'), onSuccess: signOut })
  const counts = useSummary().data?.active_alerts
  const alerts = counts ? counts.critical + counts.warning + counts.info : 0
  const update = useUpdate(permissions.admin).data
  const outdated = Boolean(update?.current && update.latest && update.current !== update.latest)
  const Signal = live === 'open' ? Wifi : WifiOff

  return (
    <div className="flex min-h-svh flex-col bg-background md:flex-row">
      {/* Selalu gelap, di kedua tema. */}
      <aside className="dark flex shrink-0 flex-col gap-2 border-b bg-background p-3 text-foreground md:sticky md:top-0 md:h-svh md:w-64 md:border-r md:border-b-0">
        <div className="flex items-center justify-between px-2 pb-1 md:pt-1 md:pb-4">
          <Brand />
          <span role="status" className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <Signal className={`size-3.5 ${live === 'open' ? 'text-green-400' : ''}`} aria-hidden />
            {LIVE[live]}
          </span>
        </div>
        <nav aria-label="Utama" className="flex gap-1 overflow-x-auto md:flex-col">
          {LINKS.filter((link) => !('needs' in link) || permissions[link.needs]).map(({ to, label, icon: Icon }) => (
            <NavLink
              key={to}
              to={to}
              end={to === '/'}
              className="flex items-center gap-2.5 rounded-lg px-3 py-2 text-sm whitespace-nowrap text-muted-foreground transition-colors hover:bg-muted hover:text-foreground aria-[current=page]:bg-primary aria-[current=page]:font-medium aria-[current=page]:text-primary-foreground"
            >
              <Icon className="size-4" aria-hidden />
              {label}
              {to === '/alerts' && alerts > 0 && (
                <span
                  aria-label={`${alerts} aktif`}
                  className={`ml-auto rounded-full px-1.5 text-xs leading-5 font-medium text-white ${counts?.critical ? 'bg-red-700' : 'bg-slate-600'}`}
                >
                  {alerts}
                </span>
              )}
              {to === '/update' && outdated && (
                <span className="ml-auto rounded-full bg-green-700 px-1.5 text-xs leading-5 font-medium text-white">
                  Baru
                </span>
              )}
            </NavLink>
          ))}
        </nav>
        <div className="flex items-center justify-between gap-1 px-2 md:mt-auto md:border-t md:pt-3">
          <div className="mr-auto min-w-0 text-sm">
            <p className="truncate">{user?.username}</p>
            <p className="text-xs text-muted-foreground">{user?.role}</p>
          </div>
          <ThemeToggle />
          <Button
            variant="ghost"
            size="icon"
            aria-label="Keluar"
            title="Keluar"
            disabled={logout.isPending}
            onClick={() => logout.mutate()}
          >
            <LogOut aria-hidden />
          </Button>
        </div>
        <InlineError error={logout.error} />
      </aside>
      <main className="mx-auto w-full max-w-6xl min-w-0 flex-1 space-y-5 p-4 has-data-wide:max-w-[120rem] md:p-8">
        <Suspense fallback={<LoadingRows />}>
          <Outlet />
        </Suspense>
      </main>
    </div>
  )
}
