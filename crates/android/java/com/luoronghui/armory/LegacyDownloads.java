package com.luoronghui.armory;

import android.Manifest;
import android.content.Context;
import android.content.pm.PackageManager;
import android.media.MediaScannerConnection;
import android.os.Build;
import android.os.Environment;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * Android 9（API 28）的「保存到系统下载目录」实现。
 *
 * API 29+ 仍由 Rust 侧走 MediaStore.Downloads（分区存储，无需任何存储权限），本类不参与，
 * 高版本用户的行为与之前完全一致。
 *
 * Android 9 没有 MediaStore.Downloads，只能直接写公共「下载」目录：
 * - 有 WRITE_EXTERNAL_STORAGE：写 Download/Armory/<名>，文件管理器/媒体库能直接看到；
 * - 没授权：降级写应用私有目录，名字不变，仍能打开/安装，只是不在系统「下载」里。
 *
 * 返回 "位置标签\ncontent://URI"（由 Rust 侧按换行拆分），URI 交给系统安装器/预览程序时可用。
 */
public final class LegacyDownloads {
    private LegacyDownloads() {
    }

    static String publish(Context ctx, String srcPath, String displayName, String relPath) throws Exception {
        if (displayName == null || displayName.trim().isEmpty()) displayName = "download.bin";

        String sub = relPath == null ? "" : relPath;
        if (sub.startsWith("Download")) sub = sub.substring("Download".length());
        while (sub.startsWith("/")) sub = sub.substring(1);

        File base;
        String labelPrefix;
        if (hasWritePermission(ctx)) {
            File pub = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS);
            if (pub == null) throw new Exception("取不到系统下载目录");
            base = sub.isEmpty() ? pub : new File(pub, sub);
            labelPrefix = "Download" + (sub.isEmpty() ? "" : "/" + sub);
        } else {
            File ext = ctx.getExternalFilesDir(null);
            if (ext == null) ext = ctx.getFilesDir();
            base = sub.isEmpty() ? ext : new File(ext, sub);
            labelPrefix = "应用私有目录" + (sub.isEmpty() ? "" : "/" + sub);
        }
        if (!base.isDirectory() && !base.mkdirs()) {
            throw new Exception("无法创建目录：" + base.getAbsolutePath());
        }

        File out = uniqueFile(base, displayName.trim());
        copyFile(new File(srcPath), out);
        // 让文件管理器 / 媒体库及时看到（音视频预览依赖媒体库索引；失败不影响保存结果）
        try {
            MediaScannerConnection.scanFile(ctx, new String[]{out.getAbsolutePath()}, null, null);
        } catch (Throwable ignored) {
        }
        return labelPrefix + "/" + out.getName() + "\n" + ArmoryFilesProvider.uriFor(out);
    }

    /** Android 9 及以下写公共「下载」目录所需的存储权限；高版本恒为 true（不走本类） */
    static boolean hasWritePermission(Context ctx) {
        if (Build.VERSION.SDK_INT >= 29) return true;
        if (Build.VERSION.SDK_INT < 23) return true;
        try {
            return ctx.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE)
                    == PackageManager.PERMISSION_GRANTED;
        } catch (Throwable t) {
            return false;
        }
    }

    /** 重名时按「名字 (1).后缀」递增，避免覆盖用户已有的文件 */
    private static File uniqueFile(File dir, String name) {
        String stem = name;
        String ext = "";
        int dot = name.lastIndexOf('.');
        if (dot > 0) {
            stem = name.substring(0, dot);
            ext = name.substring(dot);
        }
        File f = new File(dir, name);
        int i = 1;
        while (f.exists() && i < 1000) {
            f = new File(dir, stem + " (" + i + ")" + ext);
            i++;
        }
        return f;
    }

    private static void copyFile(File src, File dst) throws Exception {
        InputStream in = new FileInputStream(src);
        try {
            OutputStream out = new FileOutputStream(dst);
            try {
                byte[] buf = new byte[128 * 1024];
                int n;
                while ((n = in.read(buf)) > 0) {
                    out.write(buf, 0, n);
                }
                out.flush();
            } finally {
                try {
                    out.close();
                } catch (Throwable ignored) {
                }
            }
        } finally {
            try {
                in.close();
            } catch (Throwable ignored) {
            }
        }
    }
}
