import { useMutation } from '@tanstack/react-query'
import { isAxiosError } from 'axios'
import { type FormEvent, useState } from 'react'

import { TextField } from '@/components/fields'
import { InlineError } from '@/components/states'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { api, type Session } from '@/lib/api'
import { useAuth } from '@/lib/auth'

export function LoginPage() {
  const [client] = useState(() => new QueryClient())
  return (
    <QueryClientProvider client={client}>
      <main className="grid min-h-svh place-items-center bg-muted/40 p-4">
        <LoginForm />
      </main>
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
    <Card className="w-full max-w-sm">
      <CardHeader>
        <CardTitle>
          <h1>Masuk ke NMS</h1>
        </CardTitle>
      </CardHeader>
      <CardContent>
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
      </CardContent>
    </Card>
  )
}
