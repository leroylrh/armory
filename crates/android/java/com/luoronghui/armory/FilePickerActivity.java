package com.luoronghui.armory;

import android.app.Activity;
import android.content.ClipData;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.util.ArrayList;

/**
 * 系统文件选择器（网盘上传用）：多选文件 → 拷贝到应用缓存目录 upload_pick/ → 静态字段回传绝对路径。
 * Rust 侧轮询 picking，结束后读取 picked（换行分隔的路径列表）与 error。
 */
public class FilePickerActivity extends Activity {
    public static volatile boolean picking = false;
    public static volatile String picked = "";
    public static volatile String error = "";

    private static final int REQ = 4102;
    private boolean handling = false;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        handling = false;
        if (savedInstanceState != null) {
            return;
        }
        picking = true;
        picked = "";
        error = "";
        Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        i.addCategory(Intent.CATEGORY_OPENABLE);
        i.setType("*/*");
        i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        try {
            startActivityForResult(i, REQ);
        } catch (Exception e) {
            error = e.getMessage() == null ? e.toString() : e.toString();
            picked = "";
            picking = false;
            finish();
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != REQ || handling) {
            return;
        }
        handling = true;
        if (resultCode != RESULT_OK || data == null) {
            picked = "";
            picking = false;
            finish();
            return;
        }
        final ArrayList<Uri> uris = new ArrayList<Uri>();
        ClipData cd = data.getClipData();
        if (cd != null) {
            for (int k = 0; k < cd.getItemCount(); k++) {
                Uri u = cd.getItemAt(k).getUri();
                if (u != null) {
                    uris.add(u);
                }
            }
        }
        Uri single = data.getData();
        if (uris.isEmpty() && single != null) {
            uris.add(single);
        }
        if (uris.isEmpty()) {
            picked = "";
            picking = false;
            finish();
            return;
        }
        final Activity self = this;
        new Thread(new Runnable() {
            @Override
            public void run() {
                StringBuilder sb = new StringBuilder();
                String err = "";
                try {
                    File dir = new File(self.getCacheDir(), "upload_pick");
                    deleteRec(dir);
                    if (!dir.mkdirs() && !dir.isDirectory()) {
                        throw new Exception("无法创建缓存目录");
                    }
                    for (int k = 0; k < uris.size(); k++) {
                        Uri u = uris.get(k);
                        String name = queryName(self, u);
                        if (name == null || name.trim().isEmpty()) {
                            name = "file_" + k;
                        }
                        name = sanitize(name);
                        File out = uniqueFile(dir, name);
                        InputStream in = self.getContentResolver().openInputStream(u);
                        if (in == null) {
                            if (err.isEmpty()) {
                                err = "无法读取文件：" + name;
                            }
                            continue;
                        }
                        FileOutputStream fo = new FileOutputStream(out);
                        byte[] buf = new byte[65536];
                        int n;
                        while ((n = in.read(buf)) > 0) {
                            fo.write(buf, 0, n);
                        }
                        try { fo.close(); } catch (Exception ig) { }
                        try { in.close(); } catch (Exception ig) { }
                        if (sb.length() > 0) {
                            sb.append('\n');
                        }
                        sb.append(out.getAbsolutePath());
                    }
                } catch (Exception e) {
                    err = e.getMessage() == null ? e.toString() : e.toString();
                }
                picked = sb.toString();
                error = err;
                picking = false;
                self.runOnUiThread(new Runnable() {
                    @Override
                    public void run() {
                        self.finish();
                    }
                });
            }
        }).start();
    }

    @Override
    protected void onDestroy() {
        // 非正常关闭（例如被系统回收）时兜底复位，避免 Rust 侧一直等待
        if (picking && !handling) {
            picked = "";
            picking = false;
        }
        super.onDestroy();
    }

    private static String queryName(Activity a, Uri u) {
        Cursor c = null;
        try {
            c = a.getContentResolver().query(u, null, null, null, null);
            if (c != null && c.moveToFirst()) {
                int idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                if (idx >= 0) {
                    return c.getString(idx);
                }
            }
        } catch (Exception ig) {
        } finally {
            if (c != null) {
                try { c.close(); } catch (Exception ig) { }
            }
        }
        String last = u.getLastPathSegment();
        return last == null ? "" : last;
    }

    private static String sanitize(String name) {
        String s = name.replace('/', '_').replace('\\', '_').replace('\0', '_').trim();
        if (s.isEmpty() || s.equals(".") || s.equals("..")) {
            s = "file";
        }
        if (s.length() > 120) {
            String ext = "";
            int dot = s.lastIndexOf('.');
            if (dot > 0 && s.length() - dot <= 16) {
                ext = s.substring(dot);
                s = s.substring(0, 120 - ext.length());
            } else {
                s = s.substring(0, 120);
            }
            s = s + ext;
        }
        return s;
    }

    private static File uniqueFile(File dir, String name) {
        File f = new File(dir, name);
        if (!f.exists()) {
            return f;
        }
        int dot = name.lastIndexOf('.');
        String base = dot > 0 ? name.substring(0, dot) : name;
        String ext = dot > 0 ? name.substring(dot) : "";
        for (int n = 1; n < 10000; n++) {
            File g = new File(dir, base + " (" + n + ")" + ext);
            if (!g.exists()) {
                return g;
            }
        }
        return f;
    }

    private static void deleteRec(File f) {
        if (f == null || !f.exists()) {
            return;
        }
        if (f.isDirectory()) {
            File[] kids = f.listFiles();
            if (kids != null) {
                for (int i = 0; i < kids.length; i++) {
                    deleteRec(kids[i]);
                }
            }
        }
        try { f.delete(); } catch (Exception ig) { }
    }
}