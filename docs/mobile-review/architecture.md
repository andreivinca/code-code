# Mobile architecture review · `63e4094`

**Keep the Rust app, GPUI and the existing shared controls crate. Fix page ownership, navigation and the dependencies on chat before adding another project page.** The Android app selects a consistent set of libraries. Its largest platform workaround is ending the process to reset GPUI.

Claude followed the earlier plan for grouped rows, preview isolation and Android packaging. Those changes give us a good starting point. The remaining work is about which layer owns behavior. Keep the [functional fixes](audit.md) in separate commits, especially the Revert blockers. Authentication is outside this review.

| When | Work for Opus |
| --- | --- |
| Before adding a project page | Apply the two tests. Fix lazy page creation and Back in separate commits. Then separate phone styling and runtime ownership from chat. |
| Before adding controls | Share the duplicated layout element and row behavior. Keep the rest of the phone controls local until another consumer needs them. |
| Before adding native integrations | Pin the build inputs, bound paste delivery and prototype activity recreation on Android. Keep the existing platform path until its replacement passes the device checks. |
| After measuring | Decide whether fewer grammars, a lighter Home watch or an engine split justify their cost. |

## Where the next feature should go

| Owner | Put here | Keep out |
| --- | --- | --- |
| [Android entry point](../../mobile/android/src/lib.rs) | Activity lifetime, native input and clipboard adapters, platform startup | Screen state, attachment policy, project actions |
| [Vendored GPUI](../../mobile/android/gpui-mobile/VENDORED.md) | Reusable platform fixes with upstream revision and reason | App screens, project or chat rules |
| [Phone app](../../mobile/rust/src/phone.rs) | Routes, page lifetime, screen composition and phone styling | Global chat settings as a dependency of every page |
| [Touch kit](../../crates/touch-kit/src/lib.rs) | Small GPUI controls and layout helpers used by multiple consumers | Chat, engine, protocol, platform and navigation dependencies |
| [Chat UI](../../crates/agent-chat/chat-ui/src) | Threads, composer, approvals and chat-specific sheets | Ownership of the phone's runtime or general color scheme |
| [Phone tools](../../mobile/rust/src/tools.rs), [remote client](../../crates/remote-client/src) and [protocol](../../crates/remote-protocol/src) | Typed project operations, session management and wire types respectively | GPUI views and Android code |

