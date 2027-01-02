package com.luoronghui.armory;

import android.content.DialogInterface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.GradientDrawable;
import android.text.Editable;
import android.text.TextWatcher;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.AbsListView;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.ScrollView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.regex.Pattern;

/** Komi Store 原生页面：发现 / 排行榜 / 已安装 / 收藏 / 星标 / 仓库 + 详情与三段翻译。
 *  skillsMode = true 时作为 SKILLS（GitHub）仓库页签：模板相同，查询类型固定为 agent-skills，并用 SKILLS 专属分类。 */
public class KomiScreen extends Page {
    private static final String[] SKILL_CATEGORIES = {
        "全部", "编程开发", "智能体", "MCP 工具", "设计创意", "影音创作",
        "写作内容", "数据研究", "安全审计", "办公效率", "金融商业"
    };
    private final boolean skillsMode;
    private FrameLayout container;
    private LinearLayout mainView, chipRow, platformFilterRow, rankRow, searchRow, tokenRow, filterSearchLine, detailTopBar;
    private TextView subTv, ruleTv, tokenStateTv, emptyTv;
    private EditText searchEdit, tokenEdit;
    private Button platformChip, categoryChip, tokenToggleBtn;
    private TextView loadMoreTv;
    private View loadMoreWrap;
    private android.widget.ProgressBar listLoadingBar;
    private boolean topLoading = false;
    private long lastLoadMoreAt = 0L;
    private Button[] chartChips = new Button[3];

    private final List<JSONObject> items = new ArrayList<>();
    private final Adapter adapter = new Adapter();
    private ListView listView;

    private List<String> platforms = new ArrayList<>();
    private List<String> categories = new ArrayList<>();
    private String[] chartLabels = {"趋势", "新发布", "热门"};
    private String[] chartRules = {"", "", ""};
    private String platform = "Android";
    private String category = "全部";
    private String skillCategory = "全部";
    private int chartIdx = 0;
    private int tab = 0; // 0发现 1排行榜 2已安装 3收藏 4星标 5仓库
    private int page = 1;
    private boolean hasMore = true;
    private boolean loading = false;
    private int reqSeq = 0;
    private String committedQuery = "";
    private boolean favDirty = false;

    private static final class TabCache {
        final List<JSONObject> items = new ArrayList<>();
        int page = 1;
        boolean hasMore = true;
        boolean loaded = false;
        int scrollIndex = 0;
        String query = "";
        long savedAt = 0L;
    }
    private final Map<String, TabCache> tabCaches = new HashMap<>();

    // 详情页状态
    private LinearLayout detailBox;
    private ListView detailList;
    private JSONObject currentRepo;
    private boolean detailFaved = false;
    private JSONObject detailData;
    private int detailSeq = 0;
    private boolean showZhDesc = true, showZhRelease = true, showZhReadme = true;
    private final Set<Integer> translating = new HashSet<>();

    // 列表卡片简介译文缓存（与 kmi.json translations 同步）
    private final Map<String, String> cardTrans = new HashMap<>();
    private final Set<String> cardOrigSet = new HashSet<>();
    private final Set<String> cardTrBusy = new HashSet<>();
    // 卡片简介动态翻译队列（和头像加载一样按可见卡片触发，只翻卡片简介，不翻 Release/README）
    private final List<String[]> cardAutoQueue = new ArrayList<>();
    private final Set<String> cardAutoFailed = new HashSet<>();
    private int cardAutoInFlight = 0;

    @Override
    public void onShow() {
        // 重绑可见卡片，让每张可见卡片按开关状态动态检查/触发简介翻译
        if (adapter != null) adapter.notifyDataSetChanged();
    }

    private boolean cardAutoEnabled() {
        JSONObject s = act.settingsCache != null ? act.settingsCache.optJSONObject("settings") : null;
        return s != null && s.optBoolean("auto_translate_komi", false);
    }

    private boolean hasCardTrans(String full) {
        String zh = cardTrans.get(full);
        return zh != null && !zh.trim().isEmpty();
    }

    /** 每张可见卡片渲染时调用：开关开启且该卡片简介尚无译文、非中文时，按动态队列请求翻译 */
    private void maybeAutoTranslateCardDesc(final JSONObject r) {
        if (r == null || !cardAutoEnabled()) return;
        final String full = Ui.s(r, "full_name");
        final String desc = Ui.s(r, "description");
        if (full.isEmpty() || desc.trim().isEmpty()) return;
        if (hasCardTrans(full) || cardTrBusy.contains(full) || cardAutoFailed.contains(full)) return;
        if (hasCjk(desc) || mostlyCjk(desc)) return;
        for (String[] q : cardAutoQueue) { if (full.equals(q[0])) return; }
        cardAutoQueue.add(new String[]{full, desc});
        drainCardAutoQueue();
    }

    private void drainCardAutoQueue() {
        while (cardAutoInFlight < 3 && !cardAutoQueue.isEmpty()) {
            final String[] item = cardAutoQueue.remove(0);
            final String full = item[0], desc = item[1];
            if (!cardAutoEnabled() || hasCardTrans(full) || cardTrBusy.contains(full) || cardAutoFailed.contains(full)) continue;
            cardTrBusy.add(full);
            cardAutoInFlight++;
            act.async("komi.translate", Ui.kv("kind", 0, "key", full, "text", desc, "auto", true), new MainActivity.Cb() {
                @Override public void done(boolean ok, Object data, String err) {
                    cardAutoInFlight = Math.max(0, cardAutoInFlight - 1);
                    cardTrBusy.remove(full);
                    if (ok) {
                        JSONObject d = Ui.jo(data);
                        String zh = d != null ? Ui.s(d, "zh") : "";
                        if (zh.trim().length() > 0) {
                            cardTrans.put(full, zh);
                            cardOrigSet.remove(full);
                        } else {
                            cardAutoFailed.add(full);
                        }
                    } else {
                        cardAutoFailed.add(full);
                    }
                    if (adapter != null) adapter.notifyDataSetChanged();
                    drainCardAutoQueue();
                }
            });
        }
    }

    private void loadCardTranslations() {
        try {
            JSONObject m = act.syncData("komi.desc_translations", Ui.kv());
            if (m != null) {
                JSONArray names = m.names();
                if (names != null) {
                    for (int i = 0; i < names.length(); i++) {
                        String k = names.optString(i, "");
                        String v = m.optString(k, "");
                        if (k.length() > 0 && v.trim().length() > 0) cardTrans.put(k, v);
                    }
                }
            }
        } catch (Throwable ignored) {}
    }

