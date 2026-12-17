import { svelte } from '@sveltejs/vite-plugin-svelte'
import { defineConfig } from 'vite'

// The Tauri window loads this dev server in `npm run tauri dev`; the port is fixed in
// src-tauri/tauri.conf.json (build.devUrl).
export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: {
    port: 1450,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] },
  },
  envPrefix: ['VITE_', 'TAURI_ENV_'],
  build: {
    // The web views this window runs in: WebKitGTK 2.36 or newer on Linux, the WKWebView of
    // macOS 10.15 or newer.
    target: 'safari13',
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
})
