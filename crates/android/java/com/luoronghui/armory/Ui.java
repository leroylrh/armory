package com.luoronghui.armory;

import android.app.AlertDialog;
import android.app.Dialog;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.DialogInterface;
import android.graphics.Color;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.PixelFormat;
import android.graphics.drawable.Drawable;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.graphics.drawable.StateListDrawable;
import android.content.res.ColorStateList;
import android.text.InputType;
import android.text.TextUtils;
import android.text.method.PasswordTransformationMethod;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

/** 黑白灰 + 中性配色设计系统；所有字号用 SP、高度自适应 wrap/minHeight，杜绝文字裁切。 */
public final class Ui {
    public static boolean dark = false;
    private static float density = 2.5f;

    public static int bg, card, panelHover, border, borderStrong, text, text2, muted, accent, accentText, accentBg,
            inputBg, chipBg, chipFg, warnFg, warnBg, divider;

    static {
        setDark(false);
    }

    public static void init(Context ctx) {
        density = ctx.getResources().getDisplayMetrics().density;
    }

    public static void setDark(boolean d) {
        dark = d;
        if (!d) {
            bg = Color.rgb(0xF7, 0xF7, 0xF5);
            card = Color.rgb(0xFF, 0xFF, 0xFF);
            panelHover = Color.rgb(0xF2, 0xF2, 0xEF);
            border = Color.rgb(0xE4, 0xE4, 0xE0);
            borderStrong = Color.rgb(0xC9, 0xC9, 0xC3);
            text = Color.rgb(0x14, 0x14, 0x13);
            text2 = Color.rgb(0x4B, 0x4B, 0x47);
            muted = Color.rgb(0x6E, 0x6E, 0x68);
            accent = Color.rgb(0x17, 0x17, 0x17);
            accentText = Color.rgb(0xFF, 0xFF, 0xFF);
            accentBg = Color.rgb(0xEF, 0xEF, 0xEC);
            inputBg = Color.rgb(0xFA, 0xFA, 0xF8);
            chipBg = Color.rgb(0xF1, 0xF1, 0xEE);
            chipFg = Color.rgb(0x4B, 0x4B, 0x47);
            warnFg = Color.rgb(0x92, 0x40, 0x0E);
            warnBg = Color.rgb(0xFE, 0xF3, 0xDC);
            divider = border;
        } else {
            bg = Color.rgb(0x0E, 0x0E, 0x0D);
            card = Color.rgb(0x17, 0x17, 0x16);
            panelHover = Color.rgb(0x22, 0x22, 0x20);
            border = Color.rgb(0x2C, 0x2C, 0x29);
            borderStrong = Color.rgb(0x45, 0x45, 0x40);
            text = Color.rgb(0xF5, 0xF5, 0xF2);
            text2 = Color.rgb(0xC2, 0xC2, 0xBB);
            muted = Color.rgb(0x8E, 0x8E, 0x87);
            accent = Color.rgb(0xF5, 0xF5, 0xF2);
            accentText = Color.rgb(0x14, 0x14, 0x13);
            accentBg = Color.rgb(0x26, 0x26, 0x24);
            inputBg = Color.rgb(0x11, 0x11, 0x10);
            chipBg = Color.rgb(0x20, 0x20, 0x1E);
            chipFg = Color.rgb(0xC2, 0xC2, 0xBB);
            warnFg = Color.rgb(0xFB, 0xBF, 0x24);
            warnBg = Color.rgb(0x3A, 0x2A, 0x0D);
            divider = border;
        }
    }

    public static int dp(float v) { return (int) (v * density + 0.5f); }

    // ---------- 横竖屏 / 宽屏响应式判断 ----------
    public static boolean isLandscape(Context c) {
        android.content.res.Configuration cfg = c.getResources().getConfiguration();
        if (cfg.orientation == android.content.res.Configuration.ORIENTATION_LANDSCAPE) return true;
        return cfg.screenWidthDp > cfg.screenHeightDp && cfg.screenWidthDp >= 600;
    }

    public static int screenWidthDp(Context c) {
        return c.getResources().getConfiguration().screenWidthDp;
    }

    public static int screenHeightDp(Context c) {
        return c.getResources().getConfiguration().screenHeightDp;
    }

    /** 卡片列表列数：横屏 2 列（超宽 3 列），竖屏手机 1 列。 */
    public static int listColumns(Context c) {
        int w = screenWidthDp(c);
        if (isLandscape(c)) return w >= 1080 ? 3 : (w >= 600 ? 2 : 1);
        return w >= 640 ? 2 : 1;
    }

    // ---------- JSON helpers ----------
    public static void put(JSONObject o, String k, Object v) {
        if (o == null || k == null) return;
        try { o.put(k, v == null ? JSONObject.NULL : v); } catch (Throwable ignored) {}
    }

    public static JSONObject kv(Object... kvs) {
        JSONObject o = new JSONObject();
        try {
            for (int i = 0; i + 1 < kvs.length; i += 2) {
                if (kvs[i] != null) o.put(String.valueOf(kvs[i]), kvs[i + 1] == null ? JSONObject.NULL : kvs[i + 1]);
            }
        } catch (Throwable ignored) {}
        return o;
    }

