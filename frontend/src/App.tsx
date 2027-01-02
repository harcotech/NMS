import { QueryClientProvider } from '@tanstack/react-query'
import { lazy, Suspense, useEffect, useState } from 'react'
import { BrowserRouter, Navigate, Route, Routes } from 'react-router'

import { Layout } from '@/components/layout'
import { ErrorState } from '@/components/states'
import { refresh } from '@/lib/api'
import { useAuth, usePermissions } from '@/lib/auth'
import { createQueryClient } from '@/lib/live'
import { AlertsPage } from '@/pages/alerts'
import { DashboardPage } from '@/pages/dashboard'
import { DevicesPage } from '@/pages/devices'
import { LinkPage } from '@/pages/link'
import { LinksPage } from '@/pages/links'
import { LoginPage } from '@/pages/login'
import { LogsPage } from '@/pages/logs'
import { NotificationsPage } from '@/pages/notifications'
import { PopsPage } from '@/pages/pops'
import { ReportsPage } from '@/pages/reports'
import { UsersPage } from '@/pages/users'

// Jarang menjadi halaman pertama. Pustaka grafiknya dimuat terpisah lagi, di `series-card.tsx`.
const OpticsPage = lazy(() => import('@/pages/optics').then((m) => ({ default: m.OpticsPage })))
const VpnPage = lazy(() => import('@/pages/vpn').then((m) => ({ default: m.VpnPage })))
const AddressesPage = lazy(() => import('@/pages/addresses').then((m) => ({ default: m.AddressesPage })))
const TechnicianPage = lazy(() => import('@/pages/technician').then((m) => ({ default: m.TechnicianPage })))
const UpdatePage = lazy(() => import('@/pages/update').then((m) => ({ default: m.UpdatePage })))
const ServicesPage = lazy(() => import('@/pages/services').then((m) => ({ default: m.ServicesPage })))
const ServicePage = lazy(() => import('@/pages/service').then((m) => ({ default: m.ServicePage })))
const DevicePage = lazy(() => import('@/pages/device').then((m) => ({ default: m.DevicePage })))

export default function App() {
  const status = useAuth((s) => s.status)
  const userId = useAuth((s) => s.user?.id)
  const [error, setError] = useState<unknown>()

  useEffect(() => {
    refresh().catch(setError)
  }, [])
  const retry = () => {
    setError(undefined)
    refresh().catch(setError)
  }

  if (status === 'loading') {
    return (
      <main className="grid min-h-svh place-items-center p-6">
        {error ? <ErrorState error={error} onRetry={retry} /> : <p role="status">Memuat...</p>}
      </main>
    )
  }
  if (status === 'out') return <LoginPage />
  // `key` membuang cache data milik user sebelumnya.
  return <SignedIn key={userId} />
}

function SignedIn() {
  const [client] = useState(createQueryClient)
  const { admin, operate, technician } = usePermissions()
  if (technician) {
    return (
      <QueryClientProvider client={client}>
        <Suspense fallback={<p role="status">Memuat...</p>}>
          <TechnicianPage />
        </Suspense>
      </QueryClientProvider>
    )
  }
  return (
    <QueryClientProvider client={client}>
      <BrowserRouter>
        <Routes>
          <Route element={<Layout />}>
            <Route index element={<DashboardPage />} />
            <Route path="devices" element={<DevicesPage />} />
            <Route path="devices/:id" element={<DevicePage />} />
            <Route path="links" element={<LinksPage />} />
            <Route path="links/:id" element={<LinkPage />} />
            <Route path="services" element={<ServicesPage />} />
            <Route path="services/:id" element={<ServicePage />} />
            <Route path="optics" element={<OpticsPage />} />
            <Route path="logs" element={<LogsPage />} />
            <Route path="alerts" element={<AlertsPage />} />
            <Route path="reports" element={<ReportsPage />} />
            {operate && <Route path="notifications" element={<NotificationsPage />} />}
            {operate && <Route path="addresses" element={<AddressesPage />} />}
            {admin && <Route path="pops" element={<PopsPage />} />}
            {admin && <Route path="vpn" element={<VpnPage />} />}
            {admin && <Route path="update" element={<UpdatePage />} />}
            {admin && <Route path="users" element={<UsersPage />} />}
            <Route path="*" element={<Navigate to="/" replace />} />
          </Route>
        </Routes>
      </BrowserRouter>
    </QueryClientProvider>
  )
}
