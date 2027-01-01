import { fileURLToPath, URL } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { loadEnv } from "vite";
import { defineConfig } from "vitest/config";

export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, process.cwd(), "STREAMLAB_");

  return {
    plugins: [react(), tailwindcss()],
    build: { outDir: "dist" },
    resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
    server: { proxy: { "/api": env.STREAMLAB_API_TARGET || "http://127.0.0.1:8080" } },
    test: { environment: "jsdom", include: ["src/**/*.{vitest,test,spec}.{ts,tsx}"] },
  };
});
