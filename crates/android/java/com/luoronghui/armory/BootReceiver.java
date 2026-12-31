package com.luoronghui.armory;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

/** 开机自启接收器：仅在用户开启「开机自启」开关时静默拉起藏器，不发任何系统通知。 */
public class BootReceiver extends BroadcastReceiver {
    private static final String PREFS_NAME = "armory_boot";
    private static final String PREF_AUTO_START = "auto_start";

    /** 同步开关状态到独立 SharedPreferences，供开机广播在非 Activity 进程环境下快速读取 */
    public static void saveEnabled(Context ctx, boolean enabled) {
        if (ctx == null) return;
        ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putBoolean(PREF_AUTO_START, enabled)
                .apply();
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        if (context == null || intent == null) return;
        String action = intent.getAction();
        if (!Intent.ACTION_BOOT_COMPLETED.equals(action)
                && !"android.intent.action.QUICKBOOT_POWERON".equals(action)) {
            return;
        }
        boolean enabled = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .getBoolean(PREF_AUTO_START, false);
        if (!enabled) return;
        launchApp(context);
    }

    private static void launchApp(Context context) {
        try {
            Intent open = context.getPackageManager().getLaunchIntentForPackage(context.getPackageName());
            if (open == null) open = new Intent(context, MainActivity.class);
            open.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP);
            context.startActivity(open);
        } catch (Throwable ignored) {
        }
    }
}
