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
    private LinearLayout[] tabPills = new LinearLayout[5];
    private android.widget.ImageView[] tabIcons = new android.widget.ImageView[5];
    private Ui.LineIconDrawable gearIconDrawable = null;
    private final TextView[] tabViews = new TextView[5];
    private Page[] pages = new Page[5];
    private int currentTab = 0;
    private boolean askedNotifPermThisSession = false;
    private boolean askedLegacyStoragePermThisSession = false;
    private String lastHandledClipText = "";
    private long lastHandledClipCopyMs = Long.MIN_VALUE;
    private String clipObservedText = null;
    private long clipObservedSinceMs = 0L;
    private boolean clipObservedInit = false;
    private android.app.AlertDialog clipDialog = null;
    private final Runnable clipCheckRunnable = new Runnable() {
        @Override public void run() { runClipboardCheck(); }
    };
    private final Map<String, Cb> pending = new ConcurrentHashMap<>();
    private final List<TaskButton> taskButtons = new java.util.concurrent.CopyOnWriteArrayList<>();
    public long lastTasksRev = 0;
    public JSONArray lastTasks = new JSONArray();
    public int runningTasks = 0;
    public JSONObject settingsCache = null;
    public boolean bridgeReady = false;
    // 藏器自身 Gitee 更新检查（启动时静默检查；发现新版只显示可点击的小胶囊，不发通知、不弹横幅）
    public volatile String selfUpdateVer = "";
    public volatile JSONObject selfUpdateInfo = null;
    public volatile String selfUpdateErr = "";
    public volatile boolean selfUpdateChecking = false;
    private TextView selfUpdatePill = null;
    private String selfUpdatePillFor = "";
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
                BootReceiver.saveEnabled(this, s != null && s.optBoolean("auto_start", false));
            }
            // 将设备实际支持的 ABI 注入 Rust 核心，Komi Store 推荐 APK 时据此过滤不可安装包
            try {
                JSONArray abis = new JSONArray();
                String[] sup = android.os.Build.SUPPORTED_ABIS;
                if (sup != null) for (String abi : sup) abis.put(abi);
                JSONObject ka = Ui.kv();
                ka.put("abis", abis);
                syncData("komi.set_abis", ka);
            } catch (Throwable ignored) {}
        }

        rootColumn = Ui.vBox(this);
        rootColumn.setBackgroundColor(Ui.bg);
        contentFrame = new FrameLayout(this);
        rootColumn.addView(contentFrame, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        tabBar = Ui.hBox(this);
        tabBar.setGravity(Gravity.CENTER);
        tabBar.setBackground(Ui.shapeStroke(Ui.card, Ui.border, 0));
        tabBar.setPadding(Ui.dp(6), Ui.dp(4), Ui.dp(6), Ui.dp(5));
        String[] names = {"本机软件", "Komi Store", "SKILLS", "YunX 下载", "设置"};
        String[] iconRes = {"nav_local", "nav_komi", "nav_skills", "nav_yunx", null};
        for (int i = 0; i < 5; i++) {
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
        FrameLayout rootFrame = new FrameLayout(this);
        rootFrame.addView(rootColumn, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        selfUpdatePill = new TextView(this);
        selfUpdatePill.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
        selfUpdatePill.setTextColor(Ui.warnFg);
        selfUpdatePill.setTypeface(android.graphics.Typeface.DEFAULT_BOLD);
        selfUpdatePill.setSingleLine(true);
        selfUpdatePill.setBackground(Ui.shapeStroke(Ui.warnBg, Ui.warnFg, 20));
        selfUpdatePill.setPadding(Ui.dp(14), Ui.dp(9), Ui.dp(14), Ui.dp(9));
        selfUpdatePill.setElevation(Ui.dp(6));
        selfUpdatePill.setVisibility(View.GONE);
        selfUpdatePill.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                selfUpdatePill.setVisibility(View.GONE);
                openSettingsSection(3);
            }
        });
        FrameLayout.LayoutParams pillLp = new FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM | Gravity.END);
        pillLp.rightMargin = Ui.dp(12);
        pillLp.bottomMargin = Ui.dp(66);
        rootFrame.addView(selfUpdatePill, pillLp);
        setContentView(rootFrame);
        applyWindowTheme();

        pages[0] = new LocalScreen(this);
        pages[1] = new KomiScreen(this);
        pages[2] = new KomiScreen(this, true);
        pages[3] = new YunxScreen(this);
        pages[4] = new SettingsScreen(this);
        for (int i = 0; i < 5; i++) {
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
            if (sec >= 0 && pages[4] instanceof SettingsScreen) {
                ((SettingsScreen) pages[4]).openSectionByIndex(sec);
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
            handleOpenUpdatesIntent(launch);
            handleShareFilesIntent(launch);
        } catch (Throwable ignored) {}
        // 清理上一版本遗留的更新检查定时任务，彻底取消系统后台唤醒（只做应用内静默检查）
        try {
            android.app.job.JobScheduler js = (android.app.job.JobScheduler) getSystemService(JOB_SCHEDULER_SERVICE);
            if (js != null) js.cancel(1013);
        } catch (Throwable ignored) {}
        if (!bridgeReady) {
            armoryShowToast("核心初始化失败：" + initErr);
        } else {
            boolean autoSelf = true;
            if (settingsCache != null && settingsCache.optJSONObject("settings") != null) {
                autoSelf = settingsCache.optJSONObject("settings").optBoolean("auto_check_update", true);
            }
            if (autoSelf) {
                ui.postDelayed(new Runnable() {
                    @Override public void run() { startSelfUpdateCheck(false); }
                }, 2500);
            }
        }
    }

    /** 检查藏器自身新版本（Gitee Release）：manual=false 为启动静默检查，检出新版弹可点击胶囊直达「设置 / 更新」。 */
    public void startSelfUpdateCheck(final boolean manual) {
        if (!bridgeReady || selfUpdateChecking) return;
        selfUpdateChecking = true;
        selfUpdateErr = "";
        notifySelfUpdateStateChanged();
        async("settings.check_update", Ui.kv(), new Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                selfUpdateChecking = false;
                JSONObject d = data instanceof JSONObject ? (JSONObject) data : null;
                if (ok && d != null) {
                    selfUpdateInfo = d;
                    boolean newer = d.optBoolean("is_newer", false);
                    String ver = d.optString("version", "");
                    selfUpdateVer = newer ? ver : "";
                    selfUpdateErr = "";
                    if (!manual && newer) showSelfUpdatePill(ver);
                    notifySelfUpdateStateChanged();
                } else {
                    selfUpdateInfo = null;
                    selfUpdateErr = err != null && err.length() > 0 ? err : "网络请求失败";
                    notifySelfUpdateStateChanged();
                }
            }
        });
    }

    private void showSelfUpdatePill(final String ver) {
        if (selfUpdatePill == null || ver == null || ver.length() == 0) return;
        if (currentTab == 4 && pages[4] instanceof SettingsScreen && ((SettingsScreen) pages[4]).getSectionIdx() == 3) {
            return; // 已经停在更新页时无需再叠提示
        }
        selfUpdatePillFor = ver;
        selfUpdatePill.setText("发现新版本 v" + ver + "  ›");
        selfUpdatePill.setVisibility(View.VISIBLE);
        ui.postDelayed(new Runnable() {
            @Override public void run() {
                if (ver.equals(selfUpdatePillFor) && selfUpdatePill != null) selfUpdatePill.setVisibility(View.GONE);
            }
        }, 20000);
    }

    private void notifySelfUpdateStateChanged() {
        if (pages[4] instanceof SettingsScreen) ((SettingsScreen) pages[4]).onSelfUpdateStateChanged();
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
        } else if ("skills".equals(key)) {
            switchTab(2);
        } else if ("yunx_download".equals(key) || "yunx_drive".equals(key)) {
            switchTab(3);
            if (pages[3] instanceof YunxScreen) {
                ((YunxScreen) pages[3]).selectMainSubTab("yunx_drive".equals(key) ? 1 : 0);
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
            pendingResumeSection = (pages[4] instanceof SettingsScreen) ? ((SettingsScreen) pages[4]).getSectionIdx() : -1;
            try { recreate(); } catch (Throwable ignored) {}
        } else {
            // 即使主题未变，也刷新状态栏/导航栏颜色
            applyWindowTheme();
        }
    }

    public void switchTab(int idx) {
        if (idx < 0 || idx >= pages.length) return;
        currentTab = idx;
        for (int i = 0; i < 5; i++) {
            if (pages[i] != null && pages[i].view != null) {
                pages[i].view.setVisibility(i == idx ? View.VISIBLE : View.GONE);
            }
        }
        updateTabStyles();
        if (pages[idx] != null) {
            pages[idx].onShow();
            // 离开输入页时收起软键盘，避免遮挡其他页签
            if (idx != 3) Ui.hideKeyboard(this, pages[idx].view);
        }
    }

    private void updateTabStyles() {
        for (int i = 0; i < 5; i++) {
            boolean sel = i == currentTab;
            if (tabPills[i] != null) {
                tabPills[i].setBackground(Ui.pressableBg(sel ? Ui.accent : Ui.card, sel ? Ui.accent : 0, 12));
            }
            if (tabViews[i] != null) {
                tabViews[i].setTextColor(sel ? Ui.accentText : Ui.text2);
                tabViews[i].setTypeface(sel ? android.graphics.Typeface.DEFAULT_BOLD : android.graphics.Typeface.DEFAULT);
            }
            if (i == 4 && gearIconDrawable != null) {
                gearIconDrawable.setColor(sel ? Ui.accentText : Ui.text2);
                if (tabIcons[i] != null) tabIcons[i].invalidate();
            }
        }
    }

    private void applyTabBarMetrics() {
        if (tabBar == null) return;
        boolean land = Ui.isLandscape(this);
        tabBar.setPadding(Ui.dp(6), Ui.dp(land ? 3 : 5), Ui.dp(6), Ui.dp(land ? 3 : 6));
        for (int i = 0; i < 5; i++) {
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
            t.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, land ? 11.5f : 11f);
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
        LinearLayout.LayoutParams jlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        jlp.leftMargin = Ui.dp(6);
        row.addView(taskButton(), jlp);
        return row;
    }

    /** 生成「任务」入口按钮并纳入运行数 / 总进度同步；供各页头及详情页顶栏共用。 */
    public Button taskButton() {
        TaskButton jb = new TaskButton(this);
        jb.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { showJobs(); }
        });
        taskButtons.add(jb);
        refreshTaskButtons();
        return jb;
    }

    private void refreshTaskButtons() {
        String label = runningTasks > 0 ? "任务 " + runningTasks : "任务";
        float progress = taskTotalProgress();
        for (TaskButton b : taskButtons) {
            b.setText(label);
            b.setTaskProgress(progress);
        }
    }

    /** 运行中任务的整体进度：按总字节数加权；没有运行中任务返回 -1，未知总大小返回 0.08 作为运行提示弧。 */
    private float taskTotalProgress() {
        if (runningTasks <= 0) return -1f;
        long done = 0L, total = 0L;
        JSONArray arr = lastTasks;
        if (arr != null) {
            for (int i = 0; i < arr.length(); i++) {
                JSONObject o = arr.optJSONObject(i);
                if (o == null) continue;
                if (o.optInt("status", 0) != 1) continue;
                long t = o.optLong("total", 0L);
                long d = o.optLong("done", 0L);
                if (t > 0L) {
                    done += Math.max(0L, Math.min(d, t));
                    total += t;
                }
            }
        }
        if (total <= 0L) return 0.08f;
        return (float) Math.max(0.02, Math.min(1.0, (double) done / (double) total));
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

    public void taskOp(long id, String op) { taskOp(id, op, true); }

    /** deleteFile 仅对 remove 生效：false = 只移除任务记录、保留已下载的文件 */
    public void taskOp(long id, String op, boolean deleteFile) {
        JSONObject env = sync("task.op", Ui.kv("id", id, "op", op, "delete_file", deleteFile));
        if (!env.optBoolean("ok", false)) armoryShowToast(env.optString("error", "操作失败"));
    }

    public void showJobs() { showJobs(0); }

    /** focusId > 0 时打开任务队列并把对应任务卡片滚到可见区域、琥珀色高亮几秒 */
    public void showJobs(long focusId) {
        if (jobsDialog != null && jobsDialog.isShowing()) {
            if (focusId > 0) jobsDialog.focusTask(focusId);
            return;
        }
        jobsDialog = new JobsDialog(this, focusId);
        jobsDialog.setOnDismissListener(new android.content.DialogInterface.OnDismissListener() {
            @Override public void onDismiss(android.content.DialogInterface dialog) { jobsDialog = null; }
        });
        jobsDialog.show();
    }

    /**
     * 重复下载拦截：Rust 在判重失败时返回 `DUP:{任务JSON}`。
     * 这里弹窗让用户选「继续下载 / 重新下载」「跳至任务（定位本文件）」「取消」；
     * 文件已不在本地时主按钮换成「重新下载」。返回 true 表示已识别并处理（调用方不要再 toast）。
     */
    public boolean handleDupError(String err) {
        if (err == null || !err.startsWith("DUP:")) return false;
        JSONObject t;
        try {
            t = new JSONObject(err.substring(4));
        } catch (Throwable e) {
            return false;
        }
        showDupDialog(t);
        return true;
    }

    private void showDupDialog(final JSONObject t) {
        final long id = t.optLong("id", 0);
        final int status = t.optInt("status", 0);
        final boolean hasFile = t.optBoolean("has_file", false);
        final String label = Ui.s(t, "label", Ui.s(t, "name", "该文件"));
        final String fileName = Ui.s(t, "name");
        String stText = status == 1 ? "正在下载" : status == 2 ? "已暂停" : status == 3 ? "已完成" : status == 4 ? "下载失败" : status == 5 ? "已取消" : "队列中";
        // 已完成 / 失败 / 已取消，但任务的文件已经不在本地 → 主按钮换成「重新下载」
        final boolean fileMissing = !hasFile && (status == 3 || status == 4 || status == 5);
        // 已完成且有文件 → 主按钮「打开文件」（APK 即调起安装）；进行中 / 排队中 → 主按钮「查看进度」并隐藏重复的「跳至任务」
        final boolean openFile = !fileMissing && status == 3;
        final boolean locateOnly = !fileMissing && (status == 1 || status == 0);
        StringBuilder msg = new StringBuilder();
        msg.append("任务：").append(label);
        if (!fileName.isEmpty()) msg.append("\n文件：").append(fileName);
        msg.append("\n状态：").append(stText);
        if (fileMissing) {
            msg.append("\n\n任务里的文件已不在本地，可以重新下载。");
        } else if (openFile) {
            msg.append("\n\n该文件已下载完成，可直接打开文件或跳至任务查看。");
        } else if (locateOnly) {
            msg.append("\n\n该文件正在下载，可查看任务进度。");
        } else if (status == 2) {
            msg.append("\n\n该文件已暂停下载，可继续下载或跳至任务查看进度。");
        } else {
            msg.append("\n\n该文件已在下载任务中，可继续下载（重试）或跳至任务。");
        }
        final String name = label;
        final String primaryLabel = fileMissing ? "重新下载" : openFile ? "打开文件" : locateOnly ? "查看进度" : "继续下载";
        android.app.AlertDialog.Builder b = Ui.alert(this)
                .setTitle(fileMissing ? "文件已不在本地" : "该文件已在任务中")
                .setMessage(msg.toString())
                .setPositiveButton(primaryLabel, new android.content.DialogInterface.OnClickListener() {
                    @Override public void onClick(android.content.DialogInterface d, int w) {
                        if (fileMissing) {
                            runDupTaskOp(id, "redownload", false, name);
                            return;
                        }
                        if (openFile) {
                            taskOp(id, "open");
                            return;
                        }
                        if (status == 2 || status == 4 || status == 5) {
                            runDupTaskOp(id, "resume", status == 2, name);
                        } else {
                            // 进行中 / 队列中：主按钮就是定位到对应任务，不再显示重复的「跳至任务」
                            showJobs(id);
                        }
                    }
                })
                .setNegativeButton("取消", null);
        if (!locateOnly) {
            b.setNeutralButton("跳至任务（定位本文件）", new android.content.DialogInterface.OnClickListener() {
                @Override public void onClick(android.content.DialogInterface d, int w) { showJobs(id); }
            });
        }
        android.app.AlertDialog d = b.create();
        d.show();
        try { d.getButton(android.app.AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text); } catch (Throwable ignored) {}
        try { d.getButton(android.app.AlertDialog.BUTTON_NEUTRAL).setTextColor(Ui.text); } catch (Throwable ignored) {}
        try { d.getButton(android.app.AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text); } catch (Throwable ignored) {}
    }

    /** 后台执行 task.op（resume / redownload），完成后 toast 并在任务队列里定位新任务 */
    private void runDupTaskOp(final long id, final String op, final boolean isResume, final String name) {
        new Thread(new Runnable() {
            @Override public void run() {
                JSONObject env = sync("task.op", Ui.kv("id", id, "op", op));
                final boolean ok = env.optBoolean("ok", false);
                final String e = env.optString("error", "");
                Object data = env.opt("data");
                JSONObject dd = data instanceof JSONObject ? (JSONObject) data : null;
                final long newId = dd != null ? dd.optLong("id", 0) : 0;
                ui.post(new Runnable() {
                    @Override public void run() {
                        if (!ok) {
                            if (!handleDupError(e)) toast(e.isEmpty() ? "操作失败" : e);
                            return;
                        }
                        if (isResume) toast("已继续下载：" + name);
                        else toast("已重新开始下载：" + name);
                        showJobs(newId > 0 ? newId : 0);
                    }
                });
            }
        }).start();
    }

    /** 本机软件「在 Komi Store 中显示」：切到 Komi 页并直接打开对应 GitHub 仓库详情。 */
    public void openKomiGithubRepo(String fullName, String htmlUrl) {
        switchTab(1);
        if (pages[1] instanceof KomiScreen) {
            ((KomiScreen) pages[1]).openGithubRepo(fullName, htmlUrl);
        }
    }
    public void openSettingsSection(int idx) {
        if (idx == 3 && selfUpdatePill != null) selfUpdatePill.setVisibility(View.GONE);
        switchTab(4);
        if (pages[4] instanceof SettingsScreen) ((SettingsScreen) pages[4]).openSectionByIndex(idx);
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
            JSONArray arr = t.optJSONArray("tasks");
            if (arr != null) {
                lastTasks = arr;
                if (jobsDialog != null && jobsDialog.isShowing()) jobsDialog.onTasks(arr, t);
            }
            refreshTaskButtons();
            // 系统通知栏下载进度（前台服务常驻通知，下载结束自动移除）
            DownloadForegroundService.sync(this, arr != null ? arr : lastTasks, runningTasks);
            if (runningTasks > 0 && !hasNotificationPermission() && !askedNotifPermThisSession
                    && DownloadForegroundService.settingEnabled(this)) {
                askedNotifPermThisSession = true;
                requestNotificationPermission();
            }
            // Android 9 及以下保存到公共「下载」目录需要存储权限：有下载任务时申请一次
            if (runningTasks > 0 && !LegacyDownloads.hasWritePermission(this)
                    && !askedLegacyStoragePermThisSession && android.os.Build.VERSION.SDK_INT < 29
                    && android.os.Build.VERSION.SDK_INT >= 23) {
                askedLegacyStoragePermThisSession = true;
                requestLegacyStoragePermission();
            }
            String sh = t.optString("share_text", "");
            if (sh != null && sh.trim().length() > 0) {
                switchTab(3);
                if (pages[3] instanceof YunxScreen) ((YunxScreen) pages[3]).onSharedText(sh.trim());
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
        appInForeground = true;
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
        appInForeground = false;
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
            if (clip.length() < 8) return;

            // 只识别「最近复制」的内容（1 分钟内）：
            // 1) Android 13+ 原生 ClipDescription.getTimestamp() 直接给出本次复制时间（兼容 wall-clock / elapsedRealtime 两种时钟基准）；
            // 2) 老系统拿不到原生时间时，以「App 启动后首次观察到剪贴板内容变化的时刻」为准，冷启动时剪贴板已有的旧内容不弹。
            long nowWall = System.currentTimeMillis();
            long nativeCopyWallMs = nativeClipCopyWallMs();
            long freshRefMs;
            if (nativeCopyWallMs > 0) {
                freshRefMs = nativeCopyWallMs;
                if (freshRefMs - nowWall > 15_000L) return; // 时间异常超前，忽略
            } else {
                if (!clipObservedInit) {
                    clipObservedInit = true;
                    clipObservedText = clip;
                    clipObservedSinceMs = nowWall;
                    return;
                }
                if (!clip.equals(clipObservedText)) {
                    clipObservedText = clip;
                    clipObservedSinceMs = nowWall;
                }
                freshRefMs = clipObservedSinceMs;
            }
            if (nowWall - freshRefMs > 60_000L) return;
            if (clip.equals(lastHandledClipText) && freshRefMs == lastHandledClipCopyMs) return;

            JSONObject d = syncData("clipboard.detect", Ui.kv("text", clip));
            if (d == null || !d.optBoolean("supported", false)) return;
            String url = d.optString("url", clip);
            String pass = d.optString("passcode", "");
            String kind = d.optString("kind", "分享链接");
            if (url.isEmpty()) return;

            // 先记下已处理，避免弹窗期间焦点切换重复弹同一内容（重新复制同一链接会产生新的复制时间，可再次提示）
            lastHandledClipText = clip;
            lastHandledClipCopyMs = freshRefMs;
            String msg = kind + "\n\n" + url + (pass.isEmpty() ? "" : "\n\n提取码：" + pass);
            final String clipToUse = clip;
            try {
                android.app.AlertDialog.Builder b = new android.app.AlertDialog.Builder(this);
                b.setTitle("识别到剪贴板链接");
                b.setMessage(msg);
                b.setNegativeButton("忽略", null);
                b.setPositiveButton("去解析", new android.content.DialogInterface.OnClickListener() {
                    @Override public void onClick(android.content.DialogInterface dialog, int which) {
                        switchTab(3);
                        if (pages[3] instanceof YunxScreen) ((YunxScreen) pages[3]).onSharedText(clipToUse);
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

    /** 返回剪贴板最近一次复制对应的 wall-clock 毫秒时间；系统不支持或时间无效时返回 -1 */
    private long nativeClipCopyWallMs() {
        try {
            android.content.ClipboardManager cm = (android.content.ClipboardManager) getSystemService(android.content.Context.CLIPBOARD_SERVICE);
            android.content.ClipData cd = cm != null && cm.hasPrimaryClip() ? cm.getPrimaryClip() : null;
            if (cd == null || cd.getDescription() == null) return -1L;
            long ts = cd.getDescription().getTimestamp();
            if (ts < 1_000_000L) return -1L;
            long nowWall = System.currentTimeMillis();
            long nowEl = android.os.SystemClock.elapsedRealtime();
            long ageWall = nowWall - ts;
            long ageEl = nowEl - ts;
            // 谁算出的“复制距今时长”更接近 0，说明 ts 用的是哪个时钟基准
            if (Math.abs(ageWall) <= Math.abs(ageEl)) return nowWall - ageWall;
            return nowWall - ageEl;
        } catch (Throwable ignored) {
            return -1L;
        }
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

    public static volatile boolean appInForeground = false;

    private void handleOpenUpdatesIntent(final Intent intent) {
        if (intent == null) return;
        try {
            if (intent.getBooleanExtra("armory_open_local_updates", false)) {
                intent.removeExtra("armory_open_local_updates");
                ui.postDelayed(new Runnable() {
                    @Override public void run() {
                        try {
                            switchTab(0);
                            if (pages[0] instanceof LocalScreen) {
                                ((LocalScreen) pages[0]).showUpdatesOnly();
                            }
                        } catch (Throwable ignored) {}
                    }
                }, 250);
            }
        } catch (Throwable ignored) {}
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
        handleOpenUpdatesIntent(intent);
        if (handleShareFilesIntent(intent)) return;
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
                openInstallPermissionSettings();
            }
        });
    }

    /** 车机 ROM 设置页入口不一：逐个尝试未知来源设置、安全设置、总设置 */
    private void openInstallPermissionSettings() {
        Intent[] candidates = new Intent[]{
                new Intent(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + getPackageName())),
                new Intent(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES),
                new Intent(android.provider.Settings.ACTION_SECURITY_SETTINGS),
                new Intent(android.provider.Settings.ACTION_SETTINGS),
        };
        for (Intent it : candidates) {
            try {
                it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                startActivity(it);
                return;
            } catch (Throwable ignored) {
            }
        }
    }

    // ------------------------------------------------------------------
    // 固定下载目录（Downloads/armory，即公共 Download/armory）与系统安装器
    // ------------------------------------------------------------------

    /**
     * 把下载完成的文件固定保存到公共「下载/armory」（参考原版 YunX：能直写公共目录则直写，失败回退 MediaStore）。
     * 车机文件管理器多按物理目录浏览，直写文件最稳；MediaStore 路径以独立 content:// 返回。
     * 返回 "位置标签\ncontent://URI"。
     */
    public String publishArmoryFile(String srcPath, String displayName) throws Exception {
        final File src = new File(srcPath);
        if (!src.isFile()) throw new Exception("下载暂存文件不存在");
        String name = (displayName == null || displayName.trim().isEmpty()) ? "download.bin" : displayName.trim();
        name = name.replace('/', '_').replace('\\', '_');

        // 1) 直接写入公共 Download/armory（有「所有文件访问」或旧版存储权限时成功，车机最常见）
        try {
            File pub = android.os.Environment.getExternalStoragePublicDirectory(android.os.Environment.DIRECTORY_DOWNLOADS);
            if (pub != null) {
                File dir = new File(pub, "armory");
                if (canWriteDirDirect(dir)) {
                    File out = uniqueArmoryFile(dir, name);
                    try {
                        copyFileTo(src, out);
                        scanSavedFile(out);
                        return "Download/armory/" + out.getName() + "\n" + ArmoryFilesProvider.uriFor(out).toString();
                    } catch (Throwable t) {
                        // 清理直写半成品后再走 MediaStore
                        try { out.delete(); } catch (Throwable ignored) {}
                    }
                }
            }
        } catch (Throwable ignored) {
        }

        // 2) Android 10+ MediaStore.Downloads 写入 Download/armory（无需存储权限）
        if (android.os.Build.VERSION.SDK_INT >= 29) {
            try {
                return publishViaMediaStore(src, name, "Download/armory");
            } catch (Throwable ignored) {
            }
        }

        // 3) 兜底：应用专属外部目录 Download/armory（始终可写，保证任务有明确可用文件与 URI）
        File ext = getExternalFilesDir(android.os.Environment.DIRECTORY_DOWNLOADS);
        if (ext == null) ext = getFilesDir();
        File base = new File(ext, "armory");
        if (!base.isDirectory() && !base.mkdirs()) throw new Exception("无法创建下载目录");
        File out = uniqueArmoryFile(base, name);
        copyFileTo(src, out);
        return "应用外部目录/Download/armory/" + out.getName() + "\n" + ArmoryFilesProvider.uriFor(out).toString();
    }

    /**
     * 删除下载完成时发布到公共「下载/armory」的文件（uri 为发布时记录的 content:// URI）。
     * - 直写公共目录 / 应用外部目录的文件：URI 里编码了绝对路径（ArmoryFilesProvider），校验在允许目录内后按路径删除；
     * - Android 10+ MediaStore 写入的条目：由本应用创建，直接经 ContentResolver 删除；
     * 文件已不在（用户自己删过）视为成功；真正删不掉时抛异常由调用方提示。
     */
    public void deleteArmoryFile(String uriStr) throws Exception {
        if (uriStr == null) return;
        String s = uriStr.trim();
        if (s.isEmpty()) return;
        Uri uri = Uri.parse(s);
        if ("content".equals(uri.getScheme()) && ArmoryFilesProvider.AUTHORITY.equals(uri.getAuthority())) {
            String enc = uri.getEncodedPath();
            if (enc == null || !enc.startsWith("/f/")) throw new Exception("无法识别的文件地址");
            File f = new File(Uri.decode(enc.substring(3)));
            if (!isArmoryDeletable(f)) throw new Exception("拒绝删除不在下载目录里的文件");
            if (f.isFile() && !f.delete() && f.isFile()) throw new Exception("文件无法删除：可能被占用或没有权限");
            return;
        }
        try {
            getContentResolver().delete(uri, null, null);
        } catch (SecurityException e) {
            throw new Exception("没有权限删除该文件：" + e.getMessage());
        }
    }

    /**
     * 判断下载完成时发布到公共「下载/armory」的文件是否还在（uri 形式与 deleteArmoryFile 一致），
     * 用于任务完成但文件被外部删除后提示「重新下载」。
     */
    public boolean armoryFileExists(String uriStr) {
        if (uriStr == null) return false;
        String s = uriStr.trim();
        if (s.isEmpty()) return false;
        try {
            Uri uri = Uri.parse(s);
            if ("content".equals(uri.getScheme()) && ArmoryFilesProvider.AUTHORITY.equals(uri.getAuthority())) {
                String enc = uri.getEncodedPath();
                if (enc == null || !enc.startsWith("/f/")) return false;
                return new File(Uri.decode(enc.substring(3))).isFile();
            }
            if ("file".equals(uri.getScheme())) {
                String p = uri.getPath();
                return p != null && new File(p).isFile();
            }
            try (android.database.Cursor c = getContentResolver().query(uri, new String[]{"_id"}, null, null, null)) {
                if (c != null) return c.moveToFirst();
            }
            try (android.content.res.AssetFileDescriptor fd = getContentResolver().openAssetFileDescriptor(uri, "r")) {
                return fd != null;
            } catch (Throwable ignored) {
                return false;
            }
        } catch (Throwable t) {
            return false;
        }
    }

    /** 只允许删除本应用目录与公共「下载/armory」下的文件（与 ArmoryFilesProvider 的放行范围一致） */
    private boolean isArmoryDeletable(File f) {
        try {
            String cp = f.getCanonicalPath();
            java.util.ArrayList<String> roots = new java.util.ArrayList<>();
            if (getFilesDir() != null) roots.add(getFilesDir().getAbsolutePath());
            if (getCacheDir() != null) roots.add(getCacheDir().getAbsolutePath());
            if (getExternalFilesDir(null) != null) roots.add(getExternalFilesDir(null).getAbsolutePath());
            if (getExternalCacheDir() != null) roots.add(getExternalCacheDir().getAbsolutePath());
            File pub = android.os.Environment.getExternalStoragePublicDirectory(android.os.Environment.DIRECTORY_DOWNLOADS);
            if (pub != null) {
                roots.add(new File(pub, "armory").getAbsolutePath());
                roots.add(new File(pub, "Armory").getAbsolutePath());
            }
            for (String r0 : roots) {
                String r = new File(r0).getCanonicalPath();
                if (cp.startsWith(r + File.separator)) return true;
            }
        } catch (Throwable ignored) {
        }
        return false;
    }

    private String publishViaMediaStore(File src, String name, String relPath) throws Exception {
        android.content.ContentResolver resolver = getContentResolver();
        android.net.Uri collection = android.provider.MediaStore.Downloads.EXTERNAL_CONTENT_URI;
        android.net.Uri uri = null;
        Exception lastErr = null;
        for (String col : new String[]{"_display_name", "display_name"}) {
            android.content.ContentValues cv = new android.content.ContentValues();
            cv.put(col, name);
            cv.put("mime_type", mimeForName(name));
            cv.put("relative_path", relPath);
            cv.put("is_pending", 1);
            try {
                uri = resolver.insert(collection, cv);
                if (uri != null) break;
            } catch (Exception e) {
                lastErr = e;
            }
        }
        if (uri == null) throw lastErr != null ? lastErr : new Exception("MediaStore 插入失败");
        boolean ok = false;
        try {
            java.io.OutputStream os = resolver.openOutputStream(uri, "w");
            if (os == null) throw new Exception("MediaStore 输出流为空");
            try {
                copyStream(src, os);
            } finally {
                try { os.close(); } catch (Throwable ignored) {}
            }
            android.content.ContentValues done = new android.content.ContentValues();
            done.put("is_pending", 0);
            resolver.update(uri, done, null, null);
            ok = true;
            String actualName = name;
            try (android.database.Cursor c = resolver.query(uri, new String[]{"_display_name"}, null, null, null)) {
                if (c != null && c.moveToFirst() && !c.isNull(0)) actualName = c.getString(0);
            } catch (Throwable ignored) {}
            return relPath + "/" + actualName + "\n" + uri.toString();
        } finally {
            if (!ok) {
                // 不遗留「看不见却占空间」的 IS_PENDING 半成品（同原版 YunX abort 策略）
                try { resolver.delete(uri, null, null); } catch (Throwable ignored) {}
            }
        }
    }

    private static String mimeForName(String name) {
        String n = name.toLowerCase(java.util.Locale.ROOT);
        if (n.endsWith(".apk")) return "application/vnd.android.package-archive";
        if (n.endsWith(".mp4")) return "video/mp4";
        if (n.endsWith(".zip")) return "application/zip";
        if (n.endsWith(".json")) return "application/json";
        return "application/octet-stream";
    }

    private boolean canWriteDirDirect(File dir) {
        java.io.File probe = null;
        try {
            if (!dir.isDirectory() && !dir.mkdirs()) return false;
            if (!dir.canWrite()) return false;
            probe = new java.io.File(dir, ".armory_probe_" + System.currentTimeMillis() + ".tmp");
            boolean created = probe.createNewFile();
            return created;
        } catch (Throwable t) {
            return false;
        } finally {
            if (probe != null) { try { probe.delete(); } catch (Throwable ignored) {} }
        }
    }

    private static File uniqueArmoryFile(File dir, String name) {
        String stem = name, ext = "";
        int dot = name.lastIndexOf('.');
        if (dot > 0) { stem = name.substring(0, dot); ext = name.substring(dot); }
        File f = new File(dir, name);
        int i = 1;
        while (f.exists() && i < 1000) {
            f = new File(dir, stem + " (" + i + ")" + ext);
            i++;
        }
        return f;
    }

    private static void copyFileTo(File src, File dst) throws Exception {
        java.io.FileOutputStream out = new java.io.FileOutputStream(dst);
        try {
            copyStream(src, out);
            out.getFD().sync();
        } finally {
            try { out.close(); } catch (Throwable ignored) {}
        }
    }

    private static void copyStream(File src, java.io.OutputStream out) throws Exception {
        java.io.FileInputStream in = new java.io.FileInputStream(src);
        try {
            byte[] buf = new byte[128 * 1024];
            int n;
            while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
            out.flush();
        } finally {
            try { in.close(); } catch (Throwable ignored) {}
        }
    }

    private void scanSavedFile(File out) {
        try {
            android.media.MediaScannerConnection.scanFile(this, new String[]{out.getAbsolutePath()}, null, null);
        } catch (Throwable ignored) {
        }
    }

    /**
     * 唤起系统安装器安装 APK（参考原版 YunX）。
     * uriStr 可为 content:// URI 或本地文件绝对路径；主线程内执行 Intent 跳转，失败时返回后抛带中文说明的异常。
     */
    public void installApkFile(final String uriStr, final String displayName) throws Exception {
        Uri uri = null;
        if (uriStr != null && uriStr.startsWith("content://")) {
            uri = Uri.parse(uriStr);
        } else if (uriStr != null && !uriStr.isEmpty()) {
            String p = uriStr.startsWith("file://") ? uriStr.substring(7) : uriStr;
            File f = new File(p);
            if (f.isFile()) uri = ArmoryFilesProvider.uriFor(f);
        }
        if (uri == null) throw new Exception("找不到安装包文件，请到 Download/armory 手动安装");
        final Intent view = new Intent(Intent.ACTION_VIEW);
        view.setDataAndType(uri, "application/vnd.android.package-archive");
        view.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
        try {
            view.setClipData(android.content.ClipData.newRawUri("apk", uri));
        } catch (Throwable ignored) {
        }

        final boolean hasPerm = hasInstallPermission();
        final String[] errBox = new String[1];
        final java.util.concurrent.CountDownLatch latch = new java.util.concurrent.CountDownLatch(1);
        Runnable job = new Runnable() {
            @Override
            public void run() {
                Throwable err = null;
                if (hasPerm) {
                    // 已授予安装权限：走原来的直接拉起系统安装器路线
                    try {
                        startActivity(view);
                        latch.countDown();
                        return;
                    } catch (Throwable t1) {
                        err = t1;
                    }
                }
                // 未授权或车机误报未授权：按原版 YunX 尝试唤起系统安装器（Chooser → 直接拉起）
                try {
                    startActivity(Intent.createChooser(view, "安装应用"));
                    err = null;
                } catch (Throwable t2) {
                    try {
                        startActivity(view);
                        err = null;
                    } catch (Throwable t3) {
                        if (err == null) err = t3;
                    }
                }
                if (err != null) errBox[0] = err.getMessage() != null ? err.getMessage() : err.toString();
                else errBox[0] = null;
                latch.countDown();
            }
        };
        if (Looper.myLooper() == Looper.getMainLooper()) {
            job.run();
        } else {
            runOnUiThread(job);
            try { latch.await(10, java.util.concurrent.TimeUnit.SECONDS); } catch (Throwable ignored) {}
            if (latch.getCount() > 0) return; // 已投递主线程执行，避免后台线程死等
        }
        if (errBox[0] == null) return;

        // 唤起失败：车机上 canRequestPackageInstalls 常误报 false，不据此拦截下载；仅在唤起失败时引导授权
        if (!hasInstallPermission()) {
            openInstallPermissionSettings();
            throw new Exception("请允许藏器「安装应用」后重试；文件已保存在 Download/armory");
        }
        throw new Exception("无法唤起系统安装器（" + errBox[0] + "）；请到 Download/armory 手动点击安装包");
    }

    // ------------------------------------------------------------------
    // 系统分享列表 → 上传到指定网盘（ACTION_SEND / ACTION_SEND_MULTIPLE 带 EXTRA_STREAM）
    // ------------------------------------------------------------------

    private boolean shareUploadDialogShowing = false;

    private boolean handleShareFilesIntent(final Intent intent) {
        if (intent == null) return false;
        String action = intent.getAction();
        if (!Intent.ACTION_SEND.equals(action) && !Intent.ACTION_SEND_MULTIPLE.equals(action)) return false;
        if (intent.getBooleanExtra("armory_share_consumed", false)) return false;

        final java.util.ArrayList<Uri> uris = new java.util.ArrayList<Uri>();
        try {
            Object s = intent.getParcelableExtra(Intent.EXTRA_STREAM);
            if (s instanceof Uri) uris.add((Uri) s);
            java.util.ArrayList<android.os.Parcelable> list = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
            if (list != null) {
                for (android.os.Parcelable p : list) {
                    if (p instanceof Uri && !uris.contains(p)) uris.add((Uri) p);
                }
            }
            android.content.ClipData cd = intent.getClipData();
            if (cd != null) {
                for (int i = 0; i < cd.getItemCount(); i++) {
                    Uri u = cd.getItemAt(i).getUri();
                    if (u != null && !uris.contains(u)) uris.add(u);
                }
            }
        } catch (Throwable ignored) {
        }
        if (uris.isEmpty()) return false; // 纯文字分享仍走原解析链路

        intent.putExtra("armory_share_consumed", true);
        // 文件分享进来一律先跳到「YunX 下载-账号」页，再弹目标选择或登录提示
        switchTab(3);
        if (pages[3] instanceof YunxScreen) ((YunxScreen) pages[3]).selectMainSubTab(1);
        toast("正在读取分享的文件…");
        new Thread(new Runnable() {
            @Override
            public void run() {
                File dir = new File(getCacheDir(), "share_upload");
                FilePickerActivity.deleteRec(dir);
                java.util.ArrayList<File> files = new java.util.ArrayList<File>();
                if (!dir.isDirectory() && !dir.mkdirs()) {
                    ui.post(new Runnable() { @Override public void run() { toast("无法创建分享暂存目录"); } });
                    return;
                }
                for (int i = 0; i < uris.size(); i++) {
                    Uri u = uris.get(i);
                    String name = FilePickerActivity.queryName(MainActivity.this, u);
                    name = FilePickerActivity.sanitize(name);
                    if (name.indexOf('.') < 0) {
                        try {
                            String mime = getContentResolver().getType(u);
                            String ext = android.webkit.MimeTypeMap.getSingleton().getExtensionFromMimeType(mime);
                            if (ext != null && !ext.isEmpty()) name = name + "." + ext;
                        } catch (Throwable ignored) {}
                    }
                    File out = FilePickerActivity.uniqueFile(dir, name);
                    java.io.InputStream in = null;
                    java.io.FileOutputStream fo = null;
                    boolean okCopy = false;
                    try {
                        in = getContentResolver().openInputStream(u);
                        if (in != null) {
                            fo = new java.io.FileOutputStream(out);
                            byte[] buf = new byte[128 * 1024];
                            int n;
                            while ((n = in.read(buf)) > 0) fo.write(buf, 0, n);
                            fo.flush();
                            okCopy = true;
                        }
                    } catch (Throwable ignored) {
                    } finally {
                        try { if (fo != null) fo.close(); } catch (Throwable ignored) {}
                        try { if (in != null) in.close(); } catch (Throwable ignored) {}
                    }
                    if (okCopy && out.isFile() && out.length() >= 0) files.add(out);
                    else { try { out.delete(); } catch (Throwable ignored) {} }
                }
                final java.util.List<File> finalFiles = files;
                ui.post(new Runnable() {
                    @Override
                    public void run() {
                        if (isFinishing() || finalFiles.isEmpty()) {
                            toast("未能读取分享的可用文件");
                            FilePickerActivity.deleteRec(new File(getCacheDir(), "share_upload"));
                            return;
                        }
                        showShareUploadTargets(finalFiles);
                    }
                });
            }
        }).start();
        return true;
    }

    private String shareFilesSummary(java.util.List<File> files) {
        StringBuilder sb = new StringBuilder();
        int max = Math.min(files.size(), 3);
        for (int i = 0; i < max; i++) {
            if (i > 0) sb.append("、");
            sb.append(files.get(i).getName());
        }
        if (files.size() > max) sb.append(" 等 ").append(files.size()).append(" 个文件");
        return sb.toString();
    }

    private void cleanupShareFiles(final java.util.List<File> files) {
        new Thread(new Runnable() {
            @Override public void run() {
                for (File f : files) {
                    try { File p = f.getParentFile(); if (f.delete() && p != null) p.delete(); } catch (Throwable ignored) {}
                }
            }
        }).start();
    }

    private View shareListRow(String title, String sub) {
        LinearLayout box = Ui.vBox(this);
        box.setBackground(Ui.pressableBg(Ui.card, Ui.border, 8));
        box.setPadding(Ui.dp(12), Ui.dp(10), Ui.dp(12), Ui.dp(10));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.bottomMargin = Ui.dp(8);
        box.setLayoutParams(lp);
        box.addView(Ui.tv(this, title, 14, Ui.text, true));
        if (sub != null && sub.length() > 0) {
            TextView st = Ui.tv(this, sub, 11.5f, Ui.muted, false);
            st.setPadding(0, Ui.dp(2), 0, 0);
            box.addView(st);
        }
        return box;
    }

    private void showShareUploadTargets(final java.util.List<File> files) {
        showShareUploadTargets(files, 0);
    }

    private void showShareUploadTargets(final java.util.List<File> files, final int retry) {
        if (!bridgeReady) {
            if (retry < 50 && !isFinishing()) {
                ui.postDelayed(new Runnable() { @Override public void run() { showShareUploadTargets(files, retry + 1); } }, 100);
            } else { cleanupShareFiles(files); }
            return;
        }
        toast("正在读取可上传的网盘账号…");
        runSyncInBg("accounts.list", Ui.kv(), new Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (isFinishing()) { cleanupShareFiles(files); return; }
                final java.util.List<String[]> opts = new java.util.ArrayList<String[]>(); // {platformKey, accountId, label, sub}
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    org.json.JSONArray pan = d != null ? d.optJSONArray("pan") : null;
                    if (pan != null) {
                        for (int i = 0; i < pan.length(); i++) {
                            JSONObject card = pan.optJSONObject(i);
                            if (card == null) continue;
                            String pk = Ui.s(card, "key");
                            String label = Ui.s(card, "label", pk);
                            if (!card.optBoolean("logged", false) || !card.optBoolean("supports_upload", false) || pk.isEmpty()) continue;
                            org.json.JSONArray accs = card.optJSONArray("accounts");
                            boolean addedAcc = false;
                            if (accs != null && accs.length() > 0) {
                                for (int j = 0; j < accs.length(); j++) {
                                    JSONObject a = accs.optJSONObject(j);
                                    if (a == null) continue;
                                    String aid = Ui.s(a, "id");
                                    String aname = Ui.s(a, "name", "账号");
                                    String prim = a.optBoolean("is_primary", false) ? "主账号" : "";
                                    opts.add(new String[]{pk, aid, label + " · " + aname, prim});
                                    addedAcc = true;
                                }
                            }
                            if (!addedAcc) opts.add(new String[]{pk, "", label, "当前账号"});
                        }
                    }
                }
                if (shareUploadDialogShowing) return;
                shareUploadDialogShowing = true;

                final LinearLayout body = Ui.vBox(MainActivity.this);
                body.setPadding(Ui.dp(16), Ui.dp(16), Ui.dp(16), Ui.dp(8));
                final android.app.AlertDialog dlg = new android.app.AlertDialog.Builder(MainActivity.this).create();
                dlg.setOnDismissListener(new android.content.DialogInterface.OnDismissListener() {
                    @Override public void onDismiss(android.content.DialogInterface di) {
                        shareUploadDialogShowing = false;
                    }
                });

                if (opts.isEmpty()) {
                    // 先切到底层 YunX 下载-账号页，再弹提示；关掉弹窗即可直接登录
                    switchTab(3);
                    if (pages[3] instanceof YunxScreen) ((YunxScreen) pages[3]).selectMainSubTab(1);
                    body.addView(Ui.tv(MainActivity.this, "上传到网盘", 16, Ui.text, true));
                    body.addView(Ui.tv(MainActivity.this, "请先在「账号」页登录支持上传的网盘（如夸克、阿里云盘、百度网盘、123 云盘等），登录后重新分享文件即可选目录上传", 13, Ui.text2, false));
                    body.addView(Ui.btnRow(MainActivity.this, Ui.BTN_NORMAL, new String[]{"去登录网盘"}, new View.OnClickListener[]{
                            new View.OnClickListener() { @Override public void onClick(View v) {
                                dlg.dismiss(); cleanupShareFiles(files);
                                switchTab(3);
                                if (pages[3] instanceof YunxScreen) ((YunxScreen) pages[3]).selectMainSubTab(1);
                            } }
                    }));
                    dlg.setView(body);
                    dlg.show();
                    return;
                }

                body.addView(Ui.tv(MainActivity.this, "上传到网盘（选择目标网盘）", 16, Ui.text, true));
                TextView sumTv = Ui.tv(MainActivity.this, "文件：" + shareFilesSummary(files), 12, Ui.muted, false);
                sumTv.setPadding(0, Ui.dp(4), 0, Ui.dp(10));
                body.addView(sumTv);
                android.widget.ScrollView sv = new android.widget.ScrollView(MainActivity.this);
                LinearLayout list = Ui.vBox(MainActivity.this);
                sv.addView(list);
                for (final String[] o : opts) {
                    View row = shareListRow(o[2], o[3]);
                    row.setOnClickListener(new View.OnClickListener() {
                        @Override public void onClick(View v) {
                            dlg.dismiss();
                            shareUploadDialogShowing = false;
                            showShareFolderPicker(o[0], o[1], o[2], files);
                        }
                    });
                    list.addView(row);
                }
                body.addView(sv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(330)));
                body.addView(Ui.btnRow(MainActivity.this, Ui.BTN_NORMAL, new String[]{"取消"}, new View.OnClickListener[]{
                        new View.OnClickListener() { @Override public void onClick(View v) { dlg.dismiss(); cleanupShareFiles(files); } },
                }));
                dlg.setView(body);
                dlg.show();
            }
        });
    }

    private void showShareFolderPicker(final String platformKey, final String accountId, final String targetLabel, final java.util.List<File> files) {
        final java.util.List<String[]> trail = new java.util.ArrayList<>();
        trail.add(new String[]{"", "根目录"});
        final LinearLayout body = Ui.vBox(this);
        body.setPadding(Ui.dp(16), Ui.dp(16), Ui.dp(16), Ui.dp(8));
        final android.app.AlertDialog dlg = new android.app.AlertDialog.Builder(this).create();
        final boolean[] started = new boolean[]{false};

        body.addView(Ui.tv(this, "选择上传到 " + targetLabel + " 的目录", 15, Ui.text, true));
        final TextView pathTv = Ui.tv(this, "", 12.5f, Ui.warnFg, true);
        pathTv.setPadding(0, Ui.dp(8), 0, Ui.dp(8));
        body.addView(pathTv);
        android.widget.ScrollView sv = new android.widget.ScrollView(this);
        final LinearLayout listBox = Ui.vBox(this);
        sv.addView(listBox);
        body.addView(sv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(310)));

        final Runnable[] reload = new Runnable[1];
        reload[0] = new Runnable() {
            @Override public void run() {
                final String curId = trail.get(trail.size() - 1)[0];
                StringBuilder crumb = new StringBuilder();
                for (int i = 0; i < trail.size(); i++) {
                    if (i > 0) crumb.append(" / ");
                    crumb.append(trail.get(i)[1]);
                }
                pathTv.setText("当前位置：" + crumb + (trail.size() > 1 ? "（点上方「上一级」返回）" : ""));
                listBox.removeAllViews();
                listBox.addView(Ui.tv(MainActivity.this, "正在加载文件夹…", 12.5f, Ui.muted, false));
                async("drive.move_dirs", Ui.kv("platform", platformKey, "dir_id", curId), new Cb() {
                    @Override public void done(boolean ok, Object data, String err) {
                        if (!dlg.isShowing()) return;
                        if (!curId.equals(trail.get(trail.size() - 1)[0])) return; // 已切到其他目录，丢弃过期回调
                        listBox.removeAllViews();
                        if (!ok) {
                            listBox.addView(Ui.tv(MainActivity.this, "目录加载失败：" + err, 12.5f, Ui.text2, false));
                            return;
                        }
                        JSONObject d = Ui.jo(data);
                        org.json.JSONArray dirs = d != null ? d.optJSONArray("dirs") : null;
                        if (dirs == null || dirs.length() == 0) {
                            listBox.addView(Ui.tv(MainActivity.this, "当前目录暂无子文件夹", 12.5f, Ui.muted, false));
                        }
                        if (dirs != null) {
                            for (int i = 0; i < dirs.length(); i++) {
                                final JSONObject e = dirs.optJSONObject(i);
                                if (e == null) continue;
                                View row = shareListRow(Ui.s(e, "name", "未命名"), "点击进入子文件夹");
                                row.setOnClickListener(new View.OnClickListener() {
                                    @Override public void onClick(View v) {
                                        trail.add(new String[]{Ui.s(e, "id"), Ui.s(e, "name", "未命名")});
                                        reload[0].run();
                                    }
                                });
                                listBox.addView(row);
                            }
                        }
                    }
                });
            }
        };

        body.addView(Ui.btnRow(this, Ui.BTN_NORMAL, new String[]{"上一级", "上传到当前目录", "取消"}, new View.OnClickListener[]{
                new View.OnClickListener() { @Override public void onClick(View v) {
                    if (trail.size() > 1) { trail.remove(trail.size() - 1); reload[0].run(); }
                    else toast("已经是根目录");
                } },
                new View.OnClickListener() { @Override public void onClick(View v) {
                    started[0] = true;
                    dlg.dismiss();
                    startSharedFilesUpload(platformKey, targetLabel, trail.get(trail.size() - 1)[0], files);
                } },
                new View.OnClickListener() { @Override public void onClick(View v) { dlg.dismiss(); } },
        }));
        dlg.setView(body);
        dlg.setOnDismissListener(new android.content.DialogInterface.OnDismissListener() {
            @Override public void onDismiss(android.content.DialogInterface di) {
                if (!started[0]) cleanupShareFiles(files);
            }
        });

        // 先切到选中的网盘账号（多账号场景）再加载目录
        if (accountId != null && !accountId.isEmpty()) {
            runSyncInBg("accounts.manage", Ui.kv("key", platformKey, "id", accountId, "op", "set_primary"), new Cb() {
                @Override public void done(boolean ok, Object data, String err) { if (dlg.isShowing()) reload[0].run(); }
            });
        } else {
            reload[0].run();
        }
        dlg.show();
    }

    private void startSharedFilesUpload(final String platformKey, final String targetLabel, final String dirId, final java.util.List<File> files) {
        org.json.JSONArray arr = new org.json.JSONArray();
        for (File f : files) arr.put(f.getAbsolutePath());
        toast("正在加入上传任务…");
        async("drive.upload_paths", Ui.kv("platform", platformKey, "dir_id", dirId, "paths", arr), new Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    // 上传进度与结果统一在任务队列展示；临时缓存文件由上传线程完成后清理
                    toast("已开始上传到 " + targetLabel + "，可在任务队列查看");
                    showJobs();
                } else {
                    cleanupShareFiles(files);
                    toast("加入上传任务失败：" + err);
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
    // Android 9（API 28）：保存到公共「下载」目录（MediaStore.Downloads 不存在）
    // ------------------------------------------------------------------

    /** 供 Rust 侧调用：返回 "位置标签\ncontent://URI"（失败的异常由 JNI 侧捕获并提示） */
    public String legacyPublishFile(String srcPath, String displayName, String relPath) throws Exception {
        return LegacyDownloads.publish(this, srcPath, displayName, relPath);
    }

    private void requestLegacyStoragePermission() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    requestPermissions(new String[]{android.Manifest.permission.WRITE_EXTERNAL_STORAGE}, 1002);
                } catch (Throwable ignored) {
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
