package com.luoronghui.armory;

import android.content.Context;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.BitmapShader;
import android.graphics.Canvas;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.Typeface;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.util.LruCache;
import android.widget.ImageView;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Komi 图标/头像加载器（对齐原版 Komi Store）：
 * - 列表卡片：使用后台/接口返回的 owner.avatarUrl 显示创作者头像，失败回落占位。
 * - 详情页（preferLocal=true）：若关联应用已在本机安装或已有下载的 APK，优先显示本机应用图标
 *   （InstalledAppIcon 逻辑：getApplicationIcon → APK 内嵌图标），失败回落创作者头像。
 * - 内存 LruCache + 磁盘缓存（cacheDir/gh_avatars，按完整 URL 哈希存取）；并发同 key 合并请求；适配 ListView 回收（tag 校验）。
 */
public final class AvatarLoader {
    private static final LruCache<String, Bitmap> MEM = new LruCache<String, Bitmap>(200);
    private static final ExecutorService POOL = Executors.newFixedThreadPool(4);
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final Map<String, List<ImageView>> WAITERS = new HashMap<>();
    private static final Map<String, Bitmap> PH_CACHE = new HashMap<>();
    private static boolean phCacheDark = false;

    private AvatarLoader() {}

    /** 兼容旧调用：仅按创作者头像加载。 */
    public static void load(Context ctx, String fullName, final ImageView iv, int sizeDp) {
        loadRepo(ctx, ownerOf(fullName), fullName, "", "", false, iv, sizeDp);
    }

    /**
     * @param name          仓库/应用名（用于占位字母与无头像时的兜底）
     * @param fullName      owner/repo
     * @param ownerAvatarUrl 原版 owner.avatarUrl（可空，空时回退 github.com/<owner>.png?size=192）
     * @param apkPath       本地下载的 APK 路径（可空；详情页优先用它解析包名与本机应用图标）
     * @param preferLocal   详情页传 true：有本地应用图标优先用本地图标；卡片传 false 用创作者头像
     */
    public static void loadRepo(Context ctx, String name, String fullName, String ownerAvatarUrl,
                                String apkPath, boolean preferLocal, final ImageView iv, int sizeDp) {
        if (ctx == null || iv == null) return;
        final Context appCtx = ctx.getApplicationContext();
        final String fn = fullName == null ? "" : fullName.trim();
        String owner = ownerOf(fn);
        String label = (name == null || name.trim().isEmpty()) ? (owner.isEmpty() ? fn : owner) : name.trim();

        String avUrl = ownerAvatarUrl == null ? "" : ownerAvatarUrl.trim();
        if (avUrl.isEmpty() && !owner.isEmpty()) {
            avUrl = "https://github.com/" + owner + ".png?size=192";
        }
        final String finalAvUrl = avUrl;
        final String apk = apkPath == null ? "" : apkPath.trim();
        final String localKey = (preferLocal || !finalAvUrl.isEmpty() ? !apk.isEmpty() : false) ? "apk:" + apk : "";
        // 卡片优先头像：仅当没有头像 URL 或头像失败时才用本地图标兜底
        final String key = preferLocal && !localKey.isEmpty() ? localKey : ("av:" + finalAvUrl);
        final String labelKey = label;
        final int px = Math.max(48, Math.round(sizeDp * ctx.getResources().getDisplayMetrics().density * 2.2f));

        iv.setTag(key);
        Bitmap hit = MEM.get(key);
        if (hit != null && !hit.isRecycled()) {
            iv.setImageBitmap(hit);
            return;
        }
        iv.setImageBitmap(placeholder(appCtx, labelKey, px));
        if (key.equals("av:")) {
            // 连 owner 都没有，只能停在占位图
            return;
        }

        synchronized (WAITERS) {
            List<ImageView> list = WAITERS.get(key);
            if (list != null) {
                list.add(iv);
                return;
            }
            list = new ArrayList<>();
            list.add(iv);
            WAITERS.put(key, list);
        }

        POOL.execute(new Runnable() {
            @Override public void run() {
                Bitmap bm = null;
                try {
                    bm = MEM.get(key);
                    if (bm == null) bm = loadFromDisk(appCtx, key, px);
                    if (bm == null && key.startsWith("apk:")) {
                        bm = localAppIcon(appCtx, apk, px);
                        if (bm != null) saveToDisk(appCtx, key, px, bm);
                    }
                    if (bm == null && !finalAvUrl.isEmpty()) {
                        String avKey = "av:" + finalAvUrl;
                        bm = MEM.get(avKey);
                        if (bm == null) bm = loadFromDisk(appCtx, avKey, px);
                        if (bm == null) {
                            bm = download(finalAvUrl, px);
                            if (bm != null) saveToDisk(appCtx, avKey, px, bm);
                        }
                        if (bm != null) MEM.put(avKey, bm);
                    }
                    // 头像加载失败时，若有本地 APK/已安装应用图标则兜底显示应用图标
                    if (bm == null && !apk.isEmpty()) {
                        String lk = "apk:" + apk;
                        bm = MEM.get(lk);
                        if (bm == null) bm = loadFromDisk(appCtx, lk, px);
                        if (bm == null) {
                            bm = localAppIcon(appCtx, apk, px);
                            if (bm != null) saveToDisk(appCtx, lk, px, bm);
                        }
                    }
                } catch (Throwable ignored) {}

                final Bitmap result = bm;
                MAIN.post(new Runnable() {
                    @Override public void run() {
                        if (result != null && !result.isRecycled()) {
                            MEM.put(key, result);
                        }
                        List<ImageView> views;
                        synchronized (WAITERS) {
                            views = WAITERS.remove(key);
                        }
                        if (views != null) {
                            for (ImageView target : views) {
                                if (target == null) continue;
                                Object tag = target.getTag();
                                if (tag instanceof String && key.equals(tag) && result != null && !result.isRecycled()) {
                                    target.setImageBitmap(result);
                                }
                            }
                        }
                    }
                });
            }
        });
    }

