package dev.gpui.mobile;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.util.Log;
import android.webkit.MimeTypeMap;
import android.widget.Toast;
import androidx.core.content.FileProvider;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.util.Locale;
import java.util.concurrent.TimeUnit;

/** Only copies made for an explicit export are accessible through the provider. */
public final class GpuiExport extends Activity {
    private static final int SAVE = 1;

    /** Called on a Rust worker. Only the URI crosses process boundaries. */
    public static void export(Activity host, String action, String name,
                              String mime, String extension, byte[] bytes) {
        File directory = new File(host.getCacheDir(), "exports");
        try {
            if (!directory.isDirectory() && !directory.mkdirs() && !directory.isDirectory()) {
                throw new IOException("Cannot create export cache");
            }
            File[] old = directory.listFiles();
            long cutoff = System.currentTimeMillis() - TimeUnit.DAYS.toMillis(1);
            if (old != null) {
                for (File file : old) {
                    if (file.lastModified() < cutoff) {
                        file.delete();
                    }
                }
            }
            File file = File.createTempFile("export-", extension.isEmpty() ? null : "." + extension, directory);
            try (FileOutputStream stream = new FileOutputStream(file)) {
                stream.write(bytes);
            }
            String base = new File(name).getName().replaceAll("[\\p{Cntrl}/\\\\]", "_");
            int dot = base.lastIndexOf('.');
            if (extension.isEmpty()) {
                String type = dot > 0 ? MimeTypeMap.getSingleton().getMimeTypeFromExtension(
                    base.substring(dot + 1).toLowerCase(Locale.ROOT)) : null;
                String original = base;
                host.runOnUiThread(() -> present(host, file, action, original, type == null ? mime : type));
                return;
            }
            if (dot > 0) {
                base = base.substring(0, dot);
            }
            String title = (base.isEmpty() ? noun(mime).toLowerCase(Locale.ROOT) : base) + "." + extension;
            host.runOnUiThread(() -> present(host, file, action, title, mime));
        } catch (IOException | RuntimeException error) {
            failed(host, mime, error);
        }
    }

    private static void present(Activity host, File file, String action, String title, String mime) {
        try {
            if ("save".equals(action)) {
                host.startActivity(new Intent(host, GpuiExport.class)
                    .putExtra("file", file.getName()).putExtra(Intent.EXTRA_TITLE, title).setType(mime));
                return;
            }
            Uri uri = FileProvider.getUriForFile(host, host.getPackageName() + ".exports", file, title);
            ClipData clip = ClipData.newUri(host.getContentResolver(), title, uri);
            if ("copy".equals(action)) {
                host.getSystemService(ClipboardManager.class).setPrimaryClip(clip);
                if (Build.VERSION.SDK_INT < 33) {
                    Toast.makeText(host, noun(mime) + " copied", Toast.LENGTH_SHORT).show();
                }
                return;
            }
            boolean share = "share".equals(action);
            Intent intent = share
                ? new Intent(Intent.ACTION_SEND).setType(mime).putExtra(Intent.EXTRA_STREAM, uri)
                : new Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime);
            intent.setClipData(clip);
            intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
            host.startActivity(Intent.createChooser(intent, (share ? "Share " : "Open ") + noun(mime).toLowerCase(Locale.ROOT)));
        } catch (RuntimeException error) {
            file.delete();
            failed(host, mime, error);
        }
    }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (state != null) {
            return;
        }
        Intent picker = new Intent(Intent.ACTION_CREATE_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType(getIntent().getType())
            .putExtra(Intent.EXTRA_TITLE, getIntent().getStringExtra(Intent.EXTRA_TITLE));
        try {
            startActivityForResult(picker, SAVE);
        } catch (RuntimeException error) {
            failed(this, getIntent().getType(), error);
            source().delete();
            finish();
        }
    }

    private File source() {
        return new File(new File(getCacheDir(), "exports"), getIntent().getStringExtra("file"));
    }

    @Override protected void onActivityResult(int code, int result, Intent data) {
        super.onActivityResult(code, result, data);
        File file = source();
        if (code != SAVE || result != RESULT_OK || data == null || data.getData() == null) {
            file.delete();
            finish();
            return;
        }
        Uri destination = data.getData();
        new Thread(() -> {
            try {
                try (FileInputStream in = new FileInputStream(file);
                     OutputStream out = getContentResolver().openOutputStream(destination, "w")) {
                    if (out == null) {
                        throw new IOException("Cannot write file");
                    }
                    byte[] buffer = new byte[65536];
                    for (int n; (n = in.read(buffer)) != -1;) {
                        out.write(buffer, 0, n);
                    }
                }
                runOnUiThread(() -> Toast.makeText(this, noun(getIntent().getType()) + " saved", Toast.LENGTH_SHORT).show());
            } catch (IOException | RuntimeException error) {
                failed(this, getIntent().getType(), error);
            } finally {
                file.delete();
                runOnUiThread(this::finish);
            }
        }).start();
    }

    private static void failed(Activity host, String mime, Exception error) {
        Log.w("GpuiExport", "Export failed", error);
        String text = "Could not export " + noun(mime).toLowerCase(Locale.ROOT);
        host.runOnUiThread(() -> Toast.makeText(host, text, Toast.LENGTH_LONG).show());
    }

    /** What the user is told a file of the type mime is. */
    private static String noun(String mime) {
        return mime.startsWith("image/") ? "Image" : "File";
    }
}
