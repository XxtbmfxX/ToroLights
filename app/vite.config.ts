/// <reference types="vitest/config" />
import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
// @ts-expect-error type error without @types/node package
import process from "node:process";

const host = process.env.TAURI_DEV_HOST;
const token = process.env.TOROLIGHTS_TOKEN;

/** The proxy adds the token, so serving it beyond this machine would hand out the lights. */
const localOnly: Plugin = {
  name: "torolights-local-only",
  configResolved({ server, preview }) {
    const open = [server, preview].some(
      ({ host, proxy }) =>
        proxy && host && !["localhost", "127.0.0.1", "::1"].includes(String(host)),
    );
    if (token && open) throw new Error("TOROLIGHTS_TOKEN cannot be used with --host");
  },
};

export default defineConfig({
  plugins: [react(), localOnly],
  build: {
    // Android 8+ gets its WebView from the Play Store; this leaves room for outdated ones.
    target: "chrome90",
  },
  test: {
    environment: "jsdom",
    // Testing Library registers its cleanup on the global afterEach.
    globals: true,
    include: ["src/**/*.test.{ts,tsx}"],
  },

  // Keep Rust errors on screen.
  clearScreen: false,
  server: {
    // Tauri expects this exact port.
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
    // With TAURI_DEV_HOST the client is Tauri, which does not use it.
    proxy: host
      ? undefined
      : {
          "/api": {
            target: process.env.TOROLIGHTS_SERVER || "http://127.0.0.1:7420",
            headers: token ? { Authorization: `Bearer ${token}` } : undefined,
          },
        },
  },
});
