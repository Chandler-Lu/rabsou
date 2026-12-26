// SPDX-License-Identifier: AGPL-3.0-only
import vue from '@vitejs/plugin-vue'
import { defineConfig } from 'vite'
import config from './src-tauri/tauri.conf.json' with { type: 'json' }

const devUrl = new URL(config.build.devUrl)

export default defineConfig({
  plugins: [vue()],
  build: {
    assetsInlineLimit: 0,
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [{ name: 'locales', test: /[\\/]src[\\/]locales[\\/](en|ja|zh-CN|zh-TW)\.ts$/ }],
        },
      },
    },
  },
  server: {
    host: devUrl.hostname,
    port: Number(devUrl.port),
    strictPort: true,
    watch: { ignored: ['**/src-tauri/target/**'] },
  },
})
