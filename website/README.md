# code-code website and interactive demo

Run these commands from `website/` in a checkout of the repository. The demo imports the desktop icon, plugin logos and chat logos from the parent project.

```sh
npm ci
npm run dev
```

Open the URL Vite prints. The home page combines the product tour and an embedded IDE. Documentation uses shareable hash links such as `/#debugging` and `/#shortcuts`.

The demo opens in **Chat** (`/demo.html?chat`) with Projects, Chat and Explorer. Choose **All panels** (`/demo.html`) for the full workspace, **Debug** (`/demo.html?debug`) for the paused .NET example or **SQL** (`/demo.html?sql`) for Orbit SQL. The status bar buttons toggle panels on desktop and switch panels on phones. Drag a divider to resize adjacent panels. Use the menu to restore the selected layout.

Orbit SQL loads PostgreSQL in a browser worker using PGlite when you open the project. Browse the sample tables in Databases or press Ctrl+Enter to run a selection or the full query. The database stays in memory as you switch projects. Refreshing the demo or stopping a running query resets the database.

Select a project by name. The **+** menu in Projects previews the desktop commands with disabled items. Only the local menu includes **Add Remote code-code Machine...**. Click the crown on a remote machine to open its Lead, then use **Back** to return to the local list.

Try opening `src/main.rs`, editing a line, then switching to Changes. Type `help` in the terminal for simulated commands. Files, agent replies, machine connections, Git operations and build output are all simulated locally. Refreshing resets the demo.

## Structure

- `src/site/` contains the site navigation, artwork, guides, shortcut reference and search. Keep the content in sync with `docs/user-guide.md` and the desktop README, and the tools in `src/site/tools.ts` with `docs/mcp.md`.
- `src/site/Download.tsx` lists packages from the public GitHub releases API. Update its fallback when publishing a release so the links still work if the API is unavailable.

- `src/Demo.tsx` composes the panels. Shared interaction state lives in `src/state.ts` and sample files in `src/data.ts`.
- `src/layout/` contains the toolbar, resizable panes, popup menus and status bar.
- `src/editor/` contains code input, highlighting, file tabs and the terminal. The toolbar hosts the file tabs.
- `src/sql/` contains the sample database, query worker, database tree and results grid.
- `src/explorer/`, `src/projects/` and `src/chat/` contain their respective panels and child components.
- `src/style.css` loads the styles in cascade order.

## Build and test

`npm run build` type-checks and builds the static site in `dist/`. Use `npm run preview` to serve it locally. To embed the demo, serve the contents of `dist/` under a dedicated path and use the path to `demo.html` as the source of an iframe.

```sh
npx playwright install chromium
npm test
```

The Playwright tests build the site and start a temporary preview server on port 4174.

## GitHub Pages

The [public website](https://andreivinca.github.io/code-code/) and [standalone demo](https://andreivinca.github.io/code-code/demo.html?chat) share one deployment. The [Publish website workflow](../.github/workflows/pages.yml) runs on pushes to `main` that change the website, shared icons or the workflow itself. It runs `npm ci` and `npm test`, then publishes only `website/dist/` after the tests pass.

To redeploy the current version, open **Actions → Publish website → Run workflow** and select `main`. Keep **Settings → Pages → Source** set to **GitHub Actions**. Vite uses relative URLs so both HTML entry points and the guide links work under `/code-code/`.

The Pages build uses the first 12 characters of `GITHUB_SHA` to version the embedded demo and its full-screen link. This keeps the browser from reusing a cached `demo.html` from an earlier deployment. The standalone URLs above still work.
