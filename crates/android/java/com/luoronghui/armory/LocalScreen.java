package com.luoronghui.armory;

import android.app.AlertDialog;
import android.content.DialogInterface;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.BitmapDrawable;
import android.graphics.drawable.Drawable;
import android.text.Editable;
import android.text.TextWatcher;
import android.util.LruCache;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** 本机软件：真实应用图标、分类筛选、搜索、主页/GitHub 直达按钮、Komi Store 跳转、系统卸载确认。 */
public class LocalScreen extends Page {
    private LinearLayout chipRow, rootBox, filterArea, controlsRow, searchRow;
    private HorizontalScrollView chipHsv;
    private Button rescanBtn;
    private EditText searchEdit;
    private TextView statsTv;
    private ListView listView;
    private final List<JSONObject> all = new ArrayList<>();
    private final List<JSONObject> filtered = new ArrayList<>();
    private final Adapter adapter = new Adapter();
    private int filterMode = 0; // 0 全部 1 用户 2 系统
    private int totalN, installedN, userN, sysN;
    private boolean scanning = false;
    private boolean initialScanStarted = false;
    private boolean autoDiscoverTriggered = false;
    private boolean wasDiscoverRunning = false;

    private final LruCache<String, Bitmap> iconCache = new LruCache<>(256);
    private final ExecutorService iconExecutor = Executors.newFixedThreadPool(3);
    private final Set<String> iconLoading = new HashSet<>();

    public LocalScreen(MainActivity act) { super(act); }

