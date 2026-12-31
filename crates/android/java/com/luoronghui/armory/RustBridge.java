package com.luoronghui.armory;

import android.app.Activity;
import android.content.Intent;

/** 原生 Java UI 与 Rust 核心之间的 JNI 入口。 */
public final class RustBridge {
    static {
        System.loadLibrary("armory_android");
    }

    private RustBridge() {}

    public static native String nativeInit(android.content.Context activity, String filesDir, String extDir, String shareText);
    public static native String nativeCall(String action, String argsJson);
    public static native String nativeAsync(String tag, String action, String argsJson);

    /** 从系统分享 / 打开链接 Intent 中提取文本。 */
    public static String extractShareText(Intent intent) {
        if (intent == null) return "";
        try {
            String action = intent.getAction();
            if (Intent.ACTION_SEND.equals(action)) {
                CharSequence extra = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
                if (extra != null && extra.toString().trim().length() > 0) {
                    String subj = intent.getStringExtra(Intent.EXTRA_SUBJECT);
                    String t = extra.toString().trim();
                    return subj != null && subj.trim().length() > 0 && !t.contains(subj.trim()) ? subj.trim() + "\n" + t : t;
                }
            }
            if (Intent.ACTION_VIEW.equals(action) && intent.getData() != null) {
                return intent.getData().toString();
            }
            CharSequence extra = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
            if (extra != null) return extra.toString().trim();
        } catch (Throwable ignored) {
        }
        return "";
    }
}
