import { create } from 'zustand'

export type Theme = 'light' | 'dark'

const KEY = 'nms-theme'

/** Pilihan pengguna didahulukan; bila belum ada, ikuti pengaturan perangkatnya. */
export function initialTheme(): Theme {
  const saved = localStorage.getItem(KEY)
  if (saved === 'light' || saved === 'dark') return saved
  return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
}

export const useTheme = create<{ theme: Theme }>()(() => ({ theme: 'light' }))

export function applyTheme(theme: Theme) {
  document.documentElement.classList.toggle('dark', theme === 'dark')
  useTheme.setState({ theme })
}

export function toggleTheme() {
  const next = useTheme.getState().theme === 'dark' ? 'light' : 'dark'
  localStorage.setItem(KEY, next)
  applyTheme(next)
}
