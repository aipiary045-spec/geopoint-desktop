import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Tauri passes the dev server port through; keep it fixed so the shell and the
// browser never disagree about where the front end lives.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: "0.0.0.0",
  },
});
