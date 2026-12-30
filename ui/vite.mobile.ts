import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

// Fixed names: the Rust server embeds and serves exactly these files.
export default defineConfig({
  root: import.meta.dirname,
  base: '/',
  publicDir: 'public-mobile',
  plugins: [react()],
  build: {
    outDir: 'dist/mobile',
    emptyOutDir: true,
    target: 'safari16.4',
    modulePreload: false,
    rolldownOptions: {
      input: { app: 'mobile.html' },
      output: { entryFileNames: '[name].js', chunkFileNames: '[name].js', assetFileNames: 'app[extname]' },
    },
  },
});
