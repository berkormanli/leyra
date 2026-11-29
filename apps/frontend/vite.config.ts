import { sveltekit } from "@sveltejs/kit/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [sveltekit()],
  resolve: {
    // A single Yjs instance is required for CRDT type checks (shared package + app).
    dedupe: ["yjs"]
  },
  ssr: {
    // Bundle everything into the server output so the production image needs no node_modules.
    noExternal: true
  },
  server: {
    port: 5173,
    fs: { allow: ["../.."] }
  }
});
