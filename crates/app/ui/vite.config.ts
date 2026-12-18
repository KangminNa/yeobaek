import { defineConfig } from "vite";

// Tauri가 정한 포트(tauri.conf.json의 devUrl)와 맞춘다
export default defineConfig({
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: { target: "es2022" },
});
