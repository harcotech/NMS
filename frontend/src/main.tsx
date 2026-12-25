import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'

import App from '@/App'
import { applyTheme, initialTheme } from '@/lib/theme'
import '@/index.css'

const root = document.getElementById('root')
if (!root) throw new Error('Elemen #root tidak ada')

applyTheme(initialTheme())
createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
)
