import { defineConfig } from 'vite';

export default defineConfig({
  root: import.meta.dirname,
  publicDir: false,
  build: {
    outDir: 'dist/mobile',
    emptyOutDir: false,
    target: 'safari16.4',
    lib: { entry: 'src/mobile/worker.ts', formats: ['iife'], name: 'w', fileName: () => 'worker.js' },
  },
});
