package com.luoronghui.armory;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;

import org.json.JSONArray;
import org.json.JSONObject;

/**
 * 下载进度前台服务：
 * - 有运行中下载时以 startForeground 挂起常驻进度通知（channel：armory_downloads，低重要级静音）。
 * - 下载期间保活应用进程，减少息屏/切后台被杀导致下载中断。
 * - 每秒最多刷新一次通知；无运行中任务时自动 stopForeground + stopSelf 移除通知。
 * - 点击通知打开应用并弹出「任务」队列窗口。
 */
public class DownloadForegroundService extends Service {
    private static final String TAG = "DownloadFgs";
    public static final String CHANNEL_ID = "armory_downloads";
    private static final int NOTIF_ID = 1001;

    private static DownloadForegroundService instance;
    private static Notification pendingNotif;
    private static long lastUpdateMs = 0L;
    private static int lastTaskCount = -1;

    @Override
    public void onCreate() {
        super.onCreate();
        instance = this;
        ensureChannel(this);
    }

    @Override
    public IBinder onBind(Intent intent) { return null; }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        Notification n = (pendingNotif != null) ? pendingNotif : buildFallbackNotification(this, 1);
        try {
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(NOTIF_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
            } else {
                startForeground(NOTIF_ID, n);
            }
        } catch (Throwable t) {
            try { startForeground(NOTIF_ID, n); } catch (Throwable ignored) {}
        }
        lastUpdateMs = System.currentTimeMillis();
        return START_NOT_STICKY;
    }

    @Override
    public void onDestroy() {
        if (instance == this) instance = null;
        super.onDestroy();
    }

    private void updateForegroundNotification(Notification n) {
        try {
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(NOTIF_ID, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
            } else {
                startForeground(NOTIF_ID, n);
            }
        } catch (Throwable t) {
            try {
                NotificationManager nm = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
                if (nm != null) nm.notify(NOTIF_ID, n);
            } catch (Throwable ignored) {}
        }
    }

    public static void ensureChannel(Context ctx) {
        if (Build.VERSION.SDK_INT >= 26) {
            try {
                NotificationManager nm = (NotificationManager) ctx.getSystemService(Context.NOTIFICATION_SERVICE);
                if (nm != null) {
                    NotificationChannel ch = new NotificationChannel(CHANNEL_ID, "下载任务", NotificationManager.IMPORTANCE_LOW);
                    ch.setDescription("下载进度通知栏与完成提醒");
                    ch.setShowBadge(false);
                    nm.createNotificationChannel(ch);
                }
            } catch (Throwable ignored) {}
        }
    }

    public static boolean settingEnabled(MainActivity act) {
        try {
            JSONObject s = act.settingsCache != null ? act.settingsCache.optJSONObject("settings") : null;
            return s == null || s.optBoolean("notify_download_progress", true);
        } catch (Throwable t) {
            return true;
        }
    }

    /** 由 MainActivity.runTick() 定期调用：tasks 为任务数组，runningCount 为当前运行中任务数。 */
    public static void sync(MainActivity act, JSONArray tasks, int runningCount) {
        try {
            ensureChannel(act);
            if (runningCount <= 0 || !settingEnabled(act) || tasks == null) {
                stopDownloadNotification(act);
                return;
            }
            int count = 0;
            long sumDone = 0L, sumTotal = 0L;
            String firstLabel = "", firstDetail = "", firstBadge = "";
            int firstPct = 0;
            long firstTotal = 0L;
            StringBuilder big = new StringBuilder();
            for (int i = 0; i < tasks.length(); i++) {
                JSONObject o = tasks.optJSONObject(i);
                if (o == null || o.optInt("status", 0) != 1) continue;
                count++;
                String label = o.optString("label", o.optString("name", "下载任务"));
                String detail = o.optString("detail", "");
                String badge = o.optString("badge", "");
                int pct = o.optInt("percent", 0);
                long done = o.optLong("done", 0L), total = o.optLong("total", 0L);
                sumDone += done;
                if (total > 0) sumTotal += total;
                if (count == 1) {
                    firstLabel = label; firstDetail = detail; firstBadge = badge;
                    firstPct = pct; firstTotal = total;
                }
                if (big.length() > 0) big.append("\n");
                String lineLabel = label.length() > 26 ? label.substring(0, 26) + "…" : label;
                big.append(lineLabel).append("  ").append(badge);
                if (detail.length() > 0) big.append(" · ").append(detail);
            }
            if (count <= 0) {
                stopDownloadNotification(act);
                return;
            }

            String title = count == 1
                    ? ("下载中 " + firstPct + "% · " + firstLabel)
                    : ("正在下载 " + count + " 个任务 · 整体 " + (sumTotal > 0 ? (int) Math.min(100L, (sumDone * 100L) / sumTotal) : firstPct) + "%");
            String collapsedText = count == 1
                    ? (firstDetail.length() > 0 ? firstDetail : firstBadge)
                    : (firstLabel + "  " + firstBadge + "  ·  共 " + count + " 项下载中");

            int overallPct = sumTotal > 0 ? (int) Math.min(100L, (sumDone * 100L) / sumTotal) : firstPct;
            boolean indeterminate = (count == 1) ? (firstTotal <= 0L) : (sumTotal <= 0L);

            Intent open = new Intent(act, MainActivity.class);
            open.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
            open.putExtra("armory_open_jobs", true);
            PendingIntent pi = PendingIntent.getActivity(act, NOTIF_ID, open,
                    PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);

            Notification.Builder b = new Notification.Builder(act, CHANNEL_ID);
            b.setSmallIcon(android.R.drawable.stat_sys_download);
            b.setContentTitle(title);
            b.setContentText(collapsedText);
            b.setOngoing(true);
            b.setOnlyAlertOnce(true);
            b.setAutoCancel(false);
            b.setShowWhen(false);
            b.setCategory(Notification.CATEGORY_PROGRESS);
            b.setProgress(100, Math.max(0, Math.min(100, overallPct)), indeterminate);
            if (count > 1) {
                b.setStyle(new Notification.BigTextStyle().setBigContentTitle(title).bigText(big.toString()));
            }
            b.setContentIntent(pi);

            // 多个任务时顺带显示「查看任务」操作按钮（点击同样进入应用并弹出任务队列）
            b.addAction(0, "查看任务", pi);

            Notification notif = b.build();
            long now = System.currentTimeMillis();
            boolean countChanged = (count != lastTaskCount);

            if (instance != null) {
                if (countChanged || now - lastUpdateMs >= 1000L) {
                    instance.updateForegroundNotification(notif);
                    lastUpdateMs = now;
                    lastTaskCount = count;
                }
            } else {
                // 尚未挂起前台服务：通过 startForegroundService 拉起，服务内立即 startForeground
                pendingNotif = notif;
                lastTaskCount = count;
                lastUpdateMs = now;
                try {
                    act.startForegroundService(new Intent(act, DownloadForegroundService.class));
                } catch (Throwable t) {
                    // 极端后台启动限制场景回退为普通通知
                    try {
                        NotificationManager nm = (NotificationManager) act.getSystemService(Context.NOTIFICATION_SERVICE);
                        if (nm != null) nm.notify(NOTIF_ID, notif);
                    } catch (Throwable ignored) {}
                }
            }
        } catch (Throwable ignored) {}
    }

    public static void stopDownloadNotification(MainActivity act) {
        if (instance == null && lastTaskCount <= 0) {
            // 未启动过服务时也确保没有残留通知
        }
        try {
            if (instance != null) {
                instance.stopForeground(true);
                instance.stopSelf();
                instance = null;
            }
        } catch (Throwable ignored) {}
        try {
            NotificationManager nm = (NotificationManager) act.getSystemService(Context.NOTIFICATION_SERVICE);
            if (nm != null) nm.cancel(NOTIF_ID);
        } catch (Throwable ignored) {}
        lastTaskCount = -1;
        lastUpdateMs = 0L;
        pendingNotif = null;
    }

    private Notification buildFallbackNotification(Context ctx, int count) {
        Intent open = new Intent(ctx, MainActivity.class);
        open.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        open.putExtra("armory_open_jobs", true);
        PendingIntent pi = PendingIntent.getActivity(ctx, NOTIF_ID, open,
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
        Notification.Builder b = new Notification.Builder(thisOr(ctx), CHANNEL_ID);
        int iconRes = android.R.drawable.stat_sys_download;
        b.setSmallIcon(iconRes)
                .setContentTitle("藏器下载中")
                .setContentText("正在准备下载任务…")
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setCategory(Notification.CATEGORY_PROGRESS)
                .setProgress(100, 0, true)
                .setContentIntent(pi);
        return b.build();
    }

    private static Context thisOr(Context ctx) { return ctx; }
}
