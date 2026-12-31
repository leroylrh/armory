package com.luoronghui.armory;

import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * 原生 Android 外壳：普通 Activity + 原生 View，彻底接入系统 IME / 剪贴板 / 字体缩放。
 * Rust 核心通过 RustBridge JNI 提供数据与下载任务能力。
 */
public class MainActivity extends android.app.Activity {
    public Handler ui;
    private FrameLayout contentFrame;
    private LinearLayout rootColumn;
    private LinearLayout tabBar;
    private LinearLayout[] tabPills = new LinearLayout[4];
    private android.widget.ImageView[] tabIcons = new android.widget.ImageView[4];
    private Ui.LineIconDrawable gearIconDrawable = null;
    private final TextView[] tabViews = new TextView[4];
    private Page[] pages = new Page[4];
    private int currentTab = 0;
    private boolean askedNotifPermThisSession = false;
    private String lastHandledClipText = "";
    private android.app.AlertDialog clipDialog = null;
    private final Runnable clipCheckRunnable = new Runnable() {
        @Override public void run() { runClipboardCheck(); }
    };
    private final Map<String, Cb> pending = new ConcurrentHashMap<>();
    private final List<Button> taskButtons = new java.util.concurrent.CopyOnWriteArrayList<>();
    public long lastTasksRev = 0;
    public JSONArray lastTasks = new JSONArray();
    public int runningTasks = 0;
    public JSONObject settingsCache = null;
    public boolean bridgeReady = false;
    private JobsDialog jobsDialog = null;
    private long lastBackMs = 0;
    private final Runnable tickRunnable = new Runnable() {
        @Override public void run() {
            runTick();
            ui.postDelayed(this, 300);
        }
    };

    public interface Cb { void done(boolean ok, Object data, String err); }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        ui = new Handler(Looper.getMainLooper());
        Ui.init(this);
        Ui.setDark("1".equals(isSystemDark()));
        applyWindowTheme();

        String filesDir = getFilesDir().getAbsolutePath();
        File extF = getExternalFilesDir(null);
        String extDir = extF != null ? extF.getAbsolutePath() : filesDir;
        String shareText = RustBridge.extractShareText(getIntent());
        String initErr;
        try {
            initErr = RustBridge.nativeInit(this, filesDir, extDir, shareText == null ? "" : shareText);
        } catch (Throwable t) {
            initErr = t.toString();
        }
        bridgeReady = (initErr == null || initErr.length() == 0);
        if (bridgeReady) {
            settingsCache = syncData("settings.get", Ui.kv());
            if (settingsCache != null) {
                JSONObject s = settingsCache.optJSONObject("settings");
                applyThemeColors(s != null ? s.optString("theme", "system") : "system");
            }
        }

