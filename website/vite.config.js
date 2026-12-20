import { defineConfig } from "vite";
export default defineConfig({
  base: "./",
  build: { rolldownOptions: { input: ["index.html", "demo.html"] } },
  server: {
    fs: {
      allow: [
        ".",
        "../assets",
        "../crates/plugins/rust/src/icon.svg",
        "../crates/plugins/go/src/icon.svg",
        "../crates/plugins/dotnet/src/icon.svg",
        "../crates/agent-chat/chat-ui/assets/brand",
      ],
    },
  },
});
