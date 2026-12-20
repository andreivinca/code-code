import { defineConfig } from "@playwright/test";
export default defineConfig({
  testDir: "tests",
  use: {
    baseURL: "http://127.0.0.1:4174",
    viewport: { width: 1412, height: 906 },
  },
  webServer: {
    command: "npm run preview -- --host 127.0.0.1 --port 4174 --strictPort --bypass-lock",
    url: "http://127.0.0.1:4174",
  },
});
