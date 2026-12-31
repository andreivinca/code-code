package dev.gpui.mobile;

import android.app.NativeActivity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.text.Editable;
import android.text.InputType;
import android.text.Selection;
import android.text.TextWatcher;
import android.text.method.TextKeyListener;
import android.util.Log;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewTreeObserver;
import android.view.accessibility.AccessibilityManager;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputConnectionWrapper;
import android.view.inputmethod.InputContentInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.Toast;
import android.window.OnBackInvokedDispatcher;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;

/** NativeActivity with a UI-thread InputConnection for multistage IMEs. */
public class GpuiInputActivity extends NativeActivity {
    /** The tag of this class's lines in logcat. */
    private static final String TAG = "GpuiInputActivity";

    /**
     * What the keyboard may paste besides text: images, which it then offers from its own
     * clipboard as a suggestion. Rust hands them to the app, which attaches them where the
     * focused input takes one.
     */
    private static final String[] CONTENT_TYPES = {"image/*"};

    /**
     * What the focused field is for, as Rust's {@code TextField} names it: lines of text
     * (Enter breaks the line), a line (Done hides the keyboard), a line that seeks (Search
     * presses Enter in it), and a secret (Go presses Enter in it).
     */
    private static final int FIELD_MULTI_LINE = 0;
    private static final int FIELD_SINGLE_LINE = 1;
    private static final int FIELD_SEARCH = 2;
    private static final int FIELD_PASSWORD = 3;
    private static final int FIELD_TERMINAL = 4;

    private InputProxy input;

    /** What the focused field is for: one of the {@code FIELD_} kinds. */
    private int field = FIELD_MULTI_LINE;

    /** The keyboard type Rust asked for last, which a field's kind refines when it is the default. */
    private int keyboardType;

    /**
     * Tells Rust whether an accessibility client (a screen reader, or UiAutomation, which
     * is what {@code uiautomator dump} and Appium use) is connected. AccessKit's Android
     * adapter never learns that one left, and GPUI rebuilds its whole accessibility tree on
     * every frame until told otherwise, so Rust stops building it when this says false.
     * AccessibilityManager's enabled state is true while a service or UiAutomation is bound.
     */
    private final AccessibilityManager.AccessibilityStateChangeListener a11yListener =
            enabled -> nativeA11yClients(enabled);

    @Override protected void onCreate(Bundle state) {
        // NativeActivity's dlopen alone does not register JNI native methods.
        try {
            String library = getPackageManager().getActivityInfo(getComponentName(),
                    PackageManager.GET_META_DATA).metaData.getString("android.app.lib_name");
            if (library != null) System.loadLibrary(library);
        } catch (PackageManager.NameNotFoundException error) {
            throw new IllegalStateException(error);
        }
        super.onCreate(state);
        getWindow().getDecorView().setOnApplyWindowInsetsListener((view, insets) -> {
            nativeInsetsChanged();
            return view.onApplyWindowInsets(insets);
        });
        AccessibilityManager manager = (AccessibilityManager) getSystemService(ACCESSIBILITY_SERVICE);
        if (manager != null) manager.addAccessibilityStateChangeListener(a11yListener);
        listenToBack();
    }

