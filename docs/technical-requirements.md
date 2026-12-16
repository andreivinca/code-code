# Technical requirements

## Platforms

| Id | Requirement | Status |
| --- | --- | --- |
| TR-01 | Windows 10/11 x64. | Done (primary) |
| TR-02 | macOS and Linux. The code avoids Windows-only paths where it can (shell choice, macOS title bar padding, Cmd keys), but neither is built or tested yet. | Planned |
| TR-03 | Users need only the .NET SDK (the `dotnet` CLI on `PATH`) to build and run solutions. | Done |
| TR-04 | Android and iOS phones use GPUI Kit and share `agent-chat-ui` with desktop. Projects run exclusively on remote machines ([D-33](decisions.md#d-33-gpui-on-phones)). | Planned |

## Stack

| Id | Requirement |
| --- | --- |
| TR-10 | Rust (edition 2024, stable toolchain). |
| TR-11 | UI: [GPUI Kit](https://gpui-kit.com) 0.13 (`gpui-kit`, built on Zed's GPU UI framework), with its tree-sitter grammars for highlighting. |
| TR-12 | Terminal emulation: `alacritty_terminal` 0.26 (ConPTY on Windows), rendered by our own view. |
| TR-13 | No web views or embedded browsers in the app. |
| TR-14 | Builds and runs go through the `dotnet` CLI, never MSBuild APIs inside the app process. |
| TR-15 | C# code intelligence comes from Microsoft's Roslyn language server (the `roslyn-language-server` .NET tool), run per solution and spoken to over the Language Server Protocol on stdio. |
| TR-16 | The engine (`code-code-core`) has no UI dependency and runs without a display; the desktop app and the MCP server are frontends of it (D-13). |

## Solution model compatibility

| Id | Requirement |
| --- | --- |
| TR-20 | Parse `.sln` (text) and `.slnx` (XML, nested solution folders). A folder opens as a folder project, not as the solution inside it. |
| TR-21 | Read SDK, `OutputType` and test-project detection from project files. |
| TR-22 | Read `Properties/launchSettings.json` profiles with `commandName: "Project"`, and the active profile from `<project>.csproj.user`. |
| TR-23 | Read multi-project startup profiles from `<solution>.slnLaunch` and `<solution>.slnLaunch.user`. |
| TR-24 | Build several startup projects in one parallel build through a generated solution filter (`<solution dir>/.vs/code-code/startup.slnf`). |
| TR-25 | Run with `dotnet run --project <p> --no-build -c <config> --launch-profile <profile>`. |
| TR-26 | Recognise MSBuild diagnostics of the form `file(line,col): error|warning CODE: message`. |

## Performance

| Id | Requirement |
| --- | --- |
| TR-30 | Never block the UI thread on file-system scans; scan solutions on a background thread. |
| TR-31 | Debounce file-system events (about 250 ms) before reloading documents or rescanning. |
| TR-32 | Dependencies are optimised even in debug builds (`opt-level = 2`) so the debug app stays responsive. |
| TR-33 | Only the visible project renders; background projects keep their processes but cost no drawing. |
| TR-34 | Heavy terminal output (a 100-project build) must not make the UI sluggish. **Not met yet**; see the roadmap. |

## Reliability

| Id | Requirement |
| --- | --- |
| TR-40 | Every process started for a project is killed with its whole tree on Stop, on closing the project and on quitting (`taskkill /T /F` on Windows). |
| TR-41 | Saving preserves BOM and CRLF/LF; documents are kept with `\n` in memory. |
| TR-42 | Session state is written as JSON; unknown or missing fields fall back to defaults, so older files keep loading. |
| TR-43 | One shared in-memory state object per window, so projects never overwrite each other's saved settings. |

## Security

| Id | Requirement |
| --- | --- |
| TR-50 | The MCP server binds to `127.0.0.1` only. |
| TR-51 | MCP requests carrying a non-local `Origin` header are rejected (DNS rebinding protection). |
| TR-52 | MCP has no authentication yet: any local process can build and run the open solutions. A token is planned. |
| TR-53 | No telemetry; nothing leaves the machine except what the user's own builds and apps do. |

## Storage

| Id | Requirement |
| --- | --- |
| TR-60 | Settings live in `<config dir>/code-code/state.json` (`%APPDATA%\code-code\state.json` on Windows). |
| TR-61 | Settings from the old name (`%APPDATA%\vsmini\state.json`) are read once when the new file does not exist yet. |
| TR-62 | The settings file is replaced whole or not at all, and a save that fails is told to the user. A settings file that cannot be read is kept as `state.json.unreadable` and the user is told; the app then starts as new. |

## Quality

| Id | Requirement |
| --- | --- |
| TR-70 | `cargo build` must be warning-free. |
| TR-71 | Parsers and protocol code have unit tests (`cargo test`). |