    private static String ownerOf(String fullName) {
        String fn = fullName == null ? "" : fullName.trim();
        String owner = fn.contains("/") ? fn.substring(0, fn.indexOf('/')) : fn;
        return owner.trim();
    }

    /** 对齐原版 InstalledAppIcon.android.kt：已安装应用图标 → APK 文件内嵌图标。 */
    private static Bitmap localAppIcon(Context appCtx, String apkPath, int px) {
        try {
            File f = new File(apkPath);
            if (!f.isFile()) return null;
            PackageManager pm = appCtx.getPackageManager();
            PackageInfo pi;
            if (Build.VERSION.SDK_INT >= 33) {
                pi = pm.getPackageArchiveInfo(apkPath, PackageManager.PackageInfoFlags.of(0L));
            } else {
                pi = pm.getPackageArchiveInfo(apkPath, 0);
            }
            if (pi == null) return null;
            if (pi.packageName != null && !pi.packageName.isEmpty()) {
                try {
                    Drawable d = pm.getApplicationIcon(pi.packageName);
                    Bitmap b = drawableToBitmap(d, px);
                    if (b != null) return roundSquare(b, px);
                } catch (Throwable ignored) {}
            }
            if (pi.applicationInfo != null) {
                pi.applicationInfo.sourceDir = apkPath;
                pi.applicationInfo.publicSourceDir = apkPath;
                Drawable d = pi.applicationInfo.loadIcon(pm);
                Bitmap b = drawableToBitmap(d, px);
                if (b != null) return roundSquare(b, px);
            }
        } catch (Throwable ignored) {}
        return null;
    }

    private static Bitmap drawableToBitmap(Drawable d, int px) {
        if (d == null) return null;
        if (d instanceof BitmapDrawable && ((BitmapDrawable) d).getBitmap() != null) {
            return ((BitmapDrawable) d).getBitmap();
        }
        Bitmap b = Bitmap.createBitmap(px, px, Bitmap.Config.ARGB_8888);
        Canvas c = new Canvas(b);
        d.setBounds(0, 0, px, px);
        d.draw(c);
        return b;
    }

    private static File cacheFile(Context ctx, String key, int px) {
        File dir = new File(ctx.getCacheDir(), "gh_avatars");
        if (!dir.exists()) dir.mkdirs();
        String safe = key.startsWith("av:") ? "u_" + md5(key.substring(3)) : "p_" + md5(key.substring(4));
        return new File(dir, safe + "_" + px + ".png");
    }

    private static String md5(String s) {
        try {
            MessageDigest md = MessageDigest.getInstance("MD5");
            byte[] dig = md.digest(s.getBytes(StandardCharsets.UTF_8));
            StringBuilder sb = new StringBuilder();
            for (byte b : dig) sb.append(String.format("%02x", b));
            return sb.toString();
        } catch (Throwable t) {
            return String.valueOf(s.hashCode());
        }
    }

    private static Bitmap loadFromDisk(Context ctx, String key, int px) {
        try {
            File f = cacheFile(ctx, key, px);
            if (f.isFile() && f.length() > 0) {
                Bitmap raw = BitmapFactory.decodeFile(f.getAbsolutePath());
                return roundSquare(raw, px);
            }
        } catch (Throwable ignored) {}
        return null;
    }

