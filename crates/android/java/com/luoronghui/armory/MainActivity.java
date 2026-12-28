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

    /** 返回可启动的已安装应用 JSON 数组（package / name / version / system / updated_ms） */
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
                try {
                    PackageInfo pi = pm.getPackageInfo(ai.packageName, 0);
                    if (pi.versionName != null) version = pi.versionName;
                    updated = pi.lastUpdateTime;
                } catch (Throwable ignored) {
                }
                boolean system = (ai.flags & ApplicationInfo.FLAG_SYSTEM) != 0;
                if (!first) sb.append(',');
                first = false;
                sb.append("{\"package\":\"").append(jsonEsc(ai.packageName)).append("\"");
                sb.append(",\"name\":\"").append(jsonEsc(label)).append("\"");
                sb.append(",\"version\":\"").append(jsonEsc(version)).append("\"");
                sb.append(",\"system\":").append(system ? "true" : "false");
                sb.append(",\"updated_ms\":").append(updated);
                sb.append('}');
            }
            sb.append(']');
            return sb.toString();
        } catch (Throwable t) {
            return "[]";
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