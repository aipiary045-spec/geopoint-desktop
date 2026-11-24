import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Cloud preview hostnames are per session. Allow exactly the one handed in by
// the launcher (never a wildcard), so a hosted preview can load the app.
const previewHost = (
  globalThis as { process?: { env?: Record<string, string | undefined> } }
).process?.env?.GP_PREVIEW_HOST;

// Tauri passes the dev server port through; keep it fixed so the shell and the
// browser never disagree about where the front end lives.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: "0.0.0.0",
    allowedHosts: previewHost ? [previewHost] : [],
    // Rust build output is huge and irrelevant to the front end; watching it
    // exhausts the inotify limit and crashes the dev server with ENOSPC.
    watch: {
      ignored: ["**/target/**", "**/dist/**"],
    },
  },
});
