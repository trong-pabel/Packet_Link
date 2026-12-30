import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
  root: import.meta.dirname,
  base: './',
  publicDir: 'public-desktop',
  plugins: [react()],
  build: { outDir: 'dist/desktop', emptyOutDir: true, target: 'chrome120', modulePreload: false },
});
