# code-code

An IDE for coding agents. Claude Code, Codex and other agents work in your projects while you
follow them, review their changes, and build, run and debug the code yourself.

- **Projects:** .NET, Node.js, Go, Rust, SQL databases or any folder, several open at once.
- **Where you work:** a desktop app, a terminal UI, an Android app, and other machines over SSH.
- **For agents:** [MCP tools](https://andreivinca.github.io/code-code/#mcp-tools) to build, debug, edit and search as you do.

[Website and live demo](https://andreivinca.github.io/code-code/) · [User guide](docs/user-guide.md) ·
[Shortcuts](https://andreivinca.github.io/code-code/#shortcuts)

![code-code debugging a .NET project with Program.cs paused at line 6, local variables below the editor, projects and agent chat on the left, and Solution Explorer on the right](docs/code-code-dotnet-debug.png)

![code-code in a terminal with the same .NET project: projects and other machines on the left, the agent chat beside them, Program.cs with a breakpoint at line 6 over a terminal, and Solution Explorer on the right](docs/code-code-terminal.png)

## Download

From the [latest release](https://github.com/andreivinca/code-code/releases/latest), take the file
that ends in:

| System | File |
| --- | --- |
| Windows | `x86_64-windows.msi` (installer), `x86_64-windows.zip` or `aarch64-windows.zip` |
| macOS (Apple silicon) | `aarch64-macos.tar.gz` |
| Linux | `x86_64-linux.tar.gz`; needs a Vulkan driver |
| Android | `aarch64-android.apk`; connects over SSH to code-code on your computer |

Unpack an archive anywhere and keep its files together. Your projects need Git and their own
tools: the .NET SDK, Node.js, Go or Rust.

## Run

```sh
code-code [path]          # the desktop app
code-code tui [path]      # in a terminal
code-code serve [path]    # without a UI, for agents, other machines and the phone
```

`path` is a solution or a folder; without it, the projects of last time open. To use it from an
agent of your own:

```sh
claude mcp add --transport http code-code http://127.0.0.1:47811/mcp
```

## Build

Install [Rust](https://rustup.rs) (stable) and what your system needs:

- **Windows:** Visual Studio Build Tools with the MSVC toolset and a Windows SDK.
- **macOS:** the Xcode command line tools (`xcode-select --install`).
- **Linux** (Debian, Ubuntu): `sudo apt install pkg-config libxkbcommon-dev libxkbcommon-x11-dev
  libwayland-dev libfontconfig-dev libfreetype-dev libvulkan-dev libx11-xcb-dev`

```sh
cargo build --release             # target/release/code-code
cargo run --release -- [path]     # build and run
```

**Android** builds in Docker, with nothing else to install:

```sh
mobile/android/build.sh           # mobile/android/dist/code-code.apk
```

More in [docs/development.md](docs/development.md).

## License

Apache-2.0 (`LICENSE`). The chat comes from [Agentloft](https://github.com/agentloft/agentloft)
(Apache-2.0); see `THIRD_PARTY_NOTICES.md`.
