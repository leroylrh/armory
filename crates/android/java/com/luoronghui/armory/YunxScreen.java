package com.luoronghui.armory;

import android.app.AlertDialog;
import android.app.Dialog;
import android.content.DialogInterface;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.CheckBox;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.PopupMenu;
import android.widget.ScrollView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/** YunX 下载原生页面：解析下载、多平台账号与网盘文件管理（全部原生控件，支持中文输入与粘贴）。 */
public class YunxScreen extends Page {
    private FrameLayout container;
    private LinearLayout rootView, parseViewField, accountsView, driveView, shareView, inputCard, inputRow, inputBtnRow, tabRow, driveFilterRow, driveSearchHolder, driveTopBar;
    private Button driveBackBtn, driveJobsBtn;
    private android.widget.ImageView driveLogoIv;
    private Ui.LineIconDrawable parseTabIcon, acctTabIcon;
    private Button parseTabBtn, accountTabBtn, multiBtn;
    private EditText inputEdit, driveSearch;
    private TextView suggestTv, parseStatusTv;
    private LinearLayout parseResultBox, favBox, accountsBox, shareHeaderBox;
    private boolean quotaRefreshing = false;
    private boolean accountsRefreshing = false;
    private JSONObject lastAccountsData;
    private long lastQuotaRefreshAt = 0L;
    private int lastSeenPanLogged = -1;
    private FrameLayout parseHost, bodyHost;
    private ScrollView parseScroll, accountsScroll;
    private ListView shareLv, driveLv;
    private Button parseBtn;

    private int subTab = 0; // 0 解析下载 1 账号

    // 分享会话状态
    private String shareSessionId = "", sharePlatformLabel = "", sharePasscode = "";
    private final List<String[]> shareTrail = new ArrayList<>();
    private final List<JSONObject> shareFiles = new ArrayList<>();
    private final Set<String> shareSelected = new HashSet<>();
    private final ShareAdapter shareAdapter = new ShareAdapter();
    private final FavRowTag favTag = new FavRowTag();

    // 网盘浏览状态
    private boolean inDrive = false;
    private String driveKey = "", driveLabel = "";
    private boolean driveSupportsUpload = false;
    private int lastRunningUploads = 0;
    private final List<String[]> driveTrail = new ArrayList<>();
    private final List<JSONObject> driveAll = new ArrayList<>();
    private final List<JSONObject> driveShown = new ArrayList<>();
    private final Set<String> driveSelected = new HashSet<>();
    private boolean multiSelect = false;
    private final DriveAdapter driveAdapter = new DriveAdapter();
    private TextView driveCrumbTv;
    private LinearLayout driveToolbarRow, driveMultiBar;
    private HorizontalScrollView driveCrumbScroll;

    private static final class FavRowTag {}

