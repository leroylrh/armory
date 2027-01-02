package com.luoronghui.armory;

import android.app.AlertDialog;
import android.content.DialogInterface;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.RectF;
import android.graphics.drawable.GradientDrawable;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.Switch;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

/** 设置原生页面：外观（主题示意图）/ 下载 / Komi / 更新 / 扫描 / 同步 / 权限；所有修改自动保存、即改即生效。 */
public class SettingsScreen extends Page {
    private FrameLayout container;
    private LinearLayout overviewView, detailView, overviewBox, detailBox, currentCard, detailTopBar;
    private ScrollView detailScroll;
    private TextView detailTitle, feedbackTv, autoSaveTv;
    private LinearLayout actionInlineBox;
    private int sectionIdx = -1; // -1 总览

    private JSONObject draft; // 当前草稿，所有变更即时写盘后生效
    private boolean dirty = false;
    private int saveSeq = 0;
    private boolean suppressEvents = false;
    private String foundUpdateVer = "";

    private static final long AUTO_SAVE_DELAY_MS = 600L;

    private static final String[][] PAN_SYNC_PLATFORMS = {
            {"quark", "夸克"}, {"uc", "UC"}, {"baidu", "百度"},
            {"aliyun", "阿里云盘"}, {"123", "123 云盘"}, {"139", "移动云盘"},
            {"xunlei", "迅雷"}, {"chengtong", "城通"}, {"guangya", "光鸭"},
    };

    private static boolean isPanSyncKey(String key) {
        for (String[] p : PAN_SYNC_PLATFORMS) if (p[0].equals(key)) return true;
        return false;
    }

    private boolean panSyncLogged(String key) {
        try {
            JSONObject acc = act.syncData("accounts.list", Ui.kv());
            JSONArray pan = acc.optJSONArray("pan");
            if (pan != null) {
                for (int i = 0; i < pan.length(); i++) {
                    JSONObject c = pan.optJSONObject(i);
                    if (c != null && key.equals(c.optString("key", "")) && c.optBoolean("logged", false)) return true;
                }
            }
        } catch (Exception ignored) { }
        return false;
    }

    /** 平台主账号的显示名（优先昵称，其次脱敏账号名），未登录或无数据时返回空串 */
    private String panPrimaryName(String key) {
        try {
            JSONObject acc = act.syncData("accounts.list", Ui.kv());
            JSONArray pan = acc.optJSONArray("pan");
            if (pan != null) {
                for (int i = 0; i < pan.length(); i++) {
                    JSONObject c = pan.optJSONObject(i);
                    if (c == null || !key.equals(c.optString("key", ""))) continue;
                    JSONObject p = c.optJSONObject("primary");
                    if (p == null) return "";
                    String nick = p.optString("nick_name", "").trim();
                    if (!nick.isEmpty()) return nick;
                    String name = p.optString("name", "").trim();
                    if (!name.isEmpty() && !"已登录账号".equals(name)) return name;
                    return "";
                }
            }
        } catch (Exception ignored) { }
        return "";
    }

    private String firstLoggedPanSyncPlatform() {
        try {
            JSONObject acc = act.syncData("accounts.list", Ui.kv());
            JSONArray pan = acc.optJSONArray("pan");
            if (pan != null) {
                for (int i = 0; i < pan.length(); i++) {
                    JSONObject c = pan.optJSONObject(i);
                    if (c != null && c.optBoolean("logged", false) && isPanSyncKey(c.optString("key", ""))) {
                        return c.optString("key");
                    }
                }
            }
        } catch (Exception ignored) { }
        return "quark";
    }

    private static final String[][] SECTIONS = {
            {"外观", "主题示意图预览：跟随系统 / 浅色 / 深色，点击即生效"},
            {"下载", "下载目录、并发与线程、重试与限速、镜像加速"},
            {"Komi", "自动翻译简介、Gitee 与 GitHub 令牌"},
            {"更新", "自动检查更新、手动检查与下载新版本"},
            {"扫描", "本机软件主页与 GitHub 链接自动发现"},
            {"同步", "加密同步与备份：本地/同步盘文件夹、WebDAV、云盘"},
            {"权限", "安装应用、通知、文件访问、电池优化白名单"},
    };

    private final Runnable autoSaveRunnable = new Runnable() {
        @Override public void run() { doAutoSaveAsync(); }
    };

    public SettingsScreen(MainActivity act) { super(act); }

    public int getSectionIdx() { return sectionIdx; }

