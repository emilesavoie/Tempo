
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'

export default defineConfig({
  plugins: [
    react(),
    tailwindcss(),
  ],
  server: {
    // Listen on every interface so a phone on the same tailnet can reach the
    // dev server, not just this machine.
    host: true,
    // Tailscale MagicDNS names look like machine.tailnet.ts.net; without this
    // Vite answers "Blocked request. This host is not allowed."
    allowedHosts: ['.ts.net'],
    proxy: {
      '/api': {
        target: 'http://127.0.0.1:3000',
        changeOrigin: true,
      },
    },
  },
})
