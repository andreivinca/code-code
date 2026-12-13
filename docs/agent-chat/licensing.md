# Licensing

Agentloft is Apache-2.0, like code-code. Copying its code is allowed; Apache-2.0 asks for four things (section 4):

1. **Keep the license.** Ship Apache-2.0's text with the code. This repository has it (`LICENSE`); code-code has no `LICENSE` file yet: add one before copied code goes in.
2. **Keep their notices.** Copyright and attribution notices in copied files stay. Agentloft has no `NOTICE` file at the commit we read; if it adds one, its contents go into ours.
3. **Say what was changed.** Every copied file that we change gets a prominent notice saying so, for example at the top:
   ```rust
   // Taken from Agentloft (https://github.com/agentloft/agentloft, Apache-2.0) at 3a35dcf, and changed.
   ```
   Files copied unchanged say so in the same line (`…: crates/loft-core/src/thread.rs, unchanged.`), so an update can check them against upstream.
4. **Credit them.** A line in the README and in code-code's third-party notices.

Their dependencies come with their own licenses: `upstream/agentloft/THIRD_PARTY_NOTICES.md` and `deny.toml` list them. Check every dependency we bring along against code-code's.

The terminal crate (`loft-terminal`, Ghostty's core) is not taken.

The UI's assets come with it: the file icons (`crates/chat-ui/assets/file-icons`) are from Material Icon Theme (MIT), the agents' logos from Simple Icons (CC0) and their owners (`assets.rs` says which). Their marks belong to their owners.