    public static String s(JSONObject o, String key) { return o == null ? "" : o.optString(key, ""); }
    public static String s(JSONObject o, String key, String def) { return o == null ? def : o.optString(key, def); }
    public static int i(JSONObject o, String key, int def) { return o == null ? def : o.optInt(key, def); }
    public static long l(JSONObject o, String key, long def) { return o == null ? def : o.optLong(key, def); }
    public static boolean b(JSONObject o, String key, boolean def) { return o == null ? def : o.optBoolean(key, def); }
    public static double f(JSONObject o, String key, double def) { return o == null ? def : o.optDouble(key, def); }
    public static JSONObject jo(JSONObject o, String key) { return o == null ? null : o.optJSONObject(key); }
    public static JSONArray ja(JSONObject o, String key) { return o == null ? null : o.optJSONArray(key); }
    public static JSONObject jo(Object o) { return o instanceof JSONObject ? (JSONObject) o : null; }

    public static List<String> strList(JSONArray arr) {
        List<String> out = new ArrayList<>();
        if (arr != null) for (int i = 0; i < arr.length(); i++) out.add(arr.optString(i, ""));
        return out;
    }

    // ---------- Drawables ----------
    public static GradientDrawable shape(int color, float rDp) {
        GradientDrawable g = new GradientDrawable();
        g.setColor(color);
        g.setCornerRadius(dp(rDp));
        return g;
    }

    public static GradientDrawable shapeStroke(int color, int strokeColor, float rDp) {
        GradientDrawable g = shape(color, rDp);
        g.setStroke(dp(1), strokeColor);
        return g;
    }

    /** 琥珀语义胶囊（与桌面 pal.warn_bg / pal.warn 一致） */
    public static TextView warnPill(Context c, String text) {
        TextView t = tv(c, text, 11f, warnFg, true);
        applyWarnPill(t);
        t.setSingleLine(true);
        return t;
    }

    public static void applyWarnPill(TextView t) {
        t.setTextColor(warnFg);
        t.setBackground(shape(warnBg, 6));
        t.setPadding(dp(6), dp(2), dp(6), dp(2));
    }

    public static android.graphics.drawable.Drawable ripple(DrawableSpec spec) {
        StateListDrawable states = new StateListDrawable();
        states.addState(new int[]{android.R.attr.state_pressed}, shape(spec.pressedColor, spec.radius));
        states.addState(new int[]{}, shape(spec.color, spec.radius));
        if (spec.strokeColor != 0) {
            states.addState(new int[]{android.R.attr.state_focused}, shapeStroke(spec.color, borderStrong, spec.radius));
        }
        return new RippleDrawable(ColorStateList.valueOf(panelHover), states, null);
    }

    public static final class DrawableSpec {
        int color, pressedColor, strokeColor;
        float radius;
        DrawableSpec(int c, int p, int s, float r) { color = c; pressedColor = p; strokeColor = s; radius = r; }
    }

    public static android.graphics.drawable.Drawable bgDrawable(int color, int strokeColor, float rDp) {
        if (strokeColor != 0) return shapeStroke(color, strokeColor, rDp);
        return shape(color, rDp);
    }

    public static android.graphics.drawable.Drawable pressableBg(int color, int strokeColor, float rDp) {
        StateListDrawable s = new StateListDrawable();
        s.addState(new int[]{android.R.attr.state_pressed}, shapeStroke(dark ? panelHover : panelHover, strokeColor, rDp));
        s.addState(new int[]{android.R.attr.state_focused}, shapeStroke(color, borderStrong, rDp));
        s.addState(new int[]{}, bgDrawable(color, strokeColor, rDp));
        return s;
    }

    // ---------- Layout builders ----------
    public static LinearLayout vBox(Context c) {
        LinearLayout l = new LinearLayout(c);
        l.setOrientation(LinearLayout.VERTICAL);
        return l;
    }

    public static LinearLayout hBox(Context c) {
        LinearLayout l = new LinearLayout(c);
        l.setOrientation(LinearLayout.HORIZONTAL);
        l.setGravity(Gravity.CENTER_VERTICAL);
        return l;
    }

    public static LinearLayout.LayoutParams lp(int w, int h) {
        return new LinearLayout.LayoutParams(w, (h == 0 ? ViewGroup.LayoutParams.WRAP_CONTENT : h));
    }

    public static LinearLayout.LayoutParams weight(float w, float weight) {
        return new LinearLayout.LayoutParams(dp(w), ViewGroup.LayoutParams.WRAP_CONTENT, weight);
    }