        rootColumn = Ui.vBox(this);
        rootColumn.setBackgroundColor(Ui.bg);
        contentFrame = new FrameLayout(this);
        rootColumn.addView(contentFrame, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        tabBar = Ui.hBox(this);
        tabBar.setGravity(Gravity.CENTER);
        tabBar.setBackground(Ui.shapeStroke(Ui.card, Ui.border, 0));
        tabBar.setPadding(Ui.dp(6), Ui.dp(4), Ui.dp(6), Ui.dp(5));
        String[] names = {"本机软件", "Komi Store", "YunX 下载", "设置"};
        String[] iconRes = {"nav_local", "nav_komi", "nav_yunx", null};
        for (int i = 0; i < 4; i++) {
            final int idx = i;
            LinearLayout pill = Ui.vBox(this);
            pill.setGravity(Gravity.CENTER);
            android.widget.ImageView icon = new android.widget.ImageView(this);
            icon.setScaleType(android.widget.ImageView.ScaleType.FIT_CENTER);
            if (iconRes[i] != null) {
                icon.setImageBitmap(Ui.loadDrawableBitmap(this, iconRes[i]));
            } else {
                gearIconDrawable = new Ui.LineIconDrawable(Ui.LineIconDrawable.KIND_GEAR, Ui.text2, Ui.dp(20));
                icon.setImageDrawable(gearIconDrawable);
            }
            pill.addView(icon);
            tabIcons[i] = icon;

            TextView t = new TextView(this);
            t.setText(names[i]);
            t.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 11.5f);
            t.setGravity(Gravity.CENTER);
            t.setSingleLine(true);
            pill.addView(t);

            pill.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) { switchTab(idx); }
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            if (i > 0) lp.leftMargin = Ui.dp(4);
            tabBar.addView(pill, lp);
            tabPills[i] = pill;
            tabViews[i] = t;
        }
        rootColumn.addView(tabBar, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        setContentView(rootColumn);
        applyWindowTheme();

        pages[0] = new LocalScreen(this);
        pages[1] = new KomiScreen(this);
        pages[2] = new YunxScreen(this);
        pages[3] = new SettingsScreen(this);
        for (int i = 0; i < 4; i++) {
            View v = pages[i].build();
            pages[i].view = v;
            v.setVisibility(i == 0 ? View.VISIBLE : View.GONE);
            contentFrame.addView(v, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        }
        updateTabStyles();
        applyTabBarMetrics();
        applyWindowTheme();
        rootColumn.getViewTreeObserver().addOnGlobalLayoutListener(new android.view.ViewTreeObserver.OnGlobalLayoutListener() {
            @Override public void onGlobalLayout() { applyLandscapeCutoutPadding(); }
        });
        if (pendingResumeTab >= 0) {
            int t = pendingResumeTab;
            int sec = pendingResumeSection;
            pendingResumeTab = -1;
            pendingResumeSection = -1;
            switchTab(t);
            if (sec >= 0 && pages[3] instanceof SettingsScreen) {
                ((SettingsScreen) pages[3]).openSectionByIndex(sec);
            }
        } else if (savedInstanceState == null) {
            applyDefaultMainTab();
        }
        try {
            Intent launch = getIntent();
            if (launch != null && launch.getBooleanExtra("armory_open_jobs", false)) {
                launch.removeExtra("armory_open_jobs");
                ui.postDelayed(new Runnable() {
                    @Override public void run() { showJobs(); }
                }, 300);
            }
        } catch (Throwable ignored) {}
        if (!bridgeReady) {
            armoryShowToast("核心初始化失败：" + initErr);
        }
    }

    /** 冷启动按设置「默认主选项」进入指定主页；有分享文本时不抢占解析跳转。 */
    private void applyDefaultMainTab() {
        try {
            String sh = RustBridge.extractShareText(getIntent());
            if (sh != null && sh.trim().length() > 0) return;
        } catch (Throwable ignored) {}
        String key = "local";
        if (settingsCache != null && settingsCache.optJSONObject("settings") != null) {
            key = settingsCache.optJSONObject("settings").optString("default_main_tab", "local");
        }
        if ("komi".equals(key)) {
            switchTab(1);
        } else if ("yunx_download".equals(key) || "yunx_drive".equals(key)) {
            switchTab(2);
            if (pages[2] instanceof YunxScreen) {
                ((YunxScreen) pages[2]).selectMainSubTab("yunx_drive".equals(key) ? 1 : 0);
            }
        }
    }

    private static int pendingResumeTab = -1;
    private static int pendingResumeSection = -1;

    private void applyThemeColors(String mode) {
        boolean d;
        if ("dark".equals(mode)) d = true;
        else if ("light".equals(mode)) d = false;
        else d = "1".equals(isSystemDark());
        Ui.setDark(d);
        applyWindowTheme();
    }

    public void applyWindowTheme() {
        try {
            Window w = getWindow();
            w.setStatusBarColor(Ui.bg);
            w.setNavigationBarColor(Ui.bg);
            w.setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(Ui.bg));
            w.getDecorView().setBackgroundColor(Ui.bg);
            if (android.os.Build.VERSION.SDK_INT >= 28) {
                WindowManager.LayoutParams lp = w.getAttributes();
                lp.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
                w.setAttributes(lp);
            }
            setLightStatusBar(!Ui.dark);
            if (android.os.Build.VERSION.SDK_INT >= 26) {
                int flags = w.getDecorView().getSystemUiVisibility();
                if (!Ui.dark) flags |= View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
                else flags &= ~View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR;
                w.getDecorView().setSystemUiVisibility(flags);
            }
        } catch (Throwable ignored) {}
    }

    /** 保存设置后由 SettingsScreen 调用：若深浅色变化则重建 Activity 原生界面。 */
    public void onThemeApplied(JSONObject newSettings) {
        String mode = newSettings != null ? newSettings.optString("theme", "system") : "system";
        boolean before = Ui.dark;
        applyThemeColors(mode);
        settingsCache = syncData("settings.get", Ui.kv());
        if (Ui.dark != before) {
            pendingResumeTab = currentTab;
            pendingResumeSection = (pages[3] instanceof SettingsScreen) ? ((SettingsScreen) pages[3]).getSectionIdx() : -1;
            try { recreate(); } catch (Throwable ignored) {}
        } else {
            // 即使主题未变，也刷新状态栏/导航栏颜色
            applyWindowTheme();
        }
    }

    public void switchTab(int idx) {
        if (idx < 0 || idx >= pages.length) return;
        currentTab = idx;
        for (int i = 0; i < 4; i++) {
            if (pages[i] != null && pages[i].view != null) {
                pages[i].view.setVisibility(i == idx ? View.VISIBLE : View.GONE);
            }
        }
        updateTabStyles();
        if (pages[idx] != null) {
            pages[idx].onShow();
            // 离开输入页时收起软键盘，避免遮挡其他页签
            if (idx != 2) Ui.hideKeyboard(this, pages[idx].view);
        }
    }

    private void updateTabStyles() {
        for (int i = 0; i < 4; i++) {
            boolean sel = i == currentTab;
            if (tabPills[i] != null) {
                tabPills[i].setBackground(Ui.pressableBg(sel ? Ui.accent : Ui.card, sel ? Ui.accent : 0, 12));
            }
            if (tabViews[i] != null) {
                tabViews[i].setTextColor(sel ? Ui.accentText : Ui.text2);
                tabViews[i].setTypeface(sel ? android.graphics.Typeface.DEFAULT_BOLD : android.graphics.Typeface.DEFAULT);
            }
            if (i == 3 && gearIconDrawable != null) {
                gearIconDrawable.setColor(sel ? Ui.accentText : Ui.text2);
                if (tabIcons[i] != null) tabIcons[i].invalidate();
            }
        }
    }

    private void applyTabBarMetrics() {
        if (tabBar == null) return;
        boolean land = Ui.isLandscape(this);
        tabBar.setPadding(Ui.dp(6), Ui.dp(land ? 3 : 5), Ui.dp(6), Ui.dp(land ? 3 : 6));
        for (int i = 0; i < 4; i++) {
            LinearLayout pill = tabPills[i];
            TextView t = tabViews[i];
            android.widget.ImageView icon = tabIcons[i];
            if (pill == null || t == null || icon == null) continue;
            pill.setOrientation(land ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
            pill.setGravity(Gravity.CENTER);
            pill.setMinimumHeight(Ui.dp(land ? 36 : 52));
            LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(Ui.dp(land ? 16 : 20), Ui.dp(land ? 16 : 20));
            if (land) ilp.rightMargin = Ui.dp(6); else ilp.bottomMargin = Ui.dp(2);
            icon.setLayoutParams(ilp);
            t.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, land ? 12f : 11.5f);
            LinearLayout.LayoutParams tlp = (LinearLayout.LayoutParams) t.getLayoutParams();
            tlp.width = ViewGroup.LayoutParams.WRAP_CONTENT;
            t.setLayoutParams(tlp);
        }
    }

    /** 横屏挖孔屏：背景铺满挖孔区避免黑边，同时对内容/底栏留出挖孔安全内边距。 */
    private void applyLandscapeCutoutPadding() {
        if (rootColumn == null || android.os.Build.VERSION.SDK_INT < 28) return;
        try {
            android.view.WindowInsets wi = rootColumn.getRootWindowInsets();
            if (wi == null || wi.getDisplayCutout() == null) return;
            android.view.DisplayCutout dc = wi.getDisplayCutout();
            int l = Ui.isLandscape(this) ? dc.getSafeInsetLeft() : 0;
            int r = Ui.isLandscape(this) ? dc.getSafeInsetRight() : 0;
            if (rootColumn.getPaddingLeft() != l || rootColumn.getPaddingRight() != r) {
                rootColumn.setPadding(l, 0, r, 0);
            }
        } catch (Throwable ignored) {}
    }

    private void applyTaggedMetrics(View v) {
        if (v == null) return;
        boolean land = Ui.isLandscape(this);
        if ("pageHeader".equals(v.getTag()) && v instanceof LinearLayout) {
            LinearLayout row = (LinearLayout) v;
            row.setPadding(Ui.dp(land ? 12 : 14), Ui.dp(land ? 3 : 10), Ui.dp(12), Ui.dp(land ? 2 : 6));
            for (int i = 0; i < row.getChildCount(); i++) {
                View ch = row.getChildAt(i);
                if ("pageHeaderTitle".equals(ch.getTag()) && ch instanceof TextView) {
                    ((TextView) ch).setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, land ? 18 : 21);
                } else if (ch instanceof Button) {
                    Button b = (Button) ch;
                    b.setSingleLine(true);
                    b.setMinHeight(Ui.dp(land ? 32 : 38)); b.setMinimumHeight(Ui.dp(land ? 32 : 38));
                    if (land) { b.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f); b.setPadding(Ui.dp(9), Ui.dp(2), Ui.dp(9), Ui.dp(2)); }
                    ViewGroup.LayoutParams lp = ch.getLayoutParams();
                    if (lp != null && land) { lp.height = Ui.dp(34); ch.setLayoutParams(lp); }
                    else if (lp != null && !land) { lp.height = ViewGroup.LayoutParams.WRAP_CONTENT; ch.setLayoutParams(lp); }
                }
            }
        }
        if (v instanceof ViewGroup) {
            ViewGroup g = (ViewGroup) v;
            for (int i = 0; i < g.getChildCount(); i++) applyTaggedMetrics(g.getChildAt(i));
        }
    }

    @Override
    public void onConfigurationChanged(android.content.res.Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        Ui.init(this);
        String mode = "system";
        if (settingsCache != null && settingsCache.optJSONObject("settings") != null) {
            mode = settingsCache.optJSONObject("settings").optString("theme", "system");
        }
        applyThemeColors(mode);
        applyTabBarMetrics();
        applyTaggedMetrics(rootColumn);
        applyLandscapeCutoutPadding();
        for (Page p : pages) {
            if (p != null) p.onOrientationChanged();
        }
        updateTabStyles();
        // 任务队列窗口随横竖屏重算宽高（横屏居中宽框、竖屏高框）
        if (jobsDialog != null && jobsDialog.isShowing()) {
            try { jobsDialog.dismiss(); } catch (Throwable ignored) {}
            jobsDialog = null;
            showJobs();
        }
    }

    /** 通用页头：左侧大标题 + 右侧附加控件 + 固定「任务」入口。 */
    public LinearLayout pageHeader(String title, View... rightExtra) {
        boolean land = Ui.isLandscape(this);
        LinearLayout row = Ui.hBox(this);
        row.setTag("pageHeader");
        row.setPadding(Ui.dp(land ? 12 : 14), Ui.dp(land ? 3 : 10), Ui.dp(12), Ui.dp(land ? 2 : 6));
        TextView t = Ui.h1(this, title);
        t.setTag("pageHeaderTitle");
        if (land) t.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 18);
        row.addView(t, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        if (rightExtra != null) {
            for (View r : rightExtra) {
                if (r == null) continue;
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.leftMargin = Ui.dp(6);
                row.addView(r, lp);
            }
        }
        Button jb = Ui.btn(this, "任务", Ui.BTN_NORMAL);
        jb.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { showJobs(); }
        });
        LinearLayout.LayoutParams jlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        jlp.leftMargin = Ui.dp(6);
        row.addView(jb, jlp);
        taskButtons.add(jb);
        refreshTaskButtons();
        return row;
    }

    private void refreshTaskButtons() {
        String label = runningTasks > 0 ? "任务 " + runningTasks : "任务";
        for (Button b : taskButtons) b.setText(label);
    }

    // ---------------- Bridge helpers ----------------
    public JSONObject sync(String action, JSONObject args) {
        String s;
        try {
            s = RustBridge.nativeCall(action, args == null ? "{}" : args.toString());
        } catch (Throwable t) {
            return Ui.kv("ok", false, "error", t.toString(), "data", JSONObject.NULL);
        }
        try {
            return new JSONObject(s);
        } catch (Throwable t) {
            return Ui.kv("ok", false, "error", "返回数据解析失败", "data", JSONObject.NULL);
        }
    }

    public JSONObject syncData(String action, JSONObject args) {
        JSONObject env = sync(action, args);
        if (env.optBoolean("ok", false)) {
            Object d = env.opt("data");
            return Ui.jo(d);
        }
        return null;
    }

    public String async(final String action, final JSONObject args, final Cb cb) {
        final String id;
        try {
            id = RustBridge.nativeAsync(action, action, args == null ? "{}" : args.toString());
        } catch (Throwable t) {
            if (cb != null) ui.post(new Runnable() { @Override public void run() { cb.done(false, null, t.toString()); } });
            return "";
        }
        if (id != null && id.length() > 0 && cb != null) pending.put(id, cb);
        return id == null ? "" : id;
    }

    public void runSyncInBg(final String action, final JSONObject args, final Cb cb) {
        new Thread(new Runnable() {
            @Override public void run() {
                final JSONObject env = sync(action, args);
                final boolean ok = env.optBoolean("ok", false);
                final Object d = env.opt("data");
                final String err = env.optString("error", "");
                ui.post(new Runnable() {
                    @Override public void run() { if (cb != null) cb.done(ok, d, err); }
                });
            }
        }).start();
    }

    public void openUrl(String url) {
        if (url == null || url.trim().isEmpty()) { armoryShowToast("链接为空"); return; }
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url.trim())));
        } catch (Throwable t) {
            armoryShowToast("无法打开链接：" + t.getMessage());
        }
    }

    public void taskOp(long id, String op) {
        JSONObject env = sync("task.op", Ui.kv("id", id, "op", op));
        if (!env.optBoolean("ok", false)) armoryShowToast(env.optString("error", "操作失败"));
    }

    public void showJobs() {
        if (jobsDialog != null && jobsDialog.isShowing()) return;
        jobsDialog = new JobsDialog(this);
        jobsDialog.setOnDismissListener(new android.content.DialogInterface.OnDismissListener() {
            @Override public void onDismiss(android.content.DialogInterface dialog) { jobsDialog = null; }
        });
        jobsDialog.show();
    }

    /** 本机软件「在 Komi Store 中显示」：切到 Komi 页并直接打开对应 GitHub 仓库详情。 */
    public void openKomiGithubRepo(String fullName, String htmlUrl) {
        switchTab(1);
        if (pages[1] instanceof KomiScreen) {
            ((KomiScreen) pages[1]).openGithubRepo(fullName, htmlUrl);
        }
    }
    public void openSettingsSection(int idx) {
        switchTab(3);
        if (pages[3] instanceof SettingsScreen) ((SettingsScreen) pages[3]).openSectionByIndex(idx);
    }

    private void runTick() {
        if (!bridgeReady) return;
        try {
            String s = RustBridge.nativeCall("tick", Ui.kv("tasks_rev", lastTasksRev).toString());
            JSONObject env = new JSONObject(s);
            if (!env.optBoolean("ok", false)) return;
            JSONObject t = env.optJSONObject("data");
            if (t == null) return;

            JSONArray notices = t.optJSONArray("notices");
            if (notices != null) {
                for (int i = 0; i < notices.length(); i++) {
                    String n = notices.optString(i, "");
                    if (n.length() > 0) armoryShowToast(n);
                }
            }
            lastTasksRev = t.optLong("tasks_rev", lastTasksRev);
            runningTasks = t.optInt("running_tasks", 0);
            refreshTaskButtons();
            JSONArray arr = t.optJSONArray("tasks");
            if (arr != null) {
                lastTasks = arr;
                if (jobsDialog != null && jobsDialog.isShowing()) jobsDialog.onTasks(arr, t);
            }
            // 系统通知栏下载进度（前台服务常驻通知，下载结束自动移除）
            DownloadForegroundService.sync(this, arr != null ? arr : lastTasks, runningTasks);
            if (runningTasks > 0 && !hasNotificationPermission() && !askedNotifPermThisSession
                    && DownloadForegroundService.settingEnabled(this)) {
                askedNotifPermThisSession = true;
                requestNotificationPermission();
            }
            String sh = t.optString("share_text", "");
            if (sh != null && sh.trim().length() > 0) {
                switchTab(2);
                if (pages[2] instanceof YunxScreen) ((YunxScreen) pages[2]).onSharedText(sh.trim());
            }
            JSONObject ops = t.optJSONObject("ops");
            if (ops != null) {
                JSONArray names = ops.names();
                if (names != null) {
                    for (int i = 0; i < names.length(); i++) {
                        String key = names.optString(i);
                        Cb cb = pending.remove(key);
                        if (cb != null) {
                            JSONObject item = ops.optJSONObject(key);
                            if (item != null) {
                                cb.done(item.optBoolean("ok", false), item.opt("data"), item.optString("error", ""));
                            }
                        }
                    }
                }
            }
            for (Page p : pages) {
                if (p != null) p.onTick(t);
            }
        } catch (Throwable t) {
            android.util.Log.w("ArmoryTick", t.toString());
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        ui.removeCallbacks(tickRunnable);
        ui.postDelayed(tickRunnable, 120);
        if (pages[currentTab] != null) pages[currentTab].onShow();
        scheduleClipboardCheck();
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) scheduleClipboardCheck();
    }

    @Override
    protected void onPause() {
        super.onPause();
        ui.removeCallbacks(tickRunnable);
        ui.removeCallbacks(clipCheckRunnable);
    }

    // ---------------- 剪贴板链接自动识别（回到应用时弹窗） ----------------

    private void scheduleClipboardCheck() {
        if (!bridgeReady) return;
        ui.removeCallbacks(clipCheckRunnable);
        ui.postDelayed(clipCheckRunnable, 300);
    }

    private void runClipboardCheck() {
        try {
            if (isFinishing() || !hasWindowFocus()) return;
            if (jobsDialog != null && jobsDialog.isShowing()) return;
            if (clipDialog != null && clipDialog.isShowing()) return;
            JSONObject s = settingsCache != null ? settingsCache.optJSONObject("settings") : null;
            if (s != null && !s.optBoolean("clipboard_detect", true)) return;

            String clip = Ui.readClipboard(this);
            if (clip == null) return;
            clip = clip.trim();
            if (clip.length() < 8 || clip.equals(lastHandledClipText)) return;

            JSONObject d = syncData("clipboard.detect", Ui.kv("text", clip));
            if (d == null || !d.optBoolean("supported", false)) return;
            String url = d.optString("url", clip);
            String pass = d.optString("passcode", "");
            String kind = d.optString("kind", "分享链接");
            if (url.isEmpty()) return;

            // 先记下已处理，避免弹窗期间焦点切换重复弹同一内容
            lastHandledClipText = clip;
            String msg = kind + "\n\n" + url + (pass.isEmpty() ? "" : "\n\n提取码：" + pass);
            final String clipToUse = clip;
            try {
                android.app.AlertDialog.Builder b = new android.app.AlertDialog.Builder(this);
                b.setTitle("识别到剪贴板链接");
                b.setMessage(msg);
                b.setNegativeButton("忽略", null);
                b.setPositiveButton("去解析", new android.content.DialogInterface.OnClickListener() {
                    @Override public void onClick(android.content.DialogInterface dialog, int which) {
                        switchTab(2);
                        if (pages[2] instanceof YunxScreen) ((YunxScreen) pages[2]).onSharedText(clipToUse);
                    }
                });
                clipDialog = b.create();
                clipDialog.setOnDismissListener(new android.content.DialogInterface.OnDismissListener() {
                    @Override public void onDismiss(android.content.DialogInterface dialog) { clipDialog = null; }
                });
                clipDialog.show();
                try {
                    if (clipDialog.getWindow() != null) clipDialog.getWindow().setBackgroundDrawable(Ui.shape(Ui.card, 14));
                    android.widget.Button neg = clipDialog.getButton(android.app.AlertDialog.BUTTON_NEGATIVE);
                    android.widget.Button pos = clipDialog.getButton(android.app.AlertDialog.BUTTON_POSITIVE);
                    if (neg != null) neg.setTextColor(Ui.muted);
                    if (pos != null) pos.setTextColor(Ui.text);
                } catch (Throwable ignored) {}
            } catch (Throwable ignored) {
                clipDialog = null;
            }
        } catch (Throwable ignored) {}
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        ui.removeCallbacks(tickRunnable);
        ui.removeCallbacks(clipCheckRunnable);
        try { if (clipDialog != null && clipDialog.isShowing()) clipDialog.dismiss(); } catch (Throwable ignored) {}
    }

    @Override
    public void onBackPressed() {
        if (jobsDialog != null && jobsDialog.isShowing()) { jobsDialog.dismiss(); return; }
        if (pages[currentTab] != null && pages[currentTab].onBack()) return;
        long now = System.currentTimeMillis();
        if (now - lastBackMs < 2000) {
            try { finishAndRemoveTask(); } catch (Throwable t) { finish(); }
        } else {
            lastBackMs = now;
            armoryShowToast("再按一次返回退出");
        }
    }

    @Override
    public void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        if (intent != null && intent.getBooleanExtra("armory_open_jobs", false)) {
            intent.removeExtra("armory_open_jobs");
            ui.post(new Runnable() {
                @Override public void run() { showJobs(); }
            });
        }
        String txt = RustBridge.extractShareText(intent);
        if (txt != null && txt.length() > 0) {
            RustBridge.nativeCall("share.push", Ui.kv("text", txt).toString());
        }
    }
    /** Rust 每帧轮询一次，取走待处理的返回事件 */
    private volatile boolean backPending;
    public void toast(String msg) { armoryShowToast(msg); }
    public void toastWarn(String msg) { armoryShowWarnToast(msg); }

    private TextView activeWarnBanner;

    /** 琥珀色警示浮窗（对应桌面 ToastKind::Warn：琥珀底 + 琥珀字，不抢焦点，2.8 秒自动消失） */
    public void armoryShowWarnToast(final String msg) {
        if (msg == null || msg.length() == 0) return;
        runOnUiThread(new Runnable() {
            @Override public void run() {
                try {
                    android.view.ViewGroup root = (android.view.ViewGroup) getWindow().getDecorView();
                    if (activeWarnBanner != null) {
                        if (activeWarnBanner.getParent() instanceof android.view.ViewGroup) {
                            ((android.view.ViewGroup) activeWarnBanner.getParent()).removeView(activeWarnBanner);
                        }
                        activeWarnBanner = null;
                    }
                    final TextView tv = new TextView(MainActivity.this);
                    tv.setText(msg);
                    tv.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 13f);
                    tv.setTextColor(Ui.warnFg);
                    tv.setTypeface(android.graphics.Typeface.DEFAULT_BOLD);
                    tv.setGravity(Gravity.CENTER);
                    tv.setMaxLines(3);
                    tv.setPadding(Ui.dp(14), Ui.dp(10), Ui.dp(14), Ui.dp(10));
                    tv.setBackground(Ui.shapeStroke(Ui.warnBg, Ui.warnFg, 10));
                    tv.setElevation(Ui.dp(8));
                    tv.setClickable(false);
                    tv.setFocusable(false);
                    FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT,
                            Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
                    lp.bottomMargin = Ui.dp(110);
                    tv.setMaxWidth(getResources().getDisplayMetrics().widthPixels - Ui.dp(36));
                    activeWarnBanner = tv;
                    root.addView(tv, lp);
                    tv.setAlpha(0f);
                    tv.animate().alpha(1f).setDuration(160).start();
                    tv.postDelayed(new Runnable() {
                        @Override public void run() {
                            if (tv.getParent() == null) return;
                            tv.animate().alpha(0f).setDuration(200).withEndAction(new Runnable() {
                                @Override public void run() {
                                    if (tv.getParent() instanceof android.view.ViewGroup) {
                                        ((android.view.ViewGroup) tv.getParent()).removeView(tv);
                                    }
                                    if (activeWarnBanner == tv) activeWarnBanner = null;
                                }
                            }).start();
                        }
                    }, 2800);
                } catch (Throwable ignored) {}
            }
        });
    }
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
            // 一次性查询所有可启动 Activity（同时拿到 Launcher Activity 的 meta-data），
            // 再一次性取全部包信息，避免逐个应用调用 getLaunchIntentForPackage / getPackageInfo 的
            // 数百次 Binder IPC（真机上会卡住 5~6 秒）。
            Intent launchIntent = new Intent(Intent.ACTION_MAIN);
            launchIntent.addCategory(Intent.CATEGORY_LAUNCHER);
            java.util.Set<String> launchable = new java.util.HashSet<>();
            java.util.Map<String, java.util.List<android.os.Bundle>> activityMeta = new java.util.HashMap<>();
            boolean resolvedOk = true;
            try {
                java.util.List<ResolveInfo> resolved = pm.queryIntentActivities(launchIntent, PackageManager.GET_META_DATA);
                if (resolved != null) {
                    for (int i = 0; i < resolved.size(); i++) {
                        ResolveInfo ri = resolved.get(i);
                        if (ri == null || ri.activityInfo == null || ri.activityInfo.packageName == null) continue;
                        String pkg = ri.activityInfo.packageName;
                        launchable.add(pkg);
                        if (ri.activityInfo.metaData != null) {
                            java.util.List<android.os.Bundle> metas = activityMeta.get(pkg);
                            if (metas == null) {
                                metas = new java.util.ArrayList<>();
                                activityMeta.put(pkg, metas);
                            }
                            metas.add(ri.activityInfo.metaData);
                        }
                    }
                }
            } catch (Throwable t) {
                resolvedOk = false;
            }
            java.util.List<PackageInfo> packages = pm.getInstalledPackages(PackageManager.GET_META_DATA);
            if (!resolvedOk) {
                // 极端兼容回退：queryIntentActivities 失败时才逐包检查启动 Intent
                if (packages != null) {
                    for (int i = 0; i < packages.size(); i++) {
                        PackageInfo pi = packages.get(i);
                        if (pi == null || pi.applicationInfo == null || pi.applicationInfo.packageName == null) continue;
                        try {
                            if (pm.getLaunchIntentForPackage(pi.applicationInfo.packageName) != null) {
                                launchable.add(pi.applicationInfo.packageName);
                            }
                        } catch (Throwable ignored) {
                        }
                    }
                }
            }
            StringBuilder sb = new StringBuilder();
            sb.append('[');
            boolean first = true;
            if (packages != null) {
                for (int i = 0; i < packages.size(); i++) {
                    PackageInfo pi = packages.get(i);
                    ApplicationInfo ai = pi != null ? pi.applicationInfo : null;
                    if (ai == null || ai.packageName == null) continue;
                    if (!launchable.contains(ai.packageName)) continue;
                    String label = "";
                    try {
                        CharSequence cs = pm.getApplicationLabel(ai);
                        if (cs != null) label = cs.toString();
                    } catch (Throwable ignored) {
                    }
                    if (label == null || label.trim().isEmpty()) label = ai.packageName;
                    String version = pi.versionName != null ? pi.versionName : "";
                    long updated = pi.lastUpdateTime;
                    boolean system = (ai.flags & ApplicationInfo.FLAG_SYSTEM) != 0;
                    java.util.List<String[]> metaLinks = new java.util.ArrayList<>();
                    if (!system) {
                        try {
                            collectMetaLinks(ai.metaData, metaLinks, 40);
                            java.util.List<android.os.Bundle> metas = activityMeta.get(ai.packageName);
                            if (metas != null) {
                                for (int m = 0; m < metas.size(); m++) {
                                    collectMetaLinks(metas.get(m), metaLinks, 40);
                                }
                            }
                        } catch (Throwable ignored) {
                        }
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