    private static void saveToDisk(Context ctx, String key, int px, Bitmap bm) {
        File tmp = new File(ctx.getCacheDir(), "gh_avatars/tmp_" + key.hashCode() + "_" + System.nanoTime() + ".tmp");
        File dst = cacheFile(ctx, key, px);
        try {
            tmp.getParentFile().mkdirs();
            try (OutputStream out = new FileOutputStream(tmp)) {
                bm.compress(Bitmap.CompressFormat.PNG, 90, out);
                out.flush();
            }
            if (dst.exists()) dst.delete();
            tmp.renameTo(dst);
        } catch (Throwable t) {
            try { tmp.delete(); } catch (Throwable ignored) {}
        }
    }

    private static Bitmap download(String urlStr, int px) {
        HttpURLConnection conn = null;
        try {
            URL url = new URL(urlStr);
            conn = (HttpURLConnection) url.openConnection();
            conn.setInstanceFollowRedirects(true);
            conn.setConnectTimeout(8000);
            conn.setReadTimeout(8000);
            conn.setRequestProperty("User-Agent", "Armory-Android");
            conn.setRequestProperty("Accept", "image/png,image/jpeg,image/*,*/*;q=0.8");
            int code = conn.getResponseCode();
            if (code < 200 || code >= 300) return null;
            try (InputStream in = conn.getInputStream()) {
                Bitmap raw = BitmapFactory.decodeStream(in);
                return raw != null ? raw : null;
            }
        } catch (Throwable t) {
            return null;
        } finally {
            if (conn != null) conn.disconnect();
        }
    }

    /** 居中裁方、缩放到 px×px，并绘制圆角透明边缘，避免任何机型上显示为直角或拉伸变形。 */
    private static Bitmap roundSquare(Bitmap src, int px) {
        if (src == null) return null;
        Bitmap out = Bitmap.createBitmap(px, px, Bitmap.Config.ARGB_8888);
        Canvas c = new Canvas(out);
        float r = px * 0.20f;
        Paint bg = new Paint(Paint.ANTI_ALIAS_FLAG);
        bg.setShader(new BitmapShader(src, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP));
        Matrix m = new Matrix();
        int sw = src.getWidth(), sh = src.getHeight();
        if (sw <= 0 || sh <= 0) return null;
        float scale = Math.max(px / (float) sw, px / (float) sh);
        float dx = (px - sw * scale) / 2f;
        float dy = (px - sh * scale) / 2f;
        m.setScale(scale, scale);
        m.postTranslate(dx, dy);
        bg.getShader().setLocalMatrix(m);
        c.drawRoundRect(new RectF(0, 0, px, px), r, r, bg);
        return out;
    }

    private static Bitmap placeholder(Context ctx, String label, int px) {
        boolean dark = Ui.dark;
        synchronized (PH_CACHE) {
            if (phCacheDark != dark) {
                PH_CACHE.clear();
                phCacheDark = dark;
            }
            String clean = label == null || label.trim().isEmpty() ? "?" : label.trim();
            String k = clean.toLowerCase() + "_" + px;
            Bitmap cached = PH_CACHE.get(k);
            if (cached != null) return cached;

            Bitmap bmp = Bitmap.createBitmap(px, px, Bitmap.Config.ARGB_8888);
            Canvas c = new Canvas(bmp);
            Paint bg = new Paint(Paint.ANTI_ALIAS_FLAG);
            bg.setColor(Ui.accentBg);
            float r = px * 0.20f;
            c.drawRoundRect(new RectF(0, 0, px, px), r, r, bg);

            String ch;
            char c0 = clean.charAt(0);
            if (c0 < 128 && clean.length() >= 2 && Character.isLetterOrDigit(clean.charAt(1))) {
                ch = clean.substring(0, 2).toUpperCase();
            } else {
                ch = clean.substring(0, 1).toUpperCase();
            }
            Paint tp = new Paint(Paint.ANTI_ALIAS_FLAG);
            tp.setColor(Ui.text2);
            tp.setTypeface(Typeface.create(Typeface.DEFAULT, Typeface.BOLD));
            tp.setTextSize(ch.length() > 1 ? px * 0.34f : px * 0.44f);
            tp.setTextAlign(Paint.Align.CENTER);
            Paint.FontMetrics fm = tp.getFontMetrics();
            float ty = px / 2f - (fm.ascent + fm.descent) / 2f;
            c.drawText(ch, px / 2f, ty, tp);

            if (PH_CACHE.size() > 120) PH_CACHE.clear();
            PH_CACHE.put(k, bmp);
            return bmp;
        }
    }
}