For a new project page, add its view under `phone/project/`, its entry in `Page`, a lazy constructor and a scripted test. Keep GPUI state and user actions in the view. Keep tool names, JSON arguments and response decoding behind typed functions in [tools.rs](../../mobile/rust/src/tools.rs#L177). A routine page should need zero Android, Gradle or vendored changes.

## 1 · Give the project ownership of page lifetime

[ProjectMenu::new](../../mobile/rust/src/phone/project/menu.rs#L26) constructs [ProjectScreen](../../mobile/rust/src/phone/project.rs#L138), which creates all five views, chat subscriptions and input bindings. [AppStore](../../crates/agent-chat/chat-ui/src/store.rs#L631) connects immediately. [Home](../../mobile/rust/src/phone/home/agents.rs#L36) already watches agent activity using a store per watched machine.

I counted cumulative `OpenChat` requests on one scripted machine. These are channels over the same session.

| Point reached | Home | Project menu | Explorer | Chat |
| --- | ---: | ---: | ---: | ---: |
| Current | 1 | 2 | 2 | 2 |
| Target with Home watch retained | 1 | 1 | 1 | 2 |

1. Keep one project owner alive while its menu is on the stack. Let the menu emit a page choice. Move the live `Entity<ProjectScreen>` out of [Ask::Page](../../mobile/rust/src/phone.rs#L93) once the stack can resolve that owner. Keep explicit project identity for restoration and shortcuts.
2. Keep typed optional children. Create the selected view and its subscriptions together on first `show`, before rendering. Keep the chat's thread subscription with its view. Go straight through the same initializer for Lead and thread shortcuts. Retain drafts, scroll position and selected thread on switching. Drop children on leaving the project and preserve Run's visibility gate.
3. Put menu order, bar membership, stable ID, label and icon in one typed page description. Keep exhaustive Rust matches for construction. Skip a dynamic registry. Leave the Home watch separate from the editing store. Profile its cost before introducing a lighter status API.

**Done when** the first [diagnostic](architecture-tests.patch) passes, reopening Chat reuses its channel, and tests cover direct thread entry, return to menu, draft retention and release when the menu is popped.

## 2 · Give Back one route

[Explorer's header](../../mobile/rust/src/phone/project/explorer.rs#L79) cancels a listing and pops the folder trail. [System Back](../../mobile/rust/src/phone.rs#L197) pops the entire screen. I opened `src` twice in the same fixture. Header Back returned to the project root. GPUI Escape, the route used for Android Back, returned to the project menu.

- Give `PhoneScreen` a default local Back handler returning whether it consumed the action. Store a callback beside `tell_visible` in the stack. Delegate to the active project page. Have Explorer cancel outstanding work and return true when it moves up. The stack alone decides to pop. Avoid emitting another `Ask::Back` from the handler.
- Route both Back buttons through that logic after focused input and the top overlay get first refusal. Preserve the root double-Back behavior.
- [The global interceptor](../../mobile/rust/src/phone.rs#L400) matches the private string `"Sheet"`. It compensates for a real Escape propagation issue. Use the pinned GPUI component's `WindowExt::has_active_sheet` and `has_active_dialog` to identify overlays, honor focus and dispatch the top overlay's cancel action once. Keep its close callbacks and consume the handled event. Isolate any remaining interception in one adapter.

**Done when** the second diagnostic passes and one Back dismisses only one layer with a dialog over a sheet, a chat picker, a focused field, a pending folder listing and the app root. Verify the Android gesture on a device too.

## 3 · Extend the existing shared UI in small steps

[Touch kit](../../crates/touch-kit/src/lib.rs) currently supplies a radius and grouped rows. Both the [phone](../../mobile/rust/src/phone/ui.rs#L217) and [model picker](../../crates/agent-chat/chat-ui/src/model_picker/sheet.rs#L221) use it. Keep its only direct dependency as GPUI Kit.

| Change | Implementation and acceptance |
| --- | --- |
| Share one layout helper | [Phone](../../mobile/rust/src/phone/rem_size.rs) and [desktop](../../crates/gui/src/ui/rem_size.rs) duplicate the same 43 lines apart from visibility. Move the element to the kit and add the direct dependency to the desktop GUI. Keep the phone's 19 px choice at the call site. Check layout, prepaint and paint at both sizes, including a sibling outside the wrapper. |
| Share row interaction | Compare [phone rows](../../mobile/rust/src/phone/ui.rs#L122) and [picker choices](../../crates/agent-chat/chat-ui/src/model_picker/sheet.rs#L227). Extract a pressable row with an ID, minimum hit area, pressed state, click callback and caller-supplied children. Leave labels, icons, checks, insets and routing with callers. Check long labels, selection, accessible names and stable test IDs. Give the 36 px switch the header's 44 px hit area without enlarging its icon. |
| Remove chat dependencies from ordinary screens | [Palette::of](../../crates/agent-chat/chat-ui/src/theme.rs#L80) reads chat preferences and layout. Let phone screens read a small phone palette from the GPUI theme configured in [colors.rs](../../mobile/rust/src/phone/colors.rs). Pass colors into the kit. Keep chat-specific appearance in chat. Inject a Tokio handle into [Fleet](../../mobile/rust/src/fleet.rs#L70) at startup. Verify a non-chat page can render without chat globals. |
| Keep domain behavior with its owner | Split [phone/ui.rs](../../mobile/rust/src/phone/ui.rs) into phone navigation, forms and project controls as these changes land. Extend the existing [project icon catalog](../../crates/core/src/plugin/icons.rs#L21) with shared asset names and optional RGB values. Check desktop and phone show the same known kinds and an unknown-kind fallback. Keep project kinds out of the kit. |

Land these steps separately. Keep the current chat implementation shared with desktop. Avoid adding another widget library or a general screen framework. For input controls, keep [focus tracking](../../mobile/rust/src/keyboard.rs#L52) in one place. If chat and phone both need to declare a control's keyboard purpose, share that declaration through the kit. Only the platform adapter should translate it to Android input types. Test transitions between Search, a single-line filter and the multiline composer.

## 4 · Control which libraries the phone builds

I checked the locked normal dependencies of `code-code-android` for `aarch64-linux-android`. Building the entire workspace also selects the vendored crate's own defaults and gives a misleading picture of the phone.

| What I checked | Result at this revision |
| --- | --- |
| Rust packages | 519 names, 553 name/version pairs. One each of GPUI Kit 0.13.0, gpui-pre and gpui-pre-wgpu 0.3.16, android-activity 0.6.1, jni 0.22.5, ndk 0.9.0 and accesskit_android 0.10.0. |
| [Android manifest of Rust dependencies](../../mobile/android/Cargo.toml#L17) | Only `clipboard` enabled on gpui-mobile. Its separate widget set, the preview feature, agent host, harness, desktop GUI and project plugins are absent. |
| [Gradle](../../mobile/android/gradle/app/build.gradle.kts#L42) | Two direct AndroidX dependencies, core 1.12.0 and core-splashscreen 1.0.1. Java sources come directly from the fork. Inspect Gradle's resolved debug runtime classpath and test the splash screen before changing core. |
| Existing local APK | One native library, `lib/arm64-v8a/libcode_code_android.so`, 92,204,536 bytes uncompressed. I inspected the archive. Its build revision is unverified. |

**Do now.** Declare `gpui-kit` once under workspace dependencies. In Android, mobile, touch-kit, GUI and chat use `workspace = true` and preserve consumer-specific features, including dev-only test support. Run the [dependency check](check-architecture.py) and compare the feature lists before and after. Keep the existing root Agentloft [patches](../../Cargo.toml#L101) isolated. The empty `workspace-hack` substitutes for older upstream dependency pins. It did not appear in the phone graph. Re-evaluate it on an Agentloft update across the whole workspace.

```sh
cargo tree --locked -p code-code-android --target aarch64-linux-android -e normal --prefix none --format '{p} [{f}]' | sort -u
cargo tree --locked -p code-code-android --target aarch64-linux-android -e normal -i code-code-core
```

**Make builds predictable.** [build.sh](../../mobile/android/build.sh#L17) reuses the image whenever the tag exists. Run a cached Docker build with the current UID/GID each time or derive the tag from the Dockerfile and arguments. Pin the validated Rust and cargo-ndk versions in the [Dockerfile](../../mobile/android/Dockerfile#L67). Pass `--locked` to Cargo builds on [Android](../../mobile/android/build.sh#L31) and [iOS](../../mobile/ios/build.sh#L23). Keep the APK library assertion. Verify a warm rebuild and a changed toolchain rebuild in CI.

**Measure before removing features.** [Chat](../../crates/agent-chat/chat-ui/Cargo.toml#L16) enables `tree-sitter-languages` for every consumer. In a disposable copy I tried Bash, Markdown, Rust and diff only. JSON remained enabled transitively. The graph went from 34 grammar packages to 5 and from 553 name/version pairs to 524. This measures dependencies only. Expose a full-language feature for desktop and let the phone choose an explicit set. Retain today's coverage until a release build shows useful savings and supported code blocks, unknown-language fallback and diffs are tested.

**Split the engine only in stages.** Mobile, remote-client and remote-protocol each depend directly on [core](../../crates/core/Cargo.toml#L13). The phone consequently builds dependencies including the terminal, file watcher, ZIP and LSP types. [Protocol messages](../../crates/remote-protocol/src/lib.rs#L23) refer to editor workspace commands and replies. Removing just the mobile dependency cannot fix this.

1. Record clean build time, binary size and `cargo tree -i code-code-core` for the phone. Start by moving only shared IDs, project descriptions, path rules and change-tree data into a lightweight model. Re-export them from core so desktop callers migrate incrementally.
2. Keep one wire schema and codec. Isolate workspace payloads behind explicit desktop types and move server-only I/O to its owner. Avoid changing the meaning of a wire type when Cargo unifies desktop and mobile features.
3. Switch all three consumers. Compare serialized messages against fixtures, test desktop and phone against the same server and inspect the graph again. Preserve protocol compatibility. Defer the wider split if its cost outweighs measured savings.

## 5 · Replace the Android lifecycle workaround separately

**Highest platform risk.** [android_main](../../mobile/android/src/lib.rs#L21) calls `std::process::exit(0)` after a normal return, startup failure or caught panic. This protects the next activity from reusing [process-wide platform state](../../mobile/android/gpui-mobile/src/android/jni.rs#L328) tied to a dead thread. Removing the exit alone would reintroduce that failure.

1. Separate [app setup](../../mobile/rust/src/app.rs#L38) from the blocking application loop. Give the app owner a retained Tokio runtime and a function that installs fonts, GPUI, input and one phone window into an existing app. Share installation with [preview](../../mobile/rust/src/bin/preview.rs), keeping scripted data and window options injectable.
2. Prototype the fork's existing [embedded host](../../mobile/android/gpui-mobile/src/android/host.rs#L160) in isolation. It keeps a render thread across surfaces. Today's `NativeActivity` needs a compatible activity and surface bridge, updated activity references and safe teardown. Compare the host loop with [the current JNI event delivery](../../mobile/android/gpui-mobile/src/android/jni.rs#L930). Share handling for Back, keyboard content and keyboard height. The alternate loop cannot simply replace the current one.
3. Switch only after device tests for backgrounding, rotation, surface loss and actual activity recreation within the same process. Check one window and runtime, preserved draft, keyboard, clipboard, pasted images, accessibility and Back. Exercise startup failure separately and ensure it is reported as failure. Until then isolate the exit in the Android entry point and keep it documented.

**Keep app policy out of the fork.** The [Java paste reader](../../mobile/android/gpui-mobile/src/android/java/dev/gpui/mobile/GpuiInputActivity.java#L467) and [chat attachments](../../crates/agent-chat/chat-ui/src/attachments.rs#L22) both hard-code 20 MiB. Supply the limit from one app policy while retaining early native enforcement. Bound pending bytes across the [JNI queue](../../mobile/android/gpui-mobile/src/android/jni.rs#L100) and [app channel](../../mobile/android/src/lib.rs#L52). Preserve input-session checks. Test repeated maximum-size pastes, oversize rejection and focus changes. Update [VENDORED.md](../../mobile/android/gpui-mobile/VENDORED.md) for each platform change and correct the [stale JNI and AccessKit version comment](../../mobile/android/gpui-mobile/Cargo.toml#L110).

## 6 · Remove smaller sources of drift as their owners change

- **Remote paths.** [File](../../mobile/rust/src/phone/file.rs#L54) and [Search](../../mobile/rust/src/phone/project/search.rs#L124) use string prefixes. A root of `/api` also matches `/api2`. Extend [spelled_within](../../crates/core/src/paths.rs#L98) with a shared relative-display helper that preserves original case. Centralize [joining](../../mobile/rust/src/phone/project.rs#L263) and remote equality there. Test sibling prefixes, roots, Windows drives and UNC paths. Leave canonical resolution to the server.
- **Scripted projects.** The [fixture](../../mobile/rust/src/scripted/machine.rs#L460) opens `package.json` as kind `node`. The [plugin](../../crates/plugins/nodejs/src/lib.rs#L23) claims a directory as `nodejs`. Match the real contract and use a solution file for the file-opening scenario. Test the same cases against the real server without adding plugins to the app.
- **Persistence.** [Profiles](../../mobile/rust/src/profiles.rs#L113) stages changes before saving. [Chats](../../mobile/rust/src/chats.rs#L78) mutates first and [Forget](../../mobile/rust/src/fleet.rs#L119) closes the connection before the profile save succeeds. Share atomic file replacement, publish state after success and make secondary cleanup retryable. Inject a write failure and check the visible list, live connection and state after restart.

## Verification for the implementer

Run from the repository root. Omit the APK argument if there is no local build. Apply the tests in a disposable checkout or the implementation branch. Both tests intentionally fail on `63e4094`.

```sh
python3 docs/mobile-review/check-architecture.py mobile/android/dist/code-code.apk
git apply --check docs/mobile-review/architecture-tests.patch
git apply docs/mobile-review/architecture-tests.patch
cargo test --locked -p code-code-mobile --lib -- architecture_ --nocapture
cargo test --locked -p code-code-mobile -p code-code-touch-kit -p agent-chat-ui -p code-code-gui --lib
cargo check --locked -p code-code-mobile --features preview --bin code-code-mobile-preview
```

I ran the dependency check and both diagnostics on Linux. Both failures reproduced in five consecutive runs in an isolated copy. I did not rebuild the APK or run Android hardware tests. The dependency check covers Cargo's selected graph and optionally the APK's native entries. It cannot verify Gradle's transitive resolution, runtime behavior or binary savings.

The review folder is disposable. Once the fixes land, keep the regression tests in their owning modules and any desired dependency checks in CI. No production code should depend on this folder.
