import { resolve } from 'node:path';
import { defineConfig } from 'vite';
import laravel from 'laravel-vite-plugin';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  plugins: [
    laravel({
      input: ['resources/js/app.ts'],
      refresh: true,
    }),
    svelte(),
  ],
  resolve: {
    dedupe: ['svelte', '@bkpsdm/ui-kit-svelte'],
    alias: {
      '@': resolve(__dirname, 'resources/js'),
      '@hub/ui': resolve(__dirname, '../packages/ui/src/index.ts'),
      '@bkpsdm/ui-kit-svelte': resolve(__dirname, 'node_modules/@bkpsdm/ui-kit-svelte/dist/index.js'),
    },
  },
});
