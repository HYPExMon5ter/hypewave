import { defineConfig } from "vite"
import { svelte } from "@sveltejs/vite-plugin-svelte"

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: { watch: { ignored: ["**/src-tauri/**"] } },
  build: { target: ["es2022", "safari16"] },
})
