import { defineConfig } from "vite";
export default defineConfig({
  base: "./",
  define: {
    "import.meta.env.DEMO_REVISION": JSON.stringify(
      process.env.GITHUB_SHA?.slice(0, 12) ?? "",
    ),
  },
  build: { rolldownOptions: { input: ["index.html", "demo.html"] } },
  worker: { format: "es" },
  optimizeDeps: { exclude: ["@electric-sql/pglite"] },
  server: {
    fs: {
      allow: [
        ".",
        "../assets",
        "../crates/plugins/rust/src/icon.svg",
        "../crates/plugins/go/src/icon.svg",
        "../crates/plugins/dotnet/src/icon.svg",
        "../crates/plugins/sql/src/icon.svg",
        "../crates/agent-chat/chat-ui/assets/brand",
      ],
    },
  },
});