    public static LinearLayout.LayoutParams weightH(float weight) {
        return new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, weight);
    }

    public static void margin(View v, int l, int t, int r, int b) {
        ViewGroup.LayoutParams p = v.getLayoutParams();
        if (p instanceof ViewGroup.MarginLayoutParams) {
            ((ViewGroup.MarginLayoutParams) p).setMargins(dp(l), dp(t), dp(r), dp(b));
        }
    }

    public static TextView tv(Context c, String s, float sp, int color, boolean bold) {
        TextView t = new TextView(c);
        t.setText(s);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        t.setTextColor(color);
        if (bold) t.setTypeface(Typeface.DEFAULT_BOLD);
        t.setIncludeFontPadding(true);
        t.setLineSpacing(dp(1.5f), 1.05f);
        return t;
    }

    public static TextView h1(Context c, String s) { return tv(c, s, 21, text, true); }
    public static TextView h2(Context c, String s) { return tv(c, s, 15.5f, text, true); }
    public static TextView body(Context c, String s) { return tv(c, s, 13.5f, text, false); }
    public static TextView sub(Context c, String s) { return tv(c, s, 12, muted, false); }

    public static TextView oneLine(TextView t) {
        t.setSingleLine(true);
        t.setEllipsize(TextUtils.TruncateAt.END);
        return t;
    }

    public static TextView selectable(TextView t) {
        t.setTextIsSelectable(true);
        t.setLineSpacing(dp(3), 1.12f);
        return t;
    }

    public static LinearLayout card(Context c) {
        LinearLayout l = vBox(c);
        l.setBackground(pressableBg(card, border, 10));
        l.setPadding(dp(12), dp(10), dp(12), dp(10));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.setMargins(dp(12), dp(4), dp(12), dp(6));
        l.setLayoutParams(lp);
        return l;
    }

    public static View dividerView(Context c) {
        View v = new View(c);
        v.setBackgroundColor(divider);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(1));
        lp.setMargins(0, dp(6), 0, dp(6));
        v.setLayoutParams(lp);
        return v;
    }

    // ---------- Buttons (neutral, monochrome; equal width/height row helpers) ----------
    public static final int BTN_PRIMARY = 0;
    public static final int BTN_NORMAL = 1;
    public static final int BTN_SUBTLE = 2;

    public static Button btn(Context c, String label, int kind) {
        Button b = new Button(c);
        styleBtn(b, label, kind);
        return b;
    }

    /** 把统一按钮样式套到任意 Button（含自定义绘制的任务按钮）上。 */
    public static void styleBtn(Button b, String label, int kind) {
        b.setText(label);
        b.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
        b.setSingleLine(false);
        b.setMaxLines(2);
        b.setEllipsize(TextUtils.TruncateAt.END);
        b.setGravity(Gravity.CENTER);
        b.setMinHeight(dp(38));
        b.setMinimumHeight(dp(38));
        b.setPadding(dp(10), dp(6), dp(10), dp(6));
        b.setStateListAnimator(null);
        int bgC, fg, stC, prC;
        if (kind == BTN_PRIMARY) {
            bgC = accent; fg = accentText; stC = accent; prC = dark ? Color.rgb(0xD5, 0xD5, 0xD0) : Color.rgb(0x33, 0x33, 0x30);
        } else if (kind == BTN_SUBTLE) {
            bgC = accentBg; fg = text; stC = accentBg; prC = border;
        } else {
            bgC = card; fg = text; stC = border; prC = panelHover;
        }
        b.setTextColor(fg);
        StateListDrawable states = new StateListDrawable();
        states.addState(new int[]{android.R.attr.state_pressed}, shapeStroke(prC, stC, 8));
        states.addState(new int[]{android.R.attr.state_focused}, shapeStroke(bgC, borderStrong, 8));
        states.addState(new int[]{-android.R.attr.state_enabled}, shapeStroke(dark ? bg : accentBg, border, 8));
        states.addState(new int[]{}, bgDrawable(bgC, stC, 8));
        b.setBackground(states);
    }

    public static void tintButtons(Dialog d, int color) {
        if (d == null) return;
        try {
            android.widget.Button ok = ((AlertDialog) d).getButton(AlertDialog.BUTTON_POSITIVE);
            android.widget.Button cancel = ((AlertDialog) d).getButton(AlertDialog.BUTTON_NEGATIVE);
            if (ok != null) ok.setTextColor(color);
            if (cancel != null) cancel.setTextColor(color);
        } catch (Throwable ignored) {
        }
    }

    /** 同行按钮等宽等高、样式统一、铺满整行。 */
    public static LinearLayout btnRow(Context c, int kind, String[] labels, final View.OnClickListener[] cbs) {
        boolean land = isLandscape(c);
        LinearLayout row = hBox(c);
        row.setGravity(Gravity.CENTER_VERTICAL);
        for (int i = 0; i < labels.length; i++) {
            final Button b = btn(c, labels[i], kind);
            b.setSingleLine(true);
            if (land) {
                b.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f);
                b.setMinHeight(dp(34)); b.setMinimumHeight(dp(34));
                b.setPadding(dp(6), dp(2), dp(6), dp(2));
            }
            LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(0, land ? dp(36) : ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            if (i > 0) p.leftMargin = dp(7);
            b.setLayoutParams(p);
            if (cbs != null && i < cbs.length && cbs[i] != null) b.setOnClickListener(cbs[i]);
            row.addView(b);
        }
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, land ? dp(36) : ViewGroup.LayoutParams.WRAP_CONTENT);
        rlp.setMargins(0, dp(land ? 5 : 6), 0, 0);
        row.setLayoutParams(rlp);
        return row;
    }

    public static TextView chip(Context c, String label, boolean selected) {
        boolean land = isLandscape(c);
        TextView t = tv(c, label, land ? 12f : 12.5f, selected ? accentText : chipFg, selected);
        t.setGravity(Gravity.CENTER);
        t.setSingleLine(true);
        t.setMinHeight(dp(land ? 28 : 32));
        t.setPadding(dp(land ? 10 : 11), dp(land ? 3 : 5), dp(land ? 10 : 11), dp(land ? 3 : 5));
        t.setBackground(pressableBg(selected ? accent : chipBg, selected ? accent : border, 16));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.setMargins(0, dp(3), dp(6), dp(3));
        t.setLayoutParams(lp);
        return t;
    }

    // ---------- Native EditText (full IME, paste, cursor) ----------
    public static EditText input(Context c, String hint, boolean multi) {
        EditText e = new EditText(c);
        e.setHint(hint);
        e.setHintTextColor(muted);
        e.setTextColor(text);
        e.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        e.setPadding(dp(11), dp(9), dp(11), dp(9));
        e.setBackground(pressableBg(inputBg, border, 8));
        if (multi) {
            e.setSingleLine(false);
            e.setMinLines(3);
            e.setMaxLines(6);
            e.setGravity(Gravity.TOP | Gravity.START);
            e.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES);
            e.setImeOptions(EditorInfo.IME_ACTION_NONE | EditorInfo.IME_FLAG_NO_ENTER_ACTION);
        } else {
            e.setSingleLine(true);
            e.setImeOptions(EditorInfo.IME_ACTION_DONE);
            e.setEllipsize(TextUtils.TruncateAt.END);
        }
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.setMargins(0, dp(5), 0, dp(5));
        e.setLayoutParams(lp);
        return e;
    }

    /** 搜索框按软键盘「搜索」键或实体回车键时收起键盘并执行搜索。 */
    public static void searchAction(final EditText e, final Runnable run) {
        e.setSingleLine(true);
        e.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
        e.setOnEditorActionListener(new TextView.OnEditorActionListener() {
            @Override public boolean onEditorAction(TextView v, int actionId, KeyEvent event) {
                boolean hit = actionId == EditorInfo.IME_ACTION_SEARCH
                        || actionId == EditorInfo.IME_ACTION_DONE
                        || actionId == EditorInfo.IME_ACTION_GO;
                if (!hit && event != null && event.getAction() == KeyEvent.ACTION_DOWN) {
                    int kc = event.getKeyCode();
                    hit = kc == KeyEvent.KEYCODE_ENTER || kc == KeyEvent.KEYCODE_NUMPAD_ENTER;
                }
                if (hit) {
                    hideKeyboard(e.getContext(), e);
                    if (run != null) run.run();
                    return true;
                }
                return false;
            }
        });
    }

    /** 搜索框右侧的小「×」清除按钮：输入框有内容时显示，点击清空。 */
    public static Button clearBtn(final EditText e) {
        final Button b = btn(e.getContext(), "×", BTN_NORMAL);
        b.setTextSize(TypedValue.COMPLEX_UNIT_SP, 17);
        b.setMinWidth(0);
        b.setMinimumWidth(0);
        b.setMinHeight(dp(34));
        b.setMinimumHeight(dp(34));
        b.setPadding(0, 0, 0, 0);
        b.setVisibility(View.GONE);
        b.setOnClickListener(new View.OnClickListener() {
            @Override public void onClick(View v) {
                e.setText("");
            }
        });
        e.addTextChangedListener(new android.text.TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) {}
            @Override public void afterTextChanged(android.text.Editable s) {
                b.setVisibility(s != null && s.length() > 0 ? View.VISIBLE : View.GONE);
            }
        });
        return b;
    }

    public static void setEdit(EditText e, String text) {
        if (text == null) text = "";
        if (!e.getText().toString().equals(text)) {
            e.setText(text);
            e.setSelection(e.getText().length());
        }
    }

    /** 带「显示 / 隐藏」切换的密码输入框：只改 transformation，不重建输入连接、不丢光标。 */
    public static final class PassField {
        public final LinearLayout row;
        public final EditText edit;
        public final Button toggle;
        private boolean shown = false;
        public PassField(Context c, String hint) {
            row = hBox(c);
            edit = input(c, hint, false);
            edit.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
            LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            row.addView(edit, elp);
            toggle = btn(c, "显示", BTN_SUBTLE);
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(dp(62), ViewGroup.LayoutParams.WRAP_CONTENT);
            tlp.leftMargin = dp(7);
            row.addView(toggle, tlp);
            toggle.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) { toggle(); }
            });
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            rlp.setMargins(0, dp(4), 0, dp(4));
            row.setLayoutParams(rlp);
        }
        public void toggle() {
            String s = edit.getText().toString();
            int pos = edit.getSelectionStart();
            shown = !shown;
            if (shown) {
                edit.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD);
            } else {
                edit.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
            }
            edit.setTransformationMethod(shown ? null : PasswordTransformationMethod.getInstance());
            edit.setText(s);
            edit.setSelection(Math.max(0, Math.min(pos, s.length())));
            toggle.setText(shown ? "隐藏" : "显示");
        }
        public String text() { return edit.getText().toString(); }
    }

    // ---------- Dialogs (native AlertDialog with clean theme + full-width vertical button modals) ----------
    public static AlertDialog.Builder alert(Context c) {
        int theme = dark ? android.R.style.Theme_Material_Dialog_Alert : android.R.style.Theme_Material_Light_Dialog_Alert;
        return new AlertDialog.Builder(new android.view.ContextThemeWrapper(c, theme));
    }

    public static void showInfo(Context c, String title, String msg) {
        showInfo(c, title, msg, null);
    }

    public static void showInfo(final Context c, String title, String msg, final String copyText) {
        try {
            final AlertDialog d = alert(c)
                    .setTitle(title == null ? "提示" : title)
                    .setMessage(msg == null ? "" : msg)
                    .setPositiveButton("关闭", null)
                    .create();
            if (copyText != null && copyText.trim().length() > 0) {
                d.setButton(AlertDialog.BUTTON_NEUTRAL, "复制", new DialogInterface.OnClickListener() {
                    @Override public void onClick(DialogInterface dialog, int which) {
                        copyToClipboard(c, copyText);
                    }
                });
            }
            d.show();
            tintDialogButtons(d);
        } catch (Throwable ignored) {}
    }

    public static void copyToClipboard(Context c, String text) {
        try {
            ClipboardManager cm = (ClipboardManager) c.getSystemService(Context.CLIPBOARD_SERVICE);
            if (cm != null) {
                cm.setPrimaryClip(android.content.ClipData.newPlainText("armory", text == null ? "" : text));
            }
        } catch (Throwable ignored) {}
    }

    public static String readClipboard(Context c) {
        try {
            ClipboardManager cm = (ClipboardManager) c.getSystemService(Context.CLIPBOARD_SERVICE);
            if (cm != null && cm.hasPrimaryClip()) {
                android.content.ClipData cd = cm.getPrimaryClip();
                if (cd != null && cd.getItemCount() > 0) {
                    CharSequence cs = cd.getItemAt(0).coerceToText(c);
                    return cs == null ? "" : cs.toString();
                }
            }
        } catch (Throwable ignored) {}
        return "";
    }

    /** 纵向铺满的自定义原生弹窗（长文本/多按钮菜单/网盘移动选择等），自动随输入法调整大小。 */
    public static Dialog modal(final Context c, String title, View bodyView, String bottomCancelText) {
        final Dialog d = new Dialog(new android.view.ContextThemeWrapper(c, dark ? android.R.style.Theme_Material_Dialog_NoActionBar : android.R.style.Theme_Material_Light_Dialog_NoActionBar));
        LinearLayout outer = vBox(c);
        outer.setBackground(shape(card, 14));
        outer.setPadding(dp(16), dp(14), dp(16), dp(14));
        if (title != null && !title.isEmpty()) {
            TextView t = tv(c, title, 16, text, true);
            t.setPadding(0, 0, 0, dp(8));
            outer.addView(t);
        }
        ScrollView sv = null;
        if (bodyView.getParent() != null && bodyView.getParent() instanceof ViewGroup) {
            ((ViewGroup) bodyView.getParent()).removeView(bodyView);
        }
        boolean land = isLandscape(c);
        final TextView titleView = (title != null && !title.isEmpty()) ? (TextView) outer.getChildAt(0) : null;
        if (land) {
            sv = new ScrollView(c);
            sv.setFillViewport(false);
            if (bodyView.getParent() instanceof ViewGroup) ((ViewGroup) bodyView.getParent()).removeView(bodyView);
            sv.addView(bodyView, new ScrollView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f);
            outer.addView(sv, slp);
        } else {
            outer.addView(bodyView, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        }
        if (bottomCancelText != null && !bottomCancelText.isEmpty()) {
            Button cancel = btn(c, bottomCancelText, BTN_NORMAL);
            cancel.setOnClickListener(new View.OnClickListener() {
                @Override public void onClick(View v) { d.dismiss(); }
            });
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            clp.topMargin = dp(10);
            outer.addView(cancel, clp);
        }
        d.setContentView(outer);
        final int dmW = c.getResources().getDisplayMetrics().widthPixels;
        final int dmH = c.getResources().getDisplayMetrics().heightPixels;
        final int landW = Math.min((int) (dmW * 0.62f), dp(680));
        final int landH = Math.min((int) (dmH * 0.88f), dp(440));
        Window w = d.getWindow();
        if (w != null) {
            w.setBackgroundDrawableResource(android.R.color.transparent);
            w.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
            w.setGravity(Gravity.CENTER);
            if (land) w.setLayout(landW, landH);
            else w.setLayout((int) (dmW * 0.92f), ViewGroup.LayoutParams.WRAP_CONTENT);
        }
        d.setOnShowListener(new DialogInterface.OnShowListener() {
            @Override public void onShow(DialogInterface dialog) {
                Window w = d.getWindow();
                if (w != null) {
                    w.setGravity(Gravity.CENTER);
                    if (land) {
                        int h = landH;
                        try {
                            bodyView.measure(View.MeasureSpec.makeMeasureSpec(landW - dp(32), View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED));
                            int bodyH = bodyView.getMeasuredHeight();
                            int titleH = titleView != null ? (dp(24) + titleView.getPaddingBottom() + titleView.getPaddingTop()) : 0;
                            int cancelH = (bottomCancelText != null && !bottomCancelText.isEmpty()) ? (dp(46) + dp(10)) : 0;
                            h = Math.min(landH, bodyH + titleH + cancelH + dp(34));
                        } catch (Throwable ignored) {}
                        w.setLayout(landW, h);
                    }
                    else w.setLayout((int) (dmW * 0.92f), ViewGroup.LayoutParams.WRAP_CONTENT);
                }
            }
        });
        return d;
    }

    public static void pickOne(Context c, String title, final List<String> items, int checked, final DialogInterface.OnClickListener cb) {
        if (items == null || items.isEmpty()) return;
        final AlertDialog d = alert(c)
                .setTitle(title)
                .setSingleChoiceItems(items.toArray(new String[0]), checked, new DialogInterface.OnClickListener() {
                    @Override public void onClick(DialogInterface dialog, int which) {
                        dialog.dismiss();
                        if (cb != null) cb.onClick(dialog, which);
                    }
                })
                .setNegativeButton("取消", null)
                .create();
        d.show();
        Button cancel = d.getButton(AlertDialog.BUTTON_NEGATIVE);
        if (cancel != null) cancel.setTextColor(text);
    }

    // ---------------- 原版图标资源与矢量线条图标 ----------------
    private static final java.util.Map<String, Bitmap> iconBitmapCache = new java.util.HashMap<>();

    public static Bitmap loadDrawableBitmap(Context c, String resName) {
        if (c == null || resName == null) return null;
        if (iconBitmapCache.containsKey(resName)) return iconBitmapCache.get(resName);
        Bitmap bmp = null;
        try {
            int id = c.getResources().getIdentifier(resName, "drawable", c.getPackageName());
            if (id != 0) bmp = BitmapFactory.decodeResource(c.getResources(), id);
        } catch (Throwable ignored) {}
        iconBitmapCache.put(resName, bmp);
        return bmp;
    }

    public static String platformLogoResName(String key) {
        if (key == null) return null;
        if ("video_bilibili".equals(key) || "bilibili".equals(key)) return "video_logo_bilibili";
        if ("video_xhs".equals(key) || "xhs".equals(key)) return "video_logo_xhs";
        if ("video_pixiv".equals(key) || "pixiv".equals(key)) return "video_logo_pixiv";
        String[] panKeys = {"quark", "uc", "baidu", "123", "115", "xunlei", "139", "lanzou", "guangya", "aliyun", "tianyi", "chengtong", "webdav"};
        for (String pk : panKeys) if (pk.equals(key)) return "pan_logo_" + key;
        return null;
    }

    public static boolean applyPlatformLogo(android.widget.ImageView iv, Context c, String key) {
        if (iv == null) return false;
        String res = platformLogoResName(key);
        Bitmap bmp = res != null ? loadDrawableBitmap(c, res) : null;
        if (bmp != null) {
            iv.setImageBitmap(bmp);
            iv.setVisibility(View.VISIBLE);
            return true;
        }
        iv.setVisibility(View.GONE);
        return false;
    }

    /** 平台 Logo：优先显示原版全彩 64x64 图标，缺失时回退首字母徽标。 */
    public static View platformLogoView(Context c, String key, String label, int sizeDp) {
        String res = platformLogoResName(key);
        Bitmap bmp = res != null ? loadDrawableBitmap(c, res) : null;
        if (bmp != null) {
            android.widget.ImageView iv = new android.widget.ImageView(c);
            iv.setImageBitmap(bmp);
            iv.setScaleType(android.widget.ImageView.ScaleType.FIT_CENTER);
            return iv;
        }
        String ch = (label != null && !label.isEmpty()) ? label.substring(0, 1) : "?";
        TextView badge = tv(c, ch, 14, text, true);
        badge.setGravity(Gravity.CENTER);
        badge.setBackground(shapeStroke(accentBg, border, 9));
        return badge;
    }

    /** 与原版 egui 导航/子页签一致的线条矢量图标：设置齿轮、下载箭头、账号人像。 */
    public static class LineIconDrawable extends Drawable {
        public static final int KIND_GEAR = 1, KIND_DOWNLOAD = 2, KIND_ACCOUNT = 3, KIND_EYE = 4, KIND_REFRESH = 5;
        private final int kind;
        private final int sizePx;
        private int color;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);

        public LineIconDrawable(int kind, int color, int sizePx) {
            this.kind = kind;
            this.color = color;
            this.sizePx = Math.max(8, sizePx);
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeCap(Paint.Cap.ROUND);
            paint.setStrokeJoin(Paint.Join.ROUND);
        }

        public void setColor(int color) { this.color = color; invalidateSelf(); }

        @Override public int getIntrinsicWidth() { return sizePx; }
        @Override public int getIntrinsicHeight() { return sizePx; }

        @Override public void draw(Canvas canvas) {
            float s = sizePx;
            float cx = s / 2f, cy = s / 2f;
            paint.setColor(color);
            paint.setStrokeWidth(Math.max(dp(1.4f), s * 0.11f));
            if (kind == KIND_GEAR) {
                float rIn = s * 0.25f, rOut = s * 0.44f;
                canvas.drawCircle(cx, cy, rIn, paint);
                paint.setStrokeWidth(Math.max(dp(1.6f), s * 0.125f));
                for (int i = 0; i < 8; i++) {
                    double a = i * Math.PI / 4.0;
                    double dx = Math.cos(a), dy = Math.sin(a);
                    canvas.drawLine((float)(cx + dx * rIn), (float)(cy + dy * rIn), (float)(cx + dx * rOut), (float)(cy + dy * rOut), paint);
                }
            } else if (kind == KIND_DOWNLOAD) {
                float top = cy - s * 0.42f, mid = cy + s * 0.08f;
                canvas.drawLine(cx, top, cx, mid, paint);
                android.graphics.Path arrow = new android.graphics.Path();
                arrow.moveTo(cx - s * 0.22f, mid - s * 0.18f);
                arrow.lineTo(cx, mid);
                arrow.lineTo(cx + s * 0.22f, mid - s * 0.18f);
                canvas.drawPath(arrow, paint);
                float y0 = cy + s * 0.02f, y1 = cy + s * 0.36f, l = cx - s * 0.36f, r = cx + s * 0.36f;
                android.graphics.Path tray = new android.graphics.Path();
                tray.moveTo(l, y0); tray.lineTo(l, y1); tray.lineTo(r, y1); tray.lineTo(r, y0);
                canvas.drawPath(tray, paint);
            } else if (kind == KIND_EYE) {
                android.graphics.Path eye = new android.graphics.Path();
                eye.moveTo(cx - s * 0.44f, cy);
                eye.cubicTo(cx - s * 0.26f, cy - s * 0.30f, cx + s * 0.26f, cy - s * 0.30f, cx + s * 0.44f, cy);
                eye.cubicTo(cx + s * 0.26f, cy + s * 0.30f, cx - s * 0.26f, cy + s * 0.30f, cx - s * 0.44f, cy);
                eye.close();
                canvas.drawPath(eye, paint);
                paint.setStyle(Paint.Style.FILL);
                canvas.drawCircle(cx, cy, s * 0.13f, paint);
                paint.setStyle(Paint.Style.STROKE);
            } else if (kind == KIND_ACCOUNT) {
                canvas.drawCircle(cx, cy - s * 0.17f, s * 0.19f, paint);
                float ccY = cy + s * 0.38f, r = s * 0.33f;
                canvas.drawArc(new android.graphics.RectF(cx - r, ccY - r, cx + r, ccY + r), 180f, 180f, false, paint);
            } else if (kind == KIND_REFRESH) {
                // 顺时针环形箭头：缺口在右上方，箭头指向顺时针方向（与桌面端刷新语义一致）
                float r = s * 0.33f;
                float start = -45f, sweep = 285f;
                canvas.drawArc(new android.graphics.RectF(cx - r, cy - r, cx + r, cy + r), start, sweep, false, paint);
                double a = Math.toRadians(start);
                float px = (float)(cx + r * Math.cos(a));
                float py = (float)(cy + r * Math.sin(a));
                double tx = -Math.sin(a), ty = Math.cos(a);
                double nx = -ty, ny = tx;
                float len = s * 0.20f, half = s * 0.13f;
                android.graphics.Path head = new android.graphics.Path();
                head.moveTo(px - (float)(tx * len) + (float)(nx * half), py - (float)(ty * len) + (float)(ny * half));
                head.lineTo(px, py);
                head.lineTo(px - (float)(tx * len) - (float)(nx * half), py - (float)(ty * len) - (float)(ny * half));
                canvas.drawPath(head, paint);
            }
        }

        @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
        @Override public void setColorFilter(android.graphics.ColorFilter colorFilter) { paint.setColorFilter(colorFilter); }
        @Override public int getOpacity() { return PixelFormat.TRANSPARENT; }
    }

    /** 与 Windows 桌面 drive_entry_icon 一致的文件夹/文件矢量图标（24dp 画布等比缩放）。 */
    public static class EntryIconDrawable extends Drawable {
        private final boolean isDir;
        private final int sizePx;
        private final Paint fill = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint stroke = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final android.graphics.Path path = new android.graphics.Path();

        public EntryIconDrawable(boolean isDir, int sizePx) {
            this.isDir = isDir;
            this.sizePx = Math.max(dp(16), sizePx);
        }

        @Override public int getIntrinsicWidth() { return sizePx; }
        @Override public int getIntrinsicHeight() { return sizePx; }

        @Override public void draw(Canvas canvas) {
            float k = sizePx / 24f;
            android.graphics.RectF r = new android.graphics.RectF();
            if (isDir) {
                // 实心深灰文件夹轮廓（与参考样式一致的圆角剪影）
                path.reset();
                path.moveTo(3f * k, 5.5f * k);
                path.lineTo(9.5f * k, 5.5f * k);
                path.lineTo(11.6f * k, 7.8f * k);
                path.lineTo(21f * k, 7.8f * k);
                path.lineTo(21f * k, 19f * k);
                path.lineTo(3f * k, 19f * k);
                path.close();
                fill.setColor(Ui.text2); fill.setStyle(Paint.Style.FILL);
                canvas.drawPath(path, fill);
                stroke.setColor(Ui.text2); stroke.setStyle(Paint.Style.STROKE);
                stroke.setStrokeWidth(1.4f * k); stroke.setStrokeJoin(Paint.Join.ROUND);
                canvas.drawPath(path, stroke);
            } else {
                float x0 = 4.5f * k, x1 = 19.5f * k, y0 = 2f * k, y1 = 22f * k, fold = 5f * k;
                path.reset();
                path.moveTo(x0, y0); path.lineTo(x1 - fold, y0); path.lineTo(x1, y0 + fold);
                path.lineTo(x1, y1); path.lineTo(x0, y1); path.close();
                fill.setColor(Ui.panelHover); fill.setStyle(Paint.Style.FILL);
                canvas.drawPath(path, fill);
                stroke.setStyle(Paint.Style.STROKE);
                stroke.setColor(Ui.text2); stroke.setStrokeWidth(1.2f * k);
                stroke.setStrokeJoin(Paint.Join.ROUND);
                canvas.drawPath(path, stroke);

                path.reset();
                path.moveTo(x1 - fold, y0); path.lineTo(x1 - fold, y0 + fold); path.lineTo(x1, y0 + fold); path.close();
                fill.setColor(Ui.borderStrong); fill.setStyle(Paint.Style.FILL);
                canvas.drawPath(path, fill);
                stroke.setStrokeWidth(1f * k);
                canvas.drawPath(path, stroke);

                float[] ws = {8f, 6.5f, 4.5f};
                fill.setColor(Ui.muted);
                for (int i = 0; i < 3; i++) {
                    float ly = y0 + 8.4f * k + i * 3f * k;
                    r.set(x0 + 2.6f * k, ly, x0 + (2.6f + ws[i]) * k, ly + 1.2f * k);
                    canvas.drawRoundRect(r, 0.6f * k, 0.6f * k, fill);
                }
            }
        }

        @Override public void setAlpha(int alpha) {}
        @Override public void setColorFilter(android.graphics.ColorFilter colorFilter) {}
        @Override public int getOpacity() { return PixelFormat.TRANSPARENT; }
    }

    /** 竖向三点（⋮）菜单图标。 */
    public static class VertDotsDrawable extends Drawable {
        private final int sizePx;
        private final int color;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);

        public VertDotsDrawable(int color, int sizePx) {
            this.color = color;
            this.sizePx = Math.max(dp(12), sizePx);
            paint.setColor(color);
            paint.setStyle(Paint.Style.FILL);
        }

        @Override public int getIntrinsicWidth() { return sizePx; }
        @Override public int getIntrinsicHeight() { return sizePx; }

        @Override public void draw(Canvas canvas) {
            float k = sizePx / 24f;
            paint.setColor(color);
            float cx = 12f * k, r = 2f * k;
            canvas.drawCircle(cx, 5.5f * k, r, paint);
            canvas.drawCircle(cx, 12f * k, r, paint);
            canvas.drawCircle(cx, 18.5f * k, r, paint);
        }

        @Override public void setAlpha(int alpha) { paint.setAlpha(alpha); }
        @Override public void setColorFilter(android.graphics.ColorFilter colorFilter) { paint.setColorFilter(colorFilter); }
        @Override public int getOpacity() { return PixelFormat.TRANSPARENT; }
    }

    public static void hideKeyboard(Context c, View v) {
        try {
            android.view.inputmethod.InputMethodManager imm = (android.view.inputmethod.InputMethodManager) c.getSystemService(Context.INPUT_METHOD_SERVICE);
            if (imm != null && v != null) imm.hideSoftInputFromWindow(v.getWindowToken(), 0);
        } catch (Throwable ignored) {}
    }

    public static ScrollView scroll(Context c, View child) {
        ScrollView sv = new ScrollView(c);
        sv.setFillViewport(false);
        sv.setVerticalScrollBarEnabled(true);
        sv.setBackgroundColor(bg);
        sv.addView(child, new ScrollView.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        return sv;
    }

    public static String sizeText(long bytes) {
        if (bytes <= 0) return "0 B";
        String[] u = {"B", "KB", "MB", "GB", "TB"};
        double v = bytes;
        int idx = 0;
        while (v >= 1024 && idx < u.length - 1) { v /= 1024; idx++; }
        return idx == 0 ? bytes + " B" : String.format(java.util.Locale.ROOT, "%.1f %s", v, u[idx]);
    }

    public static android.content.res.ColorStateList neutralTint() {
        int[][] states = { new int[]{android.R.attr.state_checked}, new int[]{} };
        return new android.content.res.ColorStateList(states, new int[]{text, muted});
    }

    public static void styleSwitch(android.widget.Switch sw) {
        sw.setThumbTintList(neutralTint());
        sw.setTrackTintList(neutralTint());
    }

    public static void styleCheckBox(android.widget.CheckBox cb) {
        cb.setButtonTintList(neutralTint());
    }

    public static void tintDialogButtons(AlertDialog d) {
        if (d == null) return;
        try {
            android.widget.Button p = d.getButton(AlertDialog.BUTTON_POSITIVE);
            android.widget.Button n = d.getButton(AlertDialog.BUTTON_NEGATIVE);
            android.widget.Button u = d.getButton(AlertDialog.BUTTON_NEUTRAL);
            if (p != null) p.setTextColor(text);
            if (n != null) n.setTextColor(text);
            if (u != null) u.setTextColor(text);
        } catch (Throwable ignored) {}
    }
}