    @Override
    public View build() {
        container = new FrameLayout(act);

        overviewView = Ui.vBox(act);
        overviewView.setBackgroundColor(Ui.bg);
        overviewView.addView(act.pageHeader("设置"));
        ScrollView ovScroll = new ScrollView(act);
        ovScroll.setBackgroundColor(Ui.bg);
        overviewBox = Ui.vBox(act);
        overviewBox.setPadding(0, Ui.dp(4), 0, Ui.dp(20));
        ovScroll.addView(overviewBox);
        overviewView.addView(ovScroll, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        container.addView(overviewView, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        detailView = Ui.vBox(act);
        detailView.setBackgroundColor(Ui.bg);
        LinearLayout topBar = Ui.hBox(act);
        detailTopBar = topBar;
        topBar.setPadding(Ui.dp(12), Ui.dp(8), Ui.dp(14), Ui.dp(4));
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        Button back = Ui.btn(act, "←", Ui.BTN_NORMAL);
        back.setSingleLine(true);
        back.setOnClickListener(new View.OnClickListener() { @Override public void onClick(View v) { closeDetail(); } });
        topBar.addView(back, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        detailTitle = Ui.tv(act, "设置", 18, Ui.text, true);
        LinearLayout.LayoutParams dtp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        dtp.leftMargin = Ui.dp(10);
        topBar.addView(detailTitle, dtp);

        autoSaveTv = Ui.tv(act, "自动保存", 11.5f, Ui.muted, false);
        autoSaveTv.setSingleLine(true);
        topBar.addView(autoSaveTv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        LinearLayout.LayoutParams jblp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        jblp.leftMargin = Ui.dp(6);
        topBar.addView(act.taskButton(), jblp);
        detailView.addView(topBar);

        detailScroll = new ScrollView(act);
        detailScroll.setBackgroundColor(Ui.bg);
        detailBox = Ui.vBox(act);
        detailBox.setPadding(0, Ui.dp(2), 0, Ui.dp(12));
        detailScroll.addView(detailBox);
        detailView.addView(detailScroll, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        feedbackTv = Ui.tv(act, "", 12.5f, Ui.text, false);
        feedbackTv.setPadding(Ui.dp(16), Ui.dp(4), Ui.dp(16), Ui.dp(10));
        feedbackTv.setVisibility(View.GONE);
        detailView.addView(feedbackTv);

        container.addView(detailView, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        detailView.setVisibility(View.GONE);

        reloadDraft();
        buildOverview();
        this.view = container;
        return container;
    }

    private void reloadDraft() {
        JSONObject env = act.syncData("settings.get", Ui.kv());
        if (env != null) {
            act.settingsCache = env;
            JSONObject s = env.optJSONObject("settings");
            if (s != null) draft = deepCopy(s);
        }
    }

    private static JSONObject deepCopy(JSONObject o) {
        try { return new JSONObject(o.toString()); } catch (Throwable t) { return new JSONObject(); }
    }

    private void buildOverview() {
        overviewBox.removeAllViews();
        int cols = Ui.listColumns(act);
        boolean land = Ui.isLandscape(act);
        for (int start = 0; start < SECTIONS.length; start += cols) {
            if (cols == 1) {
                overviewBox.addView(buildOverviewCard(start));
            } else {
                LinearLayout row = Ui.hBox(act);
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setPadding(Ui.dp(6), 0, Ui.dp(6), 0);
                for (int col = 0; col < cols; col++) {
                    int idx = start + col;
                    LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, Ui.dp(88), 1f);
                    if (col > 0) lp.leftMargin = Ui.dp(4);
                    lp.topMargin = Ui.dp(3); lp.bottomMargin = Ui.dp(3);
                    if (idx < SECTIONS.length) row.addView(buildOverviewCard(idx), lp);
                    else row.addView(new View(act), lp);
                }
                overviewBox.addView(row);
            }
        }
    }

    private View buildOverviewCard(final int idx) {
        LinearLayout card = Ui.card(act);
        card.setBackground(Ui.pressableBg(Ui.card, Ui.border, 10));
        if (idx == 3 && foundUpdateVer.length() > 0) {
            String tLabel = "●  " + SECTIONS[idx][0];
            TextView titleTv = Ui.tv(act, tLabel, 15, Ui.text, true);
            android.text.SpannableStringBuilder ssb = new android.text.SpannableStringBuilder(tLabel);
            ssb.setSpan(new android.text.style.ForegroundColorSpan(Ui.warnFg), 0, 2, android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            titleTv.setText(ssb);
            card.addView(titleTv);
        } else {
            card.addView(Ui.tv(act, SECTIONS[idx][0], 15, Ui.text, true));
        }
        TextView sub = Ui.sub(act, SECTIONS[idx][1]);
        sub.setPadding(0, Ui.dp(3), 0, Ui.dp(2));
        card.addView(sub);
        card.setOnClickListener(new View.OnClickListener() { @Override public void onClick(View v) { openSection(idx); } });
        return card;
    }

    private void applyDetailTopBarMetrics() {
        if (detailTopBar == null) return;
        boolean land = Ui.isLandscape(act);
        detailTopBar.setPadding(Ui.dp(10), Ui.dp(land ? 3 : 8), Ui.dp(12), Ui.dp(land ? 2 : 4));
        detailTitle.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, land ? 16 : 18);
        for (int i = 0; i < detailTopBar.getChildCount(); i++) {
            View ch = detailTopBar.getChildAt(i);
            if (ch instanceof Button) {
                Button b = (Button) ch;
                Ui.oneLine(b);
                b.setMinHeight(Ui.dp(land ? 30 : 38)); b.setMinimumHeight(Ui.dp(land ? 30 : 38));
                LinearLayout.LayoutParams lp = (LinearLayout.LayoutParams) ch.getLayoutParams();
                lp.height = Ui.dp(land ? 32 : 38);
                if (i == 0) {
                    b.setMinWidth(0); b.setMinimumWidth(0);
                    lp.width = Ui.dp(land ? 54 : 64);
                    lp.rightMargin = Ui.dp(8);
                    lp.weight = 0f;
                }
                ch.setLayoutParams(lp);
            }
        }
    }

    @Override
    public void onOrientationChanged() {
        collectInputs(); // 把尚未到 600ms 自动保存延迟的输入先收集进草稿，重排后不丢字
        buildOverview();
        applyDetailTopBarMetrics();
        if (sectionIdx >= 0 && detailView != null && detailView.getVisibility() == View.VISIBLE) {
            final int y = detailScroll.getScrollY();
            buildDetail();
            detailScroll.post(new Runnable() { @Override public void run() { detailScroll.scrollTo(0, y); } });
        }
    }

    public void openSectionByIndex(int idx) {
        if (idx < 0 || idx >= SECTIONS.length) return;
        openSection(idx);
    }

    /** 自身更新检查状态变化（启动静默检查或手动检查完成）时同步圆点与页面内容 */
    public void onSelfUpdateStateChanged() {
        foundUpdateVer = act.selfUpdateVer != null ? act.selfUpdateVer : "";
        if (sectionIdx < 0 && overviewBox != null) {
            buildOverview();
        } else if (sectionIdx == 3 && detailView != null && detailView.getVisibility() == View.VISIBLE) {
            buildDetail();
        }
    }

    private void openSection(int idx) {
        if (draft == null) reloadDraft();
        if (draft == null) return;
        act.ui.removeCallbacks(autoSaveRunnable);
        dirty = false;
        sectionIdx = idx;
        overviewView.setVisibility(View.GONE);
        detailView.setVisibility(View.VISIBLE);
        detailTitle.setText("设置 / " + SECTIONS[idx][0]);
        applyDetailTopBarMetrics();
        setAutoSaveStatus("自动保存", false);
        feedbackTv.setVisibility(View.GONE);
        buildDetail();
    }

    private void closeDetail() {
        flushAutoSaveSync();
        sectionIdx = -1;
        detailView.setVisibility(View.GONE);
        overviewView.setVisibility(View.VISIBLE);
        buildOverview();
        Ui.hideKeyboard(act, detailBox);
    }

    @Override
    public boolean onBack() {
        if (sectionIdx >= 0) {
            closeDetail();
            return true;
        }
        return false;
    }

    @Override
    public void onShow() {
        if (sectionIdx == 6) buildDetail();
        else if (sectionIdx == 5) {
            // 回到同步页时拉取最新启动自动同步状态与上次同步结果
            act.settingsCache = act.syncData("settings.get", Ui.kv());
            JSONObject meta = act.settingsCache != null ? act.settingsCache.optJSONObject("meta") : null;
            if (lastSyncTv != null) lastSyncTv.setText(fmtLastSyncText(meta));
            refreshStartupSyncStatus();
        } else if (sectionIdx < 0) buildOverview();
    }

    private void setFeedback(String msg, boolean okStyle) {
        if (feedbackTv == null) return;
        feedbackTv.setText(msg);
        feedbackTv.setVisibility(View.VISIBLE);
    }

    private static String fmtLastSyncText(JSONObject meta) {
        String raw = (meta != null && meta.opt("last_sync") != null && !meta.isNull("last_sync")) ? meta.optString("last_sync", "") : "";
        raw = raw.trim();
        if (raw.length() == 0) return "上次同步：从未同步";
        // last_summary 本身已带「上次同步：」前缀，先剥掉避免叠出「上次同步：上次同步：」
        while (raw.startsWith("上次同步：")) raw = raw.substring(5).trim();
        return "上次同步：" + raw;
    }

    /** 同步界面明确显示「启动时自动同步」的开关状态与本次启动执行结果 */
    private String fmtStartupSyncStatusText(JSONObject meta) {
        boolean on = draft == null || draft.optBoolean("sync_auto", true);
        JSONObject st = meta != null ? meta.optJSONObject("startup_auto_sync") : null;
        String status = st != null ? st.optString("status", "idle") : "idle";
        String detail = st != null ? st.optString("text", "") : "";
        if (!on || "disabled".equals(status)) return "启动时自动同步：已关闭";
        String head = "启动时自动同步：已开启";
        if ("pending".equals(status)) return head + " · " + (detail.isEmpty() ? "启动后约 5 秒执行" : detail);
        if ("done".equals(status)) return head + " · 本次启动已完成" + (detail.isEmpty() ? "" : "（" + detail + "）");
        if ("failed".equals(status)) return head + " · 本次启动失败" + (detail.isEmpty() ? "" : "（" + detail + "）");
        if ("rescheduled".equals(status)) return head + " · " + detail;
        if ("skipped".equals(status)) return head + " · " + (detail.isEmpty() ? "暂未执行" : detail);
        return head + " · 启动后自动同步一次，配置变更后自动同步";
    }

    private void refreshStartupSyncStatus() {
        if (startupSyncTv == null) return;
        JSONObject meta = act.settingsCache != null ? act.settingsCache.optJSONObject("meta") : null;
        startupSyncTv.setText(fmtStartupSyncStatusText(meta));
        boolean on = draft == null || draft.optBoolean("sync_auto", true);
        startupSyncTv.setTextColor(on ? Ui.text2 : Ui.warnFg);
    }

    private void setInlineActionFeedback(String msg) {
        // 只更新卡片内的结果提示；外置的 feedbackTv 保持隐藏，避免同一条结果在卡片内外重复显示
        if (feedbackTv != null) feedbackTv.setVisibility(View.GONE);
        if (actionInlineBox != null) {
            actionInlineBox.removeAllViews();
            if (msg != null && msg.length() > 0) {
                TextView t = Ui.selectable(Ui.tv(act, msg, 12.5f, Ui.text2, false));
                t.setPadding(0, Ui.dp(8), 0, 0);
                actionInlineBox.addView(t);
            }
        }
    }

    // ---------------- 自动保存 ----------------
    private void setAutoSaveStatus(String text, boolean warnStyle) {
        if (autoSaveTv == null) return;
        autoSaveTv.setText(text);
        if (warnStyle) {
            Ui.applyWarnPill(autoSaveTv);
            autoSaveTv.setSingleLine(true);
        } else {
            autoSaveTv.setTextColor(Ui.muted);
            autoSaveTv.setBackground(null);
            autoSaveTv.setPadding(0, 0, 0, 0);
            autoSaveTv.setOnClickListener(null);
        }
    }

    private void scheduleAutoSave() {
        if (suppressEvents || draft == null) return;
        dirty = true;
        setAutoSaveStatus("有未保存的更改", true);
        act.ui.removeCallbacks(autoSaveRunnable);
        act.ui.postDelayed(autoSaveRunnable, AUTO_SAVE_DELAY_MS);
    }

    private void doAutoSaveAsync() {
        if (!dirty || draft == null) return;
        collectInputs();
        dirty = false;
        final int token = ++saveSeq;
        setAutoSaveStatus("保存中…", true);
        act.async("settings.save", Ui.kv("settings", draft), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (token != saveSeq) return;
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    if (d != null) act.settingsCache = d;
                    setAutoSaveStatus("已自动保存", false);
                } else {
                    dirty = true;
                    setAutoSaveStatus("保存失败，点按重试", true);
                    if (autoSaveTv != null) {
                        autoSaveTv.setOnClickListener(new View.OnClickListener() {
                            @Override public void onClick(View v) { doAutoSaveAsync(); }
                        });
                    }
                    setFeedback("自动保存失败：" + err, false);
                }
            }
        });
    }

    private void saveDraftSyncNow() {
        act.ui.removeCallbacks(autoSaveRunnable);
        collectInputs();
        dirty = false;
        saveSeq++;
        JSONObject env = act.sync("settings.save", Ui.kv("settings", draft));
        if (env.optBoolean("ok", false)) {
            JSONObject d = Ui.jo(env.opt("data"));
            if (d != null) act.settingsCache = d;
            setAutoSaveStatus("已自动保存", false);
        } else {
            dirty = true;
            String err = env.optString("error", "保存失败");
            setAutoSaveStatus("保存失败，点按重试", true);
            if (autoSaveTv != null) {
                autoSaveTv.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) { doAutoSaveAsync(); }
                });
            }
            setFeedback("保存失败：" + err, false);
        }
    }

    private void flushAutoSaveSync() {
        if (dirty) saveDraftSyncNow();
        else act.ui.removeCallbacks(autoSaveRunnable);
    }

    // ---------------- 表单构建辅助 ----------------
    private void addSwitch(LinearLayout parent, final String key, String title, String desc, boolean current) {
        LinearLayout row = Ui.hBox(act);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(0, Ui.dp(4), 0, Ui.dp(2));
        LinearLayout col = Ui.vBox(act);
        col.addView(Ui.tv(act, title, 14, Ui.text, false));
        if (desc != null && desc.length() > 0) col.addView(Ui.tv(act, desc, 11.5f, Ui.muted, false));
        row.addView(col, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        final Switch sw = new Switch(act);
        Ui.styleSwitch(sw);
        sw.setChecked(current);
        sw.setMinimumWidth(Ui.dp(52));
        sw.setPadding(Ui.dp(8), 0, 0, 0);
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        slp.leftMargin = Ui.dp(8);
        row.addView(sw, slp);
        parent.addView(row);
        parent.addView(Ui.dividerView(act));

        // setChecked 完成后再挂监听，初始填充不触发保存
        sw.setOnCheckedChangeListener(new android.widget.CompoundButton.OnCheckedChangeListener() {
            @Override public void onCheckedChanged(android.widget.CompoundButton buttonView, boolean isChecked) {
                if (suppressEvents || draft == null) return;
                Ui.put(draft, key, isChecked);
                scheduleAutoSave();
                if ("auto_check_update".equals(key) && isChecked) {
                    act.startSelfUpdateCheck(false);
                }
                if ("auto_start".equals(key)) {
                    BootReceiver.saveEnabled(act, isChecked);
                }
                if ("notify_download_progress".equals(key) && isChecked && !act.hasNotificationPermission()) {
                    act.requestNotificationPermission();
                }
                if ("sync_auto".equals(key)) {
                    refreshStartupSyncStatus();
                }
            }
        });
        row.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { sw.toggle(); }
        });
    }

    private static final class EditBinding {
        final String key; final EditText edit; final boolean isInt, isFloat, isMirrors;
        EditBinding(String key, EditText edit, boolean isInt, boolean isFloat, boolean isMirrors) {
            this.key = key; this.edit = edit; this.isInt = isInt; this.isFloat = isFloat; this.isMirrors = isMirrors;
        }
    }

    private static final class PassBinding {
        final String key; final Ui.PassField pf;
        PassBinding(String key, Ui.PassField pf) { this.key = key; this.pf = pf; }
    }

    private final List<EditBinding> edits = new ArrayList<>();
    private final List<PassBinding> passes = new ArrayList<>();

    private void attachAutoSaveToEdit(EditText e) {
        e.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) { scheduleAutoSave(); }
            @Override public void afterTextChanged(Editable s) {}
        });
        e.setOnFocusChangeListener(new View.OnFocusChangeListener() {
            @Override public void onFocusChange(View v, boolean hasFocus) {
                if (!hasFocus && dirty) flushAutoSaveSync();
            }
        });
    }

    private void addText(LinearLayout parent, String key, String label, String hint, boolean numeric, boolean multiline) {
        LinearLayout box = Ui.vBox(act);
        box.addView(Ui.tv(act, label, 12.5f, Ui.text2, true));
        EditText e = Ui.input(act, hint, multiline);
        if (numeric) e.setInputType(InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_DECIMAL);
        String val = draft.optString(key, "");
        if (multiline && key.equals("mirrors")) {
            JSONArray arr = draft.optJSONArray("mirrors");
            StringBuilder sb = new StringBuilder();
            if (arr != null) for (int i = 0; i < arr.length(); i++) { if (i > 0) sb.append('\n'); sb.append(arr.optString(i)); }
            val = sb.toString();
        }
        suppressEvents = true;
        e.setText(val);
        suppressEvents = false;
        box.addView(e);
        parent.addView(box);
        boolean isInt = key.equals("concurrency") || key.equals("threads") || key.equals("retry_count");
        boolean isFloat = key.equals("speed_limit_mbps");
        edits.add(new EditBinding(key, e, isInt, isFloat, key.equals("mirrors")));
        attachAutoSaveToEdit(e);
    }

    private void addPassword(LinearLayout parent, String key, String label, String hint) {
        LinearLayout box = Ui.vBox(act);
        box.addView(Ui.tv(act, label, 12.5f, Ui.text2, true));
        final Ui.PassField pf = new Ui.PassField(act, hint);
        suppressEvents = true;
        Ui.setEdit(pf.edit, draft.optString(key, ""));
        suppressEvents = false;
        box.addView(pf.row);
        parent.addView(box);
        passes.add(new PassBinding(key, pf));
        attachAutoSaveToEdit(pf.edit);
    }

    private void addCardSection(String title) {
        LinearLayout card = Ui.card(act);
        card.addView(Ui.tv(act, title, 14, Ui.text, true));
        detailBox.addView(card);
        currentCard = card;
    }

    private void cardSpace() {
        if (currentCard != null) currentCard.addView(Ui.dividerView(act));
    }

    // ---------------- GitHub 镜像列表（对齐桌面：计数徽标 / 逐项删除 / ＋添加 / 恢复默认 / 测速） ----------------
    private LinearLayout mirrorRowsBox, mirrorResultBox;
    private TextView mirrorCountTv;
    private Button mirrorProbeBtn;
    private JSONArray lastProbeItems = null;
    private String lastProbeMsg = "";
    private boolean probingMirrors = false;

    private static final String[] FALLBACK_DEFAULT_MIRRORS = {
            "https://gh-proxy.org/",
            "https://v4.gh-proxy.org/",
            "https://v6.gh-proxy.org/",
            "https://cdn.gh-proxy.org/",
            "https://axisnow.gh-proxy.org/",
            "https://ghproxy.net/",
            "https://gh-proxy.com/",
            "https://mirror.ghproxy.com/",
            "https://ghfast.top/",
    };

    private static Button compactSmallBtn(android.content.Context ctx, String label, int kind) {
        Button b = Ui.btn(ctx, label, kind);
        Ui.oneLine(b);
        b.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12f);
        b.setMinHeight(0); b.setMinimumHeight(0);
        b.setPadding(Ui.dp(7), 0, Ui.dp(7), 0);
        return b;
    }

    private void addMirrorSection(LinearLayout parent) {
        addSwitch(parent, "mirror_enabled", "启用镜像加速", "仅 github.com，其他域名直连", draft.optBoolean("mirror_enabled", true));
        addSwitch(parent, "auto_mirror", "自动测速选最快通道", "下载前探测最快通道（≤4.5 秒）", draft.optBoolean("auto_mirror", true));

        LinearLayout titleRow = Ui.hBox(act);
        titleRow.setGravity(Gravity.CENTER_VERTICAL);
        TextView mTitle = Ui.tv(act, "镜像列表", 14f, Ui.text, true);
        Ui.oneLine(mTitle);
        titleRow.addView(mTitle, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        mirrorCountTv = Ui.tv(act, "0 个", 11f, Ui.accent, false);
        Ui.oneLine(mirrorCountTv);
        mirrorCountTv.setGravity(Gravity.CENTER);
        mirrorCountTv.setMinWidth(Ui.dp(42));
        mirrorCountTv.setBackground(Ui.shape(Ui.accentBg, 5));
        mirrorCountTv.setPadding(Ui.dp(7), Ui.dp(2), Ui.dp(7), Ui.dp(2));
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        clp.leftMargin = Ui.dp(8);
        titleRow.addView(mirrorCountTv, clp);
        LinearLayout.LayoutParams trlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        trlp.topMargin = Ui.dp(10);
        parent.addView(titleRow, trlp);

        Button addBtn = compactSmallBtn(act, "＋ 添加", Ui.BTN_NORMAL);
        Button resetBtn = compactSmallBtn(act, "恢复默认", Ui.BTN_NORMAL);
        mirrorProbeBtn = compactSmallBtn(act, "测速", Ui.BTN_PRIMARY);
        Button[] btns = { addBtn, resetBtn, mirrorProbeBtn };
        LinearLayout btnRow = Ui.hBox(act);
        for (int i = 0; i < btns.length; i++) {
            LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(0, Ui.dp(32), 1f);
            if (i > 0) blp.leftMargin = Ui.dp(6);
            btnRow.addView(btns[i], blp);
        }
        LinearLayout.LayoutParams brlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(32));
        brlp.topMargin = Ui.dp(8);
        parent.addView(btnRow, brlp);

        LinearLayout frame = Ui.vBox(act);
        frame.setBackground(Ui.bgDrawable(Ui.inputBg, Ui.border, 6));
        frame.setPadding(Ui.dp(6), Ui.dp(4), Ui.dp(4), Ui.dp(4));
        LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        flp.topMargin = Ui.dp(8);
        parent.addView(frame, flp);
        mirrorRowsBox = Ui.vBox(act);
        frame.addView(mirrorRowsBox, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        mirrorResultBox = Ui.vBox(act);
        parent.addView(mirrorResultBox, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        renderMirrorRows();
        renderMirrorResults();
        refreshMirrorProbeBtn();

        addBtn.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                List<String> list = mirrorListCopy();
                list.add("https://");
                setMirrorList(list, true);
                final int target = list.size() - 1;
                mirrorRowsBox.post(new Runnable() {
                    @Override public void run() {
                        View rowV = mirrorRowsBox.getChildAt(target);
                        if (rowV instanceof LinearLayout) {
                            LinearLayout r = (LinearLayout) rowV;
                            for (int i = 0; i < r.getChildCount(); i++) {
                                View ch = r.getChildAt(i);
                                if (ch instanceof EditText) { ch.requestFocus(); break; }
                            }
                        }
                    }
                });
            }
        });
        resetBtn.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                Ui.hideKeyboard(act, mirrorRowsBox);
                List<String> defs = defaultMirrors();
                setMirrorList(defs, false);
                lastProbeItems = null;
                lastProbeMsg = "";
                renderMirrorResults();
                scheduleAutoSave();
                act.toast("已恢复默认 " + defs.size() + " 个镜像");
            }
        });
        mirrorProbeBtn.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { startProbeMirrors(); }
        });
    }

    private List<String> defaultMirrors() {
        List<String> out = new ArrayList<>();
        JSONObject meta = act.settingsCache != null ? act.settingsCache.optJSONObject("meta") : null;
        JSONArray arr = meta != null ? meta.optJSONArray("default_mirrors") : null;
        if (arr != null && arr.length() > 0) {
            for (int i = 0; i < arr.length(); i++) {
                String s = arr.optString(i, "").trim();
                if (!s.isEmpty()) out.add(s);
            }
        }
        if (out.isEmpty()) {
            for (String s : FALLBACK_DEFAULT_MIRRORS) out.add(s);
        }
        return out;
    }

    private List<String> mirrorListCopy() {
        List<String> list = new ArrayList<>();
        JSONArray arr = draft != null ? draft.optJSONArray("mirrors") : null;
        if (arr != null) for (int i = 0; i < arr.length(); i++) {
            String s = arr.optString(i, "");
            if (s != null) list.add(s);
        }
        return list;
    }

    private void setMirrorList(List<String> list, boolean save) {
        if (draft == null) return;
        JSONArray arr = new JSONArray();
        for (String s : list) arr.put(s);
        Ui.put(draft, "mirrors", arr);
        renderMirrorRows();
        if (save) scheduleAutoSave();
    }

    private void renderMirrorRows() {
        if (mirrorRowsBox == null) return;
        mirrorRowsBox.removeAllViews();
        final List<String> list = mirrorListCopy();
        if (mirrorCountTv != null) mirrorCountTv.setText(list.size() + " 个");
        if (list.isEmpty()) {
            TextView empty = Ui.sub(act, "暂无镜像，点上方「＋ 添加」或「恢复默认」");
            empty.setPadding(Ui.dp(4), Ui.dp(8), Ui.dp(4), Ui.dp(8));
            mirrorRowsBox.addView(empty);
            return;
        }
        for (int i = 0; i < list.size(); i++) {
            final int idx = i;
            LinearLayout row = Ui.hBox(act);
            row.setGravity(Gravity.CENTER_VERTICAL);
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(34));

            TextView idxTv = Ui.tv(act, String.format(java.util.Locale.US, "%02d", i + 1), 11f, Ui.muted, false);
            idxTv.setGravity(Gravity.CENTER);
            row.addView(idxTv, new LinearLayout.LayoutParams(Ui.dp(24), ViewGroup.LayoutParams.MATCH_PARENT));

            final EditText e = new EditText(act);
            e.setSingleLine(true);
            e.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
            e.setTextColor(Ui.text);
            e.setHintTextColor(Ui.muted);
            e.setHint("https://");
            e.setTypeface(android.graphics.Typeface.MONOSPACE);
            e.setBackgroundColor(android.graphics.Color.TRANSPARENT);
            e.setPadding(Ui.dp(4), 0, Ui.dp(4), 0);
            e.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_NEXT);
            suppressEvents = true;
            e.setText(list.get(i));
            suppressEvents = false;
            e.addTextChangedListener(new TextWatcher() {
                @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
                @Override public void onTextChanged(CharSequence s, int start, int before, int count) {
                    if (suppressEvents || draft == null) return;
                    JSONArray arr = draft.optJSONArray("mirrors");
                    if (arr != null && idx < arr.length()) {
                        try { arr.put(idx, s.toString()); } catch (Throwable ignored) {}
                        scheduleAutoSave();
                    }
                }
                @Override public void afterTextChanged(Editable s) {}
            });
            LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1f);
            elp.leftMargin = Ui.dp(4);
            row.addView(e, elp);

            TextView del = new TextView(act);
            del.setText("×");
            del.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 17);
            del.setTextColor(Ui.muted);
            del.setGravity(Gravity.CENTER);
            del.setBackground(Ui.pressableBg(Ui.inputBg, Ui.inputBg, 6));
            del.setClickable(true);
            del.setContentDescription("删除第" + (i + 1) + "个镜像");
            del.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    List<String> cur = mirrorListCopy();
                    if (idx < cur.size()) {
                        Ui.hideKeyboard(act, mirrorRowsBox);
                        cur.remove(idx);
                        setMirrorList(cur, true);
                    }
                }
            });
            LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(Ui.dp(30), Ui.dp(28));
            dlp.leftMargin = Ui.dp(4);
            row.addView(del, dlp);

            mirrorRowsBox.addView(row, rlp);
        }
    }

    private void refreshMirrorProbeBtn() {
        if (mirrorProbeBtn == null) return;
        mirrorProbeBtn.setEnabled(!probingMirrors);
        mirrorProbeBtn.setAlpha(1f);
        mirrorProbeBtn.setText(probingMirrors ? "测速中…" : "测速");
    }

    private void scrollToMirrorResults() {
        final View target = mirrorResultBox;
        if (target == null || detailScroll == null) return;
        detailScroll.postDelayed(new Runnable() {
            @Override public void run() {
                if (target != mirrorResultBox || target.getParent() == null || detailScroll == null) return;
                int[] locA = new int[2], locB = new int[2];
                detailScroll.getLocationInWindow(locA);
                target.getLocationInWindow(locB);
                int dy = locB[1] - locA[1] - Ui.dp(80);
                if (Math.abs(dy) > Ui.dp(24)) detailScroll.smoothScrollTo(0, Math.max(0, detailScroll.getScrollY() + dy));
            }
        }, 120);
    }

    private void startProbeMirrors() {
        if (probingMirrors || draft == null) return;
        List<String> clean = new ArrayList<>();
        JSONArray arr = draft.optJSONArray("mirrors");
        if (arr != null) for (int i = 0; i < arr.length(); i++) {
            String s = arr.optString(i, "").trim();
            if (!s.isEmpty() && !clean.contains(s)) clean.add(s);
        }
        if (clean.isEmpty()) {
            act.toast("镜像列表为空，请先添加镜像地址");
            return;
        }
        Ui.hideKeyboard(act, mirrorRowsBox);
        probingMirrors = true;
        lastProbeItems = null;
        lastProbeMsg = "";
        refreshMirrorProbeBtn();
        renderMirrorResults();
        scrollToMirrorResults();
        act.async("settings.probe_mirrors", Ui.kv("mirrors", new JSONArray(clean)), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                probingMirrors = false;
                refreshMirrorProbeBtn();
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    lastProbeItems = d != null ? d.optJSONArray("items") : null;
                    lastProbeMsg = d != null ? Ui.s(d, "msg") : "";
                    if (lastProbeItems == null) lastProbeItems = new JSONArray();
                } else {
                    lastProbeItems = new JSONArray();
                    lastProbeMsg = "测速失败：" + (err == null ? "未知错误" : err);
                    act.toast(lastProbeMsg);
                }
                renderMirrorResults();
                scrollToMirrorResults();
            }
        });
    }

    private void renderMirrorResults() {
        if (mirrorResultBox == null) return;
        mirrorResultBox.removeAllViews();
        if (probingMirrors) {
            mirrorResultBox.setVisibility(View.VISIBLE);
            LinearLayout box = mirrorResultPanel();
            box.addView(Ui.tv(act, "正在并发测速（含直连 github.com）…", 12.5f, Ui.text2, false));
            return;
        }
        if (lastProbeItems == null) {
            mirrorResultBox.setVisibility(View.GONE);
            return;
        }
        mirrorResultBox.setVisibility(View.VISIBLE);
        LinearLayout box = mirrorResultPanel();
        box.addView(Ui.tv(act, "测速结果", 12.5f, Ui.text, true));
        if (lastProbeItems.length() == 0) {
            box.addView(Ui.sub(act, lastProbeMsg.isEmpty() ? "没有可测速的镜像地址" : lastProbeMsg));
            return;
        }
        for (int i = 0; i < lastProbeItems.length(); i++) {
            JSONObject p = lastProbeItems.optJSONObject(i);
            if (p == null) continue;
            boolean ok = p.optBoolean("ok", false);
            LinearLayout row = Ui.hBox(act);
            row.setGravity(Gravity.CENTER_VERTICAL);
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            rlp.topMargin = Ui.dp(6);
            box.addView(row, rlp);

            TextView pill = Ui.tv(act, ok ? "可用" : "失败", 10.5f, ok ? Ui.accent : Ui.muted, true);
            Ui.oneLine(pill);
            pill.setGravity(Gravity.CENTER);
            pill.setBackground(Ui.bgDrawable(ok ? Ui.accentBg : Ui.panelHover, ok ? 0 : Ui.border, 5));
            pill.setPadding(Ui.dp(6), Ui.dp(2), Ui.dp(6), Ui.dp(2));
            row.addView(pill, new LinearLayout.LayoutParams(Ui.dp(40), ViewGroup.LayoutParams.WRAP_CONTENT));

            String label = Ui.s(p, "label");
            TextView name = Ui.tv(act, label, 12f, Ui.text, false);
            Ui.oneLine(name);
            LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            nlp.leftMargin = Ui.dp(6);
            row.addView(name, nlp);

            if (ok) {
                TextView sp = Ui.tv(act, Ui.s(p, "speed_text"), 11.5f, Ui.accent, false);
                Ui.oneLine(sp);
                LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                slp.leftMargin = Ui.dp(6);
                row.addView(sp, slp);
                TextView ms = Ui.tv(act, p.optLong("ms", 0) + " ms", 11.5f, Ui.text, true);
                ms.setGravity(Gravity.RIGHT);
                row.addView(ms, new LinearLayout.LayoutParams(Ui.dp(58), ViewGroup.LayoutParams.WRAP_CONTENT));
            } else {
                String err = Ui.s(p, "err");
                if (err.length() > 22) err = err.substring(0, 22) + "…";
                TextView er = Ui.tv(act, err.isEmpty() ? "连接失败" : err, 11f, Ui.muted, false);
                Ui.oneLine(er);
                LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                elp.leftMargin = Ui.dp(6);
                row.addView(er, elp);
            }
        }
    }

    private LinearLayout mirrorResultPanel() {
        LinearLayout box = Ui.vBox(act);
        box.setBackground(Ui.shape(Ui.panelHover, 6));
        box.setPadding(Ui.dp(10), Ui.dp(8), Ui.dp(10), Ui.dp(8));
        LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        blp.topMargin = Ui.dp(8);
        mirrorResultBox.addView(box, blp);
        return box;
    }

    // ---------------- 主题示意图（原生 Canvas 线框预览，不用图片资源） ----------------
    private static final class ThemePreviewView extends View {
        private final int mode; // 0 跟随系统（左浅右深） 1 浅色 2 深色
        public ThemePreviewView(android.content.Context ctx, int mode) {
            super(ctx);
            this.mode = mode;
        }

        @Override protected void onDraw(Canvas c) {
            super.onDraw(c);
            float w = getWidth(), h = getHeight();
            if (w <= 0 || h <= 0) return;
            if (mode == 0) {
                drawPane(c, 0, 0, w * 0.5f, h, false);
                drawPane(c, w * 0.5f, 0, w, h, true);
                Paint d = new Paint(Paint.ANTI_ALIAS_FLAG);
                d.setColor(0xFFB8B8B2);
                d.setStrokeWidth(Ui.dp(1));
                c.drawLine(w * 0.5f, Ui.dp(2), w * 0.5f, h - Ui.dp(2), d);
            } else {
                drawPane(c, 0, 0, w, h, mode == 2);
            }
        }

        private void drawPane(Canvas c, float l, float t, float r, float b, boolean dark) {
            int bg = dark ? 0xFF0E0E0D : 0xFFF7F7F5;
            int card = dark ? 0xFF171716 : 0xFFFFFFFF;
            int border = dark ? 0xFF2C2C29 : 0xFFE4E4E0;
            int text = dark ? 0xFFF5F5F2 : 0xFF141413;
            int muted = dark ? 0xFF8E8E87 : 0xFF6E6E68;
            int accent = dark ? 0xFFF5F5F2 : 0xFF171717;
            int accentText = dark ? 0xFF141413 : 0xFFFFFFFF;

            float pw = r - l, ph = b - t;
            Paint p = new Paint(Paint.ANTI_ALIAS_FLAG);

            // 外框窗口
            p.setColor(bg);
            p.setStyle(Paint.Style.FILL);
            RectF win = new RectF(l + 1, t + 1, r - 1, b - 1);
            c.drawRoundRect(win, Ui.dp(4), Ui.dp(4), p);
            p.setColor(border);
            p.setStyle(Paint.Style.STROKE);
            p.setStrokeWidth(Ui.dp(1));
            c.drawRoundRect(win, Ui.dp(4), Ui.dp(4), p);
            p.setStyle(Paint.Style.FILL);

            float padX = pw * 0.08f;
            float contentL = l + padX;
            float contentR = r - padX;
            float cw = contentR - contentL;

            // 顶部标题栏（小圆点 + 标题条）
            float hy = t + ph * 0.11f;
            p.setColor(accent);
            c.drawCircle(contentL + pw * 0.035f, hy, Ui.dp(2.2f), p);
            drawBar(c, p, contentL + pw * 0.12f, hy - ph * 0.03f, contentL + cw * 0.52f, hy + ph * 0.03f, text, 0.5f);
            drawBar(c, p, contentR - cw * 0.16f, hy - ph * 0.02f, contentR, hy + ph * 0.02f, muted, 0.5f);

            // 内容卡片 1：两行文本 + 主题色主按钮
            float c1t = t + ph * 0.20f, c1b = t + ph * 0.56f;
            RectF card1 = new RectF(contentL, c1t, contentR, c1b);
            p.setColor(card);
            c.drawRoundRect(card1, Ui.dp(3), Ui.dp(3), p);
            p.setColor(border);
            p.setStyle(Paint.Style.STROKE);
            p.setStrokeWidth(Ui.dp(1));
            c.drawRoundRect(card1, Ui.dp(3), Ui.dp(3), p);
            p.setStyle(Paint.Style.FILL);

            drawBar(c, p, contentL + cw * 0.08f, c1t + ph * 0.08f, contentL + cw * 0.56f, c1t + ph * 0.16f, text, 0.85f);
            drawBar(c, p, contentL + cw * 0.08f, c1t + ph * 0.21f, contentL + cw * 0.46f, c1t + ph * 0.27f, muted, 0.8f);
            // 按钮
            RectF btn = new RectF(contentR - cw * 0.30f, c1t + ph * 0.09f, contentR - cw * 0.08f, c1t + ph * 0.25f);
            p.setColor(accent);
            c.drawRoundRect(btn, Ui.dp(3), Ui.dp(3), p);
            drawBar(c, p, btn.left + btn.width() * 0.22f, btn.centerY() - ph * 0.018f, btn.right - btn.width() * 0.22f, btn.centerY() + ph * 0.018f, accentText, 0.5f);

            // 内容卡片 2：输入框线框 + 短文本
            float c2t = t + ph * 0.61f, c2b = t + ph * 0.80f;
            RectF card2 = new RectF(contentL, c2t, contentR, c2b);
            p.setColor(card);
            c.drawRoundRect(card2, Ui.dp(3), Ui.dp(3), p);
            p.setColor(border);
            p.setStyle(Paint.Style.STROKE);
            c.drawRoundRect(card2, Ui.dp(3), Ui.dp(3), p);
            p.setStyle(Paint.Style.FILL);
            drawBar(c, p, contentL + cw * 0.08f, c2t + (c2b - c2t) * 0.30f, contentR - cw * 0.12f, c2t + (c2b - c2t) * 0.68f, muted, 0.45f);

            // 底部导航条（三个小页签，第一个高亮）
            float ny = t + ph * 0.89f;
            for (int i = 0; i < 3; i++) {
                float segW = cw / 3f;
                float sx = contentL + i * segW + segW * 0.18f;
                RectF tab = new RectF(sx, ny - ph * 0.03f, sx + segW * 0.64f, ny + ph * 0.03f);
                p.setColor(i == 0 ? accent : muted);
                c.drawRoundRect(tab, Ui.dp(2), Ui.dp(2), p);
            }
        }

        private void drawBar(Canvas c, Paint p, float l, float t, float r, float b, int color, float alphaMul) {
            int rr = (color >> 16) & 0xFF, gg = (color >> 8) & 0xFF, bb = color & 0xFF;
            int baseA = (color >>> 24) == 0 ? 255 : (color >>> 24);
            p.setColor(android.graphics.Color.argb(Math.round(baseA * alphaMul), rr, gg, bb));
            c.drawRoundRect(new RectF(l, t, r, b), Ui.dp(2), Ui.dp(2), p);
        }
    }

    private static GradientDrawable themeOptionBg(boolean sel) {
        GradientDrawable g = new GradientDrawable();
        g.setColor(Ui.card);
        g.setCornerRadius(Ui.dp(10));
        g.setStroke(sel ? Ui.dp(2) : Ui.dp(1), sel ? Ui.accent : Ui.border);
        return g;
    }

    private void buildDetail() {
        detailBox.removeAllViews();
        edits.clear();
        passes.clear();
        mirrorRowsBox = null;
        mirrorResultBox = null;
        mirrorCountTv = null;
        mirrorProbeBtn = null;
        currentCard = null;
        actionInlineBox = null;
        if (draft == null) return;

        if (sectionIdx == 0) {
            addCardSection("主题");
            final String[] keys = {"system", "light", "dark"};
            final String[] labels = {"跟随系统", "浅色", "深色"};
            String cur = draft.optString("theme", "system");

            LinearLayout row = Ui.hBox(act);
            row.setPadding(0, Ui.dp(8), 0, Ui.dp(2));
            for (int i = 0; i < 3; i++) {
                final int idx = i;
                final String modeKey = keys[i];
                final boolean sel = cur.equals(modeKey);
                LinearLayout optCard = Ui.vBox(act);
                optCard.setBackground(themeOptionBg(sel));
                optCard.setPadding(Ui.dp(7), Ui.dp(8), Ui.dp(7), Ui.dp(8));
                optCard.setClickable(true);

                ThemePreviewView pv = new ThemePreviewView(act, idx);
                optCard.addView(pv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(Ui.isLandscape(act) ? 96 : 118)));

                LinearLayout labelWrap = Ui.vBox(act);
                labelWrap.setGravity(Gravity.CENTER);
                TextView tv = Ui.tv(act, labels[idx], 13, Ui.text, sel);
                tv.setGravity(Gravity.CENTER);
                tv.setSingleLine(true);
                labelWrap.addView(tv);
                if (sel) {
                    TextView checkTv = Ui.tv(act, "当前使用", 10.5f, Ui.muted, false);
                    checkTv.setGravity(Gravity.CENTER);
                    labelWrap.addView(checkTv);
                }
                LinearLayout.LayoutParams lwp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lwp.topMargin = Ui.dp(6);
                optCard.addView(labelWrap, lwp);

                optCard.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        if (suppressEvents) return;
                        Ui.put(draft, "theme", modeKey);
                        applyThemeImmediately();
                    }
                });

                LinearLayout.LayoutParams olp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
                if (i > 0) olp.leftMargin = Ui.dp(8);
                row.addView(optCard, olp);
            }
            currentCard.addView(row);

            TextView note = Ui.sub(act, "点击主题卡片立即保存并应用；外观无需手动保存，所有修改均自动生效。");
            note.setPadding(0, Ui.dp(8), 0, 0);
            currentCard.addView(note);

            addCardSection("默认主选项");
            TextView defNote = Ui.sub(act, "下次打开应用时默认显示的页面；「YunX 网盘」进入 YunX 网盘平台页（账号子页）。");
            defNote.setPadding(0, Ui.dp(6), 0, Ui.dp(4));
            currentCard.addView(defNote);
            final String[] dtKeys = {"local", "komi", "skills", "yunx_download", "yunx_drive"};
            final String[] dtLabels = {"本机软件", "Komi Store", "SKILLS", "YunX 下载", "YunX 网盘"};
            final String[] dtIcons = {"nav_local", "nav_komi", "nav_skills", "nav_yunx", "nav_yunx"};
            final String curDt = draft.optString("default_main_tab", "local");
            for (int r = 0; r < 2; r++) {
                LinearLayout rowDt = Ui.hBox(act);
                LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                rlp.topMargin = Ui.dp(6);
                currentCard.addView(rowDt, rlp);
                int start = r == 0 ? 0 : 3;
                int end = r == 0 ? 3 : dtKeys.length;
                for (int idx = start; idx < end; idx++) {
                    final String kv = dtKeys[idx];
                    final boolean active = curDt.equals(kv);
                    LinearLayout kb = Ui.hBox(act);
                    kb.setGravity(Gravity.CENTER);
                    kb.setPadding(Ui.dp(6), Ui.dp(9), Ui.dp(6), Ui.dp(9));
                    kb.setBackground(Ui.pressableBg(active ? Ui.accentBg : Ui.card, active ? Ui.accent : Ui.border, 10));
                    android.widget.ImageView ic = new android.widget.ImageView(act);
                    ic.setScaleType(android.widget.ImageView.ScaleType.FIT_CENTER);
                    ic.setImageBitmap(Ui.loadDrawableBitmap(act, dtIcons[idx]));
                    LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(Ui.dp(18), Ui.dp(18));
                    ilp.rightMargin = Ui.dp(6);
                    kb.addView(ic, ilp);
                    TextView kt = Ui.tv(act, dtLabels[idx], 12.5f, active ? Ui.accent : Ui.text, active);
                    kt.setSingleLine(true);
                    kb.addView(kt);
                    kb.setOnClickListener(new View.OnClickListener() {
                        @Override public void onClick(View v) {
                            if (active || suppressEvents) return;
                            Ui.put(draft, "default_main_tab", kv);
                            saveDraftSyncNow();
                            buildDetail();
                        }
                    });
                    LinearLayout.LayoutParams klp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
                    if (idx > start) klp.leftMargin = Ui.dp(8);
                    rowDt.addView(kb, klp);
                }
            }

            addCardSection("启动");
            addSwitch(currentCard, "auto_start", "开机自启", "手机开机后自动打开藏器（部分机型需在系统设置允许自启动与后台弹出界面）", draft.optBoolean("auto_start", false));
        } else if (sectionIdx == 1) {
            addCardSection("下载位置与性能");
            // 固定保存到公共下载目录下的 armory 文件夹（Downloads/armory），车机文件管理器可直接找到
            try { draft.put("download_dir", ""); } catch (Throwable ignored) {}
            LinearLayout dirBox = Ui.vBox(act);
            dirBox.addView(Ui.tv(act, "下载保存目录（固定）", 12.5f, Ui.text2, true));
            dirBox.addView(Ui.tv(act, "系统下载目录 / Download / armory", 14, Ui.text, true));
            dirBox.addView(Ui.tv(act, "所有下载文件统一保存在 Downloads 里的 armory 文件夹，可在文件管理器直接查看", 11.5f, Ui.text2, false));
            currentCard.addView(dirBox);
            addText(currentCard, "concurrency", "同时进行的任务数", "1-8", true, false);
            addText(currentCard, "threads", "单任务下载线程数", "1-16", true, false);
            addText(currentCard, "retry_count", "失败自动重试次数", "0-10", true, false);
            addText(currentCard, "speed_limit_mbps", "下载限速（MB/s，0 为不限速）", "0", true, false);
            addSwitch(currentCard, "keep_awake", "下载时保持唤醒", "下载过程中防止 CPU 休眠", draft.optBoolean("keep_awake", true));
            addSwitch(currentCard, "auto_resume_download", "自动恢复下载", "下次打开应用时，自动恢复意外中断（如退出或进程被杀）的下载；手动暂停或已取消的任务不恢复", draft.optBoolean("auto_resume_download", true));
            addSwitch(currentCard, "notify_download_progress", "通知栏下载进度", "下载时在系统通知栏显示进度与速度（Android 13 及以上需允许通知权限）", draft.optBoolean("notify_download_progress", true));
            addSwitch(currentCard, "clipboard_detect", "识别剪贴板链接", "回到应用内时仅识别 1 分钟内新复制的分享或视频链接并弹窗提示", draft.optBoolean("clipboard_detect", true));

            addCardSection("GitHub 镜像加速");
            addMirrorSection(currentCard);
        } else if (sectionIdx == 2) {
            addCardSection("Komi Store");
            addSwitch(currentCard, "auto_translate_komi", "自动翻译", "仅自动翻译卡片与详情页的简介；Release 与 README 需在详情页手动点翻译", draft.optBoolean("auto_translate_komi", false));
            addPassword(currentCard, "gitee_token", "Gitee 令牌（可选）", "用于提高 Gitee Release 接口限额");
            addPassword(currentCard, "github_token", "GitHub 令牌（可选）", "用于提高 GitHub 限额与读取星标/仓库");
        } else if (sectionIdx == 3) {
            addCardSection("应用更新");
            JSONObject meta = act.settingsCache != null ? act.settingsCache.optJSONObject("meta") : null;
            TextView vTv = Ui.tv(act, "当前版本 v" + (meta != null ? Ui.s(meta, "version") : ""), 15, Ui.text, true);
            vTv.setPadding(0, Ui.dp(6), 0, Ui.dp(2));
            currentCard.addView(vTv);
            addSwitch(currentCard, "auto_check_update", "自动检查更新", "启动时检查 Gitee Release，仅提示不下载", draft.optBoolean("auto_check_update", true));

            LinearLayout btnRow = Ui.hBox(act);
            Button checkBtn = Ui.btn(act, act.selfUpdateChecking ? "检查中…" : "检查更新", Ui.BTN_NORMAL);
            checkBtn.setEnabled(!act.selfUpdateChecking);
            Button repoBtn = Ui.btn(act, "发布页 ↗", Ui.BTN_NORMAL);
            LinearLayout.LayoutParams b1lp = new LinearLayout.LayoutParams(0, Ui.dp(40), 1f);
            LinearLayout.LayoutParams b2lp = new LinearLayout.LayoutParams(0, Ui.dp(40), 1f);
            b2lp.leftMargin = Ui.dp(8);
            btnRow.addView(checkBtn, b1lp);
            btnRow.addView(repoBtn, b2lp);
            LinearLayout.LayoutParams brlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            brlp.topMargin = Ui.dp(6);
            currentCard.addView(btnRow, brlp);

            checkBtn.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    flushAutoSaveSync();
                    act.startSelfUpdateCheck(true);
                }
            });
            repoBtn.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    String html = act.selfUpdateInfo != null ? Ui.s(act.selfUpdateInfo, "html_url") : "";
                    if (html.length() == 0) {
                        JSONObject m = act.settingsCache != null ? act.settingsCache.optJSONObject("meta") : null;
                        html = m != null ? Ui.s(m, "releases_url", "https://gitee.com") : "https://gitee.com";
                    }
                    act.openUrl(html);
                }
            });

            LinearLayout resBox = Ui.vBox(act);
            LinearLayout.LayoutParams resLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            resLp.topMargin = Ui.dp(12);
            currentCard.addView(resBox, resLp);

            if (act.selfUpdateChecking) {
                resBox.addView(Ui.tv(act, "正在检查最新版本…", 12.5f, Ui.muted, false));
            } else if (act.selfUpdateErr != null && act.selfUpdateErr.length() > 0) {
                resBox.addView(Ui.tv(act, "检查失败：" + act.selfUpdateErr, 12.5f, Ui.warnFg, false));
            } else if (act.selfUpdateInfo != null) {
                JSONObject u = act.selfUpdateInfo;
                boolean newer = u.optBoolean("is_newer", false);
                String ver = Ui.s(u, "version");
                if (newer) {
                    resBox.addView(Ui.warnPill(act, "发现新版本 v" + ver));
                    String rawBody = Ui.s(u, "body").trim();
                    String shownBody = rawBody.replace("### ", "").replace("## ", "").replace("\n- ", "\n• ");
                    if (shownBody.startsWith("- ")) shownBody = "• " + shownBody.substring(2);
                    android.widget.ScrollView notesSv = new android.widget.ScrollView(act);
                    TextView bt = Ui.selectable(Ui.tv(act, shownBody.length() > 0 ? shownBody : "暂无更新说明", 12.5f, Ui.text2, false));
                    bt.setLineSpacing(0, 1.15f);
                    notesSv.addView(bt);
                    LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(150));
                    nlp.topMargin = Ui.dp(8);
                    resBox.addView(notesSv, nlp);

                    String asset = Ui.s(u, "asset_name");
                    final String url = Ui.s(u, "asset_url");
                    if (url.length() > 0) {
                        Button dl = Ui.btn(act, "下载并安装", Ui.BTN_PRIMARY);
                        LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(40));
                        dlp.topMargin = Ui.dp(10);
                        resBox.addView(dl, dlp);
                        final TextView dlStatus = Ui.tv(act, "", 11.5f, Ui.muted, false);
                        dlStatus.setPadding(0, Ui.dp(6), 0, 0);
                        dlStatus.setVisibility(View.GONE);
                        resBox.addView(dlStatus);
                        dl.setOnClickListener(new View.OnClickListener() {
                            @Override public void onClick(View v) {
                                flushAutoSaveSync();
                                String fname = asset.endsWith(".apk") ? asset : ("Armory-" + ver + ".apk");
                                dlStatus.setVisibility(View.VISIBLE);
                                dlStatus.setText("正在准备下载安装包…");
                                act.async("task.add_update", Ui.kv("name", fname, "url", url), new MainActivity.Cb() {
                                    @Override public void done(boolean ok, Object data, String err) {
                                        if (ok) {
                                            dlStatus.setText("已开始下载，进度见右上角「任务」，完成后自动安装");
                                        } else {
                                            String msg = err != null && err.length() > 0 ? err : "添加更新任务失败";
                                            if (act.handleDupError(msg)) {
                                                dlStatus.setText("该文件已在下载任务中");
                                            } else {
                                                dlStatus.setText(msg);
                                                act.toast(msg);
                                            }
                                        }
                                    }
                                });
                            }
                        });
                    } else {
                        resBox.addView(Ui.tv(act, "该版本暂无安装包，可点「发布页」查看", 11.5f, Ui.warnFg, false));
                    }
                } else {
                    resBox.addView(Ui.tv(act, "已是最新版本", 13.5f, Ui.text2, true));
                }
            }
        } else if (sectionIdx == 4) {
            addCardSection("本机软件发现");
            addSwitch(currentCard, "auto_discover", "自动发现主页与 GitHub", "扫描本机应用后自动查询官网与 GitHub 仓库链接", draft.optBoolean("auto_discover", true));
            TextView tip = Ui.sub(act, "开关修改自动保存立即生效；本机软件数据与 Windows 端独立保存。");
            tip.setPadding(0, Ui.dp(6), 0, 0);
            currentCard.addView(tip);
        } else if (sectionIdx == 5) {
            addCardSection("同步与备份");
            LinearLayout kindRow = Ui.hBox(act);
            final String[] kindLabels = {"本地/同步盘", "WebDAV", "云盘"};
            final String[] kindKeys = {"folder", "webdav", "pan"};
            final String curKind = draft.optString("sync_kind", "folder").toLowerCase();
            for (int i = 0; i < kindKeys.length; i++) {
                final String kv = kindKeys[i];
                Button kb = Ui.btn(act, kindLabels[i], Ui.BTN_NORMAL);
                kb.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12f);
                final boolean active = curKind.equals(kv);
                kb.setTypeface(active ? android.graphics.Typeface.DEFAULT_BOLD : android.graphics.Typeface.DEFAULT);
                kb.setBackground(Ui.pressableBg(active ? Ui.accentBg : Ui.card, active ? Ui.accent : Ui.border, 10));
                kb.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        if (active || suppressEvents) return;
                        flushAutoSaveSync();
                        Ui.put(draft, "sync_kind", kv);
                        if ("pan".equals(kv) && draft.optString("sync_pan_platform", "").isEmpty()) {
                            Ui.put(draft, "sync_pan_platform", firstLoggedPanSyncPlatform());
                        }
                        saveDraftSyncNow();
                        buildDetail(); // 切换类型表单后已保存内容原样回填
                    }
                });
                LinearLayout.LayoutParams klp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
                if (i > 0) klp.leftMargin = Ui.dp(6);
                kindRow.addView(kb, klp);
            }
            currentCard.addView(kindRow);

            String k = draft.optString("sync_kind", "folder").toLowerCase();
            if ("webdav".equals(k)) {
                addText(currentCard, "sync_webdav_url", "WebDAV 地址", "https://dav.jianguoyun.com/dav/", false, false);
                addText(currentCard, "sync_webdav_user", "WebDAV 用户名", "邮箱或账号", false, false);
                addPassword(currentCard, "sync_webdav_pass", "WebDAV 密码 / 应用密码", "WebDAV 密码");
            } else if ("pan".equals(k)) {
                final String sel = draft.optString("sync_pan_platform", "quark").toLowerCase();
                final boolean logged = panSyncLogged(sel);
                LinearLayout head = Ui.hBox(act);
                head.addView(Ui.tv(act, "同步网盘", 12.5f, Ui.text2, true));
                LinearLayout.LayoutParams stp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                stp.leftMargin = Ui.dp(8);
                head.addView(Ui.tv(act, logged ? "已登录" : "未登录", 11.5f, logged ? Ui.text2 : Ui.warnFg, true), stp);
                currentCard.addView(head);

                // 下拉框：卡片样式的一行，展示当前选中网盘 Logo、名称与主账号；点击弹出网盘选择列表
                String selLabel = sel;
                for (String[] p : PAN_SYNC_PLATFORMS) {
                    if (p[0].equals(sel)) { selLabel = p[1]; break; }
                }
                LinearLayout dd = Ui.hBox(act);
                dd.setBackground(Ui.pressableBg(Ui.inputBg, Ui.border, 10));
                dd.setPadding(Ui.dp(12), Ui.dp(10), Ui.dp(12), Ui.dp(10));
                dd.setGravity(Gravity.CENTER_VERTICAL);
                View ddLogo = Ui.platformLogoView(act, sel, selLabel, 26);
                dd.addView(ddLogo, new LinearLayout.LayoutParams(Ui.dp(26), Ui.dp(26)));
                LinearLayout ddTxt = Ui.vBox(act);
                String selAcct = logged ? panPrimaryName(sel) : "";
                LinearLayout.LayoutParams dtxp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
                dtxp.leftMargin = Ui.dp(10);
                ddTxt.addView(Ui.tv(act, selLabel, 14f, Ui.text, true));
                ddTxt.addView(Ui.tv(act, logged ? (selAcct.isEmpty() ? "已登录" : selAcct) : "未登录", 11.5f, logged ? Ui.text2 : Ui.warnFg, false));
                dd.addView(ddTxt, dtxp);
                dd.addView(Ui.tv(act, "▾", 15f, Ui.muted, false));
                dd.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        if (suppressEvents) return;
                        showPanPickerDialog(draft.optString("sync_pan_platform", "quark").toLowerCase());
                    }
                });
                LinearLayout.LayoutParams ddp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                ddp.topMargin = Ui.dp(6);
                currentCard.addView(dd, ddp);
                addText(currentCard, "sync_pan_dir", "云盘同步文件夹", "默认 ArmorySync", false, false);
            } else {
                addText(currentCard, "sync_folder", "同步文件夹路径", "例如同步盘中的 Armory 文件夹", false, false);
            }
            addPassword(currentCard, "sync_password", "同步加密密码", "同步与备份均用此密码 AES 加密，多端须一致");
            addSwitch(currentCard, "sync_auto", "自动同步", "应用启动或配置修改后自动同步", draft.optBoolean("sync_auto", true));
            JSONObject meta = act.settingsCache != null ? act.settingsCache.optJSONObject("meta") : null;
            startupSyncTv = Ui.tv(act, fmtStartupSyncStatusText(meta), 12, Ui.text2, false);
            LinearLayout.LayoutParams ssp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            ssp.topMargin = Ui.dp(6);
            currentCard.addView(startupSyncTv, ssp);
            refreshStartupSyncStatus();

            lastSyncTv = Ui.tv(act, fmtLastSyncText(meta), 12, Ui.muted, false);
            LinearLayout.LayoutParams lsp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lsp.topMargin = Ui.dp(6);
            currentCard.addView(lastSyncTv, lsp);

            LinearLayout syncBtns = Ui.btnRow(act, Ui.BTN_NORMAL, new String[]{"立即同步", "测试连接"}, new View.OnClickListener[]{
                    new View.OnClickListener() { @Override public void onClick(View v) { runSyncAction("sync.now", "正在同步…"); } },
                    new View.OnClickListener() { @Override public void onClick(View v) { runSyncAction("sync.test", "正在测试连接…"); } },
            });
            LinearLayout.LayoutParams sbp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            sbp.topMargin = Ui.dp(6);
            currentCard.addView(syncBtns, sbp);

            LinearLayout backupBtns = Ui.btnRow(act, Ui.BTN_NORMAL, new String[]{"导出加密备份", "导入备份"}, new View.OnClickListener[]{
                    new View.OnClickListener() { @Override public void onClick(View v) { exportBackup(); } },
                    new View.OnClickListener() { @Override public void onClick(View v) { importBackupFlow(); } },
            });
            LinearLayout.LayoutParams bbp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            bbp.topMargin = Ui.dp(8);
            currentCard.addView(backupBtns, bbp);

            actionInlineBox = Ui.vBox(act);
            currentCard.addView(actionInlineBox);
        } else if (sectionIdx == 6) {
            addCardSection("系统权限");
            addPermRow(currentCard, "安装应用", "下载新版本 APK 后调起系统安装器", act.hasInstallPermission(), new View.OnClickListener() {
                @Override public void onClick(View v) { act.requestInstallPermission(); }
            });
            if (act.notificationPermissionApplicable()) {
                addPermRow(currentCard, "通知权限", "通知栏下载进度与完成提醒", act.hasNotificationPermission(), new View.OnClickListener() {
                    @Override public void onClick(View v) { act.requestNotificationPermission(); }
                });
            }
            addPermRow(currentCard, "所有文件访问", "保存到公共下载目录与读取本地备份", act.hasAllFilesPermission(), new View.OnClickListener() {
                @Override public void onClick(View v) { act.requestAllFilesPermission(); }
            });
            addPermRow(currentCard, "忽略电池优化", "避免后台下载被系统限制", act.isIgnoringBatteryOptimizations(), new View.OnClickListener() {
                @Override public void onClick(View v) { act.requestIgnoreBatteryOptimizations(); }
            });
            TextView hint = Ui.sub(act, "点击按钮跳转系统设置页，开启后返回本页会自动刷新状态。");
            hint.setPadding(0, Ui.dp(8), 0, 0);
            currentCard.addView(hint);
        }
    }

    private TextView lastSyncTv;
    private TextView startupSyncTv;
    private AlertDialog panPickerDialog;

    /** 同步网盘选择弹窗：9 个平台各一张卡片（Logo + 名称 + 主账号/登录状态），点选即保存 */
    private void showPanPickerDialog(final String sel) {
        if (panPickerDialog != null && panPickerDialog.isShowing()) return;
        ScrollView scroll = new ScrollView(act);
        LinearLayout list = Ui.vBox(act);
        int pad = Ui.dp(8);
        list.setPadding(pad, pad, pad, pad);
        for (final String[] p : PAN_SYNC_PLATFORMS) {
            final String pk = p[0];
            final boolean logged = panSyncLogged(pk);
            final String acct = logged ? panPrimaryName(pk) : "";
            final boolean active = pk.equals(sel);
            LinearLayout row = Ui.hBox(act);
            row.setBackground(Ui.pressableBg(active ? Ui.accentBg : Ui.card, active ? Ui.borderStrong : Ui.border, 10));
            row.setPadding(Ui.dp(12), Ui.dp(11), Ui.dp(12), Ui.dp(11));
            row.setGravity(Gravity.CENTER_VERTICAL);
            row.addView(Ui.platformLogoView(act, pk, p[1], 28), new LinearLayout.LayoutParams(Ui.dp(28), Ui.dp(28)));
            LinearLayout txt = Ui.vBox(act);
            txt.addView(Ui.tv(act, p[1], 14f, Ui.text, true));
            txt.addView(Ui.tv(act, logged ? (acct.isEmpty() ? "已登录" : acct) : "未登录", 11.5f, logged ? Ui.text2 : Ui.warnFg, false));
            LinearLayout.LayoutParams txp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            txp.leftMargin = Ui.dp(10);
            row.addView(txt, txp);
            if (active) row.addView(Ui.tv(act, "✓", 15f, Ui.text, true));
            row.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (suppressEvents) return;
                    flushAutoSaveSync();
                    Ui.put(draft, "sync_pan_platform", pk);
                    saveDraftSyncNow();
                    buildDetail();
                    if (panPickerDialog != null) panPickerDialog.dismiss();
                }
            });
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            rlp.bottomMargin = Ui.dp(8);
            list.addView(row, rlp);
        }
        scroll.addView(list);
        panPickerDialog = Ui.alert(act).setTitle("选择同步网盘").setView(scroll)
                .setNegativeButton("取消", new DialogInterface.OnClickListener() {
                    @Override public void onClick(DialogInterface d, int which) { panPickerDialog = null; }
                })
                .create();
        panPickerDialog.setOnDismissListener(new DialogInterface.OnDismissListener() {
            @Override public void onDismiss(DialogInterface d) { panPickerDialog = null; }
        });
        panPickerDialog.show();
        Ui.tintDialogButtons(panPickerDialog);
    }

    private void applyThemeImmediately() {
        // 先同步落盘再应用主题；如果深浅色翻转触发 recreate，MainActivity 会恢复回到当前设置详情页
        flushAutoSaveSync();
        saveDraftSyncNow();
        JSONObject s = act.settingsCache != null ? act.settingsCache.optJSONObject("settings") : draft;
        act.onThemeApplied(s != null ? s : draft);
        if (detailView != null && detailView.getVisibility() == View.VISIBLE && sectionIdx == 0) {
            buildDetail(); // 深浅色未翻转时也立即刷新选中态与示意图配色
        }
    }

    private void addPermRow(LinearLayout parent, String title, String desc, boolean granted, View.OnClickListener listener) {
        cardSpace();
        LinearLayout row = Ui.hBox(act);
        row.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout col = Ui.vBox(act);
        col.addView(Ui.tv(act, title, 14, Ui.text, true));
        col.addView(Ui.tv(act, desc, 11.5f, Ui.muted, false));
        TextView status = Ui.tv(act, granted ? "已开启" : "未开启", 12, granted ? Ui.text : Ui.muted, true);
        col.addView(status);
        row.addView(col, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        Button b = Ui.btn(act, granted ? "系统设置" : "去开启", Ui.BTN_NORMAL);
        b.setOnClickListener(listener);
        row.addView(b, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        parent.addView(row);
    }

    private void collectInputs() {
        if (draft == null) return;
        for (EditBinding b : edits) {
            String raw = b.edit.getText().toString();
            String v = raw.trim();
            try {
                if (b.isMirrors) {
                    JSONArray arr = new JSONArray();
                    String[] lines = raw.split("\\n");
                    for (String line : lines) if (line.trim().length() > 0) arr.put(line.trim());
                    draft.put(b.key, arr);
                } else if (b.isInt) {
                    if (!v.isEmpty()) draft.put(b.key, Long.parseLong(v));
                } else if (b.isFloat) {
                    if (!v.isEmpty()) draft.put(b.key, Double.parseDouble(v));
                } else {
                    draft.put(b.key, raw);
                }
            } catch (Throwable ignored) {}
        }
        for (PassBinding b : passes) Ui.put(draft, b.key, b.pf.text());
    }

    private void runSyncAction(final String action, String loadingMsg) {
        flushAutoSaveSync(); // 确保同步密码/路径/WebDAV 参数已自动保存并立即生效
        final boolean isTest = action.equals("sync.test");
        setFeedback(loadingMsg, true);
        setInlineActionFeedback(loadingMsg);
        act.async(action, Ui.kv(), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                String msg;
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    msg = d != null ? Ui.s(d, "msg", "完成") : "完成";
                } else msg = err;
                setFeedback((ok ? "成功：" : "失败：") + msg, ok);
                setInlineActionFeedback((ok ? "成功：" : "失败：") + msg);
                Ui.showInfo(act, isTest ? (ok ? "连接测试成功" : "连接测试失败") : (ok ? "同步完成" : "同步失败"), msg);
                act.settingsCache = act.syncData("settings.get", Ui.kv());
                JSONObject meta = act.settingsCache != null ? act.settingsCache.optJSONObject("meta") : null;
                if (lastSyncTv != null && meta != null) {
                    lastSyncTv.setText(fmtLastSyncText(meta));
                }
                refreshStartupSyncStatus();
            }
        });
    }

    private void exportBackup() {
        flushAutoSaveSync();
        if (draft.optString("sync_password", "").isEmpty()) {
            act.toast("请先填写「同步加密密码」再导出备份");
            return;
        }
        act.async("sync.export", Ui.kv("folder", ""), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    String msg = d != null ? Ui.s(d, "msg", "导出完成") : "导出完成";
                    setFeedback(msg, true);
                    setInlineActionFeedback(msg);
                    Ui.showInfo(act, "导出加密备份成功", msg, d != null ? Ui.s(d, "folder") : "");
                } else {
                    setFeedback("导出失败：" + err, false);
                    setInlineActionFeedback("导出失败：" + err);
                    Ui.showInfo(act, "导出备份失败", err);
                }
            }
        });
    }

    private void importBackupFlow() {
        flushAutoSaveSync();
        if (draft.optString("sync_password", "").isEmpty()) {
            Ui.showInfo(act, "需要同步加密密码", "请先在上方填写备份时的「同步加密密码」，用于解密导入的数据。");
            return;
        }
        final AlertDialog confirm = Ui.alert(act)
                .setTitle("导入备份？")
                .setMessage("导入会用备份文件中的配置覆盖本机对应设置与同步数据，确定继续？")
                .setNegativeButton("取消", null)
                .setPositiveButton("选择备份文件", new DialogInterface.OnClickListener() {
                    @Override public void onClick(DialogInterface dialog, int which) {
                        act.runSyncInBg("files.pick_open", Ui.kv(), new MainActivity.Cb() {
                            @Override public void done(boolean ok, Object data, String err) {
                                if (!ok) { act.toast(err); return; }
                                act.async("files.pick_wait", Ui.kv(), new MainActivity.Cb() {
                                    @Override public void done(boolean ok2, Object data2, String err2) {
                                        if (!ok2) { act.toast(err2); return; }
                                        JSONObject d2 = Ui.jo(data2);
                                        JSONArray paths = d2 != null ? d2.optJSONArray("paths") : null;
                                        if (paths == null || paths.length() == 0) { act.toast("未选择文件"); return; }
                                        String path = paths.optString(0);
                                        act.async("sync.import", Ui.kv("path", path), new MainActivity.Cb() {
                                            @Override public void done(boolean ok3, Object data3, String err3) {
                                                if (ok3) {
                                                    JSONObject d3 = Ui.jo(data3);
                                                    String msg = d3 != null ? Ui.s(d3, "msg", "导入完成") : "导入完成";
                                                    setFeedback(msg, true);
                                                    setInlineActionFeedback(msg);
                                                    Ui.showInfo(act, "导入成功", msg);
                                                    reloadDraft();
                                                    buildDetail();
                                                } else {
                                                    setFeedback("导入失败：" + err3, false);
                                                    setInlineActionFeedback("导入失败：" + err3);
                                                    Ui.showInfo(act, "导入失败", err3);
                                                }
                                            }
                                        });
                                    }
                                });
                            }
                        });
                    }
                }).create();
        confirm.show();
        confirm.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
        confirm.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
    }
}
