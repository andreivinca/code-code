# gpui-mobile, vendored

GPUI's Android (and iOS) platform, from
[itsbalamurali/gpui-mobile](https://github.com/itsbalamurali/gpui-mobile) at
`247d46235e3f5b09db8ef69c216d5ce3b354ce4e` (30 December 2026), used under its
Apache-2.0 option. code-code's phone app runs on it on Android
([docs/mobile.md](../../../docs/mobile.md)).

Changed to fit code-code's workspace and GPUI:

- Only the workspace root sets build profiles.
- When the renderer has no surface, GPUI's `HeadlessAtlas` handles
  sprite allocation and invalidation.
- The iPhone app uses the official `gpui_platform_ios` backend, not the iOS
  one here.
- GPUI 0.3.0 uses AccessKit 0.24. `accesskit_android` 0.7.5 matches its tree
  format and reexports JNI 0.21. The Android host uses JNI 0.22. The adapter
  receives the local view reference and environment in the same JNI frame.

Changed to fix what code-code's app ran into:

- `src/pinch.rs` and `src/android/window.rs` offer a pinch to GPUI at the
  midpoint of two contacts. A listener claims it with `stop_propagation`
  on the start event. Only then is the pending single contact cancelled.
  Upstream's own tracker, which sends the pinch beside the touches and lets no
  view claim it, is left out.
- `src/android/files.rs`, `src/android/images.rs` and `GpuiExport.java` save
  files the app made and export encoded pictures.
  The application registers a private activity for the document picker
  and a FileProvider scoped to `cache/exports/`. The clipboard,
  share sheet and external viewer receive read access to one URI.
  `platform.rs` handles image clipboard writes. `GpuiInputActivity.java`
  uses the same bounded reader for keyboard images and pasted content URIs.

- `src/android/window.rs`: the window answers GPUI's requests for the software
  keyboard (`show_soft_keyboard`, `hide_soft_keyboard`), as GPUI's iOS window
  does. A text field asks for it when tapped; without them, a keyboard the user
  hid never came back while a field kept focus, or when another field took it.
- `src/android/window.rs`: the surface going (`term_window`) goes through
  `set_active`, as its return does upstream, so GPUI hears of both.
- `GpuiInputActivity.java` and `src/android/jni.rs`: from Android 13 on Back
  comes as an `OnBackInvokedCallback` (opted into by the app's manifest, and
  always so for an app targeting Android 16), no longer as a key. The callback
  hands it to Rust, which presses Back in GPUI and, when nothing took it, has
  the Activity leave the app (`gpuiBackNotTaken`). Before, the app closed at the
  first Back.
- `GpuiInputActivity.java`, `src/android/jni.rs` and `src/android/platform.rs`:
  the keyboard may paste images (`EditorInfo.contentMimeTypes`), so it offers
  the one on its clipboard as a suggestion, as in other chat apps. What it
  commits (`commitContent`) is read off the UI thread and reaches the app as a
  `ClipboardItem` through `AndroidPlatform::on_keyboard_content`.
- `GpuiInputActivity.java`, `src/android/text_input.rs`, `src/android/jni.rs`,
  `src/android/host.rs` and `src/android/window.rs`: the keyboard's proxy holds
  the focused field's text, selection and composing part, as a native
  `EditText` does, instead of only the word being composed. It sends its state
  after each edit (`nativeImeState`), applied in GPUI as the difference from the
  state before; what GPUI changes itself goes back after the frame
  (`gpuiMirrorKeyboard`). The keyboard saw an empty field before: a held delete
  vibrated only on its first press (keyboards give that feedback only while
  there is text to delete), and its suggestions and capitals had no context.
  `host::ime_event` became `ime_state` and `ime_done`.
- GPUI sends the focused input configuration to the Android window.
  The host maps Enter to multiline input, Done to single-line input and
  Search to the search action. The phone reserves Go for password fields,
  which disable learning, suggestions and image pasting. GPUI 0.3.0 has
  no dedicated password property in `TextInputConfiguration`.
- `GpuiInputActivity.java`, `src/android/jni.rs`, `src/android/platform.rs`
  and `src/android/text_input.rs`: what the keyboard pastes is read up to the
  limit the app gives `AndroidPlatform::on_keyboard_content`
  (`nativeMaxPastedBytes`; nothing before the app takes it), telling the user
  when it is larger instead of holding it whole first. No more than that limit
  waits for the main loop: a paste that would pass it is dropped. It carries
  the input session it was pasted in: it is dropped when the keyboard has
  moved to another field meanwhile, rather than landing there.
- `GpuiInputActivity.java`: the keyboard's Delete key is taken as a native
  field's key listener takes it (`TextKeyListener.backspace`): the selection,
  else what is before the cursor, inside the word being composed too. Samsung's
  keyboard sends it while a word is still composed, and the connection's
  deletions start before that word: Delete removed the space before the word,
  or nothing when the word began the text.

Changed so that the app carries only what it uses:

- `Cargo.toml` and `src/lib.rs`: the Material and Cupertino widgets
  (`components`) are behind a feature of that name, a default one; the app
  draws GPUI Kit's.
- `Cargo.toml`: the crate is built as a Rust library only, not also as a
  `cdylib` and a `staticlib`: the APK carried a second, unused native library.

- `src/packages/deeplink/java/dev/gpui/mobile/GpuiDeepLink.java`: an app started
  again from the recent apps has no initial link. Android hands it the intent it
  was first started with, whose link it opened then.

Changed so that clippy passes in code-code's workspace, which the crate joins
as a path dependency:

- `src/momentum.rs`: samples sorted with `sort_by_key`.
- `src/target_platform.rs`: each platform's value is the block's value, as
  Android's and iOS's already were, not a `return`.

Changed so that its doctests pass in code-code's workspace tests:

- `src/platform_view.rs` and `src/components/platform_view_element.rs`: the
  usage examples define, in hidden lines, the factory and the imports they
  use.

Local documentation fixes for the workspace rustdoc check cover the glass,
material and shared component catalogs, the scaffold, video player and
momentum tracker. Links distinguish modules from functions and refer to
public items.

The example app and the screenshots are left out.
