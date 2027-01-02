package com.luoronghui.armory;

import android.app.Dialog;
import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.drawable.ColorDrawable;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.widget.BaseAdapter;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.ProgressBar;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

/** 原生任务队列窗口：卡片固定三行，最后一行仅放统一按钮并铺满。 */
public class JobsDialog extends Dialog {
    private final MainActivity act;
    private final List<JSONObject> items = new ArrayList<>();
    private final Adapter adapter;
    private final TextView summaryTv;
    private final TextView emptyTv;
    private final ListView lv;
    private long lastSigHash = 0;
    /** 从重复下载弹窗「跳至任务」进来时要定位并高亮的任务 id（0 表示不定位） */
    private long focusId = 0;
    private long focusUntil = 0;
    private boolean focusScrolled = false;

    public JobsDialog(final MainActivity act) {
        this(act, 0);
    }

    public JobsDialog(final MainActivity act, long focusId) {
        super(new android.view.ContextThemeWrapper(act, Ui.dark ? android.R.style.Theme_Material_Dialog_NoActionBar : android.R.style.Theme_Material_Light_Dialog_NoActionBar));
        this.act = act;
        this.focusId = focusId;
        this.focusUntil = focusId > 0 ? System.currentTimeMillis() + 4500 : 0;
        setCancelable(true);
        setCanceledOnTouchOutside(true);

        LinearLayout outer = Ui.vBox(act);
        outer.setBackground(Ui.shape(Ui.card, 14));
        boolean land = Ui.isLandscape(act);
        outer.setPadding(Ui.dp(land ? 12 : 14), Ui.dp(land ? 8 : 12), Ui.dp(land ? 12 : 14), Ui.dp(land ? 8 : 12));

        LinearLayout top = Ui.hBox(act);
        TextView title = Ui.tv(act, "任务队列", 18, Ui.text, true);
        top.addView(title, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        summaryTv = Ui.tv(act, "", 12, Ui.muted, false);
        top.addView(summaryTv);
        outer.addView(top);

        outer.addView(Ui.btnRow(act, Ui.BTN_NORMAL, new String[]{"全部暂停", "全部开始", "打开目录"}, new View.OnClickListener[]{
                new View.OnClickListener() { @Override public void onClick(View v) { act.taskOp(0, "pause_all"); } },
                new View.OnClickListener() { @Override public void onClick(View v) { act.taskOp(0, "start_all"); } },
                new View.OnClickListener() { @Override public void onClick(View v) { act.taskOp(0, "open_downloads_dir"); } },
        }));

        android.widget.FrameLayout listWrap = new android.widget.FrameLayout(act);
        LinearLayout.LayoutParams lwlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f);
        lwlp.setMargins(0, Ui.dp(8), 0, 0);
        outer.addView(listWrap, lwlp);

        lv = new ListView(act);
        lv.setDivider(new ColorDrawable(0));
        lv.setDividerHeight(0);
        lv.setSelector(new ColorDrawable(0));
        lv.setClipToPadding(false);
        adapter = new Adapter();
        lv.setAdapter(adapter);
        listWrap.addView(lv, new android.widget.FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        emptyTv = Ui.tv(act, "暂无任务\n\n从 Komi Store、YunX 解析或网盘下载 / 上传后，任务会显示在这里", 13, Ui.muted, false);
        emptyTv.setGravity(Gravity.CENTER);
        emptyTv.setBackgroundColor(Ui.card);
        listWrap.addView(emptyTv, new android.widget.FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        emptyTv.setVisibility(View.GONE);

        outer.addView(Ui.btnRow(act, Ui.BTN_NORMAL, new String[]{"清除已完成", "关闭"}, new View.OnClickListener[]{
                new View.OnClickListener() { @Override public void onClick(View v) { act.taskOp(0, "clear_done"); refreshFromServer(); } },
                new View.OnClickListener() { @Override public void onClick(View v) { dismiss(); } },
        }));

        setContentView(outer);
        refreshFromCache();
        act.ui.post(new Runnable() {
            @Override public void run() { refreshFromServer(); }
        });
    }

    @Override
    protected void onStart() {
        super.onStart();
        Window w = getWindow();
        if (w != null) {
            w.setBackgroundDrawable(new ColorDrawable(android.graphics.Color.TRANSPARENT));
            boolean land = Ui.isLandscape(act);
            int dw = getContext().getResources().getDisplayMetrics().widthPixels;
            int dh = getContext().getResources().getDisplayMetrics().heightPixels;
            int width = land ? Math.min((int) (dw * 0.74f), Ui.dp(860)) : (int) (dw * 0.94f);
            int height = land ? Math.min((int) (dh * 0.90f), Ui.dp(460)) : (int) (dh * 0.84f);
            w.setGravity(Gravity.CENTER);
            w.setLayout(width, height);
            w.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        }
    }

    private void refreshFromCache() {
        int r = 0, p = 0, f = 0;
        for (int i = 0; i < act.lastTasks.length(); i++) {
            int s = act.lastTasks.optJSONObject(i) != null ? act.lastTasks.optJSONObject(i).optInt("status", 0) : 0;
            if (s == 1) r++; else if (s == 2) p++; else f++;
        }
        updateList(act.lastTasks, r, p, f, -1, -1);
    }

    /** 主动向 Rust 拉取全量任务列表，不依赖 tick 的版本变化，保证任务界面显示全部任务。 */
    private void refreshFromServer() {
        JSONObject d = act.syncData("task.list", Ui.kv());
        if (d == null) return;
        JSONArray arr = d.optJSONArray("tasks");
        if (arr == null) return;
        act.lastTasks = arr;
        int r = 0, p = 0, f = 0;
        for (int i = 0; i < arr.length(); i++) {
            JSONObject o = arr.optJSONObject(i);
            int s = o != null ? o.optInt("status", 0) : 0;
            if (s == 1) r++; else if (s == 2) p++; else f++;
        }
        updateList(arr, r, p, f, d.optInt("concurrency", 2), d.optInt("threads", 8));
    }

    public void onTasks(JSONArray arr, JSONObject tickObj) {
        int r = 0, p = 0, f = 0;
        for (int i = 0; i < arr.length(); i++) {
            JSONObject o = arr.optJSONObject(i);
            int s = o != null ? o.optInt("status", 0) : 0;
            if (s == 1) r++; else if (s == 2) p++; else f++;
        }
        updateList(arr, r, p, f, -1, -1);
    }

    private void updateList(JSONArray arr, int r, int p, int f, int concurrency, int threads) {
        items.clear();
        long h = 17;
        // 全量显示且不按状态过滤；与桌面端一致倒序排列，最新任务排在最上面
        for (int i = arr.length() - 1; i >= 0; i--) {
            JSONObject o = arr.optJSONObject(i);
            if (o != null) {
                items.add(o);
                h = h * 31 + o.toString().hashCode();
            }
        }
        String extra = concurrency > 0 ? (" · 并发 " + concurrency + " · 线程 " + threads) : "";
        String summary = "进行中 " + r + " · 暂停 " + p + " · 结束 " + f + extra;
        summaryTv.setText(summary);
        if (p > 0) {
            android.text.SpannableStringBuilder ssb = new android.text.SpannableStringBuilder(summary);
            String seg = "暂停 " + p;
            int s0 = summary.indexOf(seg);
            if (s0 >= 0) {
                ssb.setSpan(new android.text.style.ForegroundColorSpan(Ui.warnFg), s0, s0 + seg.length(), android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                ssb.setSpan(new android.text.style.StyleSpan(android.graphics.Typeface.BOLD), s0, s0 + seg.length(), android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            }
            summaryTv.setText(ssb);
        }
        lastSigHash = h;
        adapter.notifyDataSetChanged();
        if (focusId > 0) {
            if (System.currentTimeMillis() < focusUntil) {
                if (!focusScrolled) { scrollToFocus(); focusScrolled = true; }
                scheduleClearFocus();
            } else {
                focusId = 0;
            }
        }
        boolean empty = items.isEmpty();
        lv.setVisibility(empty ? View.GONE : View.VISIBLE);
        emptyTv.setVisibility(empty ? View.VISIBLE : View.GONE);
    }

    /** 任务队列窗口已打开时再要求定位某个任务：滚到对应卡片并高亮几秒 */
    public void focusTask(long id) {
        if (id <= 0) return;
        focusId = id;
        focusUntil = System.currentTimeMillis() + 4500;
        focusScrolled = false;
        refreshFromServer();
        adapter.notifyDataSetChanged();
        if (!focusScrolled) { scrollToFocus(); focusScrolled = true; }
        scheduleClearFocus();
    }

    private void scrollToFocus() {
        if (focusId <= 0) return;
        int idx = -1;
        for (int i = 0; i < items.size(); i++) {
            if (items.get(i).optLong("id") == focusId) { idx = i; break; }
        }
        if (idx < 0) return;
        final int pos = idx;
        lv.post(new Runnable() {
            @Override public void run() {
                // 让高亮卡片尽量居中：先选中再按列表高度粗调偏移
                lv.setSelection(pos);
            }
        });
    }

    private void scheduleClearFocus() {
        if (focusId <= 0) return;
        lv.postDelayed(new Runnable() {
            @Override public void run() {
                if (focusId > 0 && System.currentTimeMillis() >= focusUntil) {
                    focusId = 0;
                    adapter.notifyDataSetChanged();
                }
            }
        }, Math.max(0, focusUntil - System.currentTimeMillis()) + 60);
    }

    private void refreshLater() {
        act.ui.postDelayed(new Runnable() {
            @Override public void run() { refreshFromServer(); }
        }, 200);
    }

    /**
     * 删除任务：还有已下载的文件时先弹确认窗（与桌面端一致），让用户选
     * 「删除记录和文件」或「仅移除记录」；没有文件（上传任务、文件已不在）则直接移除记录。
     */
    private void confirmRemove(final long id, final JSONObject t) {
        if (t == null || !t.optBoolean("has_file", false)) {
            act.taskOp(id, "remove", true);
            refreshLater();
            return;
        }
        String label = Ui.s(t, "label", Ui.s(t, "name", "任务"));
        String fileName = Ui.s(t, "name");
        int status = t.optInt("status", 0);
        StringBuilder msg = new StringBuilder();
        msg.append("任务：").append(label);
        if (!fileName.isEmpty()) msg.append("\n文件：").append(fileName);
        if (status == 3) {
            msg.append("\n\n是否同时删除已下载的文件（下载/armory 里的文件）？");
        } else {
            msg.append("\n\n是否同时删除已下载的文件？未下载完的文件删掉后无法断点续传。");
        }
        android.app.AlertDialog.Builder b = Ui.alert(act)
                .setTitle("删除任务")
                .setMessage(msg.toString())
                .setPositiveButton("删除记录和文件", new android.content.DialogInterface.OnClickListener() {
                    @Override public void onClick(android.content.DialogInterface d, int w) {
                        act.taskOp(id, "remove", true);
                        refreshLater();
                    }
                })
                .setNegativeButton("仅移除记录", new android.content.DialogInterface.OnClickListener() {
                    @Override public void onClick(android.content.DialogInterface d, int w) {
                        act.taskOp(id, "remove", false);
                        refreshLater();
                    }
                })
                .setNeutralButton("取消", null);
        android.app.AlertDialog d = b.create();
        d.show();
        // 按钮文字颜色跟主题走（与 KomiScreen 的弹窗一致）
        try { d.getButton(android.app.AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text); } catch (Throwable ignored) {}
        try { d.getButton(android.app.AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text); } catch (Throwable ignored) {}
        try { d.getButton(android.app.AlertDialog.BUTTON_NEUTRAL).setTextColor(Ui.text); } catch (Throwable ignored) {}
    }

    private final class Adapter extends BaseAdapter {
        @Override public int getCount() { return items.size(); }
        @Override public Object getItem(int position) { return items.get(position); }
        @Override public long getItemId(int position) { return items.get(position).optLong("id"); }

        @Override public View getView(int position, View convertView, ViewGroup parent) {
            LinearLayout wrap;
            if (convertView instanceof LinearLayout) {
                wrap = (LinearLayout) convertView;
                wrap.removeAllViews();
            } else {
                wrap = new LinearLayout(act);
                wrap.setOrientation(LinearLayout.VERTICAL);
                wrap.setPadding(Ui.dp(2), Ui.dp(4), Ui.dp(2), Ui.dp(4));
            }
            final JSONObject t = items.get(position);
            final long id = t.optLong("id");
            final int status = t.optInt("status", 0);

            LinearLayout card = Ui.vBox(act);
            boolean focused = focusId != 0 && id == focusId && System.currentTimeMillis() < focusUntil;
            // 定位到本任务时用琥珀色描边高亮，几秒后恢复普通卡片
            card.setBackground(focused ? Ui.shapeStroke(Ui.warnBg, Ui.warnFg, 10) : Ui.pressableBg(Ui.card, Ui.border, 10));
            card.setPadding(Ui.dp(12), Ui.dp(10), Ui.dp(12), Ui.dp(10));
            wrap.addView(card);

            // 第 1 行：名称 + 右上角状态徽标
            LinearLayout r1 = Ui.hBox(act);
            TextView name = Ui.tv(act, Ui.s(t, "label", Ui.s(t, "name", "任务")), 14, Ui.text, true);
            r1.addView(Ui.oneLine(name), new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            String badge = Ui.s(t, "badge");
            TextView badgeTv = Ui.tv(act, badge, 12, status == 4 ? Ui.warnFg : Ui.muted, true);
            Ui.oneLine(badgeTv);
            if (status == 4) Ui.applyWarnPill(badgeTv);
            LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            blp.leftMargin = Ui.dp(8);
            r1.addView(badgeTv, blp);
            card.addView(r1);

            // 第 2 行：进行中/暂停显示进度条 + 明细；已完成去进度条只显示大小与平均速度；空明细也占一行保证卡片等高
            if (status == 1 || status == 2) {
                ProgressBar pb = new ProgressBar(act, null, android.R.attr.progressBarStyleHorizontal);
                pb.setMax(1000);
                int frac = (int) (Ui.f(t, "fraction", 0) * 1000);
                pb.setProgress(frac);
                try { pb.setProgressTintList(ColorStateList.valueOf(Ui.accent)); } catch (Throwable ignored) {}
                LinearLayout.LayoutParams pblp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(5));
                pblp.topMargin = Ui.dp(8);
                card.addView(pb, pblp);
            }
            String detail = Ui.s(t, "detail");
            TextView dTv = Ui.tv(act, detail.isEmpty() ? " " : detail, 11.5f, status == 4 ? Ui.warnFg : Ui.text2, false);
            dTv.setSingleLine(true);
            dTv.setEllipsize(android.text.TextUtils.TruncateAt.END);
            dTv.setMinHeight(Ui.dp(18));
            LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            dlp.topMargin = Ui.dp(4);
            card.addView(dTv, dlp);

            // 第 3 行：仅按钮，与桌面一致的操作集，同行同一样式、等宽等高铺满
            final List<String> btnLabels = new ArrayList<>();
            final List<String> ops = new ArrayList<>();
            if ("upload".equals(Ui.s(t, "kind", "download"))) {
                if (status == 1) { btnLabels.add("取消"); ops.add("cancel"); }
                else { btnLabels.add("移除"); ops.add("remove"); }
            } else if (status == 1) {
                boolean pausing = t.optBoolean("pausing", false);
                if (t.optBoolean("can_pause", true)) { btnLabels.add(pausing ? "暂停中…" : "暂停"); ops.add("pause"); }
                btnLabels.add("取消"); ops.add("cancel");
            } else if (status == 2) {
                if (t.optBoolean("has_resume", false)) { btnLabels.add("继续"); ops.add("resume"); }
                btnLabels.add("删除"); ops.add("remove");
            } else if (status == 3) {
                if (t.optBoolean("can_open", false)) { btnLabels.add(t.optString("name").toLowerCase(java.util.Locale.ROOT).endsWith(".apk") ? "安装" : "打开"); ops.add("open"); }
                btnLabels.add("目录"); ops.add("dir");
                btnLabels.add("删除"); ops.add("remove");
            } else {
                if (t.optBoolean("has_resume", false)) { btnLabels.add("重试"); ops.add("resume"); }
                btnLabels.add("删除"); ops.add("remove");
            }
            LinearLayout row = Ui.hBox(act);
            row.setGravity(Gravity.CENTER_VERTICAL);
            for (int i = 0; i < btnLabels.size(); i++) {
                final String op = ops.get(i);
                android.widget.Button b = Ui.btn(act, btnLabels.get(i), Ui.BTN_NORMAL);
                b.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
                Ui.oneLine(b);
                if (status == 1 && t.optBoolean("pausing", false) && "pause".equals(op)) b.setEnabled(false);
                b.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        if ("remove".equals(op)) {
                            confirmRemove(id, t);
                            return;
                        }
                        act.taskOp(id, op);
                        refreshLater();
                    }
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, Ui.dp(38), 1f);
                if (i > 0) lp.leftMargin = Ui.dp(7);
                row.addView(b, lp);
            }
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            rlp.topMargin = Ui.dp(8);
            card.addView(row, rlp);

            wrap.setLayoutParams(new ListView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            return wrap;
        }
    }
}
