package com.luoronghui.armory;

import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.net.Uri;

/**
 * 继承系统 NativeActivity（原生渲染仍由 android-activity + eframe 驱动）。
 * 唯一目的：NativeActivity 不会转发 onNewIntent，这里把新 Intent 写回 getIntent()，
 * Rust 侧（share.rs）轮询 getIntent() 即可在应用驻留后台时收到新的分享 / 打开链接。
 * 另提供本机软件页所需的 PackageManager 能力（列表 / 打开 / 应用信息 / 卸载）。
 */
public class MainActivity extends android.app.NativeActivity {
    /** 系统返回键事件：Java 侧只记录，由 Rust 决定页面返回 / 二次确认退出 */
    private volatile boolean backPending = false;

    private void requestBack() {
        backPending = true;
        android.util.Log.i("ArmoryBack", "requestBack");
    }

    /**
     * NativeActivity 会把按键直接交给 native 输入队列，系统默认的 onBackPressed 不一定会触发；
     * 因此在 dispatchKeyEvent 里拦截返回键，同时给 Android 13+ 手势返回注册回调。
     */
    @Override
    protected void onCreate(android.os.Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            try {
                getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                        android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                        new android.window.OnBackInvokedCallback() {
                            @Override
                            public void onBackInvoked() {
                                requestBack();
                            }
                        });
            } catch (Throwable ignored) {
            }
        }
    }

    @Override
    public boolean dispatchKeyEvent(android.view.KeyEvent event) {
        if (event != null && event.getKeyCode() == android.view.KeyEvent.KEYCODE_BACK) {
            if (event.getAction() == android.view.KeyEvent.ACTION_UP) {
                requestBack();
            }
            return true;
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    public void onBackPressed() {
        requestBack();
    }

    /** Rust 每帧轮询一次，取走待处理的返回事件 */
    public boolean takeBackPressed() {
        boolean v = backPending;
        backPending = false;
        if (v) android.util.Log.i("ArmoryBack", "takeBackPressed");
        return v;
    }

    /** 显示系统 Toast（提示「再按一次返回退出」等） */
    public void armoryShowToast(final String msg) {
        android.util.Log.i("ArmoryBack", "toast " + msg);
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    android.widget.Toast.makeText(getApplicationContext(), msg, android.widget.Toast.LENGTH_SHORT).show();
                } catch (Throwable ignored) {
                }
            }
        });
    }

    /** 退出应用（Rust 侧在根页面二次返回时调用） */
    public void armoryExit() {
        android.util.Log.i("ArmoryBack", "exit");
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    finishAndRemoveTask();
                } catch (Throwable ignored) {
                    try {
                        finish();
                    } catch (Throwable ignored2) {
                    }
                }
                // NativeActivity 的 onDestroy 在部分机型上会超时，主动结束进程保证下次冷启动干净
                try {
                    android.os.Process.killProcess(android.os.Process.myPid());
                } catch (Throwable ignored) {
                }
            }
        });
    }

    // ------------------------------------------------------------------
    // 屏幕适配：系统栏 / 刘海 / 输入法安全区与系统字体缩放
    // ------------------------------------------------------------------

    /** 返回系统安全区（px）：left,top,right,bottom（Android 10–11 回退兼容接口） */
    public String getSystemInsetsCsv() {
        try {
            int l = 0, t = 0, r = 0, b = 0;
            android.view.WindowInsets wi = getWindow().getDecorView().getRootWindowInsets();
            if (wi != null) {
                if (android.os.Build.VERSION.SDK_INT >= 30) {
                    // 输入法由 adjustResize 缩小窗口处理，这里只取系统栏与刘海；若再叠加 ime 底部内边距会把底栏顶到键盘后面
                    android.graphics.Insets ins = wi.getInsets(
                            android.view.WindowInsets.Type.systemBars()
                                    | android.view.WindowInsets.Type.displayCutout());
                    l = ins.left;
                    t = ins.top;
                    r = ins.right;
                    b = ins.bottom;
                } else {
                    l = wi.getSystemWindowInsetLeft();
                    t = wi.getSystemWindowInsetTop();
                    r = wi.getSystemWindowInsetRight();
                    b = wi.getSystemWindowInsetBottom();
                }
            }
            if (t <= 0) {
                int id = getResources().getIdentifier("status_bar_height", "dimen", "android");
                if (id > 0) t = getResources().getDimensionPixelSize(id);
            }
            if (t <= 0) t = Math.round(24.0f * getResources().getDisplayMetrics().density);
            if (b <= 0) {
                int id = getResources().getIdentifier("navigation_bar_height", "dimen", "android");
                if (id > 0) b = getResources().getDimensionPixelSize(id);
            }
            return l + "," + t + "," + r + "," + b;
        } catch (Throwable e) {
            int d = Math.round(24.0f * getResources().getDisplayMetrics().density);
            return "0," + d + ",0," + d;
        }
    }

    /** 输入法底部占用高度（px）；边到边窗口下由界面自己预留键盘空间，0 表示键盘未弹出 */
    public int getImeBottomPx() {
        try {
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                android.view.WindowInsets wi = getWindow().getDecorView().getRootWindowInsets();
                if (wi != null) {
                    // 键盘收起后 RootWindowInsets 的 ime inset 可能短暂保留旧值；先以系统可见性为准
                    if (!wi.isVisible(android.view.WindowInsets.Type.ime())) {
                        return 0;
                    }
                    return wi.getInsets(android.view.WindowInsets.Type.ime()).bottom;
                }
            }
        } catch (Throwable ignored) {
        }
        return 0;
    }

    /** 系统字体缩放比例（1.0 为默认） */
    public float getFontScale() {
        try {
            return getResources().getConfiguration().fontScale;
        } catch (Throwable t) {
            return 1.0f;
        }
    }

    // ------------------------------------------------------------------
    // 权限：安装未知应用 / 通知 / 电池优化
    // ------------------------------------------------------------------

    public boolean hasInstallPermission() {
        try {
            return getPackageManager().canRequestPackageInstalls();
        } catch (Throwable t) {
            return false;
        }
    }

    public void requestInstallPermission() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    Intent it = new Intent(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                            Uri.parse("package:" + getPackageName()));
                    it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                    startActivity(it);
                } catch (Throwable e) {
                    try {
                        startActivity(new Intent(android.provider.Settings.ACTION_SECURITY_SETTINGS));
                    } catch (Throwable ignored) {
                    }
                }
            }
        });
    }

    public boolean notificationPermissionApplicable() {
        return android.os.Build.VERSION.SDK_INT >= 33;
    }

    public boolean hasNotificationPermission() {
        try {
            if (android.os.Build.VERSION.SDK_INT < 33) return true;
            return checkSelfPermission("android.permission.POST_NOTIFICATIONS")
                    == PackageManager.PERMISSION_GRANTED;
        } catch (Throwable t) {
            return false;
        }
    }

    public void requestNotificationPermission() {
        if (android.os.Build.VERSION.SDK_INT < 33 || hasNotificationPermission()) return;
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    requestPermissions(new String[]{"android.permission.POST_NOTIFICATIONS"}, 1001);
                } catch (Throwable ignored) {
                }
            }
        });
    }

    public boolean hasAllFilesPermission() {
        try {
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                return android.os.Environment.isExternalStorageManager();
            }
            return true;
        } catch (Throwable t) {
            return false;
        }
    }

    public void requestAllFilesPermission() {
        if (android.os.Build.VERSION.SDK_INT < 30) return;
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    Intent it = new Intent(android.provider.Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                            Uri.parse("package:" + getPackageName()));
                    it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                    startActivity(it);
                } catch (Throwable e) {
                    try {
                        Intent it = new Intent(android.provider.Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION);
                        it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                        startActivity(it);
                    } catch (Throwable ignored) {
                    }
                }
            }
        });
    }

    public boolean isIgnoringBatteryOptimizations() {
        try {
            android.os.PowerManager pm = (android.os.PowerManager) getSystemService("power");
            return pm != null && pm.isIgnoringBatteryOptimizations(getPackageName());
        } catch (Throwable t) {
            return false;
        }
    }

    public void requestIgnoreBatteryOptimizations() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    Intent it = new Intent(android.provider.Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,
                            Uri.parse("package:" + getPackageName()));
                    it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                    startActivity(it);
                } catch (Throwable e) {
                    try {
                        startActivity(new Intent(android.provider.Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS));
                    } catch (Throwable ignored) {
                    }
                }
            }
        });
    }

    // ------------------------------------------------------------------
    // 下载通知（进度 / 完成；Android 13+ 需通知权限，未授权时静默跳过）
    // ------------------------------------------------------------------

    private static final String DL_CHANNEL = "armory_downloads";

    private android.app.NotificationManager notificationManager() {
        return (android.app.NotificationManager) getSystemService("notification");
    }

    private void ensureDownloadChannel(android.app.NotificationManager nm) {
        if (android.os.Build.VERSION.SDK_INT >= 26) {
            android.app.NotificationChannel ch = new android.app.NotificationChannel(
                    DL_CHANNEL, "下载任务", android.app.NotificationManager.IMPORTANCE_LOW);
            ch.setDescription("下载进度与完成提醒");
            ch.setShowBadge(false);
            nm.createNotificationChannel(ch);
        }
    }

    public void armoryNotify(String title, String text, int progress, boolean ongoing) {
        try {
            if (!hasNotificationPermission()) return;
            android.app.NotificationManager nm = notificationManager();
            if (nm == null) return;
            ensureDownloadChannel(nm);
            android.app.Notification.Builder b;
            if (android.os.Build.VERSION.SDK_INT >= 26) {
                b = new android.app.Notification.Builder(this, DL_CHANNEL);
            } else {
                b = new android.app.Notification.Builder(this);
            }
            b.setSmallIcon(ongoing
                    ? android.R.drawable.stat_sys_download
                    : android.R.drawable.stat_sys_download_done);
            b.setContentTitle(title == null ? "藏器" : title);
            b.setContentText(text == null ? "" : text);
            b.setOngoing(ongoing);
            b.setOnlyAlertOnce(true);
            b.setAutoCancel(!ongoing);
            b.setShowWhen(false);
            if (progress >= 0) {
                b.setProgress(100, Math.max(0, Math.min(100, progress)), false);
            }
            Intent open = getPackageManager().getLaunchIntentForPackage(getPackageName());
            if (open != null) {
                open.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
                int piFlags = android.app.PendingIntent.FLAG_UPDATE_CURRENT
                        | android.app.PendingIntent.FLAG_IMMUTABLE;
                b.setContentIntent(android.app.PendingIntent.getActivity(this, 0, open, piFlags));
            }
            nm.notify(1001, b.build());
        } catch (Throwable ignored) {
        }
    }

    public void armoryCancelNotify() {
        try {
            android.app.NotificationManager nm = notificationManager();
            if (nm != null) nm.cancel(1001);
        } catch (Throwable ignored) {
        }
    }

    @Override
    public void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        android.util.Log.i("ArmoryShare", "onNewIntent: " + intent);
    }

    private static String jsonEsc(String s) {
        if (s == null) return "";
        StringBuilder sb = new StringBuilder(s.length() + 8);
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '"': sb.append("\\\""); break;
                case '\\': sb.append("\\\\"); break;
                case '\n': sb.append("\\n"); break;
                case '\r': sb.append("\\r"); break;
                case '\t': sb.append("\\t"); break;
                default:
                    if (c < 0x20) {
                        sb.append(String.format("\\u%04x", (int) c));
                    } else {
                        sb.append(c);
                    }
            }
        }
        return sb.toString();
    }

    /** 收集 Bundle（应用 / Activity 的 meta-data）里的 http/https 链接候选，供 Rust 侧解析主页与 GitHub */
    private static void collectMetaLinks(android.os.Bundle b, java.util.List<String[]> out, int cap) {
        if (b == null || out.size() >= cap) return;
        try {
            for (String k : b.keySet()) {
                if (out.size() >= cap) break;
                if (k == null || k.isEmpty()) continue;
                Object v;
                try {
                    v = b.get(k);
                } catch (Throwable t) {
                    continue;
                }
                if (v instanceof String) {
                    addMetaLink(k, (String) v, out, cap);
                } else if (v instanceof String[]) {
                    for (String s : (String[]) v) {
                        if (out.size() >= cap) break;
                        addMetaLink(k, s, out, cap);
                    }
                }
            }
        } catch (Throwable ignored) {
        }
    }

    private static void addMetaLink(String k, String v, java.util.List<String[]> out, int cap) {
        if (out.size() >= cap || v == null) return;
        String s = v.trim();
        if (s.length() < 8 || s.length() > 512) return;
        String lo = s.toLowerCase(java.util.Locale.ROOT);
        if (!lo.startsWith("http://") && !lo.startsWith("https://")) return;
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c <= 0x20 || c == 0x7f) return;
        }
        for (String[] e : out) {
            if (e[0].equals(k) && e[1].equals(s)) return;
        }
        out.add(new String[]{k, s});
    }

    /** 返回可启动的已安装应用 JSON 数组（package / name / version / system / updated_ms / meta） */
    public String listInstalledJson() {
        try {
            PackageManager pm = getPackageManager();
            java.util.List<ApplicationInfo> apps = pm.getInstalledApplications(PackageManager.GET_META_DATA);
            StringBuilder sb = new StringBuilder();
            sb.append('[');
            boolean first = true;
            for (int i = 0; i < apps.size(); i++) {
                ApplicationInfo ai = apps.get(i);
                if (ai == null || ai.packageName == null) continue;
                if (pm.getLaunchIntentForPackage(ai.packageName) == null) continue;
                String label = "";
                try {
                    CharSequence cs = pm.getApplicationLabel(ai);
                    if (cs != null) label = cs.toString();
                } catch (Throwable ignored) {
                }
                if (label == null || label.trim().isEmpty()) label = ai.packageName;
                String version = "";
                long updated = 0L;
                boolean system = (ai.flags & ApplicationInfo.FLAG_SYSTEM) != 0;
                java.util.List<String[]> metaLinks = new java.util.ArrayList<>();
                try {
                    // 仅非系统应用需要读取 meta-data / Activity 链接候选
                    int piFlags = system ? 0 : (PackageManager.GET_META_DATA | PackageManager.GET_ACTIVITIES);
                    PackageInfo pi = pm.getPackageInfo(ai.packageName, piFlags);
                    if (pi.versionName != null) version = pi.versionName;
                    updated = pi.lastUpdateTime;
                    if (!system) {
                        collectMetaLinks(ai.metaData, metaLinks, 40);
                        if (pi.applicationInfo != null) collectMetaLinks(pi.applicationInfo.metaData, metaLinks, 40);
                        if (pi.activities != null) {
                            for (int a = 0; a < pi.activities.length; a++) {
                                if (pi.activities[a] != null) collectMetaLinks(pi.activities[a].metaData, metaLinks, 40);
                            }
                        }
                    }
                } catch (Throwable ignored) {
                }
                if (!first) sb.append(',');
                first = false;
                sb.append("{\"package\":\"").append(jsonEsc(ai.packageName)).append("\"");
                sb.append(",\"name\":\"").append(jsonEsc(label)).append("\"");
                sb.append(",\"version\":\"").append(jsonEsc(version)).append("\"");
                sb.append(",\"system\":").append(system ? "true" : "false");
                sb.append(",\"updated_ms\":").append(updated);
                if (!metaLinks.isEmpty()) {
                    sb.append(",\"meta\":[");
                    for (int m = 0; m < metaLinks.size(); m++) {
                        if (m > 0) sb.append(',');
                        String[] kv = metaLinks.get(m);
                        sb.append("{\"k\":\"").append(jsonEsc(kv[0])).append("\",\"v\":\"").append(jsonEsc(kv[1])).append("\"}");
                    }
                    sb.append(']');
                }
                sb.append('}');
            }
            sb.append(']');
            return sb.toString();
        } catch (Throwable t) {
            return "[]";
        }
    }

    /** 读取应用图标并转为 RGBA8888 字节数组（size×size），失败返回 null */
    public byte[] getAppIconRgba(String pkg, int size) {
        if (pkg == null || size <= 0) return null;
        try {
            PackageManager pm = getPackageManager();
            android.graphics.drawable.Drawable d = pm.getApplicationIcon(pkg);
            if (d == null) return null;
            android.graphics.Bitmap bmp = android.graphics.Bitmap.createBitmap(
                    size, size, android.graphics.Bitmap.Config.ARGB_8888);
            android.graphics.Canvas c = new android.graphics.Canvas(bmp);
            android.graphics.Path path = new android.graphics.Path();
            float r = size * 0.22f;
            path.addRoundRect(new android.graphics.RectF(0, 0, size, size), r, r, android.graphics.Path.Direction.CCW);
            c.clipPath(path);
            d.setBounds(0, 0, size, size);
            d.draw(c);
            int[] px = new int[size * size];
            bmp.getPixels(px, 0, size, 0, 0, size, size);
            bmp.recycle();
            byte[] out = new byte[size * size * 4];
            int j = 0;
            for (int p : px) {
                out[j++] = (byte) ((p >> 16) & 0xff);
                out[j++] = (byte) ((p >> 8) & 0xff);
                out[j++] = (byte) (p & 0xff);
                out[j++] = (byte) ((p >>> 24) & 0xff);
            }
            return out;
        } catch (Throwable t) {
            return null;
        }
    }

    public String openApp(String pkg) {
        try {
            Intent it = getPackageManager().getLaunchIntentForPackage(pkg);
            if (it == null) return "该应用没有可启动的界面";
            startActivity(it);
            return "";
        } catch (Throwable t) {
            return "打开失败：" + t;
        }
    }

    public String openAppInfo(String pkg) {
        try {
            Intent it = new Intent("android.settings.APPLICATION_DETAILS_SETTINGS");
            it.setData(Uri.fromParts("package", pkg, null));
            startActivity(it);
            return "";
        } catch (Throwable t) {
            return "打开应用信息失败：" + t;
        }
    }

    public String uninstallApp(String pkg) {
        try {
            Intent it = new Intent(Intent.ACTION_DELETE);
            it.setData(Uri.fromParts("package", pkg, null));
            startActivity(it);
            return "";
        } catch (Throwable t) {
            return "调起系统卸载失败：" + t;
        }
    }

    /** 系统是否处于深色模式（"1" 深色 / "0" 浅色），供主题「跟随系统」使用 */
    public String isSystemDark() {
        try {
            int mode = getResources().getConfiguration().uiMode
                    & android.content.res.Configuration.UI_MODE_NIGHT_MASK;
            return mode == android.content.res.Configuration.UI_MODE_NIGHT_YES ? "1" : "0";
        } catch (Throwable t) {
            return "0";
        }
    }

    /** 浅色主题时状态栏使用深色图标（深色主题恢复白色图标），保证状态栏时间/电量可见 */
    public String setLightStatusBar(final boolean light) {
        try {
            getWindow().getDecorView().post(new Runnable() {
                @Override
                public void run() {
                    try {
                        if (android.os.Build.VERSION.SDK_INT >= 30) {
                            android.view.WindowInsetsController c = getWindow().getInsetsController();
                            if (c != null) {
                                int mask = android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS;
                                c.setSystemBarsAppearance(light ? mask : 0, mask);
                            }
                        } else {
                            android.view.View decor = getWindow().getDecorView();
                            int flags = decor.getSystemUiVisibility();
                            if (light) {
                                flags |= android.view.View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
                            } else {
                                flags &= ~android.view.View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR;
                            }
                            decor.setSystemUiVisibility(flags);
                        }
                    } catch (Throwable ignored) {
                    }
                }
            });
            return "";
        } catch (Throwable t) {
            return "";
        }
    }
}