    @Override
    public View build() {
        rootBox = Ui.vBox(act);
        rootBox.setBackgroundColor(Ui.bg);
        rootBox.addView(act.pageHeader("本机软件"));

        filterArea = Ui.vBox(act);
        rootBox.addView(filterArea);

        controlsRow = Ui.vBox(act);
        filterArea.addView(controlsRow);

        chipHsv = new HorizontalScrollView(act);
        chipHsv.setHorizontalScrollBarEnabled(false);
        chipRow = Ui.hBox(act);
        chipRow.setPadding(Ui.dp(12), 0, Ui.dp(8), 0);
        chipHsv.addView(chipRow);
        controlsRow.addView(chipHsv);

        searchRow = Ui.hBox(act);
        searchRow.setGravity(Gravity.CENTER_VERTICAL);
        searchRow.setPadding(Ui.dp(12), Ui.dp(2), Ui.dp(12), 0);
        searchEdit = Ui.input(act, "搜索应用名称或包名", false);
        int initSH = Ui.dp(Ui.isLandscape(act) ? 36 : 40);
        searchRow.addView(searchEdit, new LinearLayout.LayoutParams(0, initSH, 1f));
        rescanBtn = Ui.btn(act, "重新扫描", Ui.BTN_NORMAL);
        Ui.oneLine(rescanBtn);
        rescanBtn.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { startScan(true); }
        });
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(Ui.dp(92), initSH);
        rlp.leftMargin = Ui.dp(8);
        searchRow.addView(rescanBtn, rlp);
        controlsRow.addView(searchRow);

        searchEdit.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) { applyFilter(); }
            @Override public void afterTextChanged(Editable s) {}
        });

        statsTv = Ui.sub(act, "");
        statsTv.setPadding(Ui.dp(14), Ui.dp(2), Ui.dp(14), Ui.dp(4));
        filterArea.addView(statsTv);

        listView = new ListView(act);
        listView.setDivider(null);
        listView.setDividerHeight(0);
        listView.setSelector(android.R.color.transparent);
        listView.setClipToPadding(false);
        listView.setPadding(0, Ui.dp(2), 0, Ui.dp(10));
        listView.setAdapter(adapter);
        rootBox.addView(listView, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        // 先用本地已持久化的列表立即渲染（含已存的主页/GitHub），无需等扫描与联网查询
        refreshLocalData();
        if (!initialScanStarted) {
            initialScanStarted = true;
            startScan(false);
        }
        applyOrientationLayout();
        this.view = rootBox;
        return rootBox;
    }

    private void applyOrientationLayout() {
        if (controlsRow == null) return;
        boolean land = Ui.isLandscape(act);
        controlsRow.setOrientation(land ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        LinearLayout.LayoutParams hsvLp = new LinearLayout.LayoutParams(land ? 0 : ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, land ? 1f : 0f);
        if (land) { hsvLp.rightMargin = Ui.dp(6); hsvLp.gravity = Gravity.CENTER_VERTICAL; hsvLp.topMargin = Ui.dp(2); hsvLp.bottomMargin = Ui.dp(2); }
        chipHsv.setLayoutParams(hsvLp);
        chipRow.setPadding(Ui.dp(land ? 8 : 12), 0, Ui.dp(8), 0);

        LinearLayout.LayoutParams srLp = new LinearLayout.LayoutParams(land ? 0 : ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, land ? 1.25f : 0f);
        if (land) { srLp.gravity = Gravity.CENTER_VERTICAL; srLp.rightMargin = Ui.dp(4); }
        searchRow.setLayoutParams(srLp);
        searchRow.setGravity(Gravity.CENTER_VERTICAL);
        searchRow.setPadding(Ui.dp(land ? 4 : 12), 0, Ui.dp(land ? 10 : 12), 0);

        int sh = Ui.dp(land ? 36 : 40);
        LinearLayout.LayoutParams seLp = (LinearLayout.LayoutParams) searchEdit.getLayoutParams();
        searchEdit.setPadding(Ui.dp(10), Ui.dp(4), Ui.dp(10), Ui.dp(4));
        seLp.height = sh; seLp.topMargin = 0; seLp.bottomMargin = 0;
        searchEdit.setLayoutParams(seLp);
        searchEdit.setMinHeight(sh); searchEdit.setMinimumHeight(sh);

        rescanBtn.setSingleLine(true);
        rescanBtn.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, land ? 12.5f : 13);
        rescanBtn.setMinHeight(sh); rescanBtn.setMinimumHeight(sh);
        LinearLayout.LayoutParams rlp = (LinearLayout.LayoutParams) rescanBtn.getLayoutParams();
        rlp.width = Ui.dp(92); rlp.height = sh; rlp.topMargin = 0; rlp.bottomMargin = 0;
        rescanBtn.setLayoutParams(rlp);
        statsTv.setPadding(Ui.dp(12), Ui.dp(1), Ui.dp(12), Ui.dp(land ? 2 : 4));
    }

    @Override
    public void onOrientationChanged() {
        applyOrientationLayout();
        adapter.notifyDataSetChanged();
    }

    private void rebuildChips() {
        chipRow.removeAllViews();
        String[] labels = {"全部 " + totalN, "用户应用 " + userN, "系统应用 " + sysN};
        for (int i = 0; i < 3; i++) {
            final int idx = i;
            TextView c = Ui.chip(act, labels[i], filterMode == i);
            c.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) { filterMode = idx; rebuildChips(); applyFilter(); }
            });
            chipRow.addView(c);
        }
    }

    private void refreshLocalData() {
        JSONObject d = act.syncData("local.list", Ui.kv());
        if (d != null) applyListData(d);
    }

    private void applyListData(JSONObject d) {
        totalN = d.optInt("total", 0);
        installedN = d.optInt("installed", 0);
        userN = d.optInt("user_n", 0);
        sysN = d.optInt("sys_n", 0);
        all.clear();
        JSONArray arr = d.optJSONArray("entries");
        if (arr != null) for (int i = 0; i < arr.length(); i++) {
            JSONObject o = arr.optJSONObject(i);
            if (o != null) all.add(o);
        }
        rebuildChips();
        applyFilter();
        statsTv.setText(totalN + " 个应用 · 已安装 " + installedN);
    }

    private void startScan(boolean manual) {
        if (scanning) return;
        scanning = true;
        statsTv.setText("正在扫描已安装应用…");
        act.async("local.scan", Ui.kv(), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                scanning = false;
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    if (d != null) {
                        applyListData(d);
                        // 只有确实还有未检查过的应用链接时才自动触发一次后台发现（已存盘的不再重复查）
                        int pending = d.optInt("pending_discover", 0);
                        if (!autoDiscoverTriggered && pending > 0) {
                            autoDiscoverTriggered = true;
                            triggerAutoDiscover(false);
                        }
                    }
                    if (manual) act.toast("扫描完成，共 " + totalN + " 个应用");
                } else {
                    statsTv.setText("读取已安装应用失败：" + err);
                    act.toast(err);
                }
            }
        });
    }

    private void triggerAutoDiscover(boolean force) {
        boolean enabled = true;
        if (act.settingsCache != null && act.settingsCache.optJSONObject("settings") != null) {
            enabled = act.settingsCache.optJSONObject("settings").optBoolean("auto_discover", true);
        }
        if (!force && !enabled) return;
        act.async("local.discover", Ui.kv("force", force), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                refreshLocalData();
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    if (d != null && d.optInt("found", 0) > 0) act.toast("新找到 " + d.optInt("found") + " 个应用链接");
                }
            }
        });
    }

    private void applyFilter() {
        String q = searchEdit.getText().toString().trim().toLowerCase(Locale.ROOT);
        filtered.clear();
        for (JSONObject o : all) {
            boolean sys = o.optBoolean("system", false);
            if (filterMode == 1 && sys) continue;
            if (filterMode == 2 && !sys) continue;
            if (q.length() > 0) {
                String hay = (Ui.s(o, "name") + " " + Ui.s(o, "package")).toLowerCase(Locale.ROOT);
                if (!hay.contains(q)) continue;
            }
            filtered.add(o);
        }
        adapter.notifyDataSetChanged();
        if (all.isEmpty() && !scanning) {
            statsTv.setText("首次扫描完成后会显示本机应用列表");
        } else if (filtered.isEmpty() && !all.isEmpty()) {
            statsTv.setText("没有匹配的应用 · 换个分类或清空搜索词试试");
        } else if (!scanning) {
            statsTv.setText(totalN + " 个应用 · 已安装 " + installedN);
        }
    }

    @Override
    public void onShow() {
        refreshLocalData();
    }

    @Override
    public void onTick(JSONObject t) {
        // 后台链接查找不在界面显示过程或完成文案；结束后静默刷新列表即可
        JSONObject disc = Ui.jo(t.opt("discover"));
        boolean running = disc != null && disc.optBoolean("running", false);
        if (wasDiscoverRunning && !running) {
            refreshLocalData(); // 自动发现刚完成，刷新按钮与链接
        }
        wasDiscoverRunning = running;
    }

    private static String parseGithubRepoName(String url) {
        if (url == null) return "";
        String u = url.trim();
        int idx = u.indexOf("github.com/");
        if (idx < 0) return "";
        String rest = u.substring(idx + "github.com/".length());
        int q = rest.indexOf('?');
        if (q >= 0) rest = rest.substring(0, q);
        int h = rest.indexOf('#');
        if (h >= 0) rest = rest.substring(0, h);
        while (rest.startsWith("/")) rest = rest.substring(1);
        String[] segs = rest.split("/");
        if (segs.length < 2 || segs[0].isEmpty() || segs[1].isEmpty()) return "";
        String owner = segs[0];
        String repo = segs[1];
        if (repo.endsWith(".git")) repo = repo.substring(0, repo.length() - 4);
        if (owner.equalsIgnoreCase("search") || owner.equalsIgnoreCase("topics") || owner.equalsIgnoreCase("orgs")) return "";
        return owner + "/" + repo;
    }

    private void showMore(final JSONObject e) {
        final String pkg = Ui.s(e, "package");
        final String name = Ui.s(e, "name");
        final boolean installed = e.optBoolean("installed", false);
        final boolean system = e.optBoolean("system", false);
        final String ghUrl = Ui.s(e, "github").trim();
        final boolean hasGh = e.optBoolean("has_gh", false) && parseGithubRepoName(ghUrl).length() > 0;

        LinearLayout box = Ui.vBox(act);
        final android.app.Dialog[] holder = new android.app.Dialog[1];
        final List<Runnable> actions = new ArrayList<>();
        final List<String> labels = new ArrayList<>();

        labels.add("重新查找主页 / GitHub");
        actions.add(new Runnable() { @Override public void run() {
            act.toast("正在查找该应用的主页 / GitHub…");
            act.async("local.rediscover", Ui.kv("package", pkg), new MainActivity.Cb() {
                @Override public void done(boolean ok, Object data, String err) {
                    if (ok) {
                        JSONObject d = Ui.jo(data);
                        JSONObject listObj = d != null ? d.optJSONObject("list") : null;
                        if (listObj != null) applyListData(listObj);
                        else refreshLocalData();
                        act.toast(d != null ? Ui.s(d, "msg", "已完成查找") : "已完成查找");
                    } else {
                        act.toast(err == null || err.isEmpty() ? "查找失败，请稍后重试" : err);
                    }
                }
            });
        }});

        if (installed) {
            labels.add("应用信息");
            actions.add(new Runnable() { @Override public void run() {
                String r = act.openAppInfo(pkg);
                if (r != null && r.length() > 0) act.toast(r);
            }});
        }
        if (hasGh) {
            labels.add("在 Komi Store 中显示");
            actions.add(new Runnable() { @Override public void run() {
                String repoName = parseGithubRepoName(ghUrl);
                if (repoName.length() > 0) act.openKomiGithubRepo(repoName, ghUrl);
                else act.toast("该 GitHub 地址不是标准仓库链接");
            }});
        }
        labels.add("复制包名");
        actions.add(new Runnable() { @Override public void run() {
            Ui.copyToClipboard(act, pkg);
            act.toast("已复制包名");
        }});

        if (installed && !system) {
            labels.add("系统卸载");
            actions.add(new Runnable() { @Override public void run() { showUninstallConfirm(name, pkg); } });
        }

        for (int i = 0; i < labels.size(); i++) {
            final Runnable r = actions.get(i);
            Button b = Ui.btn(act, labels.get(i), Ui.BTN_NORMAL);
            b.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (holder[0] != null) holder[0].dismiss();
                    act.ui.postDelayed(new Runnable() { @Override public void run() { r.run(); } }, 120);
                }
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.topMargin = Ui.dp(7);
            box.addView(b, lp);
        }
        android.app.Dialog d = Ui.modal(act, name, box, "取消");
        holder[0] = d;
        d.show();
    }

    private void showUninstallConfirm(String name, final String pkg) {
        final AlertDialog d = Ui.alert(act)
                .setTitle("确定卸载「" + name + "」吗？")
                .setMessage("将打开系统卸载确认窗口，由系统完成卸载。")
                .setNegativeButton("取消", null)
                .setPositiveButton("卸载", new DialogInterface.OnClickListener() {
                    @Override public void onClick(DialogInterface dialog, int which) {
                        String r = act.uninstallApp(pkg);
                        if (r == null || r.length() == 0) act.toast("已打开系统卸载确认窗口");
                        else act.toast(r);
                    }
                })
                .create();
        d.show();
        d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
        d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
    }

    private void loadIconAsync(final String pkg, final ImageView iv) {
        Bitmap cached = iconCache.get(pkg);
        if (cached != null) { iv.setImageBitmap(cached); return; }
        iv.setImageDrawable(null);
        iv.setBackground(Ui.shape(Ui.accentBg, 9));
        synchronized (iconLoading) {
            if (iconLoading.contains(pkg)) return;
            iconLoading.add(pkg);
        }
        final String expectedTag = pkg;
        iv.setTag(expectedTag);
        iconExecutor.execute(new Runnable() {
            @Override public void run() {
                Bitmap bmp = null;
                try {
                    Drawable d = act.getPackageManager().getApplicationIcon(pkg);
                    if (d instanceof BitmapDrawable && ((BitmapDrawable) d).getBitmap() != null) {
                        bmp = ((BitmapDrawable) d).getBitmap();
                    } else {
                        int sz = Ui.dp(48);
                        bmp = Bitmap.createBitmap(sz, sz, Bitmap.Config.ARGB_8888);
                        Canvas canvas = new Canvas(bmp);
                        d.setBounds(0, 0, sz, sz);
                        d.draw(canvas);
                    }
                } catch (Throwable ignored) {}
                synchronized (iconLoading) { iconLoading.remove(pkg); }
                if (bmp != null) {
                    iconCache.put(pkg, bmp);
                    final Bitmap fb = bmp;
                    act.ui.post(new Runnable() {
                        @Override public void run() {
                            if (expectedTag.equals(iv.getTag())) {
                                iv.setBackground(null);
                                iv.setImageBitmap(fb);
                            }
                        }
                    });
                }
            }
        });
    }

    private final class Adapter extends BaseAdapter {
        private int cols() { return Ui.listColumns(act); }
        @Override public int getCount() { int c = cols(); return (filtered.size() + c - 1) / c; }
        @Override public Object getItem(int position) { return filtered.get(position * cols()); }
        @Override public long getItemId(int position) { return position; }

        @Override public View getView(int position, View convertView, ViewGroup parent) {
            LinearLayout row;
            if (convertView instanceof LinearLayout) {
                row = (LinearLayout) convertView;
                row.removeAllViews();
            } else {
                row = new LinearLayout(act);
                row.setOrientation(LinearLayout.HORIZONTAL);
                row.setBaselineAligned(false);
            }
            row.setPadding(Ui.dp(10), Ui.dp(2), Ui.dp(10), Ui.dp(2));
            int c = cols();
            for (int col = 0; col < c; col++) {
                int idx = position * c + col;
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
                if (col > 0) lp.leftMargin = Ui.dp(6);
                if (idx < filtered.size()) {
                    View cardWrap = buildCardView(filtered.get(idx));
                    cardWrap.setLayoutParams(lp);
                    row.addView(cardWrap);
                } else {
                    row.addView(new View(act), lp);
                }
            }
            row.setLayoutParams(new ListView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            return row;
        }

        private View buildCardView(final JSONObject e) {
            LinearLayout wrap = new LinearLayout(act);
            wrap.setOrientation(LinearLayout.VERTICAL);
            wrap.setPadding(Ui.dp(2), 0, Ui.dp(2), 0);
            final String pkg = Ui.s(e, "package");
            final String name = Ui.s(e, "name");
            final boolean installed = e.optBoolean("installed", false);
            final boolean system = e.optBoolean("system", false);
            final String homeUrl = Ui.s(e, "homepage").trim();
            final String ghUrl = Ui.s(e, "github").trim();
            final boolean rawHasGh = e.optBoolean("has_gh", false) && !ghUrl.isEmpty();
            final boolean homeOnGh = homeUrl.toLowerCase(java.util.Locale.US).contains("github.com/");
            final boolean sameAsGh = rawHasGh && !homeUrl.isEmpty()
                    && homeUrl.replaceAll("/+$", "").equalsIgnoreCase(ghUrl.replaceAll("/+$", ""));
            // 主页本身是 GitHub（或与 GitHub 地址相同）时不重复显示「主页」，只保留 GitHub 按钮
            final boolean hasHome = e.optBoolean("has_home", false) && !homeUrl.isEmpty() && !homeOnGh && !sameAsGh;
            final String ghLink = rawHasGh ? ghUrl : (homeOnGh ? homeUrl : "");
            final boolean hasGh = !ghLink.isEmpty();

            LinearLayout card = Ui.vBox(act);
            float fs = Math.max(1f, Math.min(1.4f, act.getResources().getConfiguration().fontScale));
            int cardH = Ui.dp(Math.round(fs > 1.15f ? 136 : (Ui.isLandscape(act) ? 118 : 122)));
            card.setBackground(Ui.pressableBg(Ui.card, Ui.border, 10));
            card.setPadding(Ui.dp(12), Ui.dp(8), Ui.dp(12), Ui.dp(8));
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, cardH);
            clp.topMargin = Ui.dp(2); clp.bottomMargin = Ui.dp(2);
            card.setLayoutParams(clp);
            wrap.addView(card);

            LinearLayout top = Ui.hBox(act);
            top.setGravity(Gravity.TOP);
            ImageView icon = new ImageView(act);
            icon.setScaleType(ImageView.ScaleType.FIT_CENTER);
            icon.setPadding(0, Ui.dp(1), Ui.dp(10), 0);
            LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(Ui.dp(48), Ui.dp(48));
            icon.setLayoutParams(ilp);
            loadIconAsync(pkg, icon);
            top.addView(icon);

            LinearLayout col = Ui.vBox(act);
            LinearLayout row1 = Ui.hBox(act);
            TextView nameTv = Ui.tv(act, name, 14.5f, Ui.text, true);
            row1.addView(Ui.oneLine(nameTv), new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            TextView pill = Ui.tv(act, installed ? "已安装" : "未安装", 11, installed ? Ui.text : Ui.muted, false);
            pill.setPadding(Ui.dp(8), Ui.dp(2), Ui.dp(8), Ui.dp(2));
            pill.setBackground(Ui.shape(Ui.accentBg, 10));
            LinearLayout.LayoutParams plp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            plp.leftMargin = Ui.dp(6);
            row1.addView(pill, plp);
            col.addView(row1);

            String kind = system ? "系统应用" : "用户应用";
            String ver = Ui.s(e, "version");
            String line2 = installed ? (ver.length() > 0 ? kind + " · v" + ver : kind) : (kind + " · 未安装");
            TextView sub2 = Ui.tv(act, line2, 12, Ui.text2, false);
            Ui.oneLine(sub2);
            col.addView(sub2);

            final TextView pkgTv = Ui.tv(act, pkg, 11.5f, Ui.muted, false);
            Ui.oneLine(pkgTv);
            pkgTv.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    Ui.copyToClipboard(act, pkg);
                    act.toast("已复制包名");
                }
            });
            col.addView(pkgTv);
            top.addView(col, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            card.addView(top);

            // 操作按钮同行：有打开就显示打开；有真实主页就显示主页；有 GitHub 就显示 GitHub；最后是更多
            List<String> btnLabels = new ArrayList<>();
            List<View.OnClickListener> btnCbs = new ArrayList<>();
            if (installed) {
                btnLabels.add("打开");
                btnCbs.add(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        String r = act.openApp(pkg);
                        if (r != null && r.length() > 0) act.toast(r);
                    }
                });
            }
            if (hasHome) {
                btnLabels.add("主页");
                btnCbs.add(new View.OnClickListener() {
                    @Override public void onClick(View v) { act.openUrl(homeUrl); }
                });
            }
            if (hasGh) {
                btnLabels.add("GitHub");
                btnCbs.add(new View.OnClickListener() {
                    @Override public void onClick(View v) { act.openUrl(ghLink); }
                });
            }
            btnLabels.add("更多");
            btnCbs.add(new View.OnClickListener() {
                @Override public void onClick(View v) { showMore(e); }
            });

            LinearLayout btnRow = Ui.hBox(act);
            btnRow.setGravity(Gravity.CENTER_VERTICAL);
            for (int i = 0; i < btnLabels.size(); i++) {
                Button b = Ui.btn(act, btnLabels.get(i), Ui.BTN_NORMAL);
                b.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
                Ui.oneLine(b);
                b.setOnClickListener(btnCbs.get(i));
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, Ui.dp(34), 1f);
                if (i > 0) lp.leftMargin = Ui.dp(6);
                btnRow.addView(b, lp);
            }
            LinearLayout.LayoutParams brlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(34));
            brlp.topMargin = Ui.dp(6);
            card.addView(btnRow, brlp);

            return wrap;
        }
    }
}
