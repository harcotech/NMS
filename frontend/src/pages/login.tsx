import { QueryClient, QueryClientProvider, useMutation } from '@tanstack/react-query'
import { isAxiosError } from 'axios'
import { Activity, BellRing, ChartNoAxesColumn } from 'lucide-react'
import { type FormEvent, useState } from 'react'

import { Brand, ThemeToggle } from '@/components/brand'
import { TextField } from '@/components/fields'
import { InlineError } from '@/components/states'
import { Button } from '@/components/ui/button'
import { api, type Session } from '@/lib/api'
import { useAuth } from '@/lib/auth'

const FEATURES = [
  { icon: Activity, text: 'Status dan trafik tiap port switch, diperbarui langsung' },
  { icon: BellRing, text: 'Alert saat perangkat mati, link putus, atau trafik tinggi' },
  { icon: ChartNoAxesColumn, text: 'Laporan ketersediaan perangkat' },
]

export function LoginPage() {
  const [client] = useState(() => new QueryClient())
  return (
    <QueryClientProvider client={client}>
      <div className="grid min-h-svh lg:grid-cols-2">
        <section className="dark relative hidden flex-col justify-between overflow-hidden bg-linear-to-br from-[#0b1430] via-[#12275c] to-[#1d4ed8] p-12 text-foreground lg:flex">
          <div
            aria-hidden
            className="absolute inset-0 bg-[radial-gradient(#ffffff26_1px,transparent_1px)] bg-size-[28px_28px]"
          />
          <p className="relative text-sm font-medium">Harco Teknologi Indonesia</p>
          <div className="relative max-w-md space-y-8">
            <h2 className="text-4xl leading-tight font-semibold tracking-tight">
              Pantau jaringan Anda dari satu layar
            </h2>
            <ul className="space-y-4 text-sm">
              {FEATURES.map(({ icon: Icon, text }) => (
                <li key={text} className="flex items-center gap-3">
                  <span className="rounded-lg bg-white/10 p-2">
                    <Icon className="size-4" aria-hidden />
                  </span>
                  {text}
                </li>
              ))}
            </ul>
          </div>
          <p className="relative text-xs text-white/80">Network Monitoring System</p>
        </section>
        <main className="relative grid place-items-center bg-card p-6">
          <div className="absolute top-4 right-4">
            <ThemeToggle />
          </div>
          <LoginForm />
        </main>
      </div>
    </QueryClientProvider>
  )
}

function LoginForm() {
  const signIn = useAuth((s) => s.signIn)
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const login = useMutation({
    mutationFn: () => api.post<Session>('/auth/login', { username, password }),
    onSuccess: ({ data }) => signIn(data),
  })
  const rejected = isAxiosError(login.error) && login.error.response?.status === 401
  const submit = (event: FormEvent) => {
    event.preventDefault()
    login.mutate()
  }
  return (
    <div className="w-full max-w-sm space-y-6">
      <Brand />
      <div className="space-y-1">
        <h1 className="text-2xl font-semibold tracking-tight">Masuk ke NMS</h1>
        <p className="text-sm text-muted-foreground">Gunakan username, bukan email.</p>
      </div>
      <form className="space-y-4" onSubmit={submit}>
        <TextField
          label="Username"
          autoComplete="username"
          autoFocus
          required
          value={username}
          onChange={(e) => setUsername(e.target.value)}
        />
        <TextField
          label="Password"
          type="password"
          autoComplete="current-password"
          required
          value={password}
          onChange={(e) => setPassword(e.target.value)}
        />
        {rejected ? (
          <p role="alert" className="text-sm text-destructive">
            Username atau password salah.
          </p>
        ) : (
          <InlineError error={login.error} />
        )}
        <Button type="submit" className="w-full" disabled={login.isPending}>
          {login.isPending ? 'Memeriksa...' : 'Masuk'}
        </Button>
      </form>
    </div>
  )
}
