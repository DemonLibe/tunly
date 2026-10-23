import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Порт должен совпадать с build.devUrl в src-tauri/tauri.conf.json.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
});
