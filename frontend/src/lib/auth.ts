import { create } from 'zustand'

import type { CurrentUser, Session } from '@/lib/api'

interface AuthState {
  /** `loading` sampai cookie refresh dicoba saat halaman dibuka. */
  status: 'loading' | 'in' | 'out'
  /** Hanya di memori: tidak bisa dibaca dari storage oleh skrip lain. */
  token: string | null
  user: CurrentUser | null
  signIn: (session: Session) => void
  signOut: () => void
}

export const useAuth = create<AuthState>()((set) => ({
  status: 'loading',
  token: null,
  user: null,
  signIn: (session) => set({ status: 'in', token: session.access_token, user: session.user }),
  signOut: () => set({ status: 'out', token: null, user: null }),
}))

/** Hanya untuk tampilan; server tetap memeriksa setiap permintaan. */
export function usePermissions() {
  const role = useAuth((s) => s.user?.role)
  return {
    admin: role === 'admin',
    operate: role === 'admin' || role === 'operator',
    /** Hanya mendapat `TechnicianPage`. */
    technician: role === 'technician',
  }
}