    /** 限高滚动框：内容少时自适应高度，内容多时最多 maxH 像素并在内部滚动 */
    private static final class BoundedScrollView extends ScrollView {
        private final int maxH;
        BoundedScrollView(android.content.Context c, int maxPx) { super(c); this.maxH = maxPx; }
        @Override protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
            super.onMeasure(widthMeasureSpec, MeasureSpec.makeMeasureSpec(maxH, MeasureSpec.AT_MOST));
        }
    }

    public YunxScreen(MainActivity act) { super(act); }

    @Override
    public View build() {
        container = new FrameLayout(act);
        rootView = Ui.vBox(act);
        rootView.setBackgroundColor(Ui.bg);
        container.addView(rootView, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        rootView.addView(act.pageHeader("YunX 下载"));

        tabRow = Ui.hBox(act);
        tabRow.setPadding(Ui.dp(12), 0, Ui.dp(12), Ui.dp(4));
        parseTabBtn = Ui.btn(act, "解析下载", Ui.BTN_NORMAL);
        accountTabBtn = Ui.btn(act, "账号", Ui.BTN_NORMAL);
        parseTabBtn.setOnClickListener(new View.OnClickListener() { @Override public void onClick(View v) { setSubTab(0); } });
        accountTabBtn.setOnClickListener(new View.OnClickListener() { @Override public void onClick(View v) { setSubTab(1); } });
        LinearLayout.LayoutParams p0 = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        p0.rightMargin = Ui.dp(4);
        tabRow.addView(parseTabBtn, p0);
        LinearLayout.LayoutParams p1 = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        p1.leftMargin = Ui.dp(4);
        tabRow.addView(accountTabBtn, p1);
        rootView.addView(tabRow);

        bodyHost = new FrameLayout(act);
        rootView.addView(bodyHost, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        // ---------- 解析下载页 ----------
        LinearLayout parseView = Ui.vBox(act);
        parseViewField = parseView;
        inputCard = Ui.card(act);
        inputCard.setPadding(Ui.dp(12), Ui.dp(8), Ui.dp(12), Ui.dp(10));
        inputRow = Ui.vBox(act);
        inputCard.addView(inputRow);
        inputEdit = Ui.input(act, "支持粘贴分享链接后点「解析」下载网盘文件；支持 B站、抖音、小红书、微博、快手、AcFun、Pixiv 链接解析下载视频/图文；支持 http(s) 直链下载。\n在「账号」页登录网盘后，可直接浏览网盘目录并下载或上传文件。", true);
        inputEdit.setMinLines(3);
        inputRow.addView(inputEdit);

        suggestTv = Ui.tv(act, "", 12, Ui.text, false);
        suggestTv.setBackground(Ui.pressableBg(Ui.accentBg, Ui.border, 8));
        suggestTv.setPadding(Ui.dp(10), Ui.dp(7), Ui.dp(10), Ui.dp(7));
        suggestTv.setVisibility(View.GONE);
        LinearLayout.LayoutParams sglp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        sglp.topMargin = Ui.dp(4);
        suggestTv.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                Object tgObj = suggestTv.getTag(); String t = tgObj != null ? tgObj.toString() : "";
                if (t.length() > 0) {
                    Ui.setEdit(inputEdit, t);
                    suggestTv.setVisibility(View.GONE);
                    startParse();
                }
            }
        });
        suggestTv.setTag("");
        inputCard.addView(suggestTv, sglp);

        parseBtn = Ui.btn(act, "解析", Ui.BTN_NORMAL);
        inputBtnRow = Ui.btnRow(act, Ui.BTN_NORMAL, new String[]{"粘贴", "解析", "收藏"}, new View.OnClickListener[]{
                new View.OnClickListener() { @Override public void onClick(View v) { pasteClipboardIntoInput(); } },
                new View.OnClickListener() { @Override public void onClick(View v) { startParse(); } },
                new View.OnClickListener() { @Override public void onClick(View v) { favCurrentInput(); } },
        });
        inputRow.addView(inputBtnRow);
        parseBtn = (Button) inputBtnRow.getChildAt(1);
        parseView.addView(inputCard);

        parseStatusTv = Ui.tv(act, "", 12, Ui.muted, false);
        parseStatusTv.setPadding(Ui.dp(16), 0, Ui.dp(16), Ui.dp(4));
        parseStatusTv.setVisibility(View.GONE);
        parseView.addView(parseStatusTv);

        parseHost = new FrameLayout(act);
        parseScroll = new ScrollView(act);
        parseScroll.setBackgroundColor(Ui.bg);
        parseResultBox = Ui.vBox(act);
        parseResultBox.setPadding(0, Ui.dp(2), 0, Ui.dp(14));
        parseScroll.addView(parseResultBox);
        parseHost.addView(parseScroll);

        shareView = Ui.vBox(act);
        shareHeaderBox = Ui.vBox(act);
        shareHeaderBox.setBackgroundColor(Ui.bg);
        shareView.addView(shareHeaderBox);
        shareLv = new ListView(act);
        shareLv.setDivider(null);
        shareLv.setDividerHeight(0);
        shareLv.setSelector(android.R.color.transparent);
        shareLv.setAdapter(shareAdapter);
        shareView.addView(shareLv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        parseHost.addView(shareView);
        shareView.setVisibility(View.GONE);

        parseView.addView(parseHost, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        bodyHost.addView(parseView);

        // ---------- 账号页 ----------
        accountsView = Ui.vBox(act);
        accountsScroll = new ScrollView(act);
        accountsScroll.setBackgroundColor(Ui.bg);
        accountsBox = Ui.vBox(act);
        accountsBox.setPadding(0, Ui.dp(2), 0, Ui.dp(14));
        accountsScroll.addView(accountsBox);
        accountsView.addView(accountsScroll);
        bodyHost.addView(accountsView);
        accountsView.setVisibility(View.GONE);

        // ---------- 网盘浏览页 ----------
        buildDriveView();

        setSubTab(0);
        applyYunxOrientation();
        loadFavorites();
        loadAccounts();
        this.view = container;
        return container;
    }

    private void buildDriveView() {
        driveView = Ui.vBox(act);
        driveView.setBackgroundColor(Ui.bg);
        LinearLayout topBar = Ui.hBox(act);
        driveTopBar = topBar;
        topBar.setPadding(Ui.dp(10), Ui.dp(8), Ui.dp(12), Ui.dp(4));
        Button backBtn = Ui.btn(act, "← 返回", Ui.BTN_NORMAL);
        driveBackBtn = backBtn;
        backBtn.setOnClickListener(new View.OnClickListener() { @Override public void onClick(View v) { exitDrive(); } });
        topBar.addView(backBtn);
        driveLogoIv = new android.widget.ImageView(act);
        driveLogoIv.setVisibility(View.GONE);
        LinearLayout.LayoutParams llp = new LinearLayout.LayoutParams(Ui.dp(24), Ui.dp(24));
        llp.leftMargin = Ui.dp(10);
        llp.gravity = Gravity.CENTER_VERTICAL;
        topBar.addView(driveLogoIv, llp);
        driveCrumbTv = Ui.tv(act, "网盘", 16, Ui.text, true);
        LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        dlp.leftMargin = Ui.dp(10);
        topBar.addView(driveCrumbTv, dlp);
        driveJobsBtn = act.taskButton();
        Ui.oneLine(driveJobsBtn);
        LinearLayout.LayoutParams jblp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, Ui.dp(38));
        jblp.leftMargin = Ui.dp(6);
        topBar.addView(driveJobsBtn, jblp);
        driveView.addView(topBar);

        driveCrumbScroll = new HorizontalScrollView(act);
        driveCrumbScroll.setHorizontalScrollBarEnabled(false);
        LinearLayout.LayoutParams cslp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        cslp.leftMargin = Ui.dp(8); cslp.rightMargin = Ui.dp(8);
        driveView.addView(driveCrumbScroll, cslp);
        // 面包屑按钮行容器直接放入 HorizontalScrollView 每次重建
        driveFilterRow = Ui.vBox(act);
        driveView.addView(driveFilterRow);
        driveToolbarRow = Ui.hBox(act);
        driveToolbarRow.setPadding(Ui.dp(12), Ui.dp(4), Ui.dp(12), 0);
        driveFilterRow.addView(driveToolbarRow);

        driveSearch = Ui.input(act, "筛选当前目录文件名", false);
        driveSearch.setLayoutParams(new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        driveSearchHolder = new LinearLayout(act);
        driveSearchHolder.setOrientation(LinearLayout.HORIZONTAL);
        driveSearchHolder.setGravity(Gravity.CENTER_VERTICAL);
        driveSearchHolder.setPadding(Ui.dp(12), 0, Ui.dp(12), 0);
        driveSearchHolder.addView(driveSearch, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        Button driveSearchClear = Ui.clearBtn(driveSearch);
        Ui.oneLine(driveSearchClear);
        LinearLayout.LayoutParams dsclp = new LinearLayout.LayoutParams(Ui.dp(34), Ui.dp(38));
        dsclp.leftMargin = Ui.dp(6);
        driveSearchHolder.addView(driveSearchClear, dsclp);
        driveFilterRow.addView(driveSearchHolder);
        driveSearch.addTextChangedListener(new android.text.TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) { applyDriveFilter(); }
            @Override public void afterTextChanged(android.text.Editable s) {}
        });
        // 键盘「搜索」键 / 回车确认：收起键盘并立即按当前关键词筛选
        Ui.searchAction(driveSearch, new Runnable() {
            @Override public void run() { applyDriveFilter(); }
        });


        driveMultiBar = Ui.vBox(act);
        driveView.addView(driveMultiBar);

        driveLv = new ListView(act);
        driveLv.setDivider(null);
        driveLv.setDividerHeight(0);
        driveLv.setSelector(android.R.color.transparent);
        driveLv.setAdapter(driveAdapter);
        driveView.addView(driveLv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        container.addView(driveView, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        driveView.setVisibility(View.GONE);

            }

    private void applyYunxOrientation() {
        if (inputCard == null || inputRow == null) return;
        boolean land = Ui.isLandscape(act);

        // 子页签行紧凑化
        tabRow.setPadding(Ui.dp(land ? 10 : 12), 0, Ui.dp(land ? 10 : 12), Ui.dp(land ? 2 : 4));
        for (int i = 0; i < tabRow.getChildCount(); i++) {
            View ch = tabRow.getChildAt(i);
            if (ch instanceof Button) {
                Button b = (Button) ch;
                b.setSingleLine(true);
                b.setMinHeight(Ui.dp(land ? 32 : 38)); b.setMinimumHeight(Ui.dp(land ? 32 : 38));
                LinearLayout.LayoutParams lp = (LinearLayout.LayoutParams) b.getLayoutParams();
                lp.height = Ui.dp(land ? 34 : 38); lp.topMargin = Ui.dp(land ? 0 : 2);
                b.setLayoutParams(lp);
            }
        }

        // 输入卡：竖屏上下排；横屏左输入框 + 右按钮行并排，下方结果区获得完整高度
        inputCard.setPadding(Ui.dp(land ? 10 : 12), Ui.dp(land ? 6 : 8), Ui.dp(land ? 10 : 12), Ui.dp(land ? 6 : 10));
        ViewGroup.LayoutParams cardLp = inputCard.getLayoutParams();
        if (cardLp instanceof LinearLayout.LayoutParams) {
            ((LinearLayout.LayoutParams) cardLp).setMargins(Ui.dp(land ? 10 : 12), Ui.dp(land ? 2 : 4), Ui.dp(land ? 10 : 12), Ui.dp(land ? 2 : 6));
        }
        inputRow.setOrientation(land ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        inputRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams ieLp = new LinearLayout.LayoutParams(land ? 0 : ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, land ? 1f : 0f);
        ieLp.setMargins(0, Ui.dp(2), Ui.dp(land ? 8 : 0), Ui.dp(2));
        inputEdit.setLayoutParams(ieLp);
        inputEdit.setMinLines(land ? 1 : 3);
        inputEdit.setMaxLines(land ? 3 : 6);
        inputEdit.setPadding(Ui.dp(10), Ui.dp(land ? 6 : 9), Ui.dp(10), Ui.dp(land ? 6 : 9));

        LinearLayout.LayoutParams brLp = new LinearLayout.LayoutParams(land ? Ui.dp(258) : ViewGroup.LayoutParams.MATCH_PARENT, land ? ViewGroup.LayoutParams.WRAP_CONTENT : ViewGroup.LayoutParams.WRAP_CONTENT);
        brLp.topMargin = Ui.dp(land ? 2 : 6);
        inputBtnRow.setLayoutParams(brLp);
        for (int i = 0; i < inputBtnRow.getChildCount(); i++) {
            View ch = inputBtnRow.getChildAt(i);
            if (ch instanceof Button) {
                Button b = (Button) ch;
                Ui.oneLine(b);
                b.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, land ? 12.5f : 13);
                b.setMinHeight(Ui.dp(land ? 34 : 38)); b.setMinimumHeight(Ui.dp(land ? 34 : 38));
                LinearLayout.LayoutParams p = (LinearLayout.LayoutParams) b.getLayoutParams();
                p.height = Ui.dp(land ? 34 : 38);
                b.setLayoutParams(p);
            }
        }

        // 网盘浏览顶栏与工具行紧凑并排
        if (driveTopBar != null) {
            driveTopBar.setPadding(Ui.dp(10), Ui.dp(land ? 3 : 8), Ui.dp(12), Ui.dp(land ? 1 : 4));
            Ui.oneLine(driveBackBtn);
            driveBackBtn.setMinHeight(Ui.dp(land ? 30 : 38)); driveBackBtn.setMinimumHeight(Ui.dp(land ? 30 : 38));
            LinearLayout.LayoutParams blp = (LinearLayout.LayoutParams) driveBackBtn.getLayoutParams();
            blp.height = Ui.dp(land ? 32 : 38); driveBackBtn.setLayoutParams(blp);
            if (driveJobsBtn != null) {
                Ui.oneLine(driveJobsBtn);
                driveJobsBtn.setMinHeight(Ui.dp(land ? 32 : 38)); driveJobsBtn.setMinimumHeight(Ui.dp(land ? 32 : 38));
                LinearLayout.LayoutParams jblp = (LinearLayout.LayoutParams) driveJobsBtn.getLayoutParams();
                jblp.height = Ui.dp(land ? 32 : 38); driveJobsBtn.setLayoutParams(jblp);
            }
            driveCrumbTv.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, land ? 14f : 16);
        }
        if (driveFilterRow != null) {
            driveFilterRow.setOrientation(land ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
            LinearLayout.LayoutParams dtl = new LinearLayout.LayoutParams(land ? 0 : ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, land ? 1.25f : 0f);
            dtl.gravity = Gravity.CENTER_VERTICAL;
            driveToolbarRow.setLayoutParams(dtl);
            driveToolbarRow.setPadding(Ui.dp(land ? 8 : 12), Ui.dp(land ? 2 : 4), Ui.dp(land ? 4 : 12), 0);
            for (int i = 0; i < driveToolbarRow.getChildCount(); i++) {
                View ch = driveToolbarRow.getChildAt(i);
                if (ch instanceof Button) {
                    Button b = (Button) ch; Ui.oneLine(b);
                    b.setMinHeight(Ui.dp(land ? 32 : 38)); b.setMinimumHeight(Ui.dp(land ? 32 : 38));
                    LinearLayout.LayoutParams p = (LinearLayout.LayoutParams) b.getLayoutParams();
                    p.height = Ui.dp(land ? 34 : 38); b.setLayoutParams(p);
                }
            }
            LinearLayout.LayoutParams dsl = new LinearLayout.LayoutParams(land ? 0 : ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, land ? 1f : 0f);
            dsl.gravity = Gravity.CENTER_VERTICAL;
            driveSearchHolder.setLayoutParams(dsl);
            driveSearchHolder.setPadding(Ui.dp(land ? 4 : 12), 0, Ui.dp(land ? 10 : 12), 0);
            driveSearch.setMinHeight(Ui.dp(land ? 32 : 38));
            driveSearch.setPadding(Ui.dp(10), Ui.dp(land ? 4 : 9), Ui.dp(10), Ui.dp(land ? 4 : 9));
        }
    }

    @Override
    public void onOrientationChanged() {
        applyYunxOrientation();
        if (inDrive) buildDriveToolbar();
        driveAdapter.notifyDataSetChanged();
        shareAdapter.notifyDataSetChanged();
    }

    public void selectMainSubTab(int t) {
        if (inDrive) exitDrive();
        if (subTab != t) setSubTab(t);
    }

    private void setSubTab(int t) {
        subTab = t;
        parseViewSetVisibility(t == 0);
        accountsView.setVisibility(t == 1 ? View.VISIBLE : View.GONE);
        parseTabBtn.setBackground(Ui.pressableBg(t == 0 ? Ui.accent : Ui.card, t == 0 ? Ui.accent : Ui.border, 8));
        parseTabBtn.setTextColor(t == 0 ? Ui.accentText : Ui.text);
        accountTabBtn.setBackground(Ui.pressableBg(t == 1 ? Ui.accent : Ui.card, t == 1 ? Ui.accent : Ui.border, 8));
        accountTabBtn.setTextColor(t == 1 ? Ui.accentText : Ui.text);
        if (parseTabIcon == null) parseTabIcon = new Ui.LineIconDrawable(Ui.LineIconDrawable.KIND_DOWNLOAD, t == 0 ? Ui.accentText : Ui.text, Ui.dp(15));
        if (acctTabIcon == null) acctTabIcon = new Ui.LineIconDrawable(Ui.LineIconDrawable.KIND_ACCOUNT, t == 1 ? Ui.accentText : Ui.text, Ui.dp(15));
        parseTabIcon.setColor(t == 0 ? Ui.accentText : Ui.text);
        acctTabIcon.setColor(t == 1 ? Ui.accentText : Ui.text);
        parseTabBtn.setCompoundDrawablePadding(Ui.dp(6));
        accountTabBtn.setCompoundDrawablePadding(Ui.dp(6));
        parseTabBtn.setCompoundDrawablesWithIntrinsicBounds(parseTabIcon, null, null, null);
        accountTabBtn.setCompoundDrawablesWithIntrinsicBounds(acctTabIcon, null, null, null);
        if (t == 0) suggestFromClipboardIfUseful();
        else { suggestTv.setVisibility(View.GONE); loadAccounts(); }
    }

    private void parseViewSetVisibility(boolean show) {
        if (parseViewField != null) parseViewField.setVisibility(show ? View.VISIBLE : View.GONE);
    }

    @Override
    public void onShow() {
        if (subTab == 1) loadAccounts();
        else suggestFromClipboardIfUseful();
    }

    @Override
    public boolean onBack() {
        if (inDrive) {
            if (multiSelect) { multiSelect = false; driveSelected.clear(); buildDriveToolbar(); driveAdapter.notifyDataSetChanged(); return true; }
            if (driveTrail.size() > 1) {
                driveTrail.remove(driveTrail.size() - 1);
                currentDriveDir();
                loadDrive();
                return true;
            }
            exitDrive();
            return true;
        }
        if (shareView.getVisibility() == View.VISIBLE) {
            shareView.setVisibility(View.GONE);
            parseScroll.setVisibility(View.VISIBLE);
            return true;
        }
        return false;
    }

    // ---------------- 解析下载 ----------------
    public void onSharedText(String text) {
        setSubTab(0);
        if (inDrive) exitDrive();
        Ui.setEdit(inputEdit, text);
        startParse();
    }

    private void pasteClipboardIntoInput() {
        String clip = Ui.readClipboard(act);
        if (clip == null || clip.trim().isEmpty()) {
            act.toast("剪贴板为空");
            return;
        }
        Ui.setEdit(inputEdit, clip.trim());
        suggestTv.setVisibility(View.GONE);
        act.toast("已粘贴剪贴板内容");
    }

    private void suggestFromClipboardIfUseful() {
        if (suggestTv == null) return;
        String clip = Ui.readClipboard(act);
        if (clip == null) return;
        clip = clip.trim();
        String cur = inputEdit.getText().toString().trim();
        if (clip.length() > 0 && clip.length() < 2000 && !clip.equals(cur) && (clip.contains("http") || clip.contains("口令"))) {
            suggestTv.setTag(clip);
            String preview = clip.length() > 42 ? clip.substring(0, 42) + "…" : clip;
            suggestTv.setText("剪贴板建议：点击填入并解析「" + preview + "」");
            suggestTv.setVisibility(View.VISIBLE);
        } else {
            suggestTv.setVisibility(View.GONE);
        }
    }

    private void startParse() {
        final String text = inputEdit.getText().toString().trim();
        if (text.isEmpty()) { act.toast("请输入或粘贴链接"); return; }
        parseBtn.setEnabled(false);
        parseBtn.setText("解析中…");
        parseStatusTv.setText("正在解析链接…");
        parseStatusTv.setVisibility(View.VISIBLE);
        act.async("yunx.parse", Ui.kv("text", text), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                parseBtn.setEnabled(true);
                parseBtn.setText("解析");
                parseStatusTv.setVisibility(View.GONE);
                if (!ok) {
                    act.toast(err);
                    Ui.showInfo(act, "解析失败", err);
                    return;
                }
                JSONObject r = Ui.jo(data);
                if (r == null) return;
                String type = Ui.s(r, "type");
                Ui.hideKeyboard(act, inputEdit);
                suggestTv.setVisibility(View.GONE);
                if ("share".equals(type)) renderShareResult(r);
                else renderSimpleResult(r);
            }
        });
    }

    private void renderSimpleResult(JSONObject r) {
        shareView.setVisibility(View.GONE);
        parseScroll.setVisibility(View.VISIBLE);
        parseResultBox.removeAllViews();
        String type = Ui.s(r, "type");
        if ("direct".equals(type)) {
            LinearLayout c = Ui.card(act);
            c.addView(Ui.tv(act, "直链下载 · " + Ui.s(r, "platform_label"), 14, Ui.text, true));
            c.addView(Ui.sub(act, "保存文件名（可修改）"));
            final EditText fnEdit = Ui.input(act, "文件名", false);
            fnEdit.setText(Ui.s(r, "name"));
            c.addView(fnEdit);
            TextView urlTv = Ui.tv(act, Ui.s(r, "url"), 12, Ui.muted, false);
            urlTv.setMaxLines(2);
            c.addView(urlTv);
            final String url = Ui.s(r, "url");
            c.addView(Ui.btnRow(act, Ui.BTN_NORMAL, new String[]{"复制链接", "开始下载"}, new View.OnClickListener[]{
                    new View.OnClickListener() { @Override public void onClick(View v) { Ui.copyToClipboard(act, url); act.toast("已复制链接"); } },
                    new View.OnClickListener() { @Override public void onClick(View v) {
                        JSONObject env = act.sync("task.add_direct", Ui.kv("url", url, "name", fnEdit.getText().toString().trim()));
                        if (env.optBoolean("ok", false)) { act.toast("已开始下载"); Ui.hideKeyboard(act, fnEdit); }
                        else {
                            String err = env.optString("error", "添加任务失败");
                            if (!act.handleDupError(err)) act.toast(err);
                        }
                    } },
            }));
            parseResultBox.addView(c);
        } else if ("video".equals(type)) {
            // 下载卡优先放在最上面，避免被长标题/文案挤到屏幕外
            JSONArray medias = r.optJSONArray("medias");
            if (medias == null || medias.length() == 0) {
                TextView none = Ui.tv(act, "没有解析到可下载的视频/图片资源", 13, Ui.muted, false);
                none.setPadding(Ui.dp(14), Ui.dp(4), Ui.dp(14), Ui.dp(8));
                parseResultBox.addView(none);
            } else {
                for (int i = 0; i < medias.length(); i++) {
                    final JSONObject m = medias.optJSONObject(i);
                    if (m == null) continue;
                    LinearLayout mc = Ui.card(act);
                    String quality = Ui.s(m, "quality");
                    String head = Ui.s(m, "kind_label", "视频") + (quality.length() > 0 ? (" · " + quality) : "");
                    String sz = Ui.s(m, "size_text");
                    TextView hd = Ui.tv(act, head + (sz.length() > 0 ? ("  " + sz) : ""), 13, Ui.text, true);
                    Ui.oneLine(hd);
                    mc.addView(hd);
                    TextView fn = Ui.tv(act, Ui.s(m, "file_name"), 11.5f, Ui.muted, false);
                    Ui.oneLine(fn);
                    mc.addView(fn);
                    Button dl = Ui.btn(act, "下载", Ui.BTN_PRIMARY);
                    dl.setOnClickListener(new View.OnClickListener() {
                        @Override public void onClick(View v) {
                            act.async("task.add_video", Ui.kv(
                                    "url", Ui.s(m, "url"), "file_name", Ui.s(m, "file_name"), "quality", Ui.s(m, "quality"),
                                    "headers", m.optJSONArray("headers"), "is_hls", m.optBoolean("is_hls", false),
                                    "audio_url", Ui.s(m, "audio_url"), "title", Ui.s(r, "title")),
                                    new MainActivity.Cb() {
                                        @Override public void done(boolean ok, Object data, String err) {
                                            if (ok) act.toast("已加入下载任务");
                                            else if (err != null && act.handleDupError(err)) { /* 已弹重复下载选择窗 */ }
                                            else act.toast(err != null ? err : "添加任务失败");
                                        }
                                    });
                        }
                    });
                    LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(40));
                    blp.topMargin = Ui.dp(6);
                    mc.addView(dl, blp);
                    parseResultBox.addView(mc);
                }
            }

            // 长文案窗口放在下载卡下面：标题区限 1 行来源行 + 固定限高内部滚动文字框
            LinearLayout info = Ui.card(act);
            String author = Ui.s(r, "author");
            String pl = Ui.s(r, "platform_label");
            String sub = (author.length() > 0 ? author + " · " : "") + pl;
            TextView subTv = Ui.tv(act, sub, 12, Ui.muted, false);
            Ui.oneLine(subTv);
            info.addView(subTv);

            boolean land = Ui.isLandscape(act);
            String fullText = Ui.s(r, "title", "");
            String extra = Ui.s(r, "text", "");
            if (extra.length() > 0 && !fullText.contains(extra)) {
                fullText = fullText.length() > 0 ? (fullText + "\n" + extra) : extra;
            }
            if (fullText.length() > 0) {
                BoundedScrollView bsv = new BoundedScrollView(act, Ui.dp(land ? 72 : 120));
                bsv.setBackground(Ui.shapeStroke(Ui.bg, Ui.border, 8));
                TextView tv = Ui.tv(act, fullText, 12.5f, Ui.text2, false);
                tv.setLineSpacing(0, 1.15f);
                tv.setPadding(Ui.dp(10), Ui.dp(8), Ui.dp(10), Ui.dp(8));
                bsv.addView(tv);
                LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                slp.topMargin = Ui.dp(8);
                info.addView(bsv, slp);
            }
            String notice = Ui.s(r, "notice");
            if (notice.length() > 0) {
                TextView ntv = Ui.tv(act, notice, 11.5f, Ui.warnFg, false);
                ntv.setMaxLines(2);
                ntv.setEllipsize(android.text.TextUtils.TruncateAt.END);
                info.addView(ntv);
            }
            parseResultBox.addView(info);
        }
    }

    private void favCurrentInput() {
        String text = inputEdit.getText().toString().trim();
        if (text.isEmpty()) { act.toast("请先输入链接再收藏"); return; }
        act.runSyncInBg("yunx.fav_toggle", Ui.kv("text", text, "title", ""), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    boolean faved = d != null && d.optBoolean("faved", false);
                    act.toast(faved ? "已加入收藏" : "已取消收藏");
                    loadFavorites();
                } else act.toast(err);
            }
        });
    }

    private void loadFavorites() {
        act.async("yunx.favs", Ui.kv(), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok && parseResultBox != null) {
                    JSONObject d = Ui.jo(data);
                    JSONArray favs = d != null ? d.optJSONArray("favs") : null;
                    renderDefaultParseBox(favs);
                }
            }
        });
    }

    private void renderDefaultParseBox(JSONArray favs) {
        parseScroll.setVisibility(View.VISIBLE);
        shareView.setVisibility(View.GONE);
        parseResultBox.removeAllViews();
        LinearLayout fc = Ui.card(act);
        fc.addView(Ui.tv(act, "收藏夹" + (favs != null ? (" · " + favs.length()) : ""), 14, Ui.text, true));
        if (favs == null || favs.length() == 0) {
            TextView none = Ui.sub(act, "暂无收藏。输入链接后点击上方「收藏」，或点分享结果里的收藏按钮即可保存常用链接。");
            none.setPadding(0, Ui.dp(4), 0, 0);
            fc.addView(none);
        } else {
            for (int i = 0; i < favs.length(); i++) {
                final JSONObject f = favs.optJSONObject(i);
                if (f == null) continue;
                final String url = Ui.s(f, "url");
                View div = Ui.dividerView(act);
                fc.addView(div);
                TextView title = Ui.tv(act, Ui.s(f, "title", url), 13, Ui.text, true);
                Ui.oneLine(title);
                fc.addView(title);
                TextView uTv = Ui.tv(act, url, 11.5f, Ui.muted, false);
                Ui.oneLine(uTv);
                fc.addView(uTv);
                LinearLayout row = Ui.hBox(act);
                Button parseIt = Ui.btn(act, "填入解析", Ui.BTN_NORMAL);
                parseIt.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) { Ui.setEdit(inputEdit, url); startParse(); }
                });
                row.addView(parseIt, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
                Button del = Ui.btn(act, "移除", Ui.BTN_NORMAL);
                del.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        act.async("yunx.fav_remove", Ui.kv("url", url), new MainActivity.Cb() {
                            @Override public void done(boolean ok, Object data, String err) { loadFavorites(); }
                        });
                    }
                });
                LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
                dlp.leftMargin = Ui.dp(7);
                row.addView(del, dlp);
                LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                rlp.topMargin = Ui.dp(6);
                fc.addView(row, rlp);
            }
        }
        parseResultBox.addView(fc);
    }

    // ---------------- 分享结果 ----------------
    private void renderShareResult(JSONObject r) {
        shareSessionId = Ui.s(r, "session_id");
        sharePlatformLabel = Ui.s(r, "platform_label", "分享");
        sharePasscode = Ui.s(r, "passcode", "");
        shareTrail.clear();
        shareTrail.add(new String[]{"", "根目录"});
        shareSelected.clear();
        shareFiles.clear();
        JSONArray files = r.optJSONArray("files");
        if (files != null) for (int i = 0; i < files.length(); i++) {
            JSONObject o = files.optJSONObject(i);
            if (o != null) shareFiles.add(o);
        }
        shareView.setVisibility(View.VISIBLE);
        parseScroll.setVisibility(View.GONE);
        buildShareHeader();
        shareAdapter.notifyDataSetChanged();
    }

    private void buildShareHeader() {
        shareHeaderBox.removeAllViews();
        LinearLayout wrap = Ui.vBox(act);
        wrap.setPadding(Ui.dp(12), Ui.dp(2), Ui.dp(12), Ui.dp(4));

        HorizontalScrollView hsv = new HorizontalScrollView(act);
        hsv.setHorizontalScrollBarEnabled(false);
        LinearLayout crumbs = Ui.hBox(act);
        for (int i = 0; i < shareTrail.size(); i++) {
            final int idx = i;
            String name = shareTrail.get(i)[1];
            String label = (i == 0 ? sharePlatformLabel : name) + (i < shareTrail.size() - 1 ? " › " : "");
            Button b = Ui.btn(act, label, i == shareTrail.size() - 1 ? Ui.BTN_SUBTLE : Ui.BTN_NORMAL);
            b.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) { openShareTrail(idx); }
            });
            LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            blp.rightMargin = Ui.dp(4);
            crumbs.addView(b, blp);
        }
        hsv.addView(crumbs);
        wrap.addView(hsv);

        if (sharePasscode.length() > 0) {
            TextView pwPill = Ui.warnPill(act, "提取码 " + sharePasscode);
            LinearLayout.LayoutParams plp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            plp.topMargin = Ui.dp(6);
            wrap.addView(pwPill, plp);
        }

        boolean allSel = shareFiles.size() > 0 && shareSelected.size() == shareFiles.size();
        wrap.addView(Ui.btnRow(act, Ui.BTN_NORMAL, new String[]{allSel ? "取消全选" : "全选", "下载所选", "转存"}, new View.OnClickListener[]{
                new View.OnClickListener() { @Override public void onClick(View v) {
                    if (shareSelected.size() == shareFiles.size()) shareSelected.clear();
                    else { shareSelected.clear(); for (JSONObject f : shareFiles) shareSelected.add(Ui.s(f, "id")); }
                    buildShareHeader();
                    shareAdapter.notifyDataSetChanged();
                } },
                new View.OnClickListener() { @Override public void onClick(View v) { downloadSelectedShare(); } },
                new View.OnClickListener() { @Override public void onClick(View v) { saveSelectedShare(); } },
        }));
        TextView countTv = Ui.sub(act, "已选 " + shareSelected.size() + " / " + shareFiles.size() + " 项 · 点击文件夹进入子目录");
        wrap.addView(countTv);
        shareHeaderBox.addView(wrap);
    }

    private void openShareTrail(int index) {
        if (index < 0 || index >= shareTrail.size()) return;
        final String dirId = shareTrail.get(index)[0];
        final List<String[]> newTrail = new ArrayList<>();
        for (int i = 0; i <= index; i++) newTrail.add(shareTrail.get(i));
        act.async("yunx.share_list", Ui.kv("session_id", shareSessionId, "dir_id", dirId), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    shareTrail.clear();
                    shareTrail.addAll(newTrail);
                    shareFiles.clear();
                    JSONArray files = d != null ? d.optJSONArray("files") : null;
                    if (files != null) for (int i = 0; i < files.length(); i++) {
                        JSONObject o = files.optJSONObject(i);
                        if (o != null) shareFiles.add(o);
                    }
                    shareSelected.clear();
                    buildShareHeader();
                    shareAdapter.notifyDataSetChanged();
                } else act.toast(err);
            }
        });
    }

    private JSONArray selectedShareEntries() {
        JSONArray out = new JSONArray();
        for (JSONObject f : shareFiles) {
            if (shareSelected.contains(Ui.s(f, "id"))) out.put(f);
        }
        return out;
    }

    private void downloadSelectedShare() {
        JSONArray sel = selectedShareEntries();
        if (sel.length() == 0) { act.toast("请先勾选要下载的文件"); return; }
        act.async("yunx.share_download", Ui.kv("session_id", shareSessionId, "entries", sel), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    int c = d != null ? d.optInt("count", 0) : 0;
                    int sk = d != null ? d.optInt("skipped", 0) : 0;
                    if (c == 0 && sk > 0) act.toastWarn("所选文件已在下载任务中，未重复添加");
                    else if (sk > 0) act.toastWarn("已添加 " + c + " 个任务，跳过 " + sk + " 个重复任务");
                    else act.toast("已添加 " + c + " 个下载任务");
                } else if (!act.handleDupError(err)) act.toast(err);
            }
        });
    }

    private void saveSelectedShare() {
        JSONArray sel = selectedShareEntries();
        if (sel.length() == 0) { act.toast("请先勾选要转存的文件"); return; }
        act.async("yunx.share_save", Ui.kv("session_id", shareSessionId, "entries", sel), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    act.toast(d != null ? Ui.s(d, "msg", "已转存到我的网盘（根目录）") : "已转存");
                } else act.toast(err);
            }
        });
    }

    private final class ShareAdapter extends BaseAdapter {
        @Override public int getCount() { return shareFiles.size(); }
        @Override public Object getItem(int position) { return shareFiles.get(position); }
        @Override public long getItemId(int position) { return position; }
        @Override public View getView(int position, View convertView, ViewGroup parent) {
            LinearLayout wrap;
            if (convertView instanceof LinearLayout) { wrap = (LinearLayout) convertView; wrap.removeAllViews(); }
            else {
                wrap = new LinearLayout(act); wrap.setOrientation(LinearLayout.VERTICAL);
                wrap.setPadding(Ui.dp(12), Ui.dp(4), Ui.dp(12), Ui.dp(4));
            }
            final JSONObject f = shareFiles.get(position);
            final String id = Ui.s(f, "id");
            final boolean isDir = f.optBoolean("is_dir", false);
            LinearLayout card = Ui.vBox(act);
            card.setBackground(Ui.pressableBg(Ui.card, Ui.border, 10));
            card.setPadding(Ui.dp(12), Ui.dp(8), Ui.dp(12), Ui.dp(8));
                        {
                LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                clp.topMargin = Ui.dp(4); clp.bottomMargin = Ui.dp(4);
                card.setLayoutParams(clp);
            }
            wrap.addView(card);

            LinearLayout row = Ui.hBox(act);
            row.setGravity(Gravity.CENTER_VERTICAL);
            CheckBox cb = new CheckBox(act); Ui.styleCheckBox(cb);
            cb.setChecked(shareSelected.contains(id));
            cb.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (shareSelected.contains(id)) shareSelected.remove(id); else shareSelected.add(id);
                    buildShareHeader();
                }
            });
            row.addView(cb, new LinearLayout.LayoutParams(Ui.dp(40), ViewGroup.LayoutParams.WRAP_CONTENT));

            ImageView sic = new ImageView(act);
            sic.setImageDrawable(new Ui.EntryIconDrawable(isDir, Ui.dp(24)));
            sic.setScaleType(ImageView.ScaleType.CENTER);
            LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(Ui.dp(30), Ui.dp(30));
            slp.rightMargin = Ui.dp(8);
            row.addView(sic, slp);

            LinearLayout col = Ui.vBox(act);
            TextView name = Ui.tv(act, Ui.s(f, "name"), 13.5f, Ui.text, isDir);
            name.setMaxLines(2);
            col.addView(name);
            String sz = isDir ? "文件夹" : Ui.sizeText(f.optLong("size", 0));
            String mt = Ui.s(f, "mtime_text");
            col.addView(Ui.sub(act, sz + (mt.length() > 0 ? (" · " + mt) : "")));
            row.addView(col, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            card.addView(row);

            card.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (isDir) {
                        shareTrail.add(new String[]{id, Ui.s(f, "name")});
                        act.async("yunx.share_list", Ui.kv("session_id", shareSessionId, "dir_id", id), new MainActivity.Cb() {
                            @Override public void done(boolean ok, Object data, String err) {
                                if (ok) {
                                    shareFiles.clear();
                                    JSONObject d = Ui.jo(data);
                                    JSONArray files = d != null ? d.optJSONArray("files") : null;
                                    if (files != null) for (int i = 0; i < files.length(); i++) {
                                        JSONObject o = files.optJSONObject(i);
                                        if (o != null) shareFiles.add(o);
                                    }
                                    shareSelected.clear();
                                    buildShareHeader();
                                    shareAdapter.notifyDataSetChanged();
                                } else {
                                    shareTrail.remove(shareTrail.size() - 1);
                                    act.toast(err);
                                }
                            }
                        });
                    } else {
                        if (shareSelected.contains(id)) shareSelected.remove(id); else shareSelected.add(id);
                        buildShareHeader();
                        shareAdapter.notifyDataSetChanged();
                    }
                }
            });
            return wrap;
        }
    }

    // ---------------- 账号平台 ----------------
    private void loadAccounts() {
        act.async("accounts.list", Ui.kv(), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    lastAccountsData = d;
                    renderAccounts(d);
                    maybeAutoRefreshQuota(d);
                }
            }
        });
    }

    /** 已登录网盘缺少容量缓存时自动后台拉取一次（60 秒冷却，登录平台数变化时立即重拉）。 */
    private void maybeAutoRefreshQuota(JSONObject d) {
        if (d == null) return;
        int panLogged = d.optInt("pan_logged", 0);
        boolean loginCountChanged = panLogged != lastSeenPanLogged;
        lastSeenPanLogged = panLogged;
        if (panLogged <= 0 || quotaRefreshing) return;
        long now = System.currentTimeMillis();
        if (!loginCountChanged && now - lastQuotaRefreshAt < 60_000L) return;

        boolean need = false;
        JSONArray pan = d.optJSONArray("pan");
        if (pan != null) {
            for (int i = 0; i < pan.length(); i++) {
                JSONObject it = pan.optJSONObject(i);
                if (it == null || !it.optBoolean("logged", false) || !it.optBoolean("can_drive", false)) continue;
                JSONObject info = quotaInfoOf(it);
                if (info == null || (!info.optBoolean("unlimited", false) && info.optLong("total", 0L) <= 0L) || !info.optBoolean("valid", true)) { need = true; break; }
            }
        }
        if (!need) return;
        quotaRefreshing = true;
        lastQuotaRefreshAt = now;
        act.async("accounts.refresh", Ui.kv(), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                quotaRefreshing = false;
                if (ok) loadAccounts();
            }
        });
    }

    private JSONObject quotaInfoOf(JSONObject item) {
        if (item == null) return null;
        JSONObject p = Ui.jo(item.opt("primary"));
        return p != null ? p.optJSONObject("info") : null;
    }

    private static String fmtCapBytes(long bytes) {
        String[] u = {"B", "KB", "MB", "GB", "TB"};
        double v = Math.max(0L, bytes);
        int idx = 0;
        while (v >= 1024 && idx < u.length - 1) { v /= 1024; idx++; }
        return idx == 0 ? (bytes + " B") : String.format(java.util.Locale.ROOT, "%.2f %s", v, u[idx]);
    }

    private void renderAccounts(JSONObject d) {
        accountsBox.removeAllViews();
        if (d == null) {
            TextView t = Ui.body(act, "加载账号信息失败，切换页签重试");
            t.setPadding(Ui.dp(14), Ui.dp(8), Ui.dp(14), 0);
            accountsBox.addView(t);
            return;
        }
        accountsBox.addView(sectionTitle("云盘账号", "已登录 " + d.optInt("pan_logged", 0) + "/" + d.optInt("pan_total", 0), new View.OnClickListener() {
            @Override public void onClick(View v) { refreshAllAccounts(); }
        }));
        addAccountCards(d.optJSONArray("pan"));

        accountsBox.addView(sectionTitle("视频账号", "已登录 " + d.optInt("video_logged", 0) + "/" + d.optInt("video_total", 0), null));
        addAccountCards(d.optJSONArray("video"));
    }

    /** 云盘标题栏刷新按钮：与桌面端「刷新」一致，重新校验全部网盘 / 视频账号登录态并刷新昵称、容量等信息。 */
    private void refreshAllAccounts() {
        if (accountsRefreshing || quotaRefreshing) {
            act.toast("正在刷新所有网盘信息…");
            return;
        }
        accountsRefreshing = true;
        quotaRefreshing = true;
        lastQuotaRefreshAt = System.currentTimeMillis();
        act.toast("正在刷新所有网盘信息…");
        if (lastAccountsData != null) renderAccounts(lastAccountsData);
        act.async("accounts.refresh", Ui.kv(), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                accountsRefreshing = false;
                quotaRefreshing = false;
                if (ok) {
                    loadAccounts();
                    act.toast("已刷新所有网盘信息");
                } else {
                    if (lastAccountsData != null) renderAccounts(lastAccountsData);
                    act.toast("刷新失败：" + (err == null || err.trim().isEmpty() ? "请稍后重试" : err.trim()));
                }
            }
        });
    }

    /** 网盘平台卡片列表：横排紧凑单行卡片，竖向单列（与参考样式一致）。 */
    private void addAccountCards(JSONArray arr) {
        if (arr == null) return;
        for (int i = 0; i < arr.length(); i++) {
            LinearLayout card = buildAccountCard(arr.optJSONObject(i));
            if (card != null) {
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.setMargins(Ui.dp(12), Ui.dp(3), Ui.dp(12), Ui.dp(3));
                accountsBox.addView(card, lp);
            }
        }
    }

    private LinearLayout sectionTitle(String label, String pillText) {
        return sectionTitle(label, pillText, null);
    }

    private LinearLayout sectionTitle(String label, String pillText, View.OnClickListener refreshCb) {
        LinearLayout row = Ui.hBox(act);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(Ui.dp(14), Ui.dp(10), Ui.dp(14), Ui.dp(2));
        row.addView(Ui.tv(act, label, 15, Ui.text, true));
        TextView pill = Ui.tv(act, pillText, 11.5f, Ui.muted, false);
        pill.setPadding(Ui.dp(8), Ui.dp(2), Ui.dp(8), Ui.dp(2));
        pill.setBackground(Ui.shape(Ui.accentBg, 10));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.leftMargin = Ui.dp(8);
        row.addView(pill, lp);
        if (refreshCb != null) {
            if (accountsRefreshing) {
                TextView busy = Ui.tv(act, "刷新中…", 11.5f, Ui.muted, false);
                LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                blp.leftMargin = Ui.dp(8);
                row.addView(busy, blp);
            }
            View spacer = new View(act);
            row.addView(spacer, new LinearLayout.LayoutParams(0, 1, 1f));
            android.widget.ImageButton refresh = new android.widget.ImageButton(act);
            refresh.setImageDrawable(new Ui.LineIconDrawable(Ui.LineIconDrawable.KIND_REFRESH, Ui.text2, Ui.dp(18)));
            refresh.setScaleType(ImageView.ScaleType.CENTER);
            refresh.setPadding(0, 0, 0, 0);
            refresh.setContentDescription("刷新所有网盘信息");
            refresh.setBackground(Ui.pressableBg(Ui.card, Ui.border, 8));
            refresh.setEnabled(!accountsRefreshing && !quotaRefreshing);
            refresh.setAlpha(accountsRefreshing || quotaRefreshing ? 0.4f : 1f);
            refresh.setOnClickListener(refreshCb);
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(Ui.dp(32), Ui.dp(32));
            row.addView(refresh, rlp);
        }
        return row;
    }

    private Button inlineAcctBtn(String label, int kind, int widthDp, View.OnClickListener cb) {
        Button b = Ui.btn(act, label, kind);
        b.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12f);
        Ui.oneLine(b);
        b.setPadding(Ui.dp(6), 0, Ui.dp(6), 0);
        b.setMinHeight(Ui.dp(34)); b.setMinimumHeight(Ui.dp(34));
        b.setOnClickListener(cb);
        return b;
    }

    private void addInlineAcctBtns(LinearLayout row, String[] labels, int[] kinds, int[] widths, View.OnClickListener[] cbs) {
        for (int i = 0; i < labels.length; i++) {
            View btnView;
            LinearLayout.LayoutParams lp;
            if ("更多".equals(labels[i])) {
                android.widget.ImageButton more = new android.widget.ImageButton(act);
                more.setImageDrawable(new Ui.VertDotsDrawable(Ui.text2, Ui.dp(18)));
                more.setScaleType(ImageView.ScaleType.CENTER);
                more.setPadding(0, 0, 0, 0);
                more.setContentDescription("更多");
                more.setBackground(Ui.pressableBg(Ui.card, Ui.border, 8));
                more.setOnClickListener(cbs[i]);
                btnView = more;
                lp = new LinearLayout.LayoutParams(Ui.dp(34), Ui.dp(34));
            } else {
                btnView = inlineAcctBtn(labels[i], kinds[i], widths[i], cbs[i]);
                lp = new LinearLayout.LayoutParams(Ui.dp(widths[i]), Ui.dp(34));
            }
            if (i > 0) lp.leftMargin = Ui.dp(6);
            row.addView(btnView, lp);
        }
    }

    private final java.util.Set<String> autoVideoInfoTried = new java.util.HashSet<>();

    private LinearLayout buildAccountCard(final JSONObject item) {
        if (item == null) return null;
        LinearLayout card = new LinearLayout(act);
        card.setOrientation(LinearLayout.HORIZONTAL);
        card.setGravity(Gravity.CENTER_VERTICAL);
        card.setBackground(Ui.pressableBg(Ui.card, Ui.border, 10));
        card.setPadding(Ui.dp(11), Ui.dp(9), Ui.dp(11), Ui.dp(9));

        // 左侧平台全彩 Logo
        View badge = Ui.platformLogoView(act, Ui.s(item, "key"), Ui.s(item, "label"), 36);
        LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(Ui.dp(36), Ui.dp(36));
        blp.rightMargin = Ui.dp(10);
        card.addView(badge, blp);

        // 中间：第一行平台名（+昵称/账号数胶囊），第二行容量进度条与容量说明 / 登录描述
        LinearLayout col = Ui.vBox(act);
        LinearLayout nameRow = Ui.hBox(act);
        nameRow.setGravity(Gravity.CENTER_VERTICAL);
        boolean logged = item.optBoolean("logged", false);
        boolean canDrive = item.optBoolean("can_drive", false);
        final boolean isVideo = item.optBoolean("is_video", false);
        JSONObject pObj = Ui.jo(item.opt("primary"));
        final boolean acctInvalid = logged && pObj != null && pObj.optBoolean("invalid", false);
        String pn = logged && pObj != null ? Ui.s(pObj, "name") : "";
        String title = Ui.s(item, "label");
        TextView nameTv = Ui.tv(act, title, 14, Ui.text, true);
        nameTv.setSingleLine(true);
        nameRow.addView(nameTv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        final boolean nickShownOnTop = logged && pn.length() > 0 && !pn.equals(title) && !pn.startsWith("http") && !pn.startsWith("已登录");
        if (nickShownOnTop) {
            TextView nickTv = Ui.tv(act, pn, 11.5f, acctInvalid ? Ui.warnFg : Ui.muted, false);
            Ui.oneLine(nickTv);
            LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            nlp.leftMargin = Ui.dp(6);
            nameRow.addView(nickTv, nlp);
        } else {
            View sp = new View(act);
            nameRow.addView(sp, new LinearLayout.LayoutParams(0, 1, 1f));
        }
        int acctN = item.optInt("account_count", 0);
        if (acctN > 1) {
            TextView cntPill = Ui.tv(act, acctN + " 个账号", 11, Ui.muted, false);
            cntPill.setPadding(Ui.dp(6), Ui.dp(2), Ui.dp(6), Ui.dp(2));
            cntPill.setBackground(Ui.shape(Ui.accentBg, 10));
            LinearLayout.LayoutParams cplp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            cplp.leftMargin = Ui.dp(5);
            nameRow.addView(cntPill, cplp);
        }
        col.addView(nameRow);

        JSONObject info = quotaInfoOf(item);
        boolean hasQuota = logged && !acctInvalid && info != null && info.optLong("total", 0L) > 0L;
        boolean unlimited = logged && !acctInvalid && info != null && info.optBoolean("unlimited", false);

        if (hasQuota) {
            final long used = info.optLong("used", 0L);
            final long total = info.optLong("total", 1L);
            float frac = Math.max(0f, Math.min(1f, used / (float) total));
            int pct = Math.round(frac * 100f);

            LinearLayout qRow = Ui.hBox(act);
            qRow.setGravity(Gravity.CENTER_VERTICAL);
            qRow.setPadding(0, Ui.dp(4), 0, 0);

            // 细进度条（轨道 Ui.border + 填充 Ui.accent，与桌面 progress_bar 同色）
            FrameLayout barWrap = new FrameLayout(act);
            View track = new View(act);
            track.setBackground(Ui.shape(Ui.border, 2));
            barWrap.addView(track, new FrameLayout.LayoutParams(Ui.dp(36), Ui.dp(4)));
            View fill = new View(act);
            fill.setBackground(Ui.shape(Ui.accent, 2));
            int fillW = Math.max(4, Math.round(36 * frac));
            barWrap.addView(fill, new FrameLayout.LayoutParams(Ui.dp(fillW), Ui.dp(4)));
            LinearLayout.LayoutParams barLp = new LinearLayout.LayoutParams(Ui.dp(36), Ui.dp(4));
            barLp.rightMargin = Ui.dp(6);
            qRow.addView(barWrap, barLp);

            String capText = "已用 " + fmtCapBytes(used) + " / " + fmtCapBytes(total) + " (" + pct + "%)";
            TextView capTv = Ui.tv(act, capText, 11.5f, Ui.muted, false);
            capTv.setMaxLines(3);
            qRow.addView(capTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            col.addView(qRow);
        } else {
            String secondLine;
            if (acctInvalid) {
                String pa = pObj != null ? Ui.s(pObj, "acct_text") : "";
                boolean pnShownTop = pn.length() > 0 && !pn.equals(title) && !pn.startsWith("http") && !pn.startsWith("已登录");
                if (pa.length() > 0 && (!pnShownTop || !pa.substring(2).equals(pn))) {
                    secondLine = pa;
                } else if (!pnShownTop && pn.length() > 0) {
                    secondLine = pn;
                } else {
                    secondLine = "凭据已保存，重新登录后恢复使用";
                }
            } else if (logged) {
                String pa = pObj != null ? Ui.s(pObj, "acct_text") : "";
                if (isVideo) {
                    secondLine = pa.length() > 0 ? pa : (nickShownOnTop ? "已登录 · 点卡片查看账号详情" : (pn.length() > 0 && !pn.equals(title) && !pn.startsWith("已登录") ? pn : "已登录"));
                } else if (unlimited) {
                    secondLine = pa.length() > 0 ? (pa + " · 存储空间：不限") : "存储空间：不限";
                } else {
                    String base = pa.length() > 0 ? pa : pn;
                    if (base.length() == 0) base = "已登录";
                    secondLine = base + (canDrive ? (quotaRefreshing ? " · 容量读取中…" : " · 点 ⋮ 刷新容量") : "");
                }
            } else {
                secondLine = Ui.s(item, "desc", "登录后自动获取登录态");
            }
            if (acctInvalid) {
                LinearLayout stRow = Ui.hBox(act);
                stRow.setGravity(Gravity.CENTER_VERTICAL);
                stRow.setPadding(0, Ui.dp(3), 0, 0);
                TextView stTv = Ui.tv(act, secondLine, 12, Ui.muted, false);
                stTv.setMaxLines(2);
                stRow.addView(stTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
                TextView invalidPill = Ui.warnPill(act, "登录态失效");
                LinearLayout.LayoutParams iplp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                iplp.leftMargin = Ui.dp(6);
                stRow.addView(invalidPill, iplp);
                col.addView(stRow);
            } else {
                TextView stTv = Ui.tv(act, secondLine, 12, Ui.muted, false);
                stTv.setMaxLines(3);
                stTv.setPadding(0, Ui.dp(3), 0, 0);
                col.addView(stTv);
            }
        }

        LinearLayout.LayoutParams colp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        colp.rightMargin = Ui.dp(7);
        card.addView(col, colp);

        // 右侧同一行内联按钮：主操作实心黑（BTN_PRIMARY），更多为描边次按钮（BTN_NORMAL）
        if (item.optBoolean("web_active", false)) {
            addInlineAcctBtns(card, new String[]{"取消登录"}, new int[]{Ui.BTN_PRIMARY}, new int[]{74}, new View.OnClickListener[]{
                    new View.OnClickListener() { @Override public void onClick(View v) {
                        act.sync("accounts.web_cancel", Ui.kv());
                        loadAccounts();
                    } },
            });
        } else if (acctInvalid) {
            addInlineAcctBtns(card, new String[]{"去登录", "更多"}, new int[]{Ui.BTN_PRIMARY, Ui.BTN_NORMAL}, new int[]{76, 50}, new View.OnClickListener[]{
                    new View.OnClickListener() { @Override public void onClick(View v) { showLoginChooser(item, false); } },
                    new View.OnClickListener() { @Override public void onClick(View v) { showAccountMore(item); } },
            });
        } else if (logged) {
            if (canDrive) {
                // 已登录可直接点击卡片进入网盘，右侧只留竖排三点菜单
                addInlineAcctBtns(card, new String[]{"更多"}, new int[]{Ui.BTN_NORMAL}, new int[]{34}, new View.OnClickListener[]{
                        new View.OnClickListener() { @Override public void onClick(View v) { showAccountMore(item); } },
                });
            } else if (isVideo) {
                // 视频平台无网盘容量，去掉会误报容量的「账号信息」按钮，统一留 ⋮ 菜单，点卡片看账号详情
                addInlineAcctBtns(card, new String[]{"更多"}, new int[]{Ui.BTN_NORMAL}, new int[]{34}, new View.OnClickListener[]{
                        new View.OnClickListener() { @Override public void onClick(View v) { showAccountMore(item); } },
                });
            } else {
                addInlineAcctBtns(card, new String[]{"账号信息", "更多"}, new int[]{Ui.BTN_PRIMARY, Ui.BTN_NORMAL}, new int[]{76, 34}, new View.OnClickListener[]{
                        new View.OnClickListener() { @Override public void onClick(View v) { refreshAccountInfo(item, true); } },
                        new View.OnClickListener() { @Override public void onClick(View v) { showAccountMore(item); } },
                });
            }
        } else if (item.optBoolean("web_supported", false) || item.optBoolean("pwd_supported", false)) {
            addInlineAcctBtns(card, new String[]{"去登录", "更多"}, new int[]{Ui.BTN_PRIMARY, Ui.BTN_NORMAL}, new int[]{70, 34}, new View.OnClickListener[]{
                    new View.OnClickListener() { @Override public void onClick(View v) { showLoginChooser(item, false); } },
                    new View.OnClickListener() { @Override public void onClick(View v) { showAccountMore(item); } },
            });
        } else {
            addInlineAcctBtns(card, new String[]{"更多"}, new int[]{Ui.BTN_NORMAL}, new int[]{34}, new View.OnClickListener[]{
                    new View.OnClickListener() { @Override public void onClick(View v) { showAccountMore(item); } },
            });
        }

        // 点击卡片：已登录未失效进入网盘；未登录或登录失效去登录（子按钮自行消费点击不触发卡片）
        final boolean canEnterDrive = logged && !acctInvalid && canDrive;
        final boolean canGoLogin = !item.optBoolean("web_active", false)
                && (acctInvalid || (!logged && (item.optBoolean("web_supported", false) || item.optBoolean("pwd_supported", false))));
        if (canEnterDrive) {
            card.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) { enterDrive(Ui.s(item, "key"), Ui.s(item, "label")); }
            });
        } else if (canGoLogin) {
            card.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) { showLoginChooser(item, false); }
            });
        } else if (logged && isVideo) {
            // 视频账号点击卡片查看账号详情（昵称、ID、登录时间、校验状态等），不再触发容量查询
            card.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) { showAccountMore(item); }
            });
            if (!acctInvalid && !nickShownOnTop && autoVideoInfoTried.add(Ui.s(item, "key"))) {
                // 已登录但还没拉到昵称/ID 的视频账号，首次展示时自动静默拉取一次
                act.ui.postDelayed(new Runnable() {
                    @Override public void run() { refreshAccountInfo(item, false); }
                }, 350);
            }
        }
        return card;
    }

    private void refreshAccountInfo(JSONObject item, boolean manual) {
        final String key = Ui.s(item, "key");
        final boolean videoAcct = item.optBoolean("is_video", false);
        act.async("accounts.refresh", Ui.kv("key", key), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    loadAccounts();
                    if (manual && (d == null || d.optInt("updated", 0) == 0)) {
                        act.toast(videoAcct ? "未获取到用户信息（网络异常或未登录）" : "未获取到网盘容量信息");
                    } else if (manual) act.toast("已刷新账号信息");
                } else if (manual) act.toast(err);
            }
        });
    }

    private void showLoginChooser(final JSONObject item, final boolean newAccount) {
        final String label = Ui.s(item, "label");
        final boolean web = item.optBoolean("web_supported", false);
        final boolean pwd = item.optBoolean("pwd_supported", false);
        LinearLayout box = Ui.vBox(act);
        final Dialog[] holder = new Dialog[1];
        List<String> labels = new ArrayList<>();
        List<Runnable> runnables = new ArrayList<>();
        if (web) {
            labels.add("网页登录（自动获取 Cookie）");
            runnables.add(new Runnable() { @Override public void run() { startWebLogin(item, newAccount); } });
        }
        if (pwd || "webdav".equals(Ui.s(item, "key"))) {
            labels.add("账号密码登录");
            runnables.add(new Runnable() { @Override public void run() { showPasswordDialog(item, newAccount); } });
        }
        labels.add("手动粘贴 Cookie / 凭证");
        runnables.add(new Runnable() { @Override public void run() { showCookieDialog(item, newAccount); } });
        labels.add("打开平台官网 ↗");
        runnables.add(new Runnable() { @Override public void run() { act.openUrl(Ui.s(item, "web")); } });

        for (int i = 0; i < labels.size(); i++) {
            final Runnable r = runnables.get(i);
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
        holder[0] = Ui.modal(act, label + " · 选择登录方式", box, "取消");
        holder[0].show();
    }

    private void startWebLogin(JSONObject item, boolean newAccount) {
        final String key = Ui.s(item, "key");
        final String label = Ui.s(item, "label");
        loadAccounts();
        act.toast("已打开 " + label + " 登录窗口，请在窗口中完成登录");
        act.async("accounts.login_web", Ui.kv("key", key, "new_account", newAccount), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                loadAccounts();
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    act.toast(d != null ? Ui.s(d, "msg", "登录成功") : "登录成功");
                    // 网盘类顺带拉取昵称/容量
                    act.async("accounts.refresh", Ui.kv("key", key), new MainActivity.Cb() {
                        @Override public void done(boolean ok2, Object d2, String e2) { loadAccounts(); }
                    });
                } else {
                    act.toast(err);
                }
            }
        });
    }

    private void showPasswordDialog(final JSONObject item, final boolean newAccount) {
        final String key = Ui.s(item, "key");
        LinearLayout box = Ui.vBox(act);
        box.setPadding(Ui.dp(18), Ui.dp(4), Ui.dp(18), Ui.dp(4));
        final EditText urlEdit, nameEdit;
        if ("webdav".equals(key)) {
            box.addView(Ui.tv(act, "WebDAV 地址", 12.5f, Ui.text2, true));
            urlEdit = Ui.input(act, "https://dav.example.com/dav", false);
            box.addView(urlEdit);
            nameEdit = Ui.input(act, "备注名称（可留空）", false);
            box.addView(nameEdit);
        } else {
            urlEdit = null; nameEdit = null;
        }
        box.addView(Ui.tv(act, "账号", 12.5f, Ui.text2, true));
        final EditText userEdit = Ui.input(act, "登录账号 / 邮箱 / 手机号", false);
        box.addView(userEdit);
        box.addView(Ui.tv(act, "密码", 12.5f, Ui.text2, true));
        final Ui.PassField pass = new Ui.PassField(act, "登录密码");
        box.addView(pass.row);

        final AlertDialog d = Ui.alert(act).setTitle(Ui.s(item, "label") + " · 账号密码登录").setView(box)
                .setNegativeButton("取消", null).setPositiveButton("登录", null).create();
        d.setOnShowListener(new DialogInterface.OnShowListener() {
            @Override public void onShow(DialogInterface dialog) {
                d.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        Ui.hideKeyboard(act, userEdit);
                        JSONObject args = Ui.kv("key", key, "user", userEdit.getText().toString(), "pass", pass.text(),
                                "url", urlEdit != null ? urlEdit.getText().toString() : "",
                                "name", nameEdit != null ? nameEdit.getText().toString() : "", "new_account", newAccount);
                        act.toast("正在验证并登录…");
                        act.async("accounts.login_password", args, new MainActivity.Cb() {
                            @Override public void done(boolean ok, Object data, String err) {
                                if (ok) {
                                    act.toast("登录成功");
                                    loadAccounts();
                                    d.dismiss();
                                    act.async("accounts.refresh", Ui.kv("key", key), new MainActivity.Cb() {
                                        @Override public void done(boolean ok2, Object d2, String e2) { loadAccounts(); }
                                    });
                                } else {
                                    Ui.showInfo(act, "登录失败", err);
                                }
                            }
                        });
                    }
                });
                d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
                d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
            }
        });
        d.show();
    }

    private void showCookieDialog(final JSONObject item, final boolean newAccount) {
        LinearLayout box = Ui.vBox(act);
        box.setPadding(Ui.dp(18), Ui.dp(4), Ui.dp(18), Ui.dp(4));
        TextView hint = Ui.tv(act, Ui.s(item, "hint", "粘贴完整 Cookie 字符串后保存"), 12, Ui.muted, false);
        box.addView(hint);
        final EditText cookieEdit = Ui.input(act, "在此粘贴 Cookie / 凭证（支持长按粘贴）", true);
        cookieEdit.setMinLines(4);
        box.addView(cookieEdit);

        final AlertDialog d = Ui.alert(act).setTitle(Ui.s(item, "label") + " · 手动凭证").setView(box)
                .setNegativeButton("取消", null)
                .setNeutralButton("粘贴", null)
                .setPositiveButton("保存", null).create();
        d.setOnShowListener(new DialogInterface.OnShowListener() {
            @Override public void onShow(DialogInterface dialog) {
                d.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        String c = cookieEdit.getText().toString().trim();
                        if (c.isEmpty()) { act.toast("请先粘贴 Cookie"); return; }
                        Ui.hideKeyboard(act, cookieEdit);
                        act.async("accounts.login_cookie", Ui.kv("key", Ui.s(item, "key"), "cookie", c, "new_account", newAccount), new MainActivity.Cb() {
                            @Override public void done(boolean ok, Object data, String err) {
                                if (ok) { act.toast("已保存凭证"); loadAccounts(); d.dismiss(); }
                                else act.toast(err);
                            }
                        });
                    }
                });
                d.getButton(AlertDialog.BUTTON_NEUTRAL).setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        String clip = Ui.readClipboard(act);
                        if (clip.length() > 0) { Ui.setEdit(cookieEdit, clip); act.toast("已粘贴"); }
                        else act.toast("剪贴板为空");
                    }
                });
                d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
                d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
                d.getButton(AlertDialog.BUTTON_NEUTRAL).setTextColor(Ui.text);
            }
        });
        d.show();
    }

    private void showAccountMore(final JSONObject item) {
        final String key = Ui.s(item, "key");
        final LinearLayout box = Ui.vBox(act);
        final Dialog[] holder = new Dialog[1];
        final JSONArray accounts = item.optJSONArray("accounts");

        if (accounts != null && accounts.length() > 0) {
            for (int i = 0; i < accounts.length(); i++) {
                final JSONObject a = accounts.optJSONObject(i);
                if (a == null) continue;
                final String id = Ui.s(a, "id");
                LinearLayout ac = Ui.vBox(act);
                ac.setBackground(Ui.pressableBg(Ui.bg, Ui.border, 8));
                ac.setPadding(Ui.dp(10), Ui.dp(8), Ui.dp(10), Ui.dp(8));
                ac.addView(Ui.tv(act, Ui.s(a, "name") + (a.optBoolean("is_primary", false) ? "  [主账号]" : ""), 13, Ui.text, true));
                String acctTxtV = Ui.s(a, "acct_text");
                TextView via = Ui.sub(act, Ui.s(a, "via_label") + (acctTxtV.length() > 0 ? " · " + acctTxtV : "") + " · " + Ui.s(a, "login_time"));
                ac.addView(via);

                final boolean isP = a.optBoolean("is_primary", false);
                String[] labels = isP ? new String[]{"改备注", "退出该账号"} : new String[]{"设主账号", "改备注", "退出"};
                View.OnClickListener[] cbs = new View.OnClickListener[labels.length];
                if (!isP) {
                    cbs[0] = new View.OnClickListener() { @Override public void onClick(View v) {
                        holder[0].dismiss(); doAccountManage(key, id, "set_primary", "");
                    }};
                    cbs[1] = new View.OnClickListener() { @Override public void onClick(View v) {
                        holder[0].dismiss(); showRenameAccount(key, id);
                    }};
                    cbs[2] = new View.OnClickListener() { @Override public void onClick(View v) { confirmRemoveAccount(key, id, item.optInt("account_count", 1)); } };
                } else {
                    cbs[0] = new View.OnClickListener() { @Override public void onClick(View v) {
                        holder[0].dismiss(); showRenameAccount(key, id);
                    }};
                    cbs[1] = new View.OnClickListener() { @Override public void onClick(View v) { confirmRemoveAccount(key, id, item.optInt("account_count", 1)); } };
                }
                LinearLayout builtRow = Ui.btnRow(act, Ui.BTN_NORMAL, labels, cbs);
                ac.addView(builtRow);
                LinearLayout.LayoutParams acLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                acLp.topMargin = Ui.dp(7);
                box.addView(ac, acLp);
            }
        } else {
            box.addView(Ui.sub(act, "当前平台还没有保存账号"));
        }

        List<String> topLabels = new ArrayList<>();
        final List<Runnable> topActions = new ArrayList<>();
        topLabels.add("添加新账号");
        topActions.add(new Runnable() { @Override public void run() { showLoginChooser(item, true); } });
        if (item.optInt("account_count", 0) > 1) {
            final boolean curSide = item.optBoolean("side_by_side", false);
            topLabels.add(curSide ? "多账号并列展示：开启（点击关闭）" : "多账号并列展示：关闭（点击开启）");
            topActions.add(new Runnable() { @Override public void run() {
                act.sync("accounts.manage", Ui.kv("key", key, "id", "", "op", "side_by_side", "value", "", "on", !curSide));
                loadAccounts();
            }});
        }
        topLabels.add("账号信息 / 校验登录态");
        topActions.add(new Runnable() { @Override public void run() { refreshAccountInfo(item, true); } });
        topLabels.add("手动粘贴凭证 / Cookie");
        topActions.add(new Runnable() { @Override public void run() { showCookieDialog(item, item.optInt("account_count", 0) > 0); } });

        for (int i = 0; i < topLabels.size(); i++) {
            final Runnable r = topActions.get(i);
            Button b = Ui.btn(act, topLabels.get(i), Ui.BTN_NORMAL);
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

        holder[0] = Ui.modal(act, Ui.s(item, "label") + " · 账号管理", box, "关闭");
        holder[0].show();
    }
    private void refreshManageFlag(JSONObject item) {
        loadAccounts();
    }

    private void doAccountManage(String key, String id, String op, String value) {
        act.async("accounts.manage", Ui.kv("key", key, "id", id, "op", op, "value", value, "on", true), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    renderAccounts(Ui.jo(data));
                } else {
                    act.toast(err);
                    loadAccounts();
                }
            }
        });
    }

    private void showRenameAccount(final String key, final String id) {
        LinearLayout box = new LinearLayout(act);
        box.setPadding(Ui.dp(18), 0, Ui.dp(18), 0);
        final EditText e = Ui.input(act, "备注名称（留空恢复默认）", false);
        box.addView(e);
        final AlertDialog d = Ui.alert(act).setTitle("修改备注").setView(box).setNegativeButton("取消", null).setPositiveButton("保存", null).create();
        d.setOnShowListener(new DialogInterface.OnShowListener() {
            @Override public void onShow(DialogInterface dialog) {
                d.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        doAccountManage(key, id, "rename", e.getText().toString().trim());
                        Ui.hideKeyboard(act, e);
                        d.dismiss();
                    }
                });
                d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
                d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
            }
        });
        d.show();
    }

    private void confirmRemoveAccount(final String key, final String id, int totalAccounts) {
        final AlertDialog d = Ui.alert(act)
                .setTitle("退出该账号？")
                .setMessage(totalAccounts <= 1 ? "这是该平台最后一个账号，退出后将清除该平台的登录状态。" : "退出后该账号凭证将从本机移除。")
                .setNegativeButton("取消", null)
                .setPositiveButton("退出", new DialogInterface.OnClickListener() {
                    @Override public void onClick(DialogInterface dialog, int which) { doAccountManage(key, id, "remove", ""); }
                }).create();
        d.show();
        d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
        d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
    }

    // ---------------- 网盘浏览 ----------------
    private void enterDrive(String key, String label) {
        driveKey = key;
        driveLabel = label;
        Ui.applyPlatformLogo(driveLogoIv, act, key);
        driveTrail.clear();
        driveTrail.add(new String[]{"", "根目录"});
        driveSearch.setText("");
        multiSelect = false;
        driveSelected.clear();
        inDrive = true;
        rootView.setVisibility(View.GONE);
        driveView.setVisibility(View.VISIBLE);
        buildDriveToolbar();
        loadDrive();
    }

    private void exitDrive() {
        inDrive = false;
        multiSelect = false;
        driveSelected.clear();
        driveView.setVisibility(View.GONE);
        rootView.setVisibility(View.VISIBLE);
        Ui.hideKeyboard(act, driveSearch);
        loadAccounts();
    }

    private void currentDriveDir() {
        if (driveTrail.isEmpty()) driveTrail.add(new String[]{"", "根目录"});
    }

    private String currentDriveDirId() {
        if (driveTrail.isEmpty()) return "";
        return driveTrail.get(driveTrail.size() - 1)[0];
    }

    private void buildDriveToolbar() {
        // 面包屑按钮行
        LinearLayout crumbRow = Ui.hBox(act);
        crumbRow.setPadding(Ui.dp(6), 0, Ui.dp(6), 0);
        for (int i = 0; i < driveTrail.size(); i++) {
            final int idx = i;
            String nm = driveTrail.get(i)[1];
            Button b = Ui.btn(act, (i < driveTrail.size() - 1 ? nm + " › " : nm), Ui.BTN_SUBTLE);
            b.setOnClickListener(new View.OnClickListener() { @Override public void onClick(View v) {
                while (driveTrail.size() > idx + 1) driveTrail.remove(driveTrail.size() - 1);
                loadDrive();
            }});
            Ui.oneLine(b);
            b.setMinHeight(Ui.dp(Ui.isLandscape(act) ? 28 : 38));
            LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, Ui.isLandscape(act) ? Ui.dp(30) : ViewGroup.LayoutParams.WRAP_CONTENT);
            blp.rightMargin = Ui.dp(4);
            crumbRow.addView(b, blp);
        }
        driveCrumbScroll.removeAllViews();
        driveCrumbScroll.addView(crumbRow);

        String lastName = driveTrail.get(driveTrail.size() - 1)[1];
        driveCrumbTv.setText(driveLabel + " · " + lastName);

        driveToolbarRow.removeAllViews();
        Button refresh = Ui.btn(act, "刷新", Ui.BTN_NORMAL);
        refresh.setOnClickListener(new View.OnClickListener() { @Override public void onClick(View v) { loadDrive(); } });
        driveToolbarRow.addView(refresh, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        Button mkdir = Ui.btn(act, "新建文件夹", Ui.BTN_NORMAL);
        mkdir.setOnClickListener(new View.OnClickListener() { @Override public void onClick(View v) { promptMkdir(); } });
        LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        mlp.leftMargin = Ui.dp(6);
        driveToolbarRow.addView(mkdir, mlp);
        if (driveSupportsUpload) {
            Button up = Ui.btn(act, "上传", Ui.BTN_NORMAL);
            up.setOnClickListener(new View.OnClickListener() { @Override public void onClick(View v) { startUpload(); } });
            LinearLayout.LayoutParams ulp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            ulp.leftMargin = Ui.dp(6);
            driveToolbarRow.addView(up, ulp);
        }
        Button multi = Ui.btn(act, multiSelect ? "完成多选" : "多选", Ui.BTN_NORMAL);
        multi.setOnClickListener(new View.OnClickListener() { @Override public void onClick(View v) {
            multiSelect = !multiSelect;
            driveSelected.clear();
            buildDriveToolbar();
            driveAdapter.notifyDataSetChanged();
        }});
        LinearLayout.LayoutParams mulp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        mulp.leftMargin = Ui.dp(6);
        driveToolbarRow.addView(multi, mulp);

        if (Ui.isLandscape(act)) {
            for (int i = 0; i < driveToolbarRow.getChildCount(); i++) {
                View ch = driveToolbarRow.getChildAt(i);
                if (ch instanceof Button) {
                    Button b = (Button) ch; Ui.oneLine(b);
                    b.setMinHeight(Ui.dp(32)); b.setMinimumHeight(Ui.dp(32));
                    LinearLayout.LayoutParams p = (LinearLayout.LayoutParams) b.getLayoutParams();
                    p.height = Ui.dp(34); b.setLayoutParams(p);
                }
            }
        }

        driveMultiBar.removeAllViews();
        if (multiSelect) {
            driveMultiBar.addView(Ui.btnRow(act, Ui.BTN_NORMAL, new String[]{"全选", "下载", "移动", "删除"}, new View.OnClickListener[]{
                    new View.OnClickListener() { @Override public void onClick(View v) {
                        for (JSONObject f : driveShown) driveSelected.add(Ui.s(f, "id"));
                        driveAdapter.notifyDataSetChanged();
                    } },
                    new View.OnClickListener() { @Override public void onClick(View v) { downloadDriveEntries(selectedDriveEntries()); } },
                    new View.OnClickListener() { @Override public void onClick(View v) { showMoveDialog(selectedDriveEntries()); } },
                    new View.OnClickListener() { @Override public void onClick(View v) { confirmDeleteDrive(selectedDriveEntries()); } },
            }));
        }
    }

    private void loadDrive() {
        act.async("drive.list", Ui.kv("platform", driveKey, "dir_id", currentDriveDirId()), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (!inDrive) return;
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    driveSupportsUpload = d != null && d.optBoolean("supports_upload", false);
                    driveAll.clear();
                    JSONArray arr = d != null ? d.optJSONArray("files") : null;
                    if (arr != null) for (int i = 0; i < arr.length(); i++) {
                        JSONObject o = arr.optJSONObject(i);
                        if (o != null) driveAll.add(o);
                    }
                    buildDriveToolbar();
                    applyDriveFilter();
                } else act.toast(err);
            }
        });
    }

    private void applyDriveFilter() {
        String q = driveSearch.getText().toString().trim().toLowerCase(java.util.Locale.ROOT);
        driveShown.clear();
        for (JSONObject o : driveAll) {
            if (q.length() == 0 || Ui.s(o, "name").toLowerCase(java.util.Locale.ROOT).contains(q)) driveShown.add(o);
        }
        driveAdapter.notifyDataSetChanged();
    }

    private JSONArray selectedDriveEntries() {
        JSONArray out = new JSONArray();
        for (JSONObject f : driveShown) {
            if (driveSelected.contains(Ui.s(f, "id"))) out.put(f);
        }
        return out;
    }

    private JSONArray singleEntryArray(JSONObject e) {
        JSONArray a = new JSONArray();
        a.put(e);
        return a;
    }

    private void downloadDriveEntries(JSONArray entries) {
        if (entries.length() == 0) { act.toast("请先选择文件"); return; }
        act.async("drive.download", Ui.kv("platform", driveKey, "entries", entries), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    int c = d != null ? d.optInt("count", 0) : 0;
                    int sk = d != null ? d.optInt("skipped", 0) : 0;
                    if (c == 0 && sk > 0) act.toastWarn("该文件已在下载任务中，未重复添加");
                    else if (sk > 0) act.toastWarn("已添加 " + c + " 个任务，跳过 " + sk + " 个重复任务");
                    else act.toast("已添加 " + c + " 个下载任务");
                } else if (!act.handleDupError(err)) act.toast(err);
            }
        });
    }

    private void confirmDeleteDrive(final JSONArray entries) {
        if (entries.length() == 0) { act.toast("请先选择要删除的文件"); return; }
        final AlertDialog d = Ui.alert(act)
                .setTitle("删除 " + entries.length() + " 项？")
                .setMessage("将从网盘删除所选文件/文件夹，请确认操作。")
                .setNegativeButton("取消", null)
                .setPositiveButton("删除", new DialogInterface.OnClickListener() {
                    @Override public void onClick(DialogInterface dialog, int which) { doDriveOp("delete", Ui.kv("entries", entries)); }
                }).create();
        d.show();
        d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
        d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
    }

    private void promptMkdir() {
        LinearLayout box = new LinearLayout(act);
        box.setPadding(Ui.dp(18), 0, Ui.dp(18), 0);
        final EditText e = Ui.input(act, "文件夹名称", false);
        box.addView(e);
        final AlertDialog d = Ui.alert(act).setTitle("新建文件夹").setView(box).setNegativeButton("取消", null).setPositiveButton("创建", null).create();
        d.setOnShowListener(new DialogInterface.OnShowListener() {
            @Override public void onShow(DialogInterface dialog) {
                d.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        String name = e.getText().toString().trim();
                        if (name.isEmpty()) { act.toast("名称不能为空"); return; }
                        doDriveOp("mkdir", Ui.kv("parent", currentDriveDirId(), "name", name));
                        Ui.hideKeyboard(act, e);
                        d.dismiss();
                    }
                });
                d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
                d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
            }
        });
        d.show();
    }

    private void promptRename(final JSONObject entry) {
        LinearLayout box = new LinearLayout(act);
        box.setPadding(Ui.dp(18), 0, Ui.dp(18), 0);
        final EditText e = Ui.input(act, "新名称", false);
        e.setText(Ui.s(entry, "name"));
        box.addView(e);
        final AlertDialog d = Ui.alert(act).setTitle("重命名").setView(box).setNegativeButton("取消", null).setPositiveButton("确定", null).create();
        d.setOnShowListener(new DialogInterface.OnShowListener() {
            @Override public void onShow(DialogInterface dialog) {
                d.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) {
                        String name = e.getText().toString().trim();
                        if (name.isEmpty()) { act.toast("名称不能为空"); return; }
                        doDriveOp("rename", Ui.kv("entry", entry, "name", name));
                        Ui.hideKeyboard(act, e);
                        d.dismiss();
                    }
                });
                d.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(Ui.text);
                d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
            }
        });
        d.show();
    }

    private void doDriveOp(String op, JSONObject extraArgs) {
        try { extraArgs.put("platform", driveKey); extraArgs.put("op", op); } catch (Throwable ignored) {}
        act.async("drive.op", extraArgs, new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    act.toast(d != null ? Ui.s(d, "msg", "已完成") : "已完成");
                    if ("share".equals(op)) return;
                    loadDrive();
                } else act.toast(err);
            }
        });
    }

    private void shareDriveEntry(final JSONObject e) {
        JSONObject args = Ui.kv("platform", driveKey, "op", "share", "entries", singleEntryArray(e), "period_days", 0);
        act.async("drive.op", args, new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    JSONObject d = Ui.jo(data);
                    String text = d != null ? Ui.s(d, "text") : "";
                    if (text.length() == 0) { act.toast("未生成分享链接"); return; }
                    Ui.showInfo(act, "分享链接已创建", text + "\n\n可直接复制发送给好友。", text);
                } else act.toast(err);
            }
        });
    }

    private void showMoveDialog(final JSONArray entries) {
        if (entries.length() == 0) { act.toast("请先选择要移动的文件"); return; }
        final List<String[]> mTrail = new ArrayList<>();
        mTrail.add(new String[]{"", "根目录"});
        final LinearLayout box = Ui.vBox(act);
        box.setPadding(Ui.dp(18), Ui.dp(2), Ui.dp(18), Ui.dp(2));
        final TextView crumbTv = Ui.tv(act, "", 12.5f, Ui.text, true);
        crumbTv.setPadding(0, Ui.dp(2), 0, Ui.dp(4));
        box.addView(crumbTv);
        final ListView dirList = new ListView(act);
        dirList.setDivider(Ui.shape(Ui.divider, 0));
        dirList.setDividerHeight(Ui.dp(1));
        LinearLayout.LayoutParams dllp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Ui.dp(250));
        box.addView(dirList, dllp);

        final List<JSONObject> dirItems = new ArrayList<>();
        final BaseAdapter dirAdapter = new BaseAdapter() {
            @Override public int getCount() { return dirItems.size(); }
            @Override public Object getItem(int position) { return dirItems.get(position); }
            @Override public long getItemId(int position) { return position; }
            @Override public View getView(int position, View convertView, ViewGroup parent) {
                TextView t = (TextView) convertView;
                if (t == null) {
                    t = Ui.tv(act, "", 13.5f, Ui.text, false);
                    t.setPadding(Ui.dp(10), Ui.dp(11), Ui.dp(10), Ui.dp(11));
                }
                t.setText("[文件夹] " + Ui.s(dirItems.get(position), "name"));
                return t;
            }
        };
        dirList.setAdapter(dirAdapter);

        final Runnable[] loader = new Runnable[1];
        loader[0] = new Runnable() {
            @Override public void run() {
                final String curId = mTrail.get(mTrail.size() - 1)[0];
                crumbTv.setText("目标目录：" + mTrail.get(mTrail.size() - 1)[1]);
                act.async("drive.move_dirs", Ui.kv("platform", driveKey, "dir_id", curId), new MainActivity.Cb() {
                    @Override public void done(boolean ok, Object data, String err) {
                        dirItems.clear();
                        if (ok) {
                            JSONObject obj = Ui.jo(data);
                            JSONArray dirs = obj != null ? obj.optJSONArray("dirs") : null;
                            if (dirs != null) for (int i = 0; i < dirs.length(); i++) {
                                JSONObject o = dirs.optJSONObject(i);
                                if (o != null) dirItems.add(o);
                            }
                        }
                        dirAdapter.notifyDataSetChanged();
                    }
                });
            }
        };
        dirList.setOnItemClickListener(new android.widget.AdapterView.OnItemClickListener() {
            @Override public void onItemClick(android.widget.AdapterView<?> parent, View view, int position, long id) {
                JSONObject o = dirItems.get(position);
                mTrail.add(new String[]{Ui.s(o, "id"), Ui.s(o, "name")});
                loader[0].run();
            }
        });

        final AlertDialog d = Ui.alert(act).setTitle("移动到…（选 " + entries.length() + " 项）").setView(box)
                .setNegativeButton("取消", null).create();
        LinearLayout actions = Ui.btnRow(act, Ui.BTN_NORMAL, new String[]{"上一级", "选择当前目录"}, new View.OnClickListener[]{
                new View.OnClickListener() { @Override public void onClick(View v) {
                    if (mTrail.size() > 1) mTrail.remove(mTrail.size() - 1);
                    loader[0].run();
                } },
                new View.OnClickListener() { @Override public void onClick(View v) {
                    String dest = mTrail.get(mTrail.size() - 1)[0];
                    JSONObject extra = Ui.kv("entries", entries, "dest", dest, "platform", driveKey, "op", "move");
                    act.async("drive.op", extra, new MainActivity.Cb() {
                        @Override public void done(boolean ok, Object data, String err) {
                            if (ok) { act.toast("已移动"); d.dismiss(); loadDrive(); }
                            else act.toast(err);
                        }
                    });
                } },
        });
        box.addView(actions);
        d.setOnShowListener(new DialogInterface.OnShowListener() {
            @Override public void onShow(DialogInterface dialog) {
                d.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(Ui.text);
            }
        });
        loader[0].run();
        d.show();
    }
    private void startUpload() {
        // 先打开系统文件选择器，再由 Rust 把上传任务加入任务队列
        act.runSyncInBg("files.pick_open", Ui.kv(), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) {
                if (ok) {
                    act.toast("请在系统窗口中选择要上传的文件");
                    act.async("drive.upload_pick_start", Ui.kv("platform", driveKey, "dir_id", currentDriveDirId()), new MainActivity.Cb() {
                        @Override public void done(boolean ok2, Object d2, String e2) {
                            if (ok2) act.toast("已开始上传，点右上角「任务」查看进度");
                            else act.toast(e2);
                        }
                    });
                } else act.toast(err);
            }
        });
    }

    @Override
    public void onTick(JSONObject t) {
        // 上传进度统一在「任务队列」展示；当前目录有上传任务刚全部结束时自动刷新文件列表
        int runningUploads = 0;
        JSONArray tks = t != null ? t.optJSONArray("tasks") : null;
        if (tks != null) {
            for (int i = 0; i < tks.length(); i++) {
                JSONObject o = tks.optJSONObject(i);
                if (o != null && "upload".equals(Ui.s(o, "kind")) && o.optInt("status", 0) == 1) runningUploads++;
            }
        }
        boolean justFinished = lastRunningUploads > 0 && runningUploads == 0;
        lastRunningUploads = runningUploads;
        if (justFinished && inDrive) {
            act.ui.postDelayed(new Runnable() {
                @Override public void run() { if (inDrive) loadDrive(); }
            }, 1200);
        }
    }

    private final class DriveAdapter extends BaseAdapter {
        @Override public int getCount() { return driveShown.size(); }
        @Override public Object getItem(int position) { return driveShown.get(position); }
        @Override public long getItemId(int position) { return position; }

        @Override public View getView(int position, View convertView, ViewGroup parent) {
            LinearLayout card;
            LinearLayout wrap;
            if (convertView instanceof LinearLayout && convertView.getTag() instanceof LinearLayout) {
                wrap = (LinearLayout) convertView;
                card = (LinearLayout) convertView.getTag();
                card.removeAllViews();
            } else {
                wrap = new LinearLayout(act);
                wrap.setOrientation(LinearLayout.VERTICAL);
                wrap.setPadding(Ui.dp(12), Ui.dp(3), Ui.dp(12), Ui.dp(3));
                card = new LinearLayout(act);
                card.setOrientation(LinearLayout.HORIZONTAL);
                wrap.addView(card, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
                wrap.setTag(card);
            }
            card.setGravity(Gravity.CENTER_VERTICAL);
            card.setPadding(Ui.dp(12), Ui.dp(8), Ui.dp(10), Ui.dp(8));

            final JSONObject e = driveShown.get(position);
            final String id = Ui.s(e, "id");
            final boolean isDir = e.optBoolean("is_dir", false);
            final boolean isSelected = multiSelect && driveSelected.contains(id);
            card.setBackground(Ui.pressableBg(isSelected ? Ui.accentBg : Ui.card, isSelected ? Ui.accent : Ui.border, 10));

            if (multiSelect) {
                CheckBox cb = new CheckBox(act); Ui.styleCheckBox(cb);
                cb.setChecked(isSelected);
                cb.setClickable(false);
                card.addView(cb, new LinearLayout.LayoutParams(Ui.dp(34), ViewGroup.LayoutParams.WRAP_CONTENT));
            }
            ImageView ic = new ImageView(act);
            ic.setImageDrawable(new Ui.EntryIconDrawable(isDir, Ui.dp(24)));
            ic.setScaleType(ImageView.ScaleType.CENTER);
            LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(Ui.dp(28), Ui.dp(28));
            ilp.rightMargin = Ui.dp(9);
            card.addView(ic, ilp);

            LinearLayout col = Ui.vBox(act);
            TextView name = Ui.tv(act, Ui.s(e, "name"), 14, Ui.text, isDir);
            Ui.oneLine(name);
            col.addView(name);
            String mt = Ui.s(e, "mtime_text");
            String meta = isDir ? (mt.length() > 0 ? mt : "文件夹")
                    : Ui.sizeText(e.optLong("size", 0)) + (mt.length() > 0 ? (" · " + mt) : "");
            TextView metaTv = Ui.sub(act, meta);
            Ui.oneLine(metaTv);
            LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            mlp.topMargin = Ui.dp(1);
            col.addView(metaTv, mlp);
            LinearLayout.LayoutParams colp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            colp.rightMargin = Ui.dp(8);
            card.addView(col, colp);

            // 右侧同一行：预览图标（仅支持预览格式的文件） + 下载图标 + 竖向三点菜单（纯图标，不用文字）
            int btnH = Ui.isLandscape(act) ? 30 : 34;
            boolean canPreview = !isDir && e.optBoolean("previewable", false);
            if (canPreview) {
                android.widget.ImageButton pv = new android.widget.ImageButton(act);
                pv.setImageDrawable(new Ui.LineIconDrawable(Ui.LineIconDrawable.KIND_EYE, Ui.text2, Ui.dp(19)));
                pv.setScaleType(ImageView.ScaleType.CENTER);
                pv.setPadding(0, 0, 0, 0);
                pv.setContentDescription("预览");
                pv.setBackground(Ui.pressableBg(Ui.card, Ui.border, 8));
                pv.setOnClickListener(new View.OnClickListener() {
                    @Override public void onClick(View v) { previewDriveEntry(e); }
                });
                card.addView(pv, new LinearLayout.LayoutParams(Ui.dp(34), Ui.dp(btnH)));
            }

            android.widget.ImageButton dl = new android.widget.ImageButton(act);
            dl.setImageDrawable(new Ui.LineIconDrawable(Ui.LineIconDrawable.KIND_DOWNLOAD, Ui.text2, Ui.dp(19)));
            dl.setScaleType(ImageView.ScaleType.CENTER);
            dl.setPadding(0, 0, 0, 0);
            dl.setContentDescription("下载");
            dl.setBackground(Ui.pressableBg(Ui.card, Ui.border, 8));
            dl.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(final View v) {
                    v.setEnabled(false);
                    act.ui.postDelayed(new Runnable() { @Override public void run() { v.setEnabled(true); } }, 800);
                    downloadDriveEntries(singleEntryArray(e));
                }
            });
            LinearLayout.LayoutParams dlLp = new LinearLayout.LayoutParams(Ui.dp(34), Ui.dp(btnH));
            if (canPreview) dlLp.leftMargin = Ui.dp(6);
            card.addView(dl, dlLp);

            android.widget.ImageButton more = new android.widget.ImageButton(act);
            more.setImageDrawable(new Ui.VertDotsDrawable(Ui.text2, Ui.dp(18)));
            more.setScaleType(ImageView.ScaleType.CENTER);
            more.setPadding(0, 0, 0, 0);
            more.setContentDescription("更多");
            more.setBackground(Ui.pressableBg(Ui.card, Ui.border, 8));
            more.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) { showDriveFileMenu(e, more); }
            });
            LinearLayout.LayoutParams moreLp = new LinearLayout.LayoutParams(Ui.dp(34), Ui.dp(btnH));
            moreLp.leftMargin = Ui.dp(6);
            card.addView(more, moreLp);

            card.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) {
                    if (multiSelect) {
                        if (driveSelected.contains(id)) driveSelected.remove(id); else driveSelected.add(id);
                        driveAdapter.notifyDataSetChanged();
                    } else if (isDir) {
                        driveTrail.add(new String[]{id, Ui.s(e, "name")});
                        driveSearch.setText("");
                        driveSelected.clear();
                        loadDrive();
                    } else {
                        showDriveFileMenu(e, card);
                    }
                }
            });
            return wrap;
        }
    }

    private void previewDriveEntry(final JSONObject e) {
        act.async("drive.preview", Ui.kv("platform", driveKey, "entry", e), new MainActivity.Cb() {
            @Override public void done(boolean ok, Object data, String err) { if (!ok) act.toast(err); }
        });
    }

    private void showDriveFileMenu(final JSONObject e, View anchor) {
        final boolean isDir = e.optBoolean("is_dir", false);
        int themeRes = Ui.dark ? android.R.style.Theme_Material : android.R.style.Theme_Material_Light;
        PopupMenu pm = new PopupMenu(new android.view.ContextThemeWrapper(act, themeRes), anchor);
        pm.getMenu().add("重命名");
        pm.getMenu().add("移动");
        pm.getMenu().add("分享");
        pm.getMenu().add("删除");
        pm.setOnMenuItemClickListener(new PopupMenu.OnMenuItemClickListener() {
            @Override public boolean onMenuItemClick(android.view.MenuItem item) {
                String title = String.valueOf(item.getTitle());
                if ("重命名".equals(title)) promptRename(e);
                else if ("移动".equals(title)) showMoveDialog(singleEntryArray(e));
                else if ("分享".equals(title)) shareDriveEntry(e);
                else if ("删除".equals(title)) confirmDeleteDrive(singleEntryArray(e));
                return true;
            }
        });
        pm.show();
    }
}