    /**
     * Hands Back to Rust, which presses it in GPUI and calls {@link #gpuiBackNotTaken} when
     * nothing there took it. Since Android 13 an app that opts in (as the manifest does, and
     * as every app targeting Android 16 is) gets Back as this callback, no longer as a key;
     * before, it still comes as the key, which Rust lets through the same way.
     */
    private void listenToBack() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            return;
        }
        getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT, () -> nativeBack());
    }

    /** Back that nothing in the app took: the app leaves, as Android's own Back does. */
    public void gpuiBackNotTaken() {
        runOnUiThread(() -> moveTaskToBack(true));
    }

    @Override protected void onDestroy() {
        if (a11yHost != null && a11yHostLayout != null) {
            ViewTreeObserver observer = a11yHost.getViewTreeObserver();
            if (observer.isAlive()) observer.removeOnGlobalLayoutListener(a11yHostLayout);
            a11yHost = null;
            a11yHostLayout = null;
        }
        AccessibilityManager manager = (AccessibilityManager) getSystemService(ACCESSIBILITY_SERVICE);
        if (manager != null) manager.removeAccessibilityStateChangeListener(a11yListener);
        super.onDestroy();
    }

    /**
     * The leaf view NativeActivity draws its surface into: Rust attaches the accessibility
     * adapter (AccessKit) to it, so assistive technology and UiAutomator see GPUI's node
     * tree under it. The content is a stack of wrappers over that view, and the soft-keyboard
     * proxy is added after it, so child 0 is always the way down.
     */
    public View gpuiA11yHost() {
        View view = findViewById(android.R.id.content);
        if (view == null) return null;
        while (view instanceof ViewGroup && ((ViewGroup) view).getChildCount() > 0) {
            view = ((ViewGroup) view).getChildAt(0);
        }
        final View host = view;
        runOnUiThread(() -> trackA11yHostOffset(host));
        return view;
    }

    private View a11yHost;
    private ViewTreeObserver.OnGlobalLayoutListener a11yHostLayout;
    private int a11yHostX = Integer.MIN_VALUE;
    private int a11yHostY = Integer.MIN_VALUE;

    /**
     * Tells Rust where the accessibility host view sits in the window, now and after every
     * layout pass that moves it (rotation, the status bar showing or hiding). GPUI's node
     * bounds are relative to the window, but AccessKit places them relative to the host view,
     * which is laid out below the status bar when the window is not edge to edge.
     */
    private void trackA11yHostOffset(View host) {
        if (a11yHostLayout != null) return;
        a11yHost = host;
        a11yHostLayout = () -> reportA11yHostOffset(host);
        host.getViewTreeObserver().addOnGlobalLayoutListener(a11yHostLayout);
        reportA11yHostOffset(host);
    }

    private void reportA11yHostOffset(View host) {
        int[] location = new int[2];
        host.getLocationInWindow(location);
        if (location[0] == a11yHostX && location[1] == a11yHostY) return;
        a11yHostX = location[0];
        a11yHostY = location[1];
        nativeA11yHostOffset(a11yHostX, a11yHostY);
    }

    public void gpuiShowKeyboard(int keyboardType, int field, long session) {
        runOnUiThread(() -> {
            if (input == null) {
                input = new InputProxy();
                input.setAlpha(0f);
                input.setPadding(0, 0, 0, 0);
                addContentView(input, new ViewGroup.LayoutParams(1, 1));
            }
            input.reset(session);
            this.keyboardType = keyboardType;
            this.field = field;
            applyField();
            input.requestFocus();
            InputMethodManager imm = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
            // A proxy added and focused in this same pass has not been laid out, and the IME
            // does not treat it as the served view yet, so restarting input and showing the
            // keyboard right away are ignored: the first text field never got a keyboard on
            // some phones. Do both on the proxy's next turn of the UI loop, unless a hide (which
            // clears focus) came in first. The user tapped a text field, so ask explicitly:
            // some keyboards ignore SHOW_IMPLICIT.
            final InputProxy proxy = input;
            proxy.post(() -> {
                if (!proxy.hasFocus()) return;
                imm.restartInput(proxy);
                imm.showSoftInput(proxy, 0);
            });
        });
    }

    /**
     * The focused field is for {@code field} now: the keyboard up starts over for it, in the
     * same session, keeping what the proxy holds.
     */
    public void gpuiSetTextField(int field) {
        runOnUiThread(() -> {
            this.field = field;
            if (input == null || !input.hasFocus()) return;
            input.restartFor(this::applyField);
        });
    }

    /** Has the proxy take the input type and the action key of the focused field. */
    private void applyField() {
        int type;
        int options = EditorInfo.IME_FLAG_NO_EXTRACT_UI;
        switch (field) {
            case FIELD_SINGLE_LINE:
                type = InputType.TYPE_CLASS_TEXT;
                options |= EditorInfo.IME_ACTION_DONE;
                break;
            case FIELD_SEARCH:
                type = InputType.TYPE_CLASS_TEXT;
                options |= EditorInfo.IME_ACTION_SEARCH;
                break;
            case FIELD_TERMINAL:
                type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                        | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD;
                options |= EditorInfo.IME_ACTION_NONE | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING;
                break;
            case FIELD_PASSWORD:
                type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD;
                options |= EditorInfo.IME_ACTION_GO | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING;
                break;
            default:
                type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES;
                break;
        }
        switch (keyboardType) {
            case 1: type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS; break;
            case 2: type = InputType.TYPE_CLASS_PHONE; break;
            case 3: type = InputType.TYPE_CLASS_NUMBER; break;
            case 4: type = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI; break;
            case 5: type = InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_DECIMAL; break;
        }
        input.setInputType(type);
        input.setImeOptions(options);
    }

    /** Hides the keyboard, leaving the field focused in GPUI: a tap on it brings the keyboard back. */
    private void hideKeyboard() {
        InputMethodManager imm = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
        imm.hideSoftInputFromWindow(input.getWindowToken(), 0);
    }

    public void gpuiHideKeyboard(long session) {
        runOnUiThread(() -> {
            if (input == null) return;
            input.reset(session);
            InputMethodManager imm = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
            imm.hideSoftInputFromWindow(input.getWindowToken(), 0);
            input.clearFocus();
        });
    }

    /**
     * Has the proxy hold the focused field's text and selection (UTF-16 offsets), in a
     * new session: Rust calls it when the field changed outside the keyboard.
     */
    public void gpuiMirrorKeyboard(long session, String text, int start, int end) {
        runOnUiThread(() -> {
            if (input == null) return;
            input.mirror(session, text, start, end);
        });
    }

    /**
     * The keyboard's side of the focused field. It holds the field's text, selection and
     * the part being composed, as a native field does, so the keyboard sees the text around
     * the cursor; after each edit its state goes to Rust, which applies the difference.
     */
    private final class InputProxy extends EditText {
        private long session;
        private int depth;
        /** Counts the keyboard's restarts: a connection made before the last one is stale. */
        private int generation;

        InputProxy() {
            super(GpuiInputActivity.this);
            addTextChangedListener(new TextWatcher() {
                public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
                public void onTextChanged(CharSequence s, int start, int before, int count) {}
                public void afterTextChanged(Editable text) {
                    // Hardware keyboards edit the widget directly, outside its
                    // InputConnection. IME mutations are batched by depth below.
                    if (depth == 0) { depth++; endEdit(); }
                }
            });
        }

        @Override public boolean onTextContextMenuItem(int id) {
            if (id == android.R.id.paste && field == FIELD_MULTI_LINE) {
                ClipboardManager clipboard = getSystemService(ClipboardManager.class);
                ClipData clip = clipboard == null ? null : clipboard.getPrimaryClip();
                if (clip != null && clip.getItemCount() > 0 && clip.getDescription().hasMimeType("image/*")) {
                    Uri uri = clip.getItemAt(0).getUri();
                    if (uri != null && "content".equals(uri.getScheme())) {
                        long pastedIn = session;
                        new Thread(() -> pasteImage(uri, null, pastedIn)).start();
                        return true;
                    }
                }
            }
            return super.onTextContextMenuItem(id);
        }

        void reset(long nextSession) {
            depth++;
            getText().clear();
            session = nextSession;
            generation++;
            depth = 0;
        }

        /**
         * Changes the proxy with {@code change} (its input type, its action key) without
         * the edit reaching Rust, then has the keyboard start over on it.
         */
        void restartFor(Runnable change) {
            depth++;
            change.run();
            depth = 0;
            generation++;
            ((InputMethodManager) getSystemService(INPUT_METHOD_SERVICE)).restartInput(this);
        }

        /**
         * Hold {@code next} with the selection from {@code start} to {@code end}, in
         * session {@code nextSession}. The keyboard starts over when the text changed or
         * it was composing, as it does when a native field's text is set.
         */
        void mirror(long nextSession, String next, int start, int end) {
            Editable text = getText();
            boolean changed = !text.toString().equals(next);
            boolean composing = BaseInputConnection.getComposingSpanStart(text) >= 0;
            depth++;
            if (changed) text.replace(0, text.length(), next);
            BaseInputConnection.removeComposingSpans(text);
            Selection.setSelection(text, Math.min(start, next.length()), Math.min(end, next.length()));
            session = nextSession;
            depth = 0;
            if (changed || composing) {
                generation++;
                ((InputMethodManager) getSystemService(INPUT_METHOD_SERVICE)).restartInput(this);
            }
        }

        private void endEdit() {
            if (--depth != 0) return;
            Editable text = getText();
            if (field == FIELD_TERMINAL) {
                // Let the IME compose locally. Once committed, only the PTY
                // can echo that text or decide how a subsequent key edits it.
                if (text.length() > 0 && BaseInputConnection.getComposingSpanStart(text) < 0) {
                    nativeTerminalInput(session, text.toString());
                    depth++;
                    text.clear();
                    depth--;
                }
                return;
            }
            int start = Math.max(0, Selection.getSelectionStart(text));
            int end = Math.max(0, Selection.getSelectionEnd(text));
            nativeImeState(session, text.toString(), Math.min(start, end), Math.max(start, end),
                    BaseInputConnection.getComposingSpanStart(text),
                    BaseInputConnection.getComposingSpanEnd(text));
        }

        @Override public boolean onKeyPreIme(int code, KeyEvent event) {
            if (field != FIELD_TERMINAL && code == KeyEvent.KEYCODE_BACK && event.getAction() == KeyEvent.ACTION_UP) {
                nativeImeDone(session);
            }
            return super.onKeyPreIme(code, event);
        }

        @Override public InputConnection onCreateInputConnection(EditorInfo info) {
            InputConnection connection = super.onCreateInputConnection(info);
            if (connection == null) return null;
            // Only a composer takes images: never a password, whose keyboard keeps no clipboard.
            if (field == FIELD_MULTI_LINE) info.contentMimeTypes = CONTENT_TYPES;
            final int connectionGeneration = generation;
            return new InputConnectionWrapper(connection, false) {
                @Override public boolean beginBatchEdit() {
                    if (connectionGeneration != generation) return false;
                    depth++;
                    return super.beginBatchEdit();
                }
                @Override public boolean endBatchEdit() {
                    if (connectionGeneration != generation) return false;
                    boolean result = super.endBatchEdit();
                    if (depth > 0) endEdit();
                    return result;
                }
                @Override public boolean setComposingText(CharSequence text, int cursor) {
                    if (connectionGeneration != generation) return false;
                    depth++;
                    try { return super.setComposingText(text, cursor); }
                    finally { endEdit(); }
                }
                @Override public boolean setComposingRegion(int start, int end) {
                    if (connectionGeneration != generation) return false;
                    depth++;
                    try { return super.setComposingRegion(start, end); }
                    finally { endEdit(); }
                }
                @Override public boolean finishComposingText() {
                    if (connectionGeneration != generation) return false;
                    depth++;
                    try { return super.finishComposingText(); }
                    finally { endEdit(); }
                }
                @Override public boolean commitText(CharSequence text, int cursor) {
                    if (connectionGeneration != generation) return false;
                    depth++;
                    try { return super.commitText(text, cursor); }
                    finally { endEdit(); }
                }
                @Override public boolean setSelection(int start, int end) {
                    if (connectionGeneration != generation) return false;
                    depth++;
                    try { return super.setSelection(start, end); }
                    finally { endEdit(); }
                }
                private boolean terminalBackspace(int before) {
                    if (field != FIELD_TERMINAL || before < 1 || getText().length() != 0) return false;
                    nativeTerminalInput(session, null);
                    return true;
                }
                @Override public boolean deleteSurroundingText(int before, int after) {
                    if (connectionGeneration != generation) return false;
                    if (terminalBackspace(before)) return true;
                    depth++;
                    try { return super.deleteSurroundingText(before, after); }
                    finally { endEdit(); }
                }
                @Override public boolean deleteSurroundingTextInCodePoints(int before, int after) {
                    if (connectionGeneration != generation) return false;
                    if (terminalBackspace(before)) return true;
                    depth++;
                    try { return super.deleteSurroundingTextInCodePoints(before, after); }
                    finally { endEdit(); }
                }
                @Override public boolean sendKeyEvent(KeyEvent event) {
                    if (connectionGeneration != generation) return false;
                    if (event.getKeyCode() == KeyEvent.KEYCODE_DEL) {
                        if (event.getAction() == KeyEvent.ACTION_DOWN) deleteBack(event);
                        return true;
                    }
                    if (event.getKeyCode() == KeyEvent.KEYCODE_ENTER) {
                        if (event.getAction() == KeyEvent.ACTION_DOWN) enter();
                        return true;
                    }
                    return super.sendKeyEvent(event);
                }
                /** Enter: a new line in lines of text, else Enter pressed in the field. */
                private void enter() {
                    if (field == FIELD_MULTI_LINE) {
                        commitText("\n", 1);
                        return;
                    }
                    finishComposingText();
                    nativeImeAction(session);
                }
                /**
                 * The keyboard's Delete key, as a native field's key listener takes it: the
                 * selection, else what is before the cursor, also inside the word being
                 * composed. Samsung's keyboard sends it while a word is still composed; the
                 * connection's deletions start before that word instead, so they deleted
                 * the space before it, or nothing when it began the text.
                 */
                private void deleteBack(KeyEvent event) {
                    if (terminalBackspace(1)) return;
                    depth++;
                    try { TextKeyListener.getInstance().backspace(InputProxy.this, getText(), event.getKeyCode(), event); }
                    finally { endEdit(); }
                }
                @Override public boolean commitContent(InputContentInfo content, int flags, Bundle options) {
                    if (connectionGeneration != generation) return false;
                    if ((flags & InputConnection.INPUT_CONTENT_GRANT_READ_URI_PERMISSION) != 0) {
                        try {
                            content.requestPermission();
                        } catch (Exception error) {
                            Log.w(TAG, "no permission to read the keyboard's content", error);
                            return false;
                        }
                    }
                    String type = content.getDescription().getMimeType(0);
                    long pastedIn = session;
                    new Thread(() -> pasteContent(content, type, pastedIn)).start();
                    return true;
                }
                @Override public boolean performEditorAction(int action) {
                    if (connectionGeneration != generation) return false;
                    if (field != FIELD_TERMINAL && action == EditorInfo.IME_ACTION_DONE) {
                        finishComposingText();
                        hideKeyboard();
                        return true;
                    }
                    enter();
                    if (action == EditorInfo.IME_ACTION_SEARCH) hideKeyboard();
                    return true;
                }
            };
        }
    }

    /**
     * Reads what the keyboard pasted in input session {@code session} and hands it to Rust,
     * off the UI thread: a content provider may take a while to give up an image. Rust
     * drops it if the keyboard has moved to another field meanwhile.
     */
    private void pasteContent(InputContentInfo content, String type, long session) {
        try {
            pasteImage(content.getContentUri(), type, session);
        } finally {
            content.releasePermission();
        }
    }

    private void pasteImage(Uri uri, String type, long session) {
        long max = nativeMaxPastedBytes();
        try (InputStream in = getContentResolver().openInputStream(uri)) {
            if (type == null) {
                type = getContentResolver().getType(uri);
                if (type == null || !type.startsWith("image/")) {
                    return;
                }
            }
            if (in == null || max == 0) {
                return;
            }
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            byte[] chunk = new byte[64 * 1024];
            for (int read = in.read(chunk); read > 0; read = in.read(chunk)) {
                if (bytes.size() + read > max) {
                    runOnUiThread(() -> Toast.makeText(this, "That is larger than " + max / (1024 * 1024) + " MB: it can't be attached.", Toast.LENGTH_LONG).show());
                    return;
                }
                bytes.write(chunk, 0, read);
            }
            nativeKeyboardContent(session, type, bytes.toByteArray());
        } catch (IOException | SecurityException error) {
            Log.w(TAG, "couldn't read the pasted image", error);
        }
    }

    private static native void nativeImeState(long session, String text, int selectionStart,
            int selectionEnd, int composingStart, int composingEnd);

    private static native void nativeImeDone(long session);

    private static native void nativeImeAction(long session);
    private static native void nativeTerminalInput(long session, String text);

    private static native void nativeInsetsChanged();

    private static native void nativeA11yClients(boolean connected);

    private static native void nativeA11yHostOffset(int x, int y);

    private static native void nativeBack();

    private static native void nativeKeyboardContent(long session, String type, byte[] bytes);

    /**
     * The most the keyboard may paste at once, in bytes, as the app takes it: larger
     * content stops being read once it passes this, rather than being held whole first.
     * None until the app takes what the keyboard pastes.
     */
    private static native long nativeMaxPastedBytes();
}
