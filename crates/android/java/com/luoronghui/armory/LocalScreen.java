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
    private Button rescanBtn, updateBtn;
    private EditText searchEdit;
    private TextView statsTv;
    private ListView listView;
    private final List<JSONObject> all = new ArrayList<>();
    private final List<JSONObject> filtered = new ArrayList<>();
    private final Adapter adapter = new Adapter();
    private int filterMode = 0; // 0 全部 1 用户 2 系统 3 可更新
    private int totalN, installedN, userN, sysN, updateN, homeN;
    private boolean scanning = false;
    private boolean initialScanStarted = false;
    private boolean autoDiscoverTriggered = false;
    private boolean wasDiscoverRunning = false;
    private boolean manualDiscoverToast = false;
    private long lastDiscoverRefreshMs = 0L;
    private boolean wasUpdateRunning = false;
    private boolean manualUpdateToast = false;
    private LinearLayout updateBanner;
    private TextView updateBannerTv;
    private boolean uBannerRunning = false;
    private int uBannerChecked = 0, uBannerTotal = 0, uBannerSkipped = 0;
    private long summaryBannerUntilMs = 0L;
    private String summaryBannerText = "";

    private final LruCache<String, Bitmap> iconCache = new LruCache<>(256);
    private final ExecutorService iconExecutor = Executors.newFixedThreadPool(3);
    private final Set<String> iconLoading = new HashSet<>();

    public LocalScreen(MainActivity act) { super(act); }

    @Override
    public View build() {
        rootBox = Ui.vBox(act);
        rootBox.setBackgroundColor(Ui.bg);
        updateBtn = Ui.btn(act, "检查更新", Ui.BTN_NORMAL);
        updateBtn.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
        Ui.oneLine(updateBtn);
        updateBtn.setMinHeight(Ui.dp(30));
        updateBtn.setPadding(Ui.dp(9), Ui.dp(4), Ui.dp(9), Ui.dp(4));
        updateBtn.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { startUpdateCheck(); }
        });
        rootBox.addView(act.pageHeader("本机软件", updateBtn));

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
        Button searchClear = Ui.clearBtn(searchEdit);
        Ui.oneLine(searchClear);
        LinearLayout.LayoutParams sclp = new LinearLayout.LayoutParams(Ui.dp(34), initSH);
        sclp.leftMargin = Ui.dp(6);
        searchRow.addView(searchClear, sclp);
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
        // 键盘「搜索」键 / 回车确认：收起键盘并立即按当前关键词筛选
        Ui.searchAction(searchEdit, new Runnable() {
            @Override public void run() { applyFilter(); }
        });

        statsTv = Ui.sub(act, "");
        statsTv.setPadding(Ui.dp(14), Ui.dp(2), Ui.dp(14), Ui.dp(4));
        filterArea.addView(statsTv);

        // 不显示顶部更新提示横幅：更新信息只体现在「可更新 N」标签与卡片上的「可更新」标记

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
        String[] labels = {"全部 " + totalN, "用户应用 " + userN, "系统应用 " + sysN, "可更新 " + updateN};
        for (int i = 0; i < 4; i++) {
            final int idx = i;
            TextView c = Ui.chip(act, labels[i], filterMode == i);
            if (i == 3 && updateN > 0 && filterMode != 3) {
                c.setTextColor(Ui.warnFg);
            }
            c.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) { filterMode = idx; rebuildChips(); applyFilter(); }
            });
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            if (i > 0) clp.leftMargin = Ui.dp(6);
            chipRow.addView(c, clp);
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
        updateN = d.optInt("update_n", 0);
        homeN = d.optInt("has_home_n", 0);
        all.clear();
        JSONArray arr = d.optJSONArray("entries");
        if (arr != null) for (int i = 0; i < arr.length(); i++) {
            JSONObject o = arr.optJSONObject(i);
            if (o != null) all.add(o);
        }
        rebuildChips();
        applyFilter();
        statsTv.setText(totalN + " 个应用 · 已安装 " + installedN);
        uBannerRunning = d.optBoolean("update_running", uBannerRunning);
        uBannerChecked = d.optInt("upd_checked", uBannerChecked);
        uBannerTotal = d.optInt("upd_total", uBannerTotal);
        uBannerSkipped = d.optInt("upd_skipped", uBannerSkipped);
        renderUpdateBanner();
    }

    private void renderUpdateBanner() {
        // 已按需求去掉顶部横幅，不再展示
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
                        if (manual) {
                            // 用户手动「重新扫描」：扫描后一并重查仍缺主页 / GitHub 的条目（含曾查不到的缓存），并自动静默检查更新
                            autoDiscoverTriggered = true;
                            triggerAutoDiscover(true);
                            android.util.Log.i("ArmoryLocal", "manual rescan finished, auto trigger silent update check");
                            startUpdateCheck();
                        } else {
                            // 自动扫描只查从未检查过的应用（已存盘的「查不到」缓存不自动重查）
                            int pending = d.optInt("pending_discover", 0);
                            if (!autoDiscoverTriggered && pending > 0) {
                                autoDiscoverTriggered = true;
                                triggerAutoDiscover(false);
                            }
                        }
                    }
                } else {
                    statsTv.setText("读取已安装应用失败：" + err);
                    act.toast(err);
                }
            }
        });
    }

    private boolean triggerAutoDiscover(boolean force) {
        boolean enabled = true;
        if (act.settingsCache != null && act.settingsCache.optJSONObject("settings") != null) {
            enabled = act.settingsCache.optJSONObject("settings").optBoolean("auto_discover", true);
        }
        if (!force && !enabled) return false;
        act.async("local.discover", Ui.kv("force", force), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                refreshLocalData();
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    if (d != null && !d.optBoolean("started", false) && manualDiscoverToast) {
                        manualDiscoverToast = false;
                        act.toast(d.optInt("total", 0) == 0 ? "没有待补全的缺失链接" : "正在后台补全链接");
                    }
                } else {
                    if (manualDiscoverToast) {
                        manualDiscoverToast = false;
                        act.toast(err != null && err.length() > 0 ? err : "启动链接查找失败");
                    }
                }
            }
        });
        return true;
    }

    public void showUpdatesOnly() {
        filterMode = 3;
        rebuildChips();
        applyFilter();
    }

    private void startUpdateCheck() {
        manualUpdateToast = true;
        wasUpdateRunning = true;
        uBannerRunning = true;
        uBannerChecked = 0;
        uBannerTotal = 0;
        renderUpdateBanner();
        act.async("local.check_updates", Ui.kv("manual", true), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    if (d != null && d.optInt("total", -1) == 0) {
                        wasUpdateRunning = false;
                        uBannerRunning = false;
                        refreshLocalData();
                        summaryBannerText = d.optString("msg", "");
                        summaryBannerUntilMs = System.currentTimeMillis() + 12000;
                        renderUpdateBanner();
                    } else {
                        wasUpdateRunning = true;
                        uBannerTotal = d != null ? d.optInt("total", uBannerTotal) : uBannerTotal;
                        renderUpdateBanner();
                    }
                } else {
                    manualUpdateToast = false;
                    uBannerRunning = false;
                    renderUpdateBanner();
                    act.toast(err != null && err.length() > 0 ? err : "无法启动更新检查");
                }
            }
        });
    }

    /** 更新按钮：有 .apk 直链时直接加入下载任务，下载完成后由核心自动拉起系统安装器；找不到直链时回退到发布页 / 下载页（GitHub 链接改为在 Komi 仓库详情里打开） */
    private void startUpdate(final JSONObject e, final String releaseUrl) {
        final String apkUrl = Ui.s(e, "apk_url").trim();
        if (apkUrl.length() == 0) {
            String target = releaseUrl == null ? "" : releaseUrl.trim();
            if (target.length() == 0) {
                act.toast("该应用暂无可用的更新下载地址");
                return;
            }
            String repoName = parseGithubRepoName(target);
            if (repoName.length() > 0) {
                // 回退目标在 GitHub 上：统一转到 Komi Store 的仓库详情页（可看 README 与内置翻译），不跳系统浏览器
                act.openKomiGithubRepo(repoName, "https://github.com/" + repoName);
            } else {
                act.openUrl(target);
            }
            return;
        }
        String apkName = Ui.s(e, "apk_name").trim();
        if (apkName.length() == 0) apkName = "update.apk";
        final String pkg = Ui.s(e, "package");
        final String appName = Ui.s(e, "name");
        act.async("task.add_local_update", Ui.kv("name", apkName, "url", apkUrl, "package", pkg), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    act.toast("已开始下载「" + appName + "」更新包，完成后自动安装");
                    act.showJobs();
                } else {
                    String msg = err != null && err.length() > 0 ? err : "添加更新任务失败";
                    if (!act.handleDupError(msg)) act.toast(msg);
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
            if (filterMode == 3 && !o.optBoolean("update_avail", false)) continue;
            if (q.length() > 0) {
                String hay = (Ui.s(o, "name") + " " + Ui.s(o, "package")).toLowerCase(Locale.ROOT);
                if (!hay.contains(q)) continue;
            }
            filtered.add(o);
        }
        adapter.notifyDataSetChanged();
        if (all.isEmpty() && !scanning) {
            statsTv.setText("首次扫描完成后会显示本机应用列表");
        } else if (filterMode == 3 && filtered.isEmpty()) {
            statsTv.setText("暂无可更新应用（点右上角「检查更新」检查官网与 GitHub 新版本）");
        } else if (filtered.isEmpty() && !all.isEmpty()) {
            statsTv.setText("没有匹配的应用 · 换个分类或清空搜索词试试");
        } else if (!scanning) {
            statsTv.setText(totalN + " 个应用 · 已安装 " + installedN + (homeN > 0 ? " · 已挖官网 " + homeN : ""));
        }
    }

    @Override
    public void onShow() {
        refreshLocalData();
    }

    @Override
    public void onTick(JSONObject t) {
        // 后台查找主页/GitHub：运行期间每 4 秒静默刷新一次卡片，完成后立即刷新并给出一次汇总提示（不显示过程行）
        JSONObject disc = Ui.jo(t.opt("discover"));
        boolean running = disc != null && disc.optBoolean("running", false);
        if (running && System.currentTimeMillis() - lastDiscoverRefreshMs >= 4000) {
            lastDiscoverRefreshMs = System.currentTimeMillis();
            refreshLocalData();
        }
        if (wasDiscoverRunning && !running) {
            refreshLocalData();
            if (manualDiscoverToast) {
                manualDiscoverToast = false;
                int found = disc != null ? disc.optInt("found", 0) : 0;
                if (found > 0) act.toast("链接补全完成，新找到 " + found + " 个官网 / GitHub 链接");
                else act.toast("链接补全结束，本批暂未找到更多链接");
            }
        }
        wasDiscoverRunning = running;

        // 本机应用更新检查：运行中实时显示进度横幅与「可更新 N」chip，完成后刷新持久化结果与顶部提示横幅
        JSONObject upd = Ui.jo(t.opt("local_update"));
        boolean uRunning = upd != null && upd.optBoolean("running", false);
        if (uRunning) {
            wasUpdateRunning = true;
            uBannerRunning = true;
            if (upd != null) {
                uBannerChecked = upd.optInt("checked", uBannerChecked);
                uBannerTotal = upd.optInt("total", uBannerTotal);
                updateN = upd.optInt("updates", updateN);
                uBannerSkipped = upd.optInt("skipped", uBannerSkipped);
            }
            rebuildChips();
            renderUpdateBanner();
        } else if (wasUpdateRunning && !uRunning) {
            manualUpdateToast = false;
            wasUpdateRunning = false;
            uBannerRunning = false;
            String msg = upd != null ? upd.optString("msg", "") : "";
            int cnt = upd != null ? upd.optInt("updates", 0) : 0;
            refreshLocalData();
            if (cnt == 0 && !msg.isEmpty()) {
                summaryBannerText = msg;
                summaryBannerUntilMs = System.currentTimeMillis() + 12000;
                renderUpdateBanner();
            }
        }
        if (!uRunning && updateN == 0 && summaryBannerUntilMs > 0L) {
            renderUpdateBanner();
        }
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

        labels.add("重新查找官网 / GitHub");
        actions.add(new Runnable() { @Override public void run() {
            act.toast("正在查找该应用的官网 / GitHub…");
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
        labels.add("设置官网 / GitHub");
        final String curHome = Ui.s(e, "homepage");
        actions.add(new Runnable() { @Override public void run() {
            LinearLayout lb = Ui.vBox(act);
            lb.setPadding(Ui.dp(4), Ui.dp(4), Ui.dp(4), 0);
            final EditText homeIn = Ui.input(act, "官网链接（可留空）", false);
            homeIn.setText(curHome.equals(androidDefaultHome(pkg)) ? "" : curHome);
            final EditText ghIn = Ui.input(act, "GitHub 仓库链接（可留空）", false);
            ghIn.setText(ghUrl);
            lb.addView(homeIn, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(44)));
            LinearLayout.LayoutParams glp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(44));
            glp.topMargin = Ui.dp(10);
            lb.addView(ghIn, glp);
            final AlertDialog d = Ui.alert(act)
                    .setTitle("设置官网 / GitHub")
                    .setView(lb)
                    .setNegativeButton("取消", null)
                    .setPositiveButton("保存", null)
                    .create();
            d.setOnShowListener(new DialogInterface.OnShowListener() {
                @Override public void onShow(DialogInterface dialog) {
                    d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
                    d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
                    d.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(new View.OnClickListener() {
                        @Override public void onClick(View v) {
                            String home = homeIn.getText().toString().trim();
                            String gh = ghIn.getText().toString().trim();
                            act.async("local.set_links", Ui.kv("package", pkg, "homepage", home, "github", gh), new MainActivity.Cb() {
                                @Override public void done(boolean ok, Object data, String err) {
                                    if (ok) {
                                        d.dismiss();
                                        JSONObject jo = Ui.jo(data);
                                        JSONObject listObj = jo != null ? jo.optJSONObject("list") : null;
                                        if (listObj != null) applyListData(listObj);
                                        else refreshLocalData();
                                        act.toast("已保存链接");
                                    } else {
                                        act.toast(err == null || err.isEmpty() ? "保存失败" : err);
                                    }
                                }
                            });
                        }
                    });
                }
            });
            d.show();
        }});
        // 与卡片按钮互换：原「GitHub」浏览器入口移到「更多」菜单（原 Komi Store 项的位置）
        final String homeGh = Ui.s(e, "homepage").trim();
        final String ghOpenUrl = e.optBoolean("has_gh", false) && !ghUrl.isEmpty()
                ? ghUrl
                : (homeGh.toLowerCase(java.util.Locale.US).contains("github.com/") ? homeGh : "");
        if (!ghOpenUrl.isEmpty()) {
            labels.add("打开 GitHub");
            actions.add(new Runnable() { @Override public void run() {
                act.openUrl(ghOpenUrl);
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

    private static String androidDefaultHome(String pkg) {
        return "https://play.google.com/store/apps/details?id=" + pkg.trim();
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
            // 官网本身是 GitHub（或与 GitHub 地址相同）时不重复显示「官网」，只保留 GitHub 按钮
            final boolean hasHome = e.optBoolean("has_home", false) && !homeUrl.isEmpty() && !homeOnGh && !sameAsGh;
            final String ghLink = rawHasGh ? ghUrl : (homeOnGh ? homeUrl : "");
            final boolean hasGh = !ghLink.isEmpty();
            final boolean updateAvail = installed && e.optBoolean("update_avail", false);
            final String latestVer = Ui.s(e, "latest_version").trim();
            String relUrl = Ui.s(e, "release_url").trim();
            if (relUrl.isEmpty() && ghLink.length() > 0) relUrl = ghLink.replaceAll("/+$", "") + "/releases";
            final String finalReleaseUrl = relUrl;
            final boolean canUpdateNow = updateAvail && (Ui.s(e, "apk_url").trim().length() > 0 || finalReleaseUrl.length() > 0);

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
            TextView pill = Ui.tv(act, updateAvail ? "可更新" : (installed ? "已安装" : "未安装"), 11, updateAvail ? Ui.warnFg : (installed ? Ui.text : Ui.muted), updateAvail);
            pill.setPadding(Ui.dp(8), Ui.dp(2), Ui.dp(8), Ui.dp(2));
            pill.setBackground(Ui.shape(updateAvail ? Ui.warnBg : Ui.accentBg, 10));
            if (canUpdateNow) {
                pill.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) { startUpdate(e, finalReleaseUrl); }
                });
            }
            LinearLayout.LayoutParams plp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            plp.leftMargin = Ui.dp(6);
            row1.addView(pill, plp);
            col.addView(row1);

            String kind = system ? "系统应用" : "用户应用";
            String ver = Ui.s(e, "version");
            String line2 = updateAvail
                    ? (kind + " · v" + ver + " → v" + latestVer)
                    : (installed ? (ver.length() > 0 ? kind + " · v" + ver : kind) : (kind + " · 未安装"));
            TextView sub2 = Ui.tv(act, line2, 12, updateAvail ? Ui.warnFg : Ui.text2, updateAvail);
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

            // 操作按钮同行：可更新时先放更新（有 .apk 直链直接下载安装，否则打开发布页）；有打开就显示打开；有真实官网就显示官网；有 GitHub 就显示 GitHub；最后是更多
            List<String> btnLabels = new ArrayList<>();
            List<View.OnClickListener> btnCbs = new ArrayList<>();
            if (canUpdateNow) {
                btnLabels.add("更新");
                btnCbs.add(new View.OnClickListener() {
                    @Override public void onClick(View v) { startUpdate(e, finalReleaseUrl); }
                });
            }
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
                btnLabels.add("官网");
                btnCbs.add(new View.OnClickListener() {
                    @Override public void onClick(View v) { act.openUrl(homeUrl); }
                });
            }
            if (hasGh) {
                // 原 GitHub 按钮位置改为直达 Komi Store 仓库详情（方便直接使用内置翻译）
                btnLabels.add("Komi");
                btnCbs.add(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        String repoName = parseGithubRepoName(ghLink);
                        if (repoName.length() > 0) act.openKomiGithubRepo(repoName, ghLink);
                        else act.openUrl(ghLink);
                    }
                });
            }
            btnLabels.add("更多");
            btnCbs.add(new View.OnClickListener() {
                @Override public void onClick(View v) { showMore(e); }
            });

            LinearLayout btnRow = Ui.hBox(act);
            btnRow.setGravity(Gravity.CENTER_VERTICAL);
            for (int i = 0; i < btnLabels.size(); i++) {
                String lbl = btnLabels.get(i);
                Button b = Ui.btn(act, lbl, "更新".equals(lbl) ? Ui.BTN_PRIMARY : Ui.BTN_NORMAL);
                b.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12f);
                b.setPadding(Ui.dp(3), 0, Ui.dp(3), 0);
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
