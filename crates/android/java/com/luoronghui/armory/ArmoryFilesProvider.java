package com.luoronghui.armory;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.Environment;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileNotFoundException;
import java.util.ArrayList;
import java.util.List;

/**
 * 极简文件共享 Provider（不依赖 androidx FileProvider）。
 *
 * 用途：Android 9（API 28）没有 MediaStore.Downloads，下载完成的文件由
 * {@link LegacyDownloads} 直接写入公共「下载」目录，再把该文件以 content:// 形式交给
 * 系统安装器 / 预览程序打开（targetSdk ≥ 24 不允许再传 file:// URI）。
 *
 * 只读，且只放行本应用自己的目录与「下载/Armory」子目录，其他路径一律拒绝。
 */
public final class ArmoryFilesProvider extends ContentProvider {
    static final String AUTHORITY = "com.luoronghui.armory.files";
    private static final String PREFIX = "/f/";

    /** 生成指向某个文件的 content:// URI（路径整体编码成单个路径段） */
    static Uri uriFor(File file) {
        return Uri.parse("content://" + AUTHORITY + PREFIX + Uri.encode(file.getAbsolutePath(), ""));
    }

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        File f = resolve(uri);
        if (!f.isFile()) throw new FileNotFoundException(f.getAbsolutePath());
        return ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public String getType(Uri uri) {
        try {
            return mimeOf(resolve(uri).getName());
        } catch (Throwable t) {
            return "application/octet-stream";
        }
    }

    @Override
    public Cursor query(Uri uri, String[] projection, String selection, String[] selectionArgs, String sortOrder) {
        try {
            File f = resolve(uri);
            String[] cols = projection != null ? projection
                    : new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
            MatrixCursor c = new MatrixCursor(cols, 1);
            Object[] row = new Object[cols.length];
            for (int i = 0; i < cols.length; i++) {
                if (OpenableColumns.DISPLAY_NAME.equals(cols[i])) {
                    row[i] = f.getName();
                } else if (OpenableColumns.SIZE.equals(cols[i])) {
                    row[i] = f.length();
                } else {
                    row[i] = null;
                }
            }
            c.addRow(row);
            return c;
        } catch (Throwable t) {
            return null;
        }
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        return null;
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] selectionArgs) {
        return 0;
    }

    @Override
    public int delete(Uri uri, String selection, String[] selectionArgs) {
        return 0;
    }

    // ------------------------------------------------------------------

    private File resolve(Uri uri) throws FileNotFoundException {
        String path = pathOf(uri);
        if (path == null || path.isEmpty()) throw new FileNotFoundException("bad uri: " + uri);
        File f = new File(path);
        if (!allowed(f)) throw new FileNotFoundException("denied: " + path);
        return f;
    }

    private static String pathOf(Uri uri) {
        String enc = uri.getEncodedPath();
        if (enc == null || !enc.startsWith(PREFIX)) return null;
        return Uri.decode(enc.substring(PREFIX.length()));
    }

    /** 只允许本应用目录与公共「下载/Armory」，避免这个 Provider 变成任意文件读取通道 */
    private boolean allowed(File f) {
        try {
            String cp = f.getCanonicalPath();
            for (String root : roots()) {
                if (root == null) continue;
                String r = new File(root).getCanonicalPath();
                if (cp.equals(r) || cp.startsWith(r + File.separator)) return true;
            }
        } catch (Throwable ignored) {
        }
        return false;
    }

    private List<String> roots() {
        List<String> list = new ArrayList<>();
        Context ctx = getContext();
        if (ctx == null) return list;
        try {
            list.add(ctx.getFilesDir().getAbsolutePath());
            if (ctx.getCacheDir() != null) list.add(ctx.getCacheDir().getAbsolutePath());
            if (ctx.getExternalFilesDir(null) != null) list.add(ctx.getExternalFilesDir(null).getAbsolutePath());
            if (ctx.getExternalCacheDir() != null) list.add(ctx.getExternalCacheDir().getAbsolutePath());
            File pub = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS);
            if (pub != null) {
                list.add(new File(pub, "armory").getAbsolutePath());
                list.add(new File(pub, "Armory").getAbsolutePath());
            }
        } catch (Throwable ignored) {
        }
        return list;
    }

    private static String mimeOf(String name) {
        int dot = name.lastIndexOf('.');
        String ext = dot >= 0 ? name.substring(dot + 1).toLowerCase(java.util.Locale.ROOT) : "";
        switch (ext) {
            case "mp4":
            case "m4v":
                return "video/mp4";
            case "mov":
                return "video/quicktime";
            case "webm":
                return "video/webm";
            case "mkv":
                return "video/x-matroska";
            case "flv":
                return "video/x-flv";
            case "ts":
                return "video/mp2t";
            case "mp3":
                return "audio/mpeg";
            case "m4a":
                return "audio/mp4";
            case "ogg":
            case "opus":
                return "audio/ogg";
            case "flac":
                return "audio/flac";
            case "wav":
                return "audio/wav";
            case "jpg":
            case "jpeg":
                return "image/jpeg";
            case "png":
                return "image/png";
            case "gif":
                return "image/gif";
            case "webp":
                return "image/webp";
            case "pdf":
                return "application/pdf";
            case "zip":
                return "application/zip";
            case "apk":
                return "application/vnd.android.package-archive";
            case "json":
                return "application/json";
            case "csv":
                return "text/csv";
            case "txt":
            case "md":
            case "log":
                return "text/plain";
            default:
                return "application/octet-stream";
        }
    }
}
