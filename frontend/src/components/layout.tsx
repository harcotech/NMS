import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Bell, ChartNoAxesColumn, LayoutDashboard, LogOut, Network, Users, Wifi, WifiOff } from 'lucide-react'
import { Suspense } from 'react'
import { NavLink, Outlet } from 'react-router'

import { InlineError, LoadingRows } from '@/components/states'
import { Button } from '@/components/ui/button'
import { api } from '@/lib/api'
import { useAuth, usePermissions } from '@/lib/auth'
import { type LiveStatus, useLive, useLiveUpdates } from '@/lib/live'

const LINKS = [
  { to: '/', label: 'Dashboard', icon: LayoutDashboard, admin: false },
  { to: '/devices', label: 'Perangkat', icon: Network, admin: false },
  { to: '/alerts', label: 'Alert', icon: Bell, admin: false },
  { to: '/reports', label: 'Laporan', icon: ChartNoAxesColumn, admin: false },
  { to: '/users', label: 'Pengguna', icon: Users, admin: true },
]

const LIVE: Record<LiveStatus, string> = {
  connecting: 'Menyambung...',
  open: 'Langsung',
  closed: 'Terputus',
}

export function Layout() {
  useLiveUpdates(useQueryClient())
  const live = useLive((s) => s.status)
  const { admin } = usePermissions()
  const user = useAuth((s) => s.user)
  const signOut = useAuth((s) => s.signOut)
  // Bila server tidak terjangkau, cookie belum dihapus, jadi jangan berpura-pura sudah keluar.
  const logout = useMutation({ mutationFn: () => api.post('/auth/logout'), onSuccess: signOut })
  const Signal = live === 'open' ? Wifi : WifiOff

  return (
    <div className="flex min-h-svh flex-col bg-muted/40 md:flex-row">
      <aside className="flex shrink-0 flex-col gap-1 border-b bg-background p-3 md:sticky md:top-0 md:h-svh md:w-52 md:border-r md:border-b-0">
        <div className="flex items-center justify-between px-2 pb-1 md:pb-3">
          <span className="font-semibold">NMS</span>
          <span role="status" className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <Signal className="size-3.5" aria-hidden />
            {LIVE[live]}
          </span>
        </div>
        <nav aria-label="Utama" className="flex gap-1 overflow-x-auto md:flex-col">
          {LINKS.filter((link) => admin || !link.admin).map(({ to, label, icon: Icon }) => (
            <NavLink
              key={to}
              to={to}
              end={to === '/'}
              className="flex items-center gap-2 rounded-md px-2 py-1.5 text-sm whitespace-nowrap hover:bg-muted aria-[current=page]:bg-muted aria-[current=page]:font-medium"
            >
              <Icon className="size-4" aria-hidden />
              {label}
            </NavLink>
          ))}
        </nav>
        <div className="flex items-center justify-between gap-2 px-2 md:mt-auto">
          <div className="min-w-0 text-sm">
            <p className="truncate">{user?.username}</p>
            <p className="text-xs text-muted-foreground">{user?.role}</p>
          </div>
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
      <main className="mx-auto w-full max-w-6xl min-w-0 flex-1 space-y-5 p-4 md:p-6">
        <Suspense fallback={<LoadingRows />}>
          <Outlet />
        </Suspense>
      </main>
    </div>
  )
}
