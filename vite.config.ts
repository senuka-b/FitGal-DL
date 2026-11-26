import { defineConfig } from "vitest/config";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// Tauri loads the dev server at a fixed address, so the port must not move.
export default defineConfig(({ mode }) => ({
  plugins: [svelte()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      // Rust rebuilds are Tauri's job; Vite must not reload for them.
      ignored: ["**/src-tauri/**"],
    },
  },
  test: {
    include: ["src/**/*.test.ts"],
    // status.test.ts reads tokens.css as text; vitest blanks CSS imports unless listed here.
    css: { include: [/tokens\.css/] },
  },
  // In tests, resolve Svelte's browser build so `.svelte.ts` runes compile for the client runtime.
  resolve: mode === "test" ? { conditions: ["browser"] } : {},
}));
