import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { '@': `${import.meta.dirname}/src` } },
  server: {
    // Same-origin seperti di produksi (Nginx), jadi cookie refresh dan WebSocket langsung bekerja.
    proxy: { '/api': { target: 'http://127.0.0.1:8080', ws: true } },
    // Test membaca `deploy/version`. Tanpa ini berkasnya ditolak setiap kali isinya berubah, karena Vitest memakai ulang
    // hasil olahan berkas test yang lama.
    fs: { allow: ['.', '../deploy'] },
  },
  test: { environment: 'jsdom' },
})
