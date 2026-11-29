import { defineConfig, loadEnv } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import path from 'node:path'

export default defineConfig(({ mode }) => {
  const root = import.meta.dirname
  const env = {
    ...loadEnv(mode, root, 'VITE_MONITORING_'),
    ...process.env,
  }
  return {
    plugins: [
      react(),
      tailwindcss(),
      {
        name: 'monitoring-entry',
        transformIndexHtml(html) {
          return html
            .replaceAll(
              '__NODEYE_MONITORING_NAME__',
              env.VITE_MONITORING_NAME || 'Nodeye'
            )
            .replaceAll(
              '__NODEYE_MONITORING_FAVICON__',
              env.VITE_MONITORING_FAVICON || '/brand/favicon-light.svg'
            )
        },
      },
    ],
    resolve: { alias: { '@': path.join(root, 'src') } },
    server: {
      host: '127.0.0.1',
      port: 5174,
      strictPort: true,
      proxy: {
        '/api/v1': {
          target:
            process.env.NODEYE_MONITORING_PROXY || 'http://127.0.0.1:4100',
          ws: true,
        },
      },
    },
  }
})