    private void runCardTranslate(final String full, final String descText) {
        if (cardTrBusy.contains(full) || descText == null || descText.trim().isEmpty()) return;
        cardTrBusy.add(full);
        adapter.notifyDataSetChanged();
        act.async("komi.translate", Ui.kv("kind", 0, "key", full, "text", descText, "auto", false), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                cardTrBusy.remove(full);
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    if (d != null) {
                        String zh = Ui.s(d, "zh");
                        String msg = Ui.s(d, "message");
                        if (zh.trim().length() > 0) {
                            cardTrans.put(full, zh);
                            cardOrigSet.remove(full);
                        } else if (!d.optBoolean("skipped", false) && msg.length() > 0) {
                            act.toast(msg);
                        }
                    }
                } else {
                    act.toast(err);
                }
                adapter.notifyDataSetChanged();
            }
        });
    }

    public KomiScreen(MainActivity act) { this(act, false); }

    public KomiScreen(MainActivity act, boolean skillsMode) {
        super(act);
        this.skillsMode = skillsMode;
    }

    @Override
    public View build() {
        container = new FrameLayout(act);
        mainView = Ui.vBox(act);
        mainView.setBackgroundColor(Ui.bg);
        container.addView(mainView, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        Button refreshBtn = Ui.btn(act, "刷新", Ui.BTN_NORMAL);
        refreshBtn.setSingleLine(true);
        refreshBtn.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                tabCaches.remove(cacheKey());
                loadTab(true);
            }
        });
        mainView.addView(act.pageHeader(skillsMode ? "SKILLS" : "Komi Store", refreshBtn));

        HorizontalScrollView tabsSv = new HorizontalScrollView(act);
        tabsSv.setHorizontalScrollBarEnabled(false);
        chipRow = Ui.hBox(act);
        chipRow.setPadding(Ui.dp(12), 0, Ui.dp(8), 0);
        tabsSv.addView(chipRow);
        mainView.addView(tabsSv);

        platformFilterRow = Ui.hBox(act);
        platformFilterRow.setPadding(Ui.dp(12), 0, Ui.dp(12), 0);
        platformChip = Ui.btn(act, "平台 · Android", Ui.BTN_SUBTLE);
        categoryChip = Ui.btn(act, "分类 · 全部", Ui.BTN_SUBTLE);
        platformChip.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { showPlatformPicker(); }
        });
        categoryChip.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { showCategoryPicker(); }
        });
        LinearLayout.LayoutParams pLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        pLp.topMargin = Ui.dp(4); pLp.rightMargin = Ui.dp(6);
        platformFilterRow.addView(platformChip, pLp);
        LinearLayout.LayoutParams cLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        cLp.topMargin = Ui.dp(4);
        platformFilterRow.addView(categoryChip, cLp);
        filterSearchLine = Ui.vBox(act);
        filterSearchLine.addView(platformFilterRow, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        mainView.addView(filterSearchLine);

        rankRow = Ui.hBox(act);
        rankRow.setPadding(Ui.dp(12), 0, Ui.dp(12), 0);
        for (int i = 0; i < 3; i++) {
            final int idx = i;
            Button b = Ui.btn(act, chartLabels[i], Ui.BTN_NORMAL);
            b.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (chartIdx == idx) return;
                    saveCurrentCache(false);
                    chartIdx = idx;
                    refreshTabView();
                }
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            if (i > 0) lp.leftMargin = Ui.dp(6);
            rankRow.addView(b, lp);
            chartChips[i] = b;
        }
        mainView.addView(rankRow);
        ruleTv = Ui.tv(act, "", 11.5f, Ui.muted, false);
        ruleTv.setPadding(Ui.dp(14), 0, Ui.dp(14), Ui.dp(2));
        mainView.addView(ruleTv);

        searchRow = Ui.hBox(act);
        searchRow.setGravity(Gravity.CENTER_VERTICAL);
        searchRow.setPadding(Ui.dp(12), 0, Ui.dp(12), 0);
        searchEdit = Ui.input(act, skillsMode ? "搜索 agent-skills 仓库关键词" : "搜索仓库名或关键词", false);
        int initSH = Ui.dp(Ui.isLandscape(act) ? 36 : 40);
        LinearLayout.LayoutParams seLp0 = new LinearLayout.LayoutParams(0, initSH, 1f);
        searchRow.addView(searchEdit, seLp0);
        Button searchClear = Ui.clearBtn(searchEdit);
        Ui.oneLine(searchClear);
        LinearLayout.LayoutParams sclp = new LinearLayout.LayoutParams(Ui.dp(34), initSH);
        sclp.leftMargin = Ui.dp(6);
        searchRow.addView(searchClear, sclp);
        Button searchBtn = Ui.btn(act, "搜索", Ui.BTN_NORMAL);
        Ui.oneLine(searchBtn);
        searchBtn.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                Ui.hideKeyboard(act, searchEdit);
                submitSearchFromBox();
            }
        });
        // 键盘「搜索」键 / 回车直接搜索（与点搜索按钮一致）
        Ui.searchAction(searchEdit, new Runnable() {
            @Override public void run() { submitSearchFromBox(); }
        });
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(Ui.dp(74), initSH);
        slp.leftMargin = Ui.dp(8);
        searchRow.addView(searchBtn, slp);
        filterSearchLine.addView(searchRow, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        tokenRow = Ui.hBox(act);
        tokenRow.setPadding(Ui.dp(12), Ui.dp(2), Ui.dp(12), Ui.dp(2));
        tokenStateTv = Ui.tv(act, "", 12, Ui.muted, false);
        tokenRow.addView(tokenStateTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        tokenToggleBtn = Ui.btn(act, "更换令牌", Ui.BTN_NORMAL);
        tokenToggleBtn.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) { showTokenDialog(); }
        });
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tokenRow.addView(tokenToggleBtn, tlp);
        // GitHub 令牌状态/更换入口统一收敛到「设置 → Komi」，列表顶部不再常驻显示
        tokenRow.setVisibility(View.GONE);

        subTv = Ui.tv(act, "", 12, Ui.muted, false);
        subTv.setPadding(Ui.dp(14), 0, Ui.dp(14), Ui.dp(4));
        // 平台与分类已在筛选按钮上展示，不再显示重复的摘要行
        subTv.setVisibility(View.GONE);

        listLoadingBar = new android.widget.ProgressBar(act, null, android.R.attr.progressBarStyleHorizontal);
        listLoadingBar.setIndeterminate(true);
        try {
            listLoadingBar.setIndeterminateTintList(android.content.res.ColorStateList.valueOf(Ui.accent));
        } catch (Throwable ignored) {}
        listLoadingBar.setVisibility(View.GONE);
        mainView.addView(listLoadingBar, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(3)));

        FrameLayout listWrap = new FrameLayout(act);
        listView = new ListView(act);
        listView.setDivider(null);
        listView.setDividerHeight(0);
        listView.setSelector(android.R.color.transparent);
        listView.setClipToPadding(false);
        listView.setPadding(0, Ui.dp(2), 0, Ui.dp(4));
        // 底部仅在加载下一页时短暂显示轻量提示文字，不再放「加载更多」按钮，滚动到底自动加载
        android.widget.FrameLayout footerBox = new android.widget.FrameLayout(act);
        footerBox.setPadding(Ui.dp(12), 0, Ui.dp(12), Ui.dp(2));
        loadMoreWrap = footerBox;
        loadMoreWrap.setVisibility(View.GONE);
        listView.addFooterView(footerBox, null, false);
        listWrap.addView(listView, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        emptyTv = Ui.tv(act, "加载中", 13.5f, Ui.muted, false);
        emptyTv.setGravity(Gravity.CENTER);
        emptyTv.setClickable(false);
        listWrap.addView(emptyTv, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        mainView.addView(listWrap, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        loadMoreTv = Ui.tv(act, "正在加载更多…", 12, Ui.muted, false);
        loadMoreTv.setGravity(Gravity.CENTER);
        footerBox.addView(loadMoreTv, new android.widget.FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(26)));
        listView.setAdapter(adapter);
        listView.setOnScrollListener(new AbsListView.OnScrollListener() {
            @Override public void onScrollStateChanged(AbsListView view, int scrollState) {}
            @Override public void onScroll(AbsListView view, int firstVisibleItem, int visibleItemCount, int totalItemCount) {
                maybeAutoLoadMore(firstVisibleItem, visibleItemCount, totalItemCount);
            }
        });

        applyKomiOrientation();
        loadFiltersThenInitial();
        this.view = container;
        return container;
    }

    private void loadFiltersThenInitial() {
        act.async("komi.filters", Ui.kv(), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    if (d != null) {
                        platforms = Ui.strList(d.optJSONArray("platforms"));
                        categories = Ui.strList(d.optJSONArray("categories"));
                        JSONArray charts = d.optJSONArray("charts");
                        if (charts != null && charts.length() >= 3) {
                            for (int i = 0; i < 3; i++) {
                                JSONObject c = charts.optJSONObject(i);
                                if (c != null) {
                                    chartLabels[i] = Ui.s(c, "label", chartLabels[i]);
                                    chartRules[i] = Ui.s(c, "rule");
                                }
                            }
                        }
                        String defPlat = Ui.s(d, "default_platform");
                        boolean found = false;
                        for (String p : platforms) if (p.equalsIgnoreCase(defPlat) || p.equalsIgnoreCase(defPlat + "")) { platform = p; found = true; break; }
                        if (!found && !platforms.contains("Android") && platforms.size() > 0) platform = platforms.get(0);
                        else if (!found && platforms.contains("Android")) platform = "Android";
                        if (platforms.isEmpty()) { platforms.add("全部"); platforms.add("Android"); }
                        if (categories.isEmpty()) categories.add("全部");
                    }
                }
                loadTab(true);
            }
        });
        if (platforms.isEmpty()) { platforms.add("全部"); platforms.add("Android"); platforms.add("Windows"); platforms.add("macOS"); platforms.add("Linux"); }
        if (categories.isEmpty()) categories.add("全部");
    }

    private void applyKomiOrientation() {
        if (mainView == null || filterSearchLine == null) return;
        boolean land = Ui.isLandscape(act);
        filterSearchLine.setOrientation(land ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        LinearLayout.LayoutParams pfLp = new LinearLayout.LayoutParams(land ? 0 : ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, land ? 1f : 0f);
        if (land) pfLp.gravity = Gravity.CENTER_VERTICAL;
        platformFilterRow.setLayoutParams(pfLp);
        platformFilterRow.setPadding(Ui.dp(land ? 10 : 12), 0, Ui.dp(land ? 4 : 12), 0);

        LinearLayout.LayoutParams srLp = new LinearLayout.LayoutParams(land ? 0 : ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, land ? 1.15f : 0f);
        if (land) { srLp.gravity = Gravity.CENTER_VERTICAL; srLp.topMargin = Ui.dp(2); srLp.bottomMargin = Ui.dp(2); }
        searchRow.setLayoutParams(srLp);
        searchRow.setPadding(Ui.dp(land ? 4 : 12), Ui.dp(0), Ui.dp(land ? 10 : 12), Ui.dp(land ? 2 : 0));

        LinearLayout.LayoutParams pchipLp = (LinearLayout.LayoutParams) platformChip.getLayoutParams();
        pchipLp.height = Ui.dp(land ? 34 : 38); pchipLp.topMargin = Ui.dp(land ? 2 : 4);
        platformChip.setLayoutParams(pchipLp); platformChip.setMinHeight(Ui.dp(land ? 34 : 38)); Ui.oneLine(platformChip);
        platformChip.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, land ? 12.5f : 13);

        LinearLayout.LayoutParams cchipLp = (LinearLayout.LayoutParams) categoryChip.getLayoutParams();
        cchipLp.height = Ui.dp(land ? 34 : 38); cchipLp.topMargin = Ui.dp(land ? 2 : 4);
        categoryChip.setLayoutParams(cchipLp); categoryChip.setMinHeight(Ui.dp(land ? 34 : 38)); Ui.oneLine(categoryChip);
        categoryChip.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, land ? 12.5f : 13);

        int sh = Ui.dp(land ? 36 : 40);
        LinearLayout.LayoutParams seLp = (LinearLayout.LayoutParams) searchEdit.getLayoutParams();
        seLp.height = sh; seLp.topMargin = 0; seLp.bottomMargin = 0;
        searchEdit.setLayoutParams(seLp);
        searchEdit.setMinHeight(sh); searchEdit.setMinimumHeight(sh);
        searchEdit.setPadding(Ui.dp(10), Ui.dp(4), Ui.dp(10), Ui.dp(4));
        View sb = searchRow.getChildAt(searchRow.getChildCount() - 1);
        if (sb instanceof Button) {
            Button b = (Button) sb;
            Ui.oneLine(b); b.setMinHeight(sh); b.setMinimumHeight(sh);
            LinearLayout.LayoutParams blp = (LinearLayout.LayoutParams) b.getLayoutParams();
            blp.height = sh; blp.topMargin = 0; blp.bottomMargin = 0; blp.width = Ui.dp(74);
            b.setLayoutParams(blp);
        }
        applyDetailTopBarMetrics();
        updateChrome();
    }

    private void applyDetailTopBarMetrics() {
        if (detailTopBar == null) return;
        boolean land = Ui.isLandscape(act);
        detailTopBar.setPadding(Ui.dp(10), Ui.dp(land ? 3 : 8), Ui.dp(12), Ui.dp(land ? 2 : 6));
        for (int i = 0; i < detailTopBar.getChildCount(); i++) {
            View ch = detailTopBar.getChildAt(i);
            if (ch instanceof Button) {
                ViewGroup.LayoutParams lp = ch.getLayoutParams();
                lp.height = Ui.dp(land ? 34 : 36); ch.setLayoutParams(lp);
                ((Button) ch).setMinHeight(Ui.dp(land ? 32 : 36)); ((Button) ch).setMinimumHeight(Ui.dp(land ? 32 : 36));
            }
        }
    }

    @Override
    public void onOrientationChanged() {
        applyKomiOrientation();
        adapter.notifyDataSetChanged();
        detailAdapter.notifyDataSetChanged();
    }

    private void rebuildTabChips() {
        chipRow.removeAllViews();
        String[] names = {"发现", "排行榜", "已安装", "收藏", "星标", "仓库"};
        for (int i = 0; i < names.length; i++) {
            final int idx = i;
            TextView c = Ui.chip(act, names[i], tab == i);
            c.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (tab == idx) return;
                    saveCurrentCache(false);
                    tab = idx;
                    refreshTabView(); // 切页签优先命中内存缓存，不重新联网拉取
                }
            });
            chipRow.addView(c);
        }
    }

    /** 按搜索框当前关键词提交搜索（点「搜索」按钮或按键盘搜索 / 回车共用）。 */
    private void submitSearchFromBox() {
        if (searchEdit == null) return;
        String q = searchEdit.getText().toString().trim();
        if (tab == 0 && q.equals(committedQuery)
                && (skillsMode ? skillCategory.equals("全部") : category.equals("全部"))) return; // 相同搜索不重复拉取
        saveCurrentCache(false);
        category = "全部";
        skillCategory = "全部";
        committedQuery = q;
        tab = 0;
        tabCaches.remove(cacheKey()); // 主动搜索视为重新搜索
        loadTab(true);
        updateChrome();
    }

    private void updateChrome() {
        rebuildTabChips();
        // SKILLS（GitHub）仓库固定按 topic:agent-skills 查询，不显示平台筛选，改显示 SKILLS 专属分类（发现 / 排行榜均生效）
        platformFilterRow.setVisibility(tab == 0 || tab == 1 ? View.VISIBLE : View.GONE);
        platformChip.setVisibility(skillsMode ? View.GONE : View.VISIBLE);
        categoryChip.setVisibility(skillsMode ? (tab == 0 || tab == 1 ? View.VISIBLE : View.GONE)
                : (tab == 0 ? View.VISIBLE : View.GONE));
        platformChip.setText("平台 · " + platform + " ▾");
        categoryChip.setText("分类 · " + (skillsMode ? skillCategory : category) + " ▾");
        rankRow.setVisibility(tab == 1 ? View.VISIBLE : View.GONE);
        ruleTv.setVisibility(tab == 1 && !Ui.isLandscape(act) ? View.VISIBLE : View.GONE);
        if (tab == 1 && chartIdx < chartRules.length) ruleTv.setText(chartRules[chartIdx]);
        for (int i = 0; i < chartChips.length; i++) {
            chartChips[i].setBackground(Ui.pressableBg(i == chartIdx ? Ui.accentBg : Ui.card, i == chartIdx ? Ui.borderStrong : Ui.border, 8));
            chartChips[i].setTypeface(i == chartIdx ? android.graphics.Typeface.DEFAULT_BOLD : android.graphics.Typeface.DEFAULT);
        }
        searchRow.setVisibility(tab == 0 ? View.VISIBLE : View.GONE);
        if (filterSearchLine != null) {
            filterSearchLine.setVisibility((platformFilterRow.getVisibility() == View.VISIBLE || searchRow.getVisibility() == View.VISIBLE) ? View.VISIBLE : View.GONE);
        }

        tokenRow.setVisibility(View.GONE);
        subTv.setVisibility(View.GONE);
        if (listLoadingBar != null) listLoadingBar.setVisibility(topLoading ? View.VISIBLE : View.GONE);
        updateFooter();
    }

    private boolean canPaginate() {
        return tab == 0 || tab == 1 || tab == 4 || tab == 5;
    }

    private void updateFooter() {
        if (loadMoreWrap == null) return;
        boolean show = loading && !topLoading && !items.isEmpty() && canPaginate();
        loadMoreWrap.setVisibility(show ? View.VISIBLE : View.GONE);
    }

    private void maybeAutoLoadMore(int firstVisibleItem, int visibleItemCount, int totalItemCount) {
        if (!canPaginate() || !hasMore || loading || items.isEmpty() || visibleItemCount <= 0) return;
        if (detailBox != null && detailBox.getVisibility() == View.VISIBLE) return;
        if (totalItemCount > 0 && firstVisibleItem + visibleItemCount >= totalItemCount - 2) {
            long now = System.currentTimeMillis();
            if (now - lastLoadMoreAt < 900L) return;
            lastLoadMoreAt = now;
            loadTab(false);
        }
    }

    private void showPlatformPicker() {
        if (platforms.isEmpty()) return;
        int checked = Math.max(0, platforms.indexOf(platform));
        Ui.pickOne(act, "选择平台", platforms, checked, new DialogInterface.OnClickListener() {
            @Override public void onClick(DialogInterface dialog, int which) {
                if (which < 0 || which >= platforms.size()) return;
                String np = platforms.get(which);
                if (np.equals(platform)) return;
                saveCurrentCache(false);
                platform = np;
                // 与原版一致：排行榜切平台留在排行榜，其他页签回发现
                if (tab != 1) tab = 0;
                refreshTabView();
            }
        });
    }

    private void showCategoryPicker() {
        List<String> opts = skillsMode ? java.util.Arrays.asList(SKILL_CATEGORIES) : categories;
        if (opts.isEmpty()) return;
        String cur = skillsMode ? skillCategory : category;
        int checked = Math.max(0, opts.indexOf(cur));
        Ui.pickOne(act, "选择分类", opts, checked, new DialogInterface.OnClickListener() {
            @Override public void onClick(DialogInterface dialog, int which) {
                if (which < 0 || which >= opts.size()) return;
                String nc = opts.get(which);
                if (nc.equals(cur)) return;
                saveCurrentCache(false);
                if (skillsMode) {
                    skillCategory = nc; // SKILLS 分类在发现与排行榜均生效
                } else {
                    category = nc;
                    tab = 0; // 与原版一致：切分类回发现
                }
                refreshTabView();
            }
        });
    }

    private void showTokenDialog() {
        LinearLayout box = Ui.vBox(act);
        box.setPadding(Ui.dp(18), Ui.dp(2), Ui.dp(18), Ui.dp(2));
        final Ui.PassField tokenPass = new Ui.PassField(act, "ghp_… GitHub Personal Access Token");
        box.addView(tokenPass.row);
        TextView tip = Ui.tv(act, "令牌仅保存在本机设置中，用于提高 GitHub API 限额与读取星标/仓库列表。", 12, Ui.muted, false);
        box.addView(tip);

        final android.app.AlertDialog d = Ui.alert(act).setTitle("GitHub 令牌").setView(box)
                .setNegativeButton("取消", null).setPositiveButton("保存", null).create();
        d.setOnShowListener(new DialogInterface.OnShowListener() {
            @Override public void onShow(DialogInterface dialog) {
                d.getButton(android.app.AlertDialog.BUTTON_POSITIVE).setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        String t = tokenPass.text().trim();
                        if (t.isEmpty()) { act.toast("令牌不能为空"); return; }
                        JSONObject env = act.sync("komi.save_token", Ui.kv("token", t));
                        if (env.optBoolean("ok", false)) {
                            act.settingsCache = act.syncData("settings.get", Ui.kv());
                            act.toast("已保存 GitHub 令牌");
                            Ui.hideKeyboard(act, tokenPass.edit);
                            d.dismiss();
                            tabCaches.clear();
                            updateChrome();
                            loadTab(true);
                        } else act.toast(env.optString("error", "保存失败"));
                    }
                });
                d.getButton(android.app.AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
                d.getButton(android.app.AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
            }
        });
        d.show();
    }

    private String cacheKey() {
        JSONObject so = act.settingsCache != null ? act.settingsCache.optJSONObject("settings") : null;
        String tok = (so != null && so.optString("github_token", "").trim().length() > 0) ? "t1" : "t0";
        if (tab == 0) return "0|" + (skillsMode ? "skills" : platform) + "|" + (skillsMode ? skillCategory : category) + "|" + committedQuery;
        if (tab == 1) return "1|" + chartLabels[chartIdx] + "|" + (skillsMode ? "skills" : platform) + "|" + (skillsMode ? skillCategory : "");
        if (tab == 4 || tab == 5) return tab + "|" + tok;
        return String.valueOf(tab);
    }

    private void saveCurrentCache(boolean markLoaded) {
        if (items == null) return;
        String key = cacheKey();
        TabCache c = tabCaches.get(key);
        if (c == null) { c = new TabCache(); tabCaches.put(key, c); }
        c.items.clear();
        c.items.addAll(items);
        c.page = page;
        c.hasMore = hasMore;
        if (markLoaded) c.loaded = true;
        if (listView != null) c.scrollIndex = Math.max(0, listView.getFirstVisiblePosition());
        c.query = committedQuery;
        c.savedAt = System.currentTimeMillis();
        trimCaches();
    }

    private void trimCaches() {
        while (tabCaches.size() > 12) {
            String oldestKey = null;
            long oldest = Long.MAX_VALUE;
            String cur = cacheKey();
            for (Map.Entry<String, TabCache> e : tabCaches.entrySet()) {
                if (e.getKey().equals(cur)) continue;
                if (e.getValue().savedAt < oldest) { oldest = e.getValue().savedAt; oldestKey = e.getKey(); }
            }
            if (oldestKey == null) break;
            tabCaches.remove(oldestKey);
        }
    }

    /** 切页签/筛选时调用：命中内存缓存则原样恢复列表和滚动位置（不发网络请求），未命中才联网拉取。 */
    private void refreshTabView() {
        reqSeq++;
        rebuildTabChips();
        updateChrome();
        final String key = cacheKey();
        if (tab == 2 || tab == 3) {
            loadLocalLists(false); // 本地收藏/已安装只读本地文件，不联网
            TabCache lc = tabCaches.get(key);
            if (lc != null && listView != null) {
                final int pos = Math.max(0, lc.scrollIndex);
                listView.post(new Runnable() { @Override public void run() { listView.setSelection(pos); } });
            }
            return;
        }
        TabCache c = tabCaches.get(key);
        if (c != null && c.loaded) {
            loading = false;
            topLoading = false;
            items.clear();
            items.addAll(c.items);
            page = c.page;
            hasMore = c.hasMore;
            committedQuery = c.query;
            searchEdit.setText(committedQuery);
            adapter.notifyDataSetChanged();
            emptyTv.setVisibility(items.isEmpty() ? View.VISIBLE : View.GONE);
            if (items.isEmpty()) emptyTv.setText("该条件下暂无结果，点右上角「刷新」重新获取");
            updateChrome();
            final int pos = Math.max(0, c.scrollIndex);
            if (listView != null) {
                listView.post(new Runnable() { @Override public void run() { listView.setSelection(pos); } });
            }
            return;
        }
        loadTab(true);
    }

    private void loadLocalLists(boolean preserveScroll) {
        final int oldPos = preserveScroll && listView != null ? listView.getFirstVisiblePosition() : 0;
        topLoading = false;
        loading = true;
        JSONObject d = act.syncData("komi.local_lists", Ui.kv());
        items.clear();
        if (d != null) {
            JSONArray arr = d.optJSONArray(tab == 3 ? "favorites" : "installed");
            if (arr != null) for (int i = 0; i < arr.length(); i++) {
                JSONObject o = arr.optJSONObject(i);
                if (o != null) items.add(o);
            }
        }
        hasMore = false;
        loading = false;
        adapter.notifyDataSetChanged();
        emptyTv.setVisibility(items.isEmpty() ? View.VISIBLE : View.GONE);
        emptyTv.setText(tab == 3 ? "还没有收藏的仓库\n在详情页点击「☆ 收藏」即可加入" : "还没有通过 Komi Store 安装的记录");
        updateChrome();
        if (preserveScroll && listView != null) {
            final int pos = oldPos;
            listView.post(new Runnable() { @Override public void run() { listView.setSelection(pos); } });
        }
        saveCurrentCache(true);
        favDirty = false;
    }

    private static String repoDedupKey(JSONObject r) {
        String k = Ui.s(r, "full_name");
        if (k.length() == 0) k = Ui.s(r, "html_url");
        if (k.length() == 0) k = Ui.s(r, "name");
        return k;
    }

    private void loadTab(boolean reset) {
        if (!reset && (!hasMore || loading || !canPaginate())) return;
        if (reset) { page = 1; hasMore = true; }
        final int req = ++reqSeq;
        if (tab == 2 || tab == 3) {
            loadLocalLists(false);
            return;
        }

        // 固定本次请求对应的缓存 key 与筛选快照，回调即使切了页也能写回对应缓存
        final String reqKey = cacheKey();
        final String reqQuery = committedQuery;
        final int reqPage = reset ? 1 : (page + 1);
        loading = true;
        if (reset) {
            // 已有旧列表时保留旧结果，只在顶部显示加载条，等新结果回来再整体替换，避免搜索 / 筛选时白屏
            topLoading = !items.isEmpty();
            if (!topLoading) {
                items.clear();
                adapter.notifyDataSetChanged();
            }
        } else {
            topLoading = false;
        }
        updateChrome();
        if (items.isEmpty()) {
            emptyTv.setVisibility(View.VISIBLE);
            emptyTv.setText("正在加载仓库列表…");
        } else {
            emptyTv.setVisibility(View.GONE);
        }

        JSONObject args;
        String action;
        String kindArg = skillsMode ? "agent-skills" : "";
        if (tab == 0) {
            action = "komi.feed";
            args = Ui.kv("platform", platform, "category", category, "skillCategory", skillCategory, "query", reqQuery, "page", reqPage, "kind", kindArg);
        } else if (tab == 1) {
            action = "komi.rank";
            args = Ui.kv("chart", chartLabels[chartIdx], "platform", platform, "skillCategory", skillCategory, "page", reqPage, "kind", kindArg);
        } else {
            action = "komi.user";
            args = Ui.kv("kind", tab == 5 ? "repos" : "starred", "page", reqPage);
        }

        act.async(action, args, new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                // 写入 reqKey 对应的独立缓存
                TabCache rc = tabCaches.get(reqKey);
                if (rc == null) { rc = new TabCache(); tabCaches.put(reqKey, rc); }
                if (reset) rc.items.clear();
                if (ok) {
                    Set<String> seen = new HashSet<>();
                    for (JSONObject o : rc.items) {
                        String k = repoDedupKey(o);
                        if (k.length() > 0) seen.add(k);
                    }
                    JSONObject d = Ui.jo(data);
                    JSONArray repos = d != null ? d.optJSONArray("repos") : null;
                    int rawCount = repos != null ? repos.length() : 0;
                    int addedNow = 0;
                    if (repos != null) for (int i = 0; i < repos.length(); i++) {
                        JSONObject r = repos.optJSONObject(i);
                        if (r == null) continue;
                        String k = repoDedupKey(r);
                        if (k.length() > 0) {
                            if (seen.contains(k)) continue;
                            seen.add(k);
                        }
                        rc.items.add(r);
                        addedNow++;
                    }
                    // 返回空页或整页都是重复项时停止继续自动加载，避免死循环
                    rc.hasMore = d != null && d.optBoolean("has_more", false) && rawCount > 0 && addedNow > 0;
                    rc.page = reqPage;
                } else if (reset) {
                    rc.hasMore = false;
                }
                rc.query = reqQuery;
                rc.loaded = true;
                rc.savedAt = System.currentTimeMillis();

                boolean stillHere = (req == reqSeq && reqKey.equals(cacheKey()));
                if (stillHere) {
                    loading = false;
                    topLoading = false;
                    items.clear();
                    items.addAll(rc.items);
                    hasMore = rc.hasMore;
                    page = rc.page;
                    emptyTv.setVisibility(items.isEmpty() ? View.VISIBLE : View.GONE);
                    if (items.isEmpty()) {
                        emptyTv.setText(ok
                                ? (skillsMode ? "暂无仓库结果，可更换关键词试试" : "暂无仓库结果，可尝试切换平台/分类或更换关键词")
                                : (err.length() > 0 ? err : "加载失败，点右上角「刷新」重试"));
                    }
                    if (!ok && (reset || items.isEmpty())) act.toast(err);
                    loadCardTranslations();
                    adapter.notifyDataSetChanged();
                    updateChrome();
                    if (!ok) lastLoadMoreAt = System.currentTimeMillis();
                }
                trimCaches();
            }
        });
    }

    public void openGithubRepo(String fullName, String htmlUrl) {
        if (fullName == null || fullName.trim().isEmpty()) return;
        String clean = fullName.trim();
        String name = clean.contains("/") ? clean.substring(clean.lastIndexOf('/') + 1) : clean;
        String url = (htmlUrl == null || htmlUrl.trim().isEmpty()) ? ("https://github.com/" + clean) : htmlUrl.trim();
        JSONObject pseudo = Ui.kv("full_name", clean, "name", name, "description", "", "html_url", url, "stars", 0);
        openRepo(pseudo);
        // 外部跳入时补拉仓库真实简介 / 星数，填进详情概览卡，并让「自动翻译简介」拿到真实英文简介
        act.async("komi.repo_info", Ui.kv("full_name", clean), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (!ok || currentRepo == null || detailBox == null) return;
                if (!clean.equals(Ui.s(currentRepo, "full_name"))) return;
                JSONObject info = Ui.jo(data);
                if (info == null) return;
                String desc = Ui.s(info, "description");
                if (!desc.isEmpty()) Ui.put(currentRepo, "description", desc);
                Ui.put(currentRepo, "stars", info.optLong("stars", 0));
                if (!Ui.s(info, "html_url").isEmpty()) Ui.put(currentRepo, "html_url", Ui.s(info, "html_url"));
                if (detailData != null && detailBox.getVisibility() == View.VISIBLE) {
                    renderDetailContentPreservingScroll();
                    maybeAutoTranslate();
                }
            }
        });
    }
    // ---------------- Detail ----------------
    private Button refreshDetailBtn;

    public void openRepo(JSONObject repo) { openRepo(repo, false); }

    public void openRepo(final JSONObject repo, final boolean force) {
        if (repo == null) return;
        if (repo.optBoolean("installed_only", false) && Ui.s(repo, "full_name").isEmpty()) return;
        boolean hasExistingForSame = currentRepo != null && detailData != null
                && Ui.s(repo, "full_name").equals(Ui.s(currentRepo, "full_name"));
        currentRepo = repo;
        if (!force || !hasExistingForSame) detailData = null;
        detailFaved = isFaved(Ui.s(repo, "full_name"));
        translating.clear();
        final int seq = ++detailSeq;
        final String full = Ui.s(repo, "full_name");
        if (full.isEmpty()) { act.toast("该条目没有仓库名"); return; }

        if (detailBox == null) {
            detailBox = Ui.vBox(act);
            detailBox.setBackgroundColor(Ui.bg);
            LinearLayout topBar = Ui.hBox(act);
            detailTopBar = topBar;
            applyDetailTopBarMetrics();
            topBar.setGravity(Gravity.CENTER_VERTICAL);
            Button backBtn = Ui.btn(act, "← 返回列表", Ui.BTN_NORMAL);
            backBtn.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
            Ui.oneLine(backBtn);
            backBtn.setMinHeight(Ui.dp(36)); backBtn.setMinimumHeight(Ui.dp(36));
            backBtn.setOnClickListener(new View.OnClickListener() { @Override public void onClick(View v) { closeDetail(); } });
            topBar.addView(backBtn, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, Ui.dp(36)));
            TextView crumb = Ui.tv(act, "  仓库详情", 12.5f, Ui.muted, false);
            Ui.oneLine(crumb);
            topBar.addView(crumb, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            refreshDetailBtn = Ui.btn(act, "刷新", Ui.BTN_NORMAL);
            refreshDetailBtn.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
            Ui.oneLine(refreshDetailBtn);
            refreshDetailBtn.setMinHeight(Ui.dp(36)); refreshDetailBtn.setMinimumHeight(Ui.dp(36));
            refreshDetailBtn.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) { if (currentRepo != null) openRepo(currentRepo, true); }
            });
            topBar.addView(refreshDetailBtn, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, Ui.dp(36)));
            Button jobsBtn = act.taskButton();
            jobsBtn.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
            Ui.oneLine(jobsBtn);
            jobsBtn.setMinHeight(Ui.dp(36)); jobsBtn.setMinimumHeight(Ui.dp(36));
            LinearLayout.LayoutParams jblp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, Ui.dp(36));
            jblp.leftMargin = Ui.dp(6);
            topBar.addView(jobsBtn, jblp);
            detailBox.addView(topBar);

            detailList = new ListView(act);
            detailList.setBackgroundColor(Ui.bg);
            detailList.setDivider(new ColorDrawable(android.graphics.Color.TRANSPARENT));
            detailList.setDividerHeight(0);
            detailList.setSelector(new ColorDrawable(android.graphics.Color.TRANSPARENT));
            detailList.setClipToPadding(false);
            detailList.setPadding(0, Ui.dp(4), 0, Ui.dp(14));
            detailList.setAdapter(detailAdapter);
            detailBox.addView(detailList, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
            container.addView(detailBox, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        }
        dlPlat = "Android";
        mainView.setVisibility(View.GONE);
        detailBox.setVisibility(View.VISIBLE);
        if (detailData == null) {
            renderDetailLoading(full);
            detailList.setSelection(0);
        } else {
            if (refreshDetailBtn != null) { refreshDetailBtn.setText("刷新中…"); refreshDetailBtn.setEnabled(false); }
            act.toast("正在刷新仓库详情…");
        }
        Ui.hideKeyboard(act, searchEdit);

        act.async("komi.detail", Ui.kv("full_name", full, "force", force), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (refreshDetailBtn != null) { refreshDetailBtn.setText("刷新"); refreshDetailBtn.setEnabled(true); }
                if (seq != detailSeq || detailBox == null || detailBox.getVisibility() != View.VISIBLE) return;
                if (ok) {
                    detailData = Ui.jo(data);
                    if (detailData != null) {
                        showZhDesc = Ui.s(detailData, "desc_zh").trim().length() > 0;
                        showZhRelease = Ui.s(detailData, "release_zh").trim().length() > 0;
                        showZhReadme = Ui.s(detailData, "readme_zh").trim().length() > 0;
                    }
                    renderDetailContent();
                    if (force) {
                        if (detailData != null && detailData.optBoolean("refresh_failed", false)) act.toast("刷新失败，已显示上次缓存的内容");
                        else act.toast("已刷新仓库详情");
                    }
                    maybeAutoTranslate();
                } else {
                    if (detailData != null) { act.toast("刷新失败：" + err); renderDetailContent(); }
                    else renderDetailError(err);
                }
            }
        });
    }

    // ---------------- 详情页：统一由 ListView 列表渲染 ----------------
    // 行类型：概要卡(含简介) -> 下载头部(平台筛选) -> ★推荐卡 / 资产列表行 -> Release 头部 -> Release 正文列表行 -> README 头部 -> README 正文列表行
    private static final int T_INFO = 0, T_DL_HEAD = 1, T_PICK = 2, T_ASSET = 3, T_NOTE = 4,
            T_REL_HEAD = 5, T_README_CARD = 6, T_BODY = 7, T_LOADING = 8, T_ERR = 9, T_REL_SCROLL = 10;
    private static final int F_FIRST = 1, F_LAST = 2, F_HEADING = 4, F_ATTACH = 8;

    private static final class DRow {
        int type, flags;
        String s1 = "", s2 = "";
        JSONObject obj;
        DRow(int t) { type = t; }
    }

    private final List<DRow> dRows = new ArrayList<>();
    private final List<String> dlPlatLabels = new ArrayList<>();
    private final List<String> dlPlatKeys = new ArrayList<>();
    private String dlPlat = "Android";
    private final DetailAdapter detailAdapter = new DetailAdapter();

    private LinearLayout outerWrap(int l, int t, int r, int b) {
        LinearLayout w = Ui.vBox(act);
        w.setPadding(Ui.dp(l), Ui.dp(t), Ui.dp(r), Ui.dp(b));
        return w;
    }

    private GradientDrawable cornerBg(float rTop, float rBottom, int color) {
        GradientDrawable g = new GradientDrawable();
        g.setColor(color);
        float a = Ui.dp(rTop), b = Ui.dp(rBottom);
        g.setCornerRadii(new float[]{a, a, a, a, b, b, b, b});
        return g;
    }

    private Button dBtn(String label, View.OnClickListener cb) {
        Button b = Ui.btn(act, label, Ui.BTN_NORMAL);
        b.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
        Ui.oneLine(b);
        b.setPadding(Ui.dp(6), Ui.dp(2), Ui.dp(6), Ui.dp(2));
        int h = Ui.dp(Ui.isLandscape(act) ? 32 : 36);
        b.setMinHeight(h); b.setMinimumHeight(h);
        if (cb != null) b.setOnClickListener(cb);
        return b;
    }

    /// 原文是否以中文为主：先剥离代码块、行内代码、URL 与 HTML 标签，汉字 ≥8 且占剩余非空白字符 ≥12%
    private static boolean mostlyCjk(String s) {
        if (s == null || s.trim().isEmpty()) return false;
        StringBuilder cleaned = new StringBuilder(Math.min(s.length(), 40000));
        boolean inFence = false;
        String[] lines = s.split("\n", -1);
        for (String line : lines) {
            String t = line.replaceFirst("^\\s+", "");
            if (t.startsWith("```") || t.startsWith("~~~")) {
                inFence = !inFence;
                continue;
            }
            if (inFence) continue;
            int i = 0, n = line.length();
            while (i < n) {
                char c = line.charAt(i);
                if (c == '`') {
                    i++;
                    while (i < n && line.charAt(i) != '`') i++;
                    i++;
                    continue;
                }
                if (c == '<' && i + 1 < n) {
                    char p = line.charAt(i + 1);
                    if ((p >= 'a' && p <= 'z') || (p >= 'A' && p <= 'Z') || p == '/' || p == '!') {
                        i += 2;
                        while (i < n && line.charAt(i) != '>') i++;
                        i++;
                        continue;
                    }
                }
                if (c == 'h' && (line.startsWith("http://", i) || line.startsWith("https://", i))) {
                    i += 5;
                    while (i < n) {
                        char c2 = line.charAt(i);
                        if (Character.isWhitespace(c2) || c2 == ')' || c2 == ']' || c2 == '<' || c2 == '>') break;
                        i++;
                    }
                    continue;
                }
                cleaned.append(c);
                i++;
            }
            cleaned.append('\n');
        }
        int cjk = 0, total = 0;
        for (int i = 0; i < cleaned.length(); i++) {
            char ch = cleaned.charAt(i);
            if (Character.isWhitespace(ch)) continue;
            total++;
            if (ch >= '\u4e00' && ch <= '\u9fff') cjk++;
        }
        return (cjk >= 8 && cjk * 25 >= total * 3) || (cjk >= 500 && cjk * 100 >= total * 6);
    }

    private LinearLayout dBtnRow(Button... btns) {
        boolean land = Ui.isLandscape(act);
        LinearLayout r = Ui.hBox(act);
        r.setGravity(Gravity.CENTER_VERTICAL);
        for (Button b : btns) {
            if (b == null) continue;
            LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(0, Ui.dp(land ? 32 : 38), 1f);
            if (r.getChildCount() > 0) p.leftMargin = Ui.dp(7);
            r.addView(b, p);
        }
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(land ? 34 : 38));
        lp.topMargin = Ui.dp(8);
        r.setLayoutParams(lp);
        return r;
    }

    private TextView pill(String text) {
        TextView t = Ui.tv(act, text, 10.5f, Ui.text, true);
        Ui.oneLine(t);
        t.setPadding(Ui.dp(6), Ui.dp(2), Ui.dp(6), Ui.dp(2));
        t.setBackground(Ui.shape(Ui.accentBg, 5));
        LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        p.rightMargin = Ui.dp(7);
        t.setLayoutParams(p);
        return t;
    }

    private void renderDetailLoading(String full) {
        dRows.clear();
        DRow r = new DRow(T_LOADING); r.s1 = full; dRows.add(r);
        detailAdapter.notifyDataSetChanged();
    }

    private void renderDetailError(String err) {
        dRows.clear();
        DRow r = new DRow(T_ERR); r.s1 = err == null ? "加载失败" : err; dRows.add(r);
        detailAdapter.notifyDataSetChanged();
    }

    private void renderDetailContent() {
        buildDetailRows();
        detailAdapter.notifyDataSetChanged();
    }

    private void renderDetailContentPreservingScroll() {
        if (detailList == null) return;
        final int pos = detailList.getFirstVisiblePosition();
        View v = detailList.getChildAt(0);
        final int top = v != null ? v.getTop() : 0;
        buildDetailRows();
        detailAdapter.notifyDataSetChanged();
        detailList.post(new Runnable() { @Override public void run() { if (detailList != null) detailList.setSelectionFromTop(pos, top); } });
    }

    private void closeDetail() {
        detailSeq++;
        if (detailBox != null) detailBox.setVisibility(View.GONE);
        if (mainView != null) mainView.setVisibility(View.VISIBLE);
        if (tab == 3 && favDirty) loadLocalLists(true);
    }

    private static boolean hasCjk(String s) {
        if (s == null) return false;
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c >= 0x4E00 && c <= 0x9FFF) return true;
        }
        return false;
    }

    private void maybeAutoTranslate() {
        if (detailData == null || currentRepo == null) return;
        JSONObject s = act.settingsCache != null ? act.settingsCache.optJSONObject("settings") : null;
        if (s == null || !s.optBoolean("auto_translate_komi", false)) return;
        String full = Ui.s(currentRepo, "full_name");
        String desc = Ui.s(currentRepo, "description");
        if (desc.isEmpty()) desc = Ui.s(detailData, "description");
        if (Ui.s(detailData, "desc_zh").isEmpty() && !desc.trim().isEmpty() && !hasCjk(desc)) {
            runTranslate(0, full, desc, true);
        }
        // 「自动翻译」只自动翻译简介：Release 与 README 均不自动后台翻译，由用户点击对应「翻译」按钮手动触发
    }

    private void runTranslate(final int kind, final String key, final String text, final boolean auto) {
        if (text == null || text.trim().isEmpty()) {
            if (!auto) act.toast("没有可翻译的内容");
            return;
        }
        if (translating.contains(kind)) {
            if (!auto) act.toast("正在翻译中，请稍候…");
            return;
        }
        translating.add(kind);
        if (!auto) act.toast(kind == 1 ? "正在翻译 README，完成后自动显示中文…" : "正在翻译…");
        if (!auto || detailData != null) renderDetailContentPreservingScroll();
        act.async("komi.translate", Ui.kv("kind", kind, "key", key, "text", text, "auto", auto), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                translating.remove(kind);
                if (ok && detailData != null) {
                    JSONObject d = Ui.jo(data);
                    boolean applied = false;
                    if (d != null) {
                        boolean skipped = d.optBoolean("skipped", false);
                        String zh = Ui.s(d, "zh");
                        if (!skipped && zh.length() > 0) {
                            if (kind == 0) { Ui.put(detailData, "desc_zh", zh); showZhDesc = true; cardTrans.put(key, zh); cardOrigSet.remove(key); adapter.notifyDataSetChanged(); }
                            else if (kind == 1) { Ui.put(detailData, "readme_zh", zh); showZhReadme = true; }
                            else if (kind == 2) { Ui.put(detailData, "release_zh", zh); showZhRelease = true; }
                            applied = true;
                            if (!auto) act.toast(kind == 1 ? "README 翻译完成" : "翻译完成");
                        }
                        if (!applied && !auto) {
                            String msg = Ui.s(d, "message");
                            act.toast(msg.isEmpty() ? "没有可显示的新译文" : msg);
                        }
                    } else if (!auto) {
                        act.toast("翻译返回异常，请稍后重试");
                    }
                    renderDetailContentPreservingScroll();
                } else if (!auto) {
                    act.toast(err == null || err.trim().isEmpty() ? "翻译失败，请稍后重试" : err);
                    renderDetailContentPreservingScroll();
                }
            }
        });
    }

    private void buildDetailRows() {
        dRows.clear();
        if (currentRepo == null || detailData == null) return;
        final JSONObject rel = Ui.jo(detailData.opt("release"));
        final String curPlat = "Android";

        dRows.add(new DRow(T_INFO));

        if (!skillsMode) {
        // ---------- 下载列表数据与平台筛选 ----------
        List<JSONObject> allAssets = new ArrayList<>();
        if (rel != null) {
            JSONArray arr = rel.optJSONArray("assets");
            if (arr != null) for (int i = 0; i < arr.length(); i++) {
                JSONObject o = arr.optJSONObject(i);
                if (o != null) allAssets.add(o);
            }
        }
        final String[] platOrder = {"全部", "Android", "Windows", "macOS", "Linux", "源码", "其他"};
        int[] cnts = new int[platOrder.length];
        for (JSONObject a : allAssets) {
            String nm = Ui.s(a, "name");
            if (isAuxAsset(nm)) continue;
            cnts[0]++;
            String ap = assetPlatform(nm);
            for (int k = 1; k < platOrder.length; k++) if (platOrder[k].equals(ap)) { cnts[k]++; break; }
        }
        if (!"全部".equals(dlPlat)) {
            int selIdx = -1;
            for (int k = 1; k < platOrder.length; k++) if (platOrder[k].equals(dlPlat)) selIdx = k;
            if (selIdx >= 0 && cnts[selIdx] == 0) {
                int fb = -1;
                if (cnts[1] > 0) fb = 1;
                else for (int k = 1; k < platOrder.length; k++) if (cnts[k] > 0) { fb = k; break; }
                dlPlat = fb >= 0 ? platOrder[fb] : "全部";
            }
        }
        dlPlatLabels.clear(); dlPlatKeys.clear();
        for (int k = 0; k < platOrder.length; k++) {
            dlPlatLabels.add(platOrder[k] + " " + cnts[k]);
            dlPlatKeys.add(platOrder[k]);
        }

        List<JSONObject> filtered = new ArrayList<>();
        for (JSONObject a : allAssets) {
            String nm = Ui.s(a, "name");
            if (isAuxAsset(nm)) continue;
            if ("全部".equals(dlPlat) || dlPlat.equals(assetPlatform(nm))) filtered.add(a);
        }
        JSONObject pick = "全部".equals(dlPlat) ? null : recommendIn(filtered, dlPlat);

        DRow dlh = new DRow(T_DL_HEAD);
        dlh.s1 = dlPlat;
        dlh.flags = cnts[1] > 0 ? 1 : 0;
        dRows.add(dlh);

        if (allAssets.isEmpty()) {
            DRow n = new DRow(T_NOTE);
            n.s1 = rel == null ? "该仓库还没有发布任何 Release，可在下方查看最新 Release 或 GitHub 主页。" : "该 Release 没有提供安装包资产。";
            n.flags = F_ATTACH;
            dRows.add(n);
        } else if (filtered.isEmpty()) {
            DRow n = new DRow(T_NOTE);
            n.s1 = "该分类下没有可下载的资产。";
            n.flags = F_ATTACH;
            dRows.add(n);
        } else {
            if (pick != null) { DRow pr = new DRow(T_PICK); pr.obj = pick; dRows.add(pr); }
            for (JSONObject a : filtered) {
                if (a == pick) continue;
                DRow ar = new DRow(T_ASSET); ar.obj = a; dRows.add(ar);
            }
        }

        } // SKILLS 详情页不提供下载 / 安装

        // ---------- 最新 Release（SKILLS 也展示版本、日期、说明与翻译，仅不显示下载 / 安装资产） ----------
        DRow rhRow = new DRow(T_REL_HEAD);
        rhRow.flags = rel != null ? 1 : 0;
        dRows.add(rhRow);
        if (rel != null) {
            String relZh = Ui.s(detailData, "release_zh");
            String relBody = Ui.s(rel, "body");
            String relText = (showZhRelease && !relZh.isEmpty()) ? relZh : relBody;
            DRow rb = new DRow(T_REL_SCROLL);
            rb.s1 = relText;
            dRows.add(rb);
        }

        // ---------- README（普通卡片正文，不拆列表行） ----------
        String readmeOrig = detailData.optString("readme", "");
        if ("null".equals(readmeOrig)) readmeOrig = "";
        String readmeZh = Ui.s(detailData, "readme_zh");
        String readmeText = (showZhReadme && !readmeZh.isEmpty()) ? readmeZh : readmeOrig;
        DRow mhRow = new DRow(T_README_CARD);
        mhRow.s1 = previewPlainText(readmeText);
        dRows.add(mhRow);
    }

    /** README 纯文本预览：与 Windows md_preview_readme 一致，不限 420 行（正文直接平铺在详情页外层滚动中）。 */
    private static String previewPlainText(String md) {
        List<String[]> lines = mdPreviewLines(md, true);
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < lines.size(); i++) {
            if (i > 0) sb.append('\n');
            sb.append(lines.get(i)[0]);
        }
        return sb.toString().trim();
    }

    private void appendBodyRows(String md, String emptyMsg) {
        List<String[]> lines = mdPreviewLines(md);
        if (lines.isEmpty()) {
            DRow n = new DRow(T_NOTE); n.s1 = emptyMsg; n.flags = F_ATTACH;
            dRows.add(n);
            return;
        }
        for (int i = 0; i < lines.size(); i++) {
            String txt = lines.get(i)[0];
            boolean head = "1".equals(lines.get(i)[1]);
            DRow br = new DRow(T_BODY);
            br.s1 = txt;
            if (i == 0) br.flags |= F_FIRST;
            if (i == lines.size() - 1) br.flags |= F_LAST;
            if (head) br.flags |= F_HEADING;
            dRows.add(br);
        }
    }

    /** 与 Windows md_preview 对齐：去 HTML 标签、图片行、链接语法，还原 HTML 实体，Release 默认限制 420 行预览。 */
    private static List<String[]> mdPreviewLines(String rawMd) {
        return mdPreviewLines(rawMd, false);
    }

    private static List<String[]> mdPreviewLines(String rawMd, boolean unlimited) {
        List<String[]> out = new ArrayList<>();
        if (rawMd == null) return out;
        String md = rawMd.replace("&#10;", "\n").replace("&#x0a;", "\n").replace("&#xA;", "\n")
                .replace("&nbsp;", " ").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"");
        String[] rawLines = md.split("\n", -1);
        int blank = 0;
        for (String line : rawLines) {
            String t = line.trim();
            if (t.startsWith("![") || t.startsWith("[![") || t.startsWith("<img") || t.startsWith("<p align")
                    || t.startsWith("</") || t.startsWith("<div") || t.startsWith("<a ")) continue;
            String noTag = stripHtmlTags(t);
            boolean heading = noTag.trim().startsWith("#");
            String clean = mdPlain(noTag);
            if (clean.isEmpty() || clean.equals(".") || clean.equals(":") || clean.equals("-") || clean.equals("·") || clean.equals("•")) {
                blank++;
                if (blank <= 1 && !out.isEmpty() && !out.get(out.size() - 1)[0].isEmpty()) {
                    out.add(new String[]{"", "0"});
                }
                continue;
            }
            blank = 0;
            if (heading && !out.isEmpty() && !out.get(out.size() - 1)[0].isEmpty()) out.add(new String[]{"", "0"});
            out.add(new String[]{clean, heading ? "1" : "0"});
            if (heading) out.add(new String[]{"", "0"});
            if (!unlimited && out.size() > 420) {
                out.add(new String[]{"…（内容较长，仅预览前 420 行，完整内容请查看原文）", "0"});
                break;
            }
        }
        while (!out.isEmpty() && out.get(0)[0].isEmpty()) out.remove(0);
        while (!out.isEmpty() && out.get(out.size() - 1)[0].isEmpty()) out.remove(out.size() - 1);
        return out;
    }

    private static String stripHtmlTags(String s) {
        StringBuilder sb = new StringBuilder();
        boolean inTag = false;
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            if (c == '<') inTag = true;
            else if (c == '>') inTag = false;
            else if (!inTag) sb.append(c);
        }
        return sb.toString().trim();
    }

    private static String mdPlain(String s) {
        String t = s.trim();
        while (t.startsWith("#")) t = t.substring(1).trim();
        t = t.replace("**", "").replace("__", "").replace("`", "");
        int guard = 0;
        while (guard++ < 200) {
            int a = t.indexOf('[');
            if (a < 0) break;
            int b = t.indexOf("](", a);
            if (b < 0) break;
            int c = t.indexOf(')', b);
            if (c < 0) break;
            String label = t.substring(a + 1, b);
            t = t.substring(0, a) + label + t.substring(c + 1);
        }
        return t.trim();
    }

    // ---------- 平台判定与推荐（完整对齐原版 AssetPlatform / AssetArchitectureMatcher / AssetSelector） ----------
    private static final int ARCH_FOREIGN = -2;
    private static final int ARCH_UNIVERSAL_MATCH = -1;
    private static final int ARCH_X86_64 = 0;
    private static final int ARCH_X86 = 1;
    private static final int ARCH_AARCH64 = 2;
    private static final int ARCH_ARM = 3;
    private static final int ARCH_UNKNOWN = 4;

    private static final Pattern RE_ALPINE_APK = Pattern.compile("(?i)(^|[^a-z0-9])(alpine3\\.\\d+|alpine[-_](?:3\\.\\d+[-_])?(?:aarch64|x86_64|armv7)|linux|amd64|386|armhf|armel|armv7l|armv6l|arm32|riscv64|riscv|s390x|ppc64le|ppc64|powerpc|mips64|mips|loong64|loongarch|sparc64|sparc)([^a-z0-9]|$)");
    private static final Pattern RE_CAMEL = Pattern.compile("(?<=[a-z0-9])(?=[A-Z])");
    private static final Pattern RE_BOX_ROOT = Pattern.compile("(?i)(^|[^a-z0-9])[a-z0-9]*box(?:64|86)[a-z0-9]*(?=[^a-z0-9]|$)");
    private static final Pattern RE_ZERO_X = Pattern.compile("0x[a-z0-9]+");
    private static final Pattern RE_LONG_HEX = Pattern.compile("[0-9a-f]{16,}");
    private static final Pattern RE_X86_64_ABI = tailTokenRegex("x86[_-]64", "amd64", "x64");
    private static final Pattern RE_AARCH64_ABI = tailTokenRegex("aarch64", "arm64-v8a", "arm64v8a", "arm64v8", "arm64", "armv8a", "armv8l", "armv8", "arm-v8", "v8a");
    private static final Pattern RE_X86_HIGH_ABI = tailTokenRegex("i386", "i586", "i686");
    private static final Pattern RE_ARM_HIGH_ABI = tailTokenRegex("armv7l", "armv7a", "armv7", "arm-v7", "armv6l", "armv6", "arm32v7", "arm32", "v7a");
    private static final Pattern RE_X86_LOW_ABI = tokenRegex("ia32", "x86");
    private static final Pattern RE_GO386 = tokenRegex("386");
    private static final Pattern RE_ARM_LOW_ABI = tokenRegex("armeabi-v7a", "armeabi", "armhf", "armel", "arm");
    private static final Pattern RE_UNIVERSAL = tokenRegex("universal", "noarch", "fat", "all[-_.\\s()+]+arch");
    private static final Pattern RE_UNIVERSAL2 = tokenRegex("universal2");
    private static final Pattern RE_FOREIGN = tokenRegex("riscv64", "riscv", "ppc64le", "ppc64", "powerpc", "ppc", "s390x", "loong64", "loongarch", "mips64", "mips", "sparc64", "sparc");
    private static final Pattern RE_WIN64 = tokenRegex("win64");
    private static final Pattern RE_WIN32 = tokenRegex("win32");
    private static final Pattern RE_FLAVOR_DEBUG = tokenRegex("debug", "dbg", "profile");
    private static final Pattern RE_FLAVOR_UNSTABLE = tokenRegex("nightly", "canary", "snapshot");
    private static final Pattern RE_FLAVOR_PRE = Pattern.compile("(^|[^a-z0-9])(alpha|beta|rc|preview|pre)[-_.]?\\d*([^a-z0-9]|$)");
    private static final Pattern RE_SYMBOL_CLI = Pattern.compile("(?:symbols|cli)");
    private static final Pattern RE_MOBILE = tokenRegex("mobile");
    private static final Pattern RE_SPECIAL_FORM = tokenRegex("android-tv", "androidtv", "leanback", "tv", "wear", "watch", "automotive");

    private static Pattern tokenRegex(String... tokens) {
        return Pattern.compile("(^|[^a-z0-9])(?:" + TextUtils.join("|", tokens) + ")(?=[^a-z0-9]|$)");
    }

    private static Pattern tailTokenRegex(String... tokens) {
        return Pattern.compile("(^|[^a-z0-9]|[a-z]+)(?:" + TextUtils.join("|", tokens) + ")(?=[^a-z0-9]|$)");
    }

    private static boolean isAuxAsset(String raw) {
        String n = raw.toLowerCase(java.util.Locale.US);
        return n.endsWith(".sha256") || n.endsWith(".sha512") || n.endsWith(".sig") || n.endsWith(".asc")
                || n.endsWith(".txt") || n.endsWith(".blockmap") || n.endsWith(".yml") || n.endsWith(".yaml")
                || n.endsWith(".json") || n.endsWith(".md5");
    }

    /** Alpine Linux 的 .apk 不是 Android 包。 */
    private static boolean isAndroidApk(String raw) {
        String lower = raw.toLowerCase(java.util.Locale.US);
        return lower.endsWith(".apk") && !RE_ALPINE_APK.matcher(lower).find();
    }

    private static int fromAbi(String raw) {
        String s = raw == null ? "" : raw.trim().toLowerCase(java.util.Locale.US);
        switch (s) {
            case "arm64-v8a": case "aarch64": case "arm64": case "arm-v8a": return ARCH_AARCH64;
            case "armeabi-v7a": case "armeabi": case "armv7": case "armv7a": case "armv7l": case "arm": case "arm32": return ARCH_ARM;
            case "x86_64": case "x86-64": case "amd64": case "x64": return ARCH_X86_64;
            case "x86": case "i386": case "i486": case "i586": case "i686": return ARCH_X86;
            default: return ARCH_UNKNOWN;
        }
    }

    private static String normalizeAssetName(String assetName) {
        String camel = RE_CAMEL.matcher(assetName).replaceAll("-").toLowerCase(java.util.Locale.US).replace('_', '-');
        String s = RE_BOX_ROOT.matcher(camel).replaceAll(" ");
        s = RE_ZERO_X.matcher(s).replaceAll(" ");
        return RE_LONG_HEX.matcher(s).replaceAll(" ");
    }

    private static boolean isUniversalMacBuild(String normalized) {
        return RE_UNIVERSAL2.matcher(normalized).find()
                || (RE_X86_64_ABI.matcher(normalized).find() && RE_AARCH64_ABI.matcher(normalized).find());
    }

    private static String collectHighAbi(String remaining, Pattern re, int arch, Set<Integer> into) {
        if (!re.matcher(remaining).find()) return remaining;
        into.add(arch);
        return re.matcher(remaining).replaceAll(" ");
    }

    /** 返回 ARCH_FOREIGN / ARCH_UNIVERSAL_MATCH / 具体架构常量；对齐原版 AssetArchitectureMatcher.matchArchitecture。 */
    private static int matchArchitecture(String assetName) {
        String lower = assetName.toLowerCase(java.util.Locale.US).replace('_', '-');
        switch (lower) {
            case "bravemonox64.apk": return ARCH_X86_64;
            case "bravemonox86.apk": return ARCH_X86;
            case "bravemonoarm.apk": return ARCH_ARM;
            case "bravemonoarm64.apk": return ARCH_AARCH64;
            case "bravearm64universal.apk": return ARCH_AARCH64;
            default: break;
        }
        boolean macInstaller = lower.endsWith(".dmg") || lower.endsWith(".pkg");
        String normalized = normalizeAssetName(assetName);
        if (macInstaller && isUniversalMacBuild(normalized)) return ARCH_UNIVERSAL_MATCH;
        Set<Integer> abis = new HashSet<>();
        String remaining = normalized;
        remaining = collectHighAbi(remaining, RE_X86_64_ABI, ARCH_X86_64, abis);
        remaining = collectHighAbi(remaining, RE_AARCH64_ABI, ARCH_AARCH64, abis);
        remaining = collectHighAbi(remaining, RE_X86_HIGH_ABI, ARCH_X86, abis);
        remaining = collectHighAbi(remaining, RE_ARM_HIGH_ABI, ARCH_ARM, abis);
        if (RE_X86_LOW_ABI.matcher(remaining).find() || (!macInstaller && RE_GO386.matcher(remaining).find())) abis.add(ARCH_X86);
        if (RE_ARM_LOW_ABI.matcher(remaining).find()) abis.add(ARCH_ARM);
        if (RE_UNIVERSAL.matcher(normalized).find()) return ARCH_UNIVERSAL_MATCH;
        if (abis.size() == 1) return abis.iterator().next();
        if (abis.size() > 1) return ARCH_UNIVERSAL_MATCH;
        boolean win64 = RE_WIN64.matcher(normalized).find();
        boolean win32 = RE_WIN32.matcher(normalized).find();
        if (win64 && !win32) return ARCH_X86_64;
        if (win32 && !win64) return ARCH_X86;
        if (win64 && win32) return ARCH_UNIVERSAL_MATCH;
        if (RE_FOREIGN.matcher(normalized).find()) return ARCH_FOREIGN;
        return ARCH_UNIVERSAL_MATCH;
    }

    private static boolean isArchCompatible(String assetName, int deviceArch) {
        int m = matchArchitecture(assetName);
        if (m == ARCH_UNIVERSAL_MATCH) return true;
        if (m == ARCH_FOREIGN) return false;
        if (deviceArch == ARCH_UNKNOWN) return true;
        if (deviceArch == ARCH_X86_64) return m == ARCH_X86_64 || m == ARCH_X86;
        if (deviceArch == ARCH_AARCH64) return m == ARCH_AARCH64 || m == ARCH_ARM;
        return m == deviceArch;
    }

    private static int archRank(String assetName, int deviceArch) {
        int m = matchArchitecture(assetName);
        if (m == ARCH_UNIVERSAL_MATCH) return 2;
        if (m == ARCH_FOREIGN) return 0;
        if (m == deviceArch) return 3;
        if ((deviceArch == ARCH_AARCH64 && m == ARCH_ARM) || (deviceArch == ARCH_X86_64 && m == ARCH_X86)) return 1;
        return 0;
    }

    private static int flavorRank(String assetName) {
        String name = assetName.toLowerCase(java.util.Locale.US);
        if (RE_FLAVOR_DEBUG.matcher(name).find()) return 0;
        if (RE_FLAVOR_UNSTABLE.matcher(name).find()) return 1;
        if (RE_FLAVOR_PRE.matcher(name).find()) return 2;
        return 3;
    }

    private static int deviceVariantRank(String assetName) {
        String name = assetName.toLowerCase(java.util.Locale.US);
        if (!name.endsWith(".apk")) return 1;
        if (name.equals("bravemonoarm64.apk")) return 0;
        if (RE_MOBILE.matcher(name).find()) return 2;
        if (RE_SPECIAL_FORM.matcher(name).find()) return 0;
        return 1;
    }

    private static int extRankBy(String name, String[] priority) {
        String n = name.toLowerCase(java.util.Locale.US);
        for (int i = 0; i < priority.length; i++) {
            if (n.endsWith(priority[i])) return priority.length - i;
        }
        return -1;
    }

    private static String assetPlatform(String raw) {
        String n = raw.toLowerCase(java.util.Locale.US);
        boolean isSrc = n.startsWith("source code") || n.contains("sourcecode") || n.contains("source-code")
                || n.contains("source_code") || (n.endsWith(".zip") && n.contains("source"))
                || (n.endsWith(".tar.gz") && n.contains("source")) || (n.endsWith(".tgz") && n.contains("source"))
                || (n.endsWith(".tar.xz") && n.contains("source")) || (n.endsWith(".tar.bz2") && n.contains("source"));
        if (isSrc) return "源码";
        if (n.endsWith(".apk")) return isAndroidApk(raw) ? "Android" : "Linux";
        if (n.endsWith(".ipa")) return "其他";
        if (n.endsWith(".msi") || n.endsWith(".exe") || n.endsWith(".msixbundle") || n.endsWith(".msix")) return "Windows";
        if (n.endsWith(".dmg") || n.endsWith(".pkg")) return "macOS";
        boolean rpmOk = n.endsWith(".rpm") && !n.endsWith(".src.rpm") && !n.endsWith(".nosrc.rpm");
        if (n.endsWith(".deb") || n.endsWith(".appimage") || n.endsWith(".pkg.tar.zst") || rpmOk
                || n.endsWith(".snap") || n.endsWith(".flatpakref")) return "Linux";
        return "其他";
    }

    private static List<Integer> deviceSupportedArchs() {
        List<Integer> out = new ArrayList<>();
        try {
            String[] abis = android.os.Build.SUPPORTED_ABIS;
            if (abis != null) {
                for (String abi : abis) {
                    int a = fromAbi(abi);
                    if (a != ARCH_UNKNOWN) out.add(a);
                }
            }
        } catch (Throwable ignored) {}
        return out;
    }

    private static boolean androidInstallable(String name, List<Integer> supported) {
        if (!isAndroidApk(name)) return false;
        int m = matchArchitecture(name);
        if (m == ARCH_UNIVERSAL_MATCH) return true;
        if (m == ARCH_FOREIGN) return false;
        return supported.isEmpty() || supported.contains(m);
    }

    private static int cmpDescInt(int a, int b) {
        return Integer.compare(b, a);
    }

    private static JSONObject betterOf(JSONObject cur, JSONObject cand, int cmp) {
        return cur == null || cmp < 0 ? cand : cur;
    }

    /** 按设备实际支持的 ABI 过滤并按原版排序选 Android APK。 */
    private static JSONObject pickAndroid(List<JSONObject> assets) {
        List<Integer> supported = deviceSupportedArchs();
        int preferred = supported.isEmpty() ? ARCH_UNKNOWN : supported.get(0);
        JSONObject best = null;
        for (JSONObject a : assets) {
            String name = Ui.s(a, "name");
            if (isAuxAsset(name) || !androidInstallable(name, supported)) continue;
            long size = a.optLong("size", 0L);
            int cmp = 0;
            if (best != null) {
                String bn = Ui.s(best, "name");
                long bs = best.optLong("size", 0L);
                cmp = cmpDescInt(flavorRank(name), flavorRank(bn));
                if (cmp == 0) cmp = cmpDescInt(archRank(name, preferred), archRank(bn, preferred));
                if (cmp == 0) cmp = cmpDescInt(deviceVariantRank(name), deviceVariantRank(bn));
                if (cmp == 0) cmp = Long.compare(bs, size);
                if (cmp == 0) cmp = name.toLowerCase(java.util.Locale.US).compareTo(bn.toLowerCase(java.util.Locale.US));
            }
            best = betterOf(best, a, cmp);
        }
        return best;
    }

    private static int windowsExtRank(String name) {
        String n = name.toLowerCase(java.util.Locale.US);
        int rank;
        if (n.endsWith(".exe")) rank = (n.contains("setup") || n.contains("install")) ? 5 : 4;
        else if (n.endsWith(".msi") || n.endsWith(".msix") || n.endsWith(".msixbundle")) rank = 3;
        else if (n.endsWith(".zip")) rank = 1;
        else if (n.endsWith(".7z")) rank = 0;
        else rank = -1;
        if (rank >= 0 && n.contains("portable")) rank -= 2;
        return rank;
    }

    /** Windows 推荐：保留 Setup exe 优先于 MSI 的偏好，同时按版本通道 / 架构 / 形态 / 大小排序。 */
    private static JSONObject pickWindows(List<JSONObject> assets) {
        List<JSONObject> candidates = new ArrayList<>();
        List<JSONObject> compatible = new ArrayList<>();
        for (JSONObject a : assets) {
            String name = Ui.s(a, "name");
            if (isAuxAsset(name)) continue;
            String n = name.toLowerCase(java.util.Locale.US);
            if (!(n.endsWith(".exe") || n.endsWith(".msi") || n.endsWith(".msix") || n.endsWith(".msixbundle")
                    || n.endsWith(".zip") || n.endsWith(".7z"))) continue;
            candidates.add(a);
            if (isArchCompatible(name, ARCH_X86_64)) compatible.add(a);
        }
        List<JSONObject> pool = compatible.isEmpty() ? candidates : compatible;
        JSONObject best = null;
        for (JSONObject a : pool) {
            String name = Ui.s(a, "name");
            long size = a.optLong("size", 0L);
            int cmp = 0;
            if (best != null) {
                String bn = Ui.s(best, "name");
                long bs = best.optLong("size", 0L);
                cmp = cmpDescInt(windowsExtRank(name), windowsExtRank(bn));
                if (cmp == 0) {
                    int fa = RE_SYMBOL_CLI.matcher(name.toLowerCase(java.util.Locale.US)).find() ? 0 : flavorRank(name);
                    int fb = RE_SYMBOL_CLI.matcher(bn.toLowerCase(java.util.Locale.US)).find() ? 0 : flavorRank(bn);
                    cmp = cmpDescInt(fa, fb);
                }
                if (cmp == 0) cmp = cmpDescInt(archRank(name, ARCH_X86_64), archRank(bn, ARCH_X86_64));
                if (cmp == 0) cmp = cmpDescInt(deviceVariantRank(name), deviceVariantRank(bn));
                if (cmp == 0) cmp = Long.compare(bs, size);
                if (cmp == 0) cmp = name.toLowerCase(java.util.Locale.US).compareTo(bn.toLowerCase(java.util.Locale.US));
            }
            best = betterOf(best, a, cmp);
        }
        return best;
    }

    private static JSONObject recommendGeneric(List<JSONObject> list, String plat, String[] priority) {
        List<JSONObject> pool = new ArrayList<>();
        for (JSONObject a : list) {
            String name = Ui.s(a, "name");
            if (!isAuxAsset(name) && plat.equals(assetPlatform(name))) pool.add(a);
        }
        JSONObject best = null;
        for (JSONObject a : pool) {
            String name = Ui.s(a, "name");
            long size = a.optLong("size", 0L);
            int cmp = 0;
            if (best != null) {
                String bn = Ui.s(best, "name");
                long bs = best.optLong("size", 0L);
                cmp = cmpDescInt(extRankBy(name, priority), extRankBy(bn, priority));
                if (cmp == 0) cmp = cmpDescInt(flavorRank(name), flavorRank(bn));
                if (cmp == 0) cmp = cmpDescInt(archRank(name, ARCH_X86_64), archRank(bn, ARCH_X86_64));
                if (cmp == 0) cmp = cmpDescInt(deviceVariantRank(name), deviceVariantRank(bn));
                if (cmp == 0) cmp = Long.compare(bs, size);
                if (cmp == 0) cmp = name.toLowerCase(java.util.Locale.US).compareTo(bn.toLowerCase(java.util.Locale.US));
            }
            best = betterOf(best, a, cmp);
        }
        return best;
    }

    private static JSONObject recommendIn(List<JSONObject> list, String plat) {
        if ("Android".equals(plat)) return pickAndroid(list);
        if ("Windows".equals(plat)) return pickWindows(list);
        if ("macOS".equals(plat)) return recommendGeneric(list, plat, new String[]{".dmg", ".pkg"});
        if ("Linux".equals(plat)) return recommendGeneric(list, plat, new String[]{".appimage", ".deb", ".rpm", ".pkg.tar.zst", ".snap", ".flatpakref"});
        for (JSONObject a : list) {
            if (!isAuxAsset(Ui.s(a, "name")) && plat.equals(assetPlatform(Ui.s(a, "name")))) return a;
        }
        return null;
    }

    private boolean canInstallAsset(JSONObject a) {
        if (a == null) return false;
        String n = Ui.s(a, "name");
        return "Android".equals(assetPlatform(n)) && n.toLowerCase(java.util.Locale.US).endsWith(".apk");
    }

    private LinearLayout assetBtnRow(final JSONObject a) {
        final String url = Ui.s(a, "url");
        final String name = Ui.s(a, "name");
        Button dlBtn = dBtn("下载", new View.OnClickListener() {
            @Override public void onClick(View v) { downloadAsset(a, false); }
        });
        Button cpBtn = dBtn("复制链接", new View.OnClickListener() {
            @Override public void onClick(View v) {
                Ui.copyToClipboard(act, url);
                act.toast("已复制下载链接：" + (name.length() > 36 ? name.substring(0, 36) + "…" : name));
            }
        });
        if (canInstallAsset(a)) {
            Button instBtn = dBtn("安装", new View.OnClickListener() {
                @Override public void onClick(View v) { downloadAsset(a, true); }
            });
            return dBtnRow(instBtn, dlBtn, cpBtn);
        }
        return dBtnRow(dlBtn, cpBtn);
    }

    /** 对齐 Windows：installAfter=true 传仓库 meta 下载并安装并记入已安装；false 仅下载保存到公共下载目录不自动安装。 */
    private void downloadAsset(final JSONObject a, final boolean installAfter) {
        final String name = Ui.s(a, "name"), url = Ui.s(a, "url");
        if (url.isEmpty()) { act.toast("该资产缺少下载地址"); return; }
        // 车机上 canRequestPackageInstalls 常误报 false：不预拦下载，完成后直接唤起系统安装器，失败再引导授权
        final JSONObject args = Ui.kv("name", name, "url", url);
        if (installAfter && currentRepo != null) {
            JSONObject rel = detailData != null ? Ui.jo(detailData.opt("release")) : null;
            String ver = rel != null ? Ui.s(rel, "ver", Ui.s(rel, "tag")) : "";
            Ui.put(args, "full", Ui.s(currentRepo, "full_name"));
            Ui.put(args, "repo_name", Ui.s(currentRepo, "name", Ui.s(currentRepo, "full_name")));
            Ui.put(args, "version", ver);
        }
        act.async("task.add_asset", args, new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    act.toast(installAfter ? "已加入下载任务，完成后自动安装" : "已开始下载，保存到下载目录");
                    act.showJobs();
                } else {
                    if (err != null && act.handleDupError(err)) {
                        // 重复下载：已弹「继续下载 / 重新下载 / 跳至任务 / 取消」选择窗
                    } else if (installAfter && (err.contains("安装") || !act.hasInstallPermission())) showInstallPermDialog(err, a);
                    else act.toast(err);
                }
            }
        });
    }

    private void showInstallPermDialog(String err, final JSONObject asset) {
        android.app.AlertDialog.Builder b = Ui.alert(act)
                .setTitle("需要安装应用权限")
                .setMessage(err)
                .setNegativeButton("取消", null)
                .setPositiveButton("去授权", new DialogInterface.OnClickListener() {
                    @Override public void onClick(DialogInterface dialog, int which) { act.requestInstallPermission(); }
                });
        if (asset != null) {
            b.setNeutralButton("仅下载", new DialogInterface.OnClickListener() {
                @Override public void onClick(DialogInterface dialog, int which) { downloadAsset(asset, false); }
            });
        }
        android.app.AlertDialog d = b.create();
        d.show();
        d.getButton(android.app.AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
        d.getButton(android.app.AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
        if (d.getButton(android.app.AlertDialog.BUTTON_NEUTRAL) != null) d.getButton(android.app.AlertDialog.BUTTON_NEUTRAL).setTextColor(Ui.text);
    }

    private final class DetailAdapter extends BaseAdapter {
        @Override public int getCount() { return dRows.size(); }
        @Override public Object getItem(int position) { return dRows.get(position); }
        @Override public long getItemId(int position) { return position; }

        @Override public View getView(int position, View convertView, ViewGroup parent) {
            DRow row = dRows.get(position);
            switch (row.type) {
                case T_INFO: return buildInfoRow();
                case T_DL_HEAD: return buildDlHeadRow();
                case T_PICK: return buildAssetCard(row.obj, true);
                case T_ASSET: return buildAssetCard(row.obj, false);
                case T_NOTE: return buildNoteRow(row);
                case T_REL_HEAD: return buildRelHeadRow();
                case T_README_CARD: return buildReadmeCardRow(row);
                case T_REL_SCROLL: return buildRelScrollRow(row);
                case T_BODY: return buildBodyRow(row);
                case T_ERR: return buildErrRow(row.s1);
                default: return buildLoadingRow(row.s1);
            }
        }

        private LinearLayout cardBase(int l, int t, int r, int b) {
            LinearLayout w = outerWrap(l, t, r, b);
            LinearLayout c = Ui.card(act);
            w.addView(c, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            return c;
        }

        private View buildLoadingRow(String full) {
            LinearLayout c = cardBase(12, 6, 12, 6);
            TextView t = Ui.h2(act, full); t.setSingleLine(true); c.addView(t);
            TextView sub = Ui.sub(act, "正在获取 Release 与资产列表…");
            sub.setPadding(0, Ui.dp(6), 0, 0); c.addView(sub);
            return c.getParent() instanceof View ? (View) c.getParent() : c;
        }

        private View buildErrRow(String err) {
            LinearLayout c = cardBase(12, 6, 12, 6);
            TextView t = Ui.tv(act, err, 13.5f, Ui.text, false); c.addView(t);
            TextView s = Ui.sub(act, "GitHub 接口可能限流或网络较慢，可在浏览器中直接查看。");
            s.setPadding(0, Ui.dp(6), 0, 0); c.addView(s);
            c.addView(dBtnRow(dBtn("GitHub ↗", new View.OnClickListener() {
                @Override public void onClick(View v) { act.openUrl(Ui.s(currentRepo, "html_url")); }
            }), dBtn("返回列表", new View.OnClickListener() {
                @Override public void onClick(View v) { closeDetail(); }
            })));
            return (View) c.getParent();
        }

        private View buildInfoRow() {
            LinearLayout w = outerWrap(12, 4, 12, 6);
            LinearLayout c = Ui.card(act);
            w.addView(c, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

            LinearLayout titleRow = Ui.hBox(act);
            titleRow.setGravity(Gravity.CENTER_VERTICAL);
            android.widget.ImageView dAvatarIv = new android.widget.ImageView(act);
            dAvatarIv.setScaleType(android.widget.ImageView.ScaleType.CENTER_CROP);
            LinearLayout.LayoutParams davLp = new LinearLayout.LayoutParams(Ui.dp(46), Ui.dp(46));
            davLp.rightMargin = Ui.dp(12);
            titleRow.addView(dAvatarIv, davLp);
            String dAv = Ui.s(detailData, "owner_avatar");
            if (dAv.isEmpty()) dAv = Ui.s(currentRepo, "owner_avatar");
            AvatarLoader.loadRepo(act, Ui.s(currentRepo, "name"), Ui.s(currentRepo, "full_name"), dAv, Ui.s(detailData, "installed_apk"), true, dAvatarIv, 46);

            LinearLayout titleCol = Ui.vBox(act);
            TextView nameTv = Ui.tv(act, Ui.s(currentRepo, "name", Ui.s(currentRepo, "full_name")), 16, Ui.text, true);
            titleCol.addView(nameTv);
            TextView fullTv = Ui.tv(act, Ui.s(currentRepo, "full_name"), 12, Ui.muted, false);
            Ui.oneLine(fullTv);
            fullTv.setPadding(0, Ui.dp(3), 0, 0);
            titleCol.addView(fullTv);
            titleRow.addView(titleCol, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            c.addView(titleRow);

            JSONObject rel = Ui.jo(detailData.opt("release"));
            String relVer = rel != null ? Ui.s(rel, "ver", Ui.s(rel, "tag")) : "";
            String lang = Ui.s(currentRepo, "language");
            String starPart = "★ " + fmtStarsPlain(currentRepo.optLong("stars", 0));
            String restStr = (lang.isEmpty() ? "" : ("  ·  " + lang)) + (relVer.isEmpty() ? "" : ("  ·  最新 " + relVer));
            TextView meta = Ui.sub(act, starPart + restStr);
            android.text.SpannableStringBuilder ssb = new android.text.SpannableStringBuilder(meta.getText());
            ssb.setSpan(new android.text.style.ForegroundColorSpan(Ui.warnFg), 0, starPart.length(), android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            ssb.setSpan(new android.text.style.StyleSpan(android.graphics.Typeface.BOLD), 0, starPart.length(), android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
            meta.setText(ssb);
            meta.setPadding(0, Ui.dp(4), 0, 0); c.addView(meta);

            String instVer = Ui.s(detailData, "installed_version");
            if (!instVer.isEmpty()) {
                TextView iv = Ui.tv(act, "已安装 v" + instVer, 12, Ui.text, true);
                iv.setPadding(0, Ui.dp(4), 0, 0); c.addView(iv);
            }

            final String full = Ui.s(currentRepo, "full_name");
            final String descZh = Ui.s(detailData, "desc_zh");
            final String descOrig = Ui.s(currentRepo, "description");
            final boolean descShowZh = showZhDesc && !descZh.isEmpty();
            String shownDesc = descShowZh ? descZh : descOrig;
            if (shownDesc.trim().isEmpty()) shownDesc = descOrig.isEmpty() ? "（暂无简介）" : descOrig;
            TextView descTv = Ui.tv(act, shownDesc, 13.5f, Ui.text, false);
            descTv.setPadding(0, Ui.dp(8), 0, 0);
            c.addView(descTv);
            if (descShowZh && !descOrig.isEmpty()) {
                TextView origTv = Ui.tv(act, "原文：" + descOrig, 11.5f, Ui.muted, false);
                origTv.setPadding(0, Ui.dp(4), 0, 0);
                c.addView(origTv);
            }

            boolean hasDescZh = descZh.trim().length() > 0;
            String trLabel = translating.contains(0) ? "翻译中…" : (hasDescZh ? (descShowZh ? "显示原文" : "显示译文") : "翻译简介");
            Button infoTrBtn = dBtn(trLabel, new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (descZh.trim().length() > 0) { showZhDesc = !showZhDesc; renderDetailContentPreservingScroll(); }
                    else runTranslate(0, full, descOrig, false);
                }
            });
            infoTrBtn.setEnabled(!translating.contains(0));
            final boolean needInfoTrBtn = hasDescZh || (descOrig != null && !descOrig.trim().isEmpty() && !mostlyCjk(descOrig));
            Button ghBtn = dBtn("GitHub ↗", new View.OnClickListener() {
                @Override public void onClick(View v) { act.openUrl(Ui.s(currentRepo, "html_url")); }
            });
            boolean starred = detailData != null && detailData.optBoolean("starred", false);
            Button starBtn = dBtn(starred ? "取消 Star" : "Star ★", new View.OnClickListener() {
                @Override public void onClick(View v) {
                    boolean cur = detailData != null && detailData.optBoolean("starred", false);
                    toggleStar(cur);
                }
            });
            Button favBtn = dBtn(detailFaved ? "已收藏 ✓" : "收藏", new View.OnClickListener() {
                @Override public void onClick(View v) { toggleFav(); }
            });
            if (!needInfoTrBtn) {
                c.addView(dBtnRow(ghBtn, starBtn, favBtn));
            } else if (Ui.isLandscape(act)) {
                c.addView(dBtnRow(infoTrBtn, ghBtn, starBtn, favBtn));
            } else {
                c.addView(dBtnRow(infoTrBtn, ghBtn));
                c.addView(dBtnRow(starBtn, favBtn));
            }
            return w;
        }

        private View buildDlHeadRow() {
            LinearLayout w = outerWrap(12, 6, 12, 0);
            LinearLayout c = Ui.vBox(act);
            c.setBackground(cornerBg(10, 10, Ui.card));
            c.setPadding(Ui.dp(12), Ui.dp(10), Ui.dp(12), Ui.dp(10));
            w.addView(c, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

            LinearLayout top = Ui.hBox(act);
            top.setGravity(Gravity.CENTER_VERTICAL);
            TextView title = Ui.h2(act, "下载列表");
            top.addView(title, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            TextView hint = Ui.sub(act, "安装：下载后自动安装；下载：仅保存");
            Ui.oneLine(hint);
            top.addView(hint);
            c.addView(top);

            HorizontalScrollView hsv = new HorizontalScrollView(act);
            hsv.setHorizontalScrollBarEnabled(false);
            LinearLayout chipLine = Ui.hBox(act);
            chipLine.setPadding(0, Ui.dp(8), 0, Ui.dp(4));
            for (int i = 0; i < dlPlatLabels.size(); i++) {
                final String key = dlPlatKeys.get(i);
                boolean sel = key.equals(dlPlat);
                TextView ch = Ui.tv(act, dlPlatLabels.get(i), 12f, sel ? Ui.accentText : Ui.text, sel);
                Ui.oneLine(ch);
                ch.setGravity(Gravity.CENTER);
                ch.setPadding(Ui.dp(11), 0, Ui.dp(11), 0);
                ch.setBackground(Ui.pressableBg(sel ? Ui.accent : Ui.bg, sel ? Ui.accent : Ui.border, 7));
                LinearLayout.LayoutParams cp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, Ui.dp(32));
                cp.rightMargin = Ui.dp(7);
                chipLine.addView(ch, cp);
                ch.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        if (!key.equals(dlPlat)) {
                            dlPlat = key;
                            renderDetailContentPreservingScroll();
                        }
                    }
                });
            }
            hsv.addView(chipLine, new HorizontalScrollView.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            c.addView(hsv);

            String curPlat = "Android";
            String tip;
            if (dlPlat.equals(curPlat)) tip = "已默认选中当前平台 Android：选中平台内的推荐安装包会用 ★ 标出。";
            else if ("全部".equals(dlPlat)) tip = "显示全部平台的安装包与源码包，建议使用对应平台的按钮下载。";
            else tip = "当前选中平台：" + curPlat + "（当前显示 " + dlPlat + " 资产）。";
            TextView tipTv = Ui.tv(act, tip, 11.5f, Ui.muted, false);
            tipTv.setPadding(0, Ui.dp(2), 0, 0);
            c.addView(tipTv);
            return w;
        }

        private View buildAssetCard(final JSONObject a, boolean isPick) {
            LinearLayout w = outerWrap(12, isPick ? 5 : 4, 12, 0);
            LinearLayout c = Ui.vBox(act);
            c.setBackground(isPick ? Ui.pressableBg(Ui.accentBg, Ui.accent, 9) : Ui.bgDrawable(Ui.card, Ui.border, 9));
            c.setPadding(Ui.dp(11), Ui.dp(9), Ui.dp(11), Ui.dp(10));
            w.addView(c, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

            String name = Ui.s(a, "name");
            String ap = assetPlatform(name);
            LinearLayout r1 = Ui.hBox(act);
            r1.setGravity(Gravity.CENTER_VERTICAL);
            TextView tag = isPick ? pill("★ 推荐") : pill(ap);
            if (isPick) {
                tag.setTextColor(Ui.warnFg);
                tag.setBackground(Ui.shape(Ui.warnBg, 5));
            } else tag.setTextColor(Ui.muted);
            r1.addView(tag);
            TextView nm = Ui.tv(act, name, 13.5f, Ui.text, true);
            Ui.oneLine(nm);
            r1.addView(nm, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            c.addView(r1);

            long size = a.optLong("size", 0);
            String sizeStr = size > 0 ? Ui.sizeText(size) : "大小未知";
            TextView sz = Ui.sub(act, sizeStr + "  ·  " + ap + (isPick ? "  ·  当前平台推荐" : ""));
            sz.setPadding(0, Ui.dp(4), 0, 0);
            c.addView(sz);

            c.addView(assetBtnRow(a));
            return w;
        }

        private View buildNoteRow(DRow row) {
            LinearLayout w = outerWrap(12, (row.flags & F_ATTACH) != 0 ? 0 : 4, 12, (row.flags & F_ATTACH) != 0 ? 6 : 4);
            LinearLayout box = Ui.vBox(act);
            box.setBackground(cornerBg(10, 10, Ui.card));
            box.setPadding(Ui.dp(12), Ui.dp(10), Ui.dp(12), Ui.dp(12));
            TextView t = Ui.tv(act, row.s1, 13, Ui.muted, false);
            box.addView(t);
            w.addView(box, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            return w;
        }

        private View buildRelHeadRow() {
            final JSONObject rel = Ui.jo(detailData.opt("release"));
            LinearLayout w = outerWrap(12, 6, 12, 0);
            LinearLayout c = Ui.vBox(act);
            c.setBackground(cornerBg(10, rel != null ? 0 : 10, Ui.card));
            c.setPadding(Ui.dp(12), Ui.dp(11), Ui.dp(12), Ui.dp(8));
            w.addView(c, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

            LinearLayout rh = Ui.hBox(act);
            rh.setGravity(Gravity.CENTER_VERTICAL);
            TextView rt = Ui.h2(act, "最新 Release");
            rh.addView(rt, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            String relZh = Ui.s(detailData, "release_zh");
            String relBody = rel != null ? Ui.s(rel, "body") : "";
            final boolean hasRelZh = relZh.trim().length() > 0;
            final boolean showingTr = showZhRelease && hasRelZh;
            if (showingTr) {
                TextView cn = pill("中文"); rh.addView(cn);
            }
            String rLabel = translating.contains(2) ? "翻译中…" : (hasRelZh ? (showingTr ? "显示原文" : "显示译文") : "翻译 Release");
            Button rBtn = dBtn(rLabel, new View.OnClickListener() {
                @Override public void onClick(View v) {
                    String key = Ui.s(detailData, "release_tr_key", Ui.s(currentRepo, "full_name"));
                    if (hasRelZh) { showZhRelease = !showZhRelease; renderDetailContentPreservingScroll(); }
                    else runTranslate(2, key, relBody, false);
                }
            });
            rBtn.setEnabled(!translating.contains(2));
            if (hasRelZh || (relBody != null && !relBody.trim().isEmpty() && !mostlyCjk(relBody))) {
                rh.addView(rBtn, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, Ui.dp(38)));
            }
            c.addView(rh);

            if (rel == null) {
                String rerr = Ui.s(detailData, "release_err");
                TextView empty = Ui.sub(act, rerr.isEmpty() ? "该仓库还没有发布任何 Release。" : ("Release 加载未完成：" + rerr));
                empty.setPadding(0, Ui.dp(6), 0, 0); c.addView(empty);
                Button retryBtn = dBtn("重试加载", new View.OnClickListener() {
                    @Override public void onClick(View v) { openRepo(currentRepo, true); }
                });
                Button relPageB = dBtn("Release 页面 ↗", new View.OnClickListener() {
                    @Override public void onClick(View v) { act.openUrl(Ui.s(currentRepo, "html_url") + "/releases"); }
                });
                c.addView(dBtnRow(retryBtn, relPageB));
            } else {
                String tag = Ui.s(rel, "tag"), ver = Ui.s(rel, "ver", tag), pub = Ui.s(rel, "published_at");
                if (pub.length() >= 10) pub = pub.substring(0, 10);
                JSONArray arr = rel.optJSONArray("assets");
                int n = arr != null ? arr.length() : 0;
                TextView info = Ui.tv(act, ver + "   发布于 " + (pub.isEmpty() ? "未知" : pub) + (skillsMode ? "" : ("   " + n + " 个资产")), 11.5f, Ui.muted, false);
                info.setPadding(0, Ui.dp(6), 0, 0); c.addView(info);

                Button relPageBtn = dBtn("Release 页面 ↗", new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        String u = Ui.s(rel, "html_url", "");
                        if (u.isEmpty()) u = Ui.s(currentRepo, "html_url") + "/releases";
                        act.openUrl(u);
                    }
                });
                Button dlAllBtn = dBtn("全部资产页 ↗", new View.OnClickListener() {
                    @Override public void onClick(View v) { act.openUrl(Ui.s(currentRepo, "html_url") + "/releases"); }
                });
                if (skillsMode) c.addView(relPageBtn);
                else c.addView(dBtnRow(relPageBtn, dlAllBtn));
            }
            return w;
        }

        /** Release 正文放在有固定高度限制的滚动框里，框内滑动不带动外层详情列表。 */
        private View buildRelScrollRow(DRow row) {
            LinearLayout w = outerWrap(12, 0, 12, 0);
            LinearLayout c = new LinearLayout(act);
            c.setOrientation(LinearLayout.VERTICAL);
            c.setBackground(cornerBg(0, 10, Ui.card));
            c.setPadding(Ui.dp(12), Ui.dp(2), Ui.dp(12), Ui.dp(10));

            final ScrollView sv = new ScrollView(act);
            sv.setFillViewport(false);
            sv.setVerticalScrollBarEnabled(true);
            sv.setNestedScrollingEnabled(true);
            int boxH = Ui.dp(Ui.isLandscape(act) ? 180 : 250);
            c.addView(sv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, boxH));

            LinearLayout bodyBox = Ui.vBox(act);
            List<String[]> lines = mdPreviewLines(row.s1);
            if (lines.isEmpty()) {
                TextView empty = Ui.sub(act, "（该 Release 正文为空）");
                bodyBox.addView(empty);
            } else {
                for (String[] ln : lines) {
                    boolean heading = "1".equals(ln[1]);
                    if (ln[0].isEmpty() && bodyBox.getChildCount() == 0) continue;
                    TextView tv = Ui.tv(act, ln[0].isEmpty() ? " " : ln[0], heading ? 13.5f : 12.5f,
                            heading ? Ui.text : Ui.text2, heading);
                    tv.setLineSpacing(Ui.dp(2), 1.05f);
                    LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                    tlp.topMargin = Ui.dp(ln[0].isEmpty() ? 2 : (heading ? 6 : 3));
                    bodyBox.addView(tv, tlp);
                }
            }
            sv.addView(bodyBox, new ScrollView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            sv.setOnTouchListener(new View.OnTouchListener() {
                @Override public boolean onTouch(View v, android.view.MotionEvent ev) {
                    int a = ev.getActionMasked();
                    if (a == android.view.MotionEvent.ACTION_DOWN) {
                        if (v.getParent() != null) v.getParent().requestDisallowInterceptTouchEvent(true);
                    } else if (a == android.view.MotionEvent.ACTION_UP || a == android.view.MotionEvent.ACTION_CANCEL) {
                        if (v.getParent() != null) v.getParent().requestDisallowInterceptTouchEvent(false);
                    }
                    return false;
                }
            });
            w.addView(c, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            return w;
        }

        private View buildReadmeCardRow(DRow row) {
            LinearLayout w = outerWrap(12, 10, 12, 8);
            LinearLayout c = Ui.card(act);
            w.addView(c, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

            LinearLayout mh = Ui.hBox(act);
            mh.setGravity(Gravity.CENTER_VERTICAL);
            TextView mt = Ui.h2(act, "README");
            mh.addView(mt, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            String readmeOrig = detailData.optString("readme", "");
            if ("null".equals(readmeOrig)) readmeOrig = "";
            final String readmeOrigF = readmeOrig;
            final boolean hasRdZh = Ui.s(detailData, "readme_zh").trim().length() > 0;
            final boolean showingTr = showZhReadme && hasRdZh;
            final boolean rdNativeZh = mostlyCjk(readmeOrigF);
            if (showingTr || rdNativeZh) mh.addView(pill("中文"));
            String mLabel = translating.contains(1) ? "翻译中…" : (hasRdZh ? (showingTr ? "显示原文" : "显示译文") : "翻译 README");
            Button mBtn = dBtn(mLabel, new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (hasRdZh) { showZhReadme = !showZhReadme; renderDetailContentPreservingScroll(); }
                    else runTranslate(1, Ui.s(currentRepo, "full_name"), readmeOrigF, false);
                }
            });
            mBtn.setEnabled(!translating.contains(1));
            if (hasRdZh || (!readmeOrigF.trim().isEmpty() && !rdNativeZh)) {
                mh.addView(mBtn, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, Ui.dp(38)));
            }
            c.addView(mh);

            if (row.s1.isEmpty()) {
                TextView empty = Ui.sub(act, "（该仓库没有可读取的 README）");
                empty.setPadding(0, Ui.dp(8), 0, 0); c.addView(empty);
            } else {
                // README 正文直接平铺在详情页外层滚动里，不套内嵌固定高度滚动容器
                TextView body = Ui.tv(act, row.s1, 12.5f, Ui.text2, false);
                body.setLineSpacing(Ui.dp(2), 1.05f);
                body.setPadding(0, Ui.dp(8), 0, Ui.dp(4));
                body.setTextIsSelectable(true);
                c.addView(body, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            }
            return w;
        }

        private View buildBodyRow(DRow row) {
            boolean last = (row.flags & F_LAST) != 0;
            boolean first = (row.flags & F_FIRST) != 0;
            LinearLayout w = outerWrap(12, 0, 12, last ? 0 : 0);
            LinearLayout holder = new LinearLayout(act);
            holder.setOrientation(LinearLayout.VERTICAL);
            holder.setBackground(cornerBg(first ? 0 : 0, last ? 10 : 0, Ui.card));
            if (row.s1.isEmpty()) {
                holder.setPadding(Ui.dp(12), Ui.dp(3), Ui.dp(12), Ui.dp(3));
            } else {
                TextView tv = Ui.tv(act, row.s1, (row.flags & F_HEADING) != 0 ? 13.5f : 12.5f,
                        (row.flags & F_HEADING) != 0 ? Ui.text : Ui.text2, (row.flags & F_HEADING) != 0);
                tv.setLineSpacing(Ui.dp(2), 1.05f);
                holder.setPadding(Ui.dp(12), Ui.dp((row.flags & F_HEADING) != 0 ? 8 : 4), Ui.dp(12), Ui.dp(last ? 12 : 4));
                holder.addView(tv);
            }
            w.addView(holder, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            return w;
        }
    }

    private static String fmtStarsPlain(long n) { return n >= 1000 ? String.format(java.util.Locale.US, "%.1fk", n / 1000.0) : String.valueOf(n); }

    private boolean isFaved(String full) {
        JSONObject d = act.syncData("komi.local_lists", Ui.kv());
        if (d == null) return false;
        JSONArray favs = d.optJSONArray("favorites");
        if (favs != null) for (int i = 0; i < favs.length(); i++) {
            JSONObject f = favs.optJSONObject(i);
            if (f != null && full.equalsIgnoreCase(Ui.s(f, "full_name"))) return true;
        }
        return false;
    }

    private void toggleStar(final boolean currentlyStarred) {
        if (currentRepo == null) return;
        act.async("komi.star_toggle", Ui.kv("full_name", Ui.s(currentRepo, "full_name"), "starred", currentlyStarred), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject o = Ui.jo(data);
                    boolean now = o != null && o.optBoolean("starred", !currentlyStarred);
                    Ui.put(detailData, "starred", now);
                    act.toast(now ? "已 Star" : "已取消 Star");
                    renderDetailContentPreservingScroll();
                } else act.toast(err);
            }
        });
    }

    private void toggleFav() {
        if (currentRepo == null) return;
        JSONObject env = act.sync("komi.fav_toggle", Ui.kv("repo", currentRepo));
        if (env.optBoolean("ok", false)) {
            JSONObject d = Ui.jo(env.opt("data"));
            boolean faved = d != null && d.optBoolean("faved", false);
            detailFaved = faved;
            favDirty = true;
            act.toast(faved ? "已加入收藏" : "已取消收藏");
            renderDetailContentPreservingScroll();
        } else act.toast(env.optString("error", "操作失败"));
    }

    @Override
    public boolean onBack() {
        if (detailBox != null && detailBox.getVisibility() == View.VISIBLE) {
            closeDetail();
            return true;
        }
        return false;
    }

    @Override
    public void onTick(JSONObject t) {
        // 自动发现进度等与本页无关，无需处理
    }

    private final class Adapter extends BaseAdapter {
        private int cols() { return Ui.listColumns(act); }

        private String fmtStars(long s) {
            if (s >= 10000) return String.format(java.util.Locale.ROOT, "%.1fw", s / 10000.0);
            if (s >= 1000) return String.format(java.util.Locale.ROOT, "%.1fk", s / 1000.0);
            return String.valueOf(s);
        }
        @Override public int getCount() { int c = cols(); return (items.size() + c - 1) / c; }
        @Override public Object getItem(int position) { return items.get(position * cols()); }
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
                if (idx < items.size()) {
                    View cv = buildCardView(items.get(idx));
                    cv.setLayoutParams(lp);
                    row.addView(cv);
                } else {
                    row.addView(new View(act), lp);
                }
            }
            row.setLayoutParams(new ListView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            return row;
        }

        private View buildCardView(final JSONObject r) {
            maybeAutoTranslateCardDesc(r);
            LinearLayout wrap = new LinearLayout(act);
            wrap.setOrientation(LinearLayout.VERTICAL);
            wrap.setPadding(Ui.dp(2), 0, Ui.dp(2), 0);
            final boolean installedRow = tab == 2 && r.has("asset");

            // 参考桌面版紧凑卡片：去掉底部「查看详情」按钮行，翻译入口并入标签行右端，整体降高
            float fs = Math.max(1f, Math.min(1.4f, act.getResources().getConfiguration().fontScale));
            boolean landCard = Ui.isLandscape(act);
            int cardH = installedRow
                    ? Ui.dp(landCard ? 150 : 160)
                    : Ui.dp(Math.round(landCard ? (fs > 1.15 ? 122 : 114) : (fs > 1.15 ? 132 : 122)));
            LinearLayout card = Ui.vBox(act);
            card.setBackground(Ui.pressableBg(Ui.card, Ui.border, 10));
            card.setPadding(Ui.dp(11), Ui.dp(landCard ? 7 : 9), Ui.dp(11), Ui.dp(landCard ? 6 : 8));
            card.setLayoutParams(new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, cardH));
            wrap.addView(card, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, cardH));

            String displayTitle = installedRow ? Ui.s(r, "name", Ui.s(r, "full_name")) : Ui.s(r, "name", Ui.s(r, "full_name"));
            String descZhCard = cardTrans.get(Ui.s(r, "full_name"));
            boolean hasTrCard = descZhCard != null && descZhCard.trim().length() > 0;
            boolean showingTrCard = hasTrCard && !cardOrigSet.contains(Ui.s(r, "full_name"));
            String origDesc = Ui.s(r, "description");
            String descStr = showingTrCard ? descZhCard : origDesc;
            if (descStr.trim().isEmpty()) descStr = origDesc.isEmpty() ? descZhCard : origDesc;

            if (!installedRow) {
                // 头部：左侧仓库头像 + 右侧两行（名称+星标胶囊 / full_name），不增加卡片固定高度
                LinearLayout headRow = Ui.hBox(act);
                headRow.setGravity(Gravity.CENTER_VERTICAL);
                android.widget.ImageView avatarIv = new android.widget.ImageView(act);
                avatarIv.setScaleType(android.widget.ImageView.ScaleType.CENTER_CROP);
                LinearLayout.LayoutParams avLp = new LinearLayout.LayoutParams(Ui.dp(36), Ui.dp(36));
                avLp.rightMargin = Ui.dp(10);
                headRow.addView(avatarIv, avLp);
                AvatarLoader.loadRepo(act, Ui.s(r, "name"), Ui.s(r, "full_name"), Ui.s(r, "owner_avatar"), "", false, avatarIv, 36);

                LinearLayout headText = Ui.vBox(act);
                LinearLayout topRow = Ui.hBox(act);
                topRow.setGravity(Gravity.CENTER_VERTICAL);
                TextView t1 = Ui.tv(act, displayTitle, 14, Ui.text, true);
                Ui.oneLine(t1);
                topRow.addView(t1, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
                TextView starTv = Ui.tv(act, "★ " + fmtStars(r.optLong("stars", 0)), 11f, Ui.warnFg, true);
                starTv.setPadding(Ui.dp(6), Ui.dp(1), Ui.dp(6), Ui.dp(1));
                starTv.setBackground(Ui.shape(Ui.warnBg, 6));
                Ui.oneLine(starTv);
                LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                slp.leftMargin = Ui.dp(6);
                topRow.addView(starTv, slp);
                headText.addView(topRow);

                TextView t2 = Ui.tv(act, Ui.s(r, "full_name", ""), 11f, Ui.muted, false);
                Ui.oneLine(t2);
                LinearLayout.LayoutParams t2lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                t2lp.topMargin = Ui.dp(1);
                headText.addView(t2, t2lp);
                headRow.addView(headText, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
                card.addView(headRow);

                TextView desc = Ui.tv(act, descStr, 11.5f, showingTrCard ? Ui.text2 : Ui.muted, false);
                desc.setMaxLines(2);
                desc.setEllipsize(TextUtils.TruncateAt.END);
                LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(32));
                dlp.topMargin = Ui.dp(3);
                card.addView(desc, dlp);

                // 标签行：左侧 language / topics 胶囊，右端翻译按钮（同排等高、右端不被挤压）
                LinearLayout tagRow = Ui.hBox(act);
                tagRow.setGravity(Gravity.CENTER_VERTICAL);
                LinearLayout tagBox = Ui.hBox(act);
                tagBox.setGravity(Gravity.CENTER_VERTICAL);
                List<String> tags = new ArrayList<>();
                String lang = Ui.s(r, "language");
                if (lang.length() > 0) tags.add(lang);
                JSONArray topics = r.optJSONArray("topics");
                if (topics != null) {
                    for (int i = 0; i < topics.length() && tags.size() < (landCard ? 1 : 2); i++) {
                        String tp = topics.optString(i, "").trim();
                        if (tp.length() > 0 && !tags.contains(tp)) tags.add(tp);
                    }
                }
                int maxChips = landCard ? 1 : 2;
                for (int i = 0; i < tags.size() && i < maxChips; i++) {
                    TextView chip = Ui.tv(act, tags.get(i), 10.5f, Ui.muted, false);
                    chip.setPadding(Ui.dp(6), Ui.dp(1), Ui.dp(6), Ui.dp(1));
                    chip.setBackground(Ui.shape(Ui.accentBg, 5));
                    Ui.oneLine(chip);
                    chip.setMaxWidth(Ui.dp(landCard ? 116 : 104));
                    LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                    if (i > 0) clp.leftMargin = Ui.dp(5);
                    tagBox.addView(chip, clp);
                }
                tagRow.addView(tagBox, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

                final String fullNameF = Ui.s(r, "full_name");
                final String descForTrF = origDesc;
                final boolean hasTrF = hasTrCard;
                final boolean showingTrF = showingTrCard;
                boolean busy = cardTrBusy.contains(fullNameF);
                String trLabel = busy ? "译中…" : (hasTrCard ? (showingTrCard ? "原文" : "译文") : "翻译");
                TextView trBtn = Ui.tv(act, trLabel, 11.5f, busy ? Ui.muted : Ui.text, true);
                trBtn.setGravity(Gravity.CENTER);
                Ui.oneLine(trBtn);
                trBtn.setContentDescription("翻译简介");
                trBtn.setBackground(Ui.pressableBg(Ui.card, Ui.border, 7));
                trBtn.setEnabled(!busy);
                LinearLayout.LayoutParams trLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, Ui.dp(24));
                trLp.leftMargin = Ui.dp(6);
                trBtn.setLayoutParams(trLp);
                trBtn.setPadding(Ui.dp(9), 0, Ui.dp(9), 0);
                trBtn.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        if (hasTrF) {
                            if (showingTrF) cardOrigSet.add(fullNameF);
                            else cardOrigSet.remove(fullNameF);
                            adapter.notifyDataSetChanged();
                        } else {
                            runCardTranslate(fullNameF, descForTrF);
                        }
                    }
                });
                if (hasTrCard || (descForTrF != null && !descForTrF.trim().isEmpty() && !mostlyCjk(descForTrF))) {
                    tagRow.addView(trBtn, trLp);
                }
                LinearLayout.LayoutParams tagLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(24));
                tagLp.topMargin = Ui.dp(4);
                card.addView(tagRow, tagLp);
            } else {
                LinearLayout iHead = Ui.hBox(act);
                iHead.setGravity(Gravity.CENTER_VERTICAL);
                android.widget.ImageView iAv = new android.widget.ImageView(act);
                iAv.setScaleType(android.widget.ImageView.ScaleType.CENTER_CROP);
                LinearLayout.LayoutParams iAvLp = new LinearLayout.LayoutParams(Ui.dp(36), Ui.dp(36));
                iAvLp.rightMargin = Ui.dp(10);
                iHead.addView(iAv, iAvLp);
                AvatarLoader.loadRepo(act, Ui.s(r, "name"), Ui.s(r, "full_name"), Ui.s(r, "owner_avatar"), Ui.s(r, "path"), false, iAv, 36);
                LinearLayout iCol = Ui.vBox(act);
                TextView t1 = Ui.tv(act, displayTitle, 14.5f, Ui.text, true);
                Ui.oneLine(t1);
                iCol.addView(t1);
                TextView t2 = Ui.tv(act, Ui.s(r, "full_name", Ui.s(r, "asset")), 11.5f, Ui.muted, false);
                Ui.oneLine(t2);
                iCol.addView(t2);
                iHead.addView(iCol, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
                card.addView(iHead);
                TextView t3 = Ui.tv(act, "版本 v" + Ui.s(r, "version") + " · " + Ui.s(r, "time"), 11.5f, Ui.text2, false);
                Ui.oneLine(t3);
                t3.setPadding(0, Ui.dp(2), 0, Ui.dp(4));
                card.addView(t3);
                TextView desc = Ui.tv(act, descStr, 12, Ui.muted, false);
                desc.setMaxLines(2);
                desc.setEllipsize(TextUtils.TruncateAt.END);
                card.addView(desc, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

                Button reinstallBtn = Ui.btn(act, "更新 / 重装", Ui.BTN_NORMAL);
                reinstallBtn.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
                Ui.oneLine(reinstallBtn);
                reinstallBtn.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        act.toast("正在获取最新版本并准备下载…");
                        act.async("komi.reinstall", Ui.kv("full_name", Ui.s(r, "full_name"), "name", Ui.s(r, "name")), new MainActivity.Cb() {
                            @Override public void done(boolean ok, Object data, String err) {
                                if (ok) { act.toast("已加入下载，完成后自动安装"); act.showJobs(); }
                                else if (err == null || !act.handleDupError(err)) act.toast(err);
                            }
                        });
                    }
                });
                Button ghBtn = Ui.btn(act, "GitHub ↗", Ui.BTN_NORMAL);
                ghBtn.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
                Ui.oneLine(ghBtn);
                ghBtn.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) { act.openUrl("https://github.com/" + Ui.s(r, "full_name")); }
                });
                LinearLayout btnRow = Ui.hBox(act);
                btnRow.setGravity(Gravity.CENTER_VERTICAL);
                int bh = landCard ? 30 : 36;
                btnRow.addView(reinstallBtn, new LinearLayout.LayoutParams(0, Ui.dp(bh), 1f));
                LinearLayout.LayoutParams gp = new LinearLayout.LayoutParams(0, Ui.dp(bh), 1f);
                gp.leftMargin = Ui.dp(7);
                btnRow.addView(ghBtn, gp);
                LinearLayout.LayoutParams brlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(bh));
                brlp.topMargin = Ui.dp(4);
                card.addView(btnRow, brlp);
            }

            card.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    JSONObject target = r;
                    if (installedRow) {
                        target = Ui.kv("full_name", Ui.s(r, "full_name"), "name", Ui.s(r, "name"), "description", "", "html_url", "https://github.com/" + Ui.s(r, "full_name"), "stars", 0);
                    }
                    openRepo(target);
                }
            });
            return wrap;
        }
    }
}
