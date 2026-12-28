# Third-party notices

code-code is Apache-2.0 (`LICENSE`). Parts of it come from others:

- **Agentloft** (https://github.com/agentloft/agentloft, Apache-2.0): the chat with coding
  agents (`crates/agent-chat`), whose view, client, host and protocol are taken from Agentloft
  at 3a35dcf and updated through 41ec1d3f. Each file taken says so on its first line, and what was changed. The crates
  `loft-protocol` and `loft-client` are Agentloft's own.
- **Material Symbols Rounded** (https://github.com/google/material-design-icons,
  Apache-2.0) provides the phone's Material icons through gpui-material-symbols.
  Copyright 2026 gpui-material-symbols contributors.
- **Material Icon Theme** (https://github.com/material-extensions/vscode-material-icon-theme,
  MIT): the chat's file icons.
- **Simple Icons** (https://simpleicons.org, CC0-1.0): the agents' logos in the chat. The
  marks belong to their owners.

The crates code-code builds on come with their own licenses, as `Cargo.lock` lists them.
