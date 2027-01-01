package com.vrfusion.tracker;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import java.io.File;
import java.io.FileNotFoundException;

/** Minimal read-only provider exposing only the SHA-256-verified cached update APK. */
public final class UpdateApkProvider extends ContentProvider {
    static final String AUTHORITY = "com.vrfusion.tracker.updates";
    static final String APK_FILE_NAME = "VRFusion.apk";
    static final String APK_MIME = "application/vnd.android.package-archive";
    static final Uri APK_URI = Uri.parse(UpdateChecker.APK_CONTENT_URI);
    private static final UpdateChecker.VerifiedApk VERIFIED = new UpdateChecker.VerifiedApk();

    static File apkFile(android.content.Context context) {
        return new File(new File(context.getCacheDir(), "updates"), APK_FILE_NAME);
    }

    static File partFile(android.content.Context context) {
        return new File(apkFile(context).getParentFile(), APK_FILE_NAME + ".part");
    }

    static boolean download(android.content.Context context, UpdateChecker.UpdateInfo info,UpdateChecker.Progress progress,
                            UpdateChecker.DownloadCancellation cancellation) {
        return VERIFIED.download(info,partFile(context),apkFile(context),progress,android.os.SystemClock::elapsedRealtimeNanos,cancellation);
    }

    static boolean available(android.content.Context context) {
        return VERIFIED.resolve(apkFile(context)) != null;
    }

    private File resolveAllowed(Uri uri) {
        if (getContext() == null || uri == null || !UpdateChecker.exactApkUri(uri.toString())) return null;
        return VERIFIED.resolve(apkFile(getContext()));
    }

    @Override public boolean onCreate() {
        // Providers are created before Activities. Neither a stale final nor an interrupted
        // part file may become a new process's verified update; only exact private names.
        VERIFIED.clear();
        if (getContext() != null) {
            apkFile(getContext()).delete();
            partFile(getContext()).delete();
        }
        return true;
    }
    @Override public String getType(Uri uri) { return resolveAllowed(uri) != null ? APK_MIME : null; }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!"r".equals(mode)) throw new FileNotFoundException("read-only");
        synchronized (VERIFIED) {
            File file = resolveAllowed(uri);
            if (file == null) throw new FileNotFoundException("verified update APK missing");
            return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY);
        }
    }

    @Override
    public Cursor query(Uri uri, String[] projection, String sel, String[] args, String order) {
        synchronized (VERIFIED) {
            File file = resolveAllowed(uri);
            if (file == null) return null;
            String[] cols = projection != null ? projection
                    : new String[] { OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE };
            MatrixCursor cursor = new MatrixCursor(cols, 1);
            MatrixCursor.RowBuilder row = cursor.newRow();
            for (String col : cols) {
                if (OpenableColumns.DISPLAY_NAME.equals(col)) row.add(APK_FILE_NAME);
                else if (OpenableColumns.SIZE.equals(col)) row.add(file.length());
                else row.add(null);
            }
            return cursor;
        }
    }

    @Override public Uri insert(Uri uri, ContentValues values) { return null; }
    @Override public int delete(Uri uri, String sel, String[] args) { return 0; }
    @Override public int update(Uri uri, ContentValues values, String sel, String[] args) { return 0; }
}
