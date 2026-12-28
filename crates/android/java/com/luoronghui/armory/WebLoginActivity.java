package com.luoronghui.armory;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.WebChromeClient;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.LinearLayout;

/**
 * 云盘 / 视频账号「网页登录」窗口：独立 Activity 内嵌系统 WebView 打开平台登录页。
 * 用户扫码 / 验证码登录后，Rust 侧轮询 CookieManager（Cookie 平台）或本 Activity 定时注入的
 * localStorage 探测脚本（123 云盘 / 迅雷）拿到登录凭据并保存，然后关闭本窗口。
 */
public class WebLoginActivity extends Activity {
    /** 窗口是否仍在前台打开（Rust 侧用于判断用户是否关闭了窗口） */
    public static volatile boolean running = false;
    /** 最近一次 evaluateJavascript 的返回值（JSON 编码字符串） */
    public static volatile String lastScriptRaw = "";
    /** 当前登录平台 key（quark / baidu / 123 / xunlei / video_bilibili …） */
    public static volatile String key = "";

    private static WebLoginActivity current;
    private WebView web;
    private final Handler handler = new Handler(Looper.getMainLooper());
    private boolean probing = false;
    private final Runnable probeTask = new Runnable() {
        @Override
        public void run() {
            probe();
        }
    };

    private static final String SCRIPT_123 =
        "(function(){try{return String(localStorage.getItem('authorToken')||'');}catch(e){return '';}})()";

    private static final String SCRIPT_XUNLEI =
        "(function(){try{" +
        "var cid='Xqp0kJBXWhwaTpB6';var pick='';" +
        "try{var sub=localStorage.getItem('current_sub');if(sub)pick=localStorage.getItem('credentials_'+cid+'@'+sub)||'';}catch(e){}" +
        "if(!pick){try{pick=localStorage.getItem('credentials_'+cid)||'';}catch(e){}}" +
        "if(!pick){try{for(var i=0;i<localStorage.length;i++){var k=localStorage.key(i);if(!k||k.indexOf('credentials_')!==0)continue;var s=localStorage.getItem(k);if(s&&s.indexOf('access_token')>-1){pick=s;break;}}}catch(e){}}" +
        "if(!pick)return '';" +
        "var data=JSON.parse(pick);if(!data||typeof data!=='object'||Array.isArray(data))return '';" +
        "try{var c=JSON.parse(localStorage.getItem('captcha_'+cid)||'{}');if(c&&c.token&&Date.parse(c.expires_at)>Date.now())data.captcha_token=c.token;}catch(e){}" +
        "try{var all=document.cookie.split(';');for(var j=0;j<all.length;j++){var d0=all[j].trim();if(d0.indexOf('deviceid=')!==0)continue;var d=decodeURIComponent(d0.slice(9));data.device_id=(d.indexOf('.')>-1&&d.length>32)?d.split('.')[1].slice(0,32):d;break;}}catch(e){}" +
        "return JSON.stringify(data);" +
        "}catch(e){return '';}})()";

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        Intent it = getIntent();
        String k = it.getStringExtra("key");
        String url = it.getStringExtra("url");
        key = k == null ? "" : k;
        lastScriptRaw = "";
        running = true;
        current = this;
        web = new WebView(this);
        web.setLayoutParams(new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        setContentView(web);
        try {
            WebSettings s = web.getSettings();
            s.setJavaScriptEnabled(true);
            s.setDomStorageEnabled(true);
            s.setDatabaseEnabled(true);
            CookieManager cm = CookieManager.getInstance();
            cm.setAcceptCookie(true);
            cm.setAcceptThirdPartyCookies(web, true);
        } catch (Throwable t) {
            // ignore
        }
        web.setWebViewClient(new WebViewClient());
        web.setWebChromeClient(new WebChromeClient());
        web.loadUrl(url == null ? "about:blank" : url);
        handler.postDelayed(probeTask, 1000);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        String k = intent.getStringExtra("key");
        String url = intent.getStringExtra("url");
        key = k == null ? "" : k;
        lastScriptRaw = "";
        running = true;
        current = this;
        if (web != null && url != null) web.loadUrl(url);
    }

    private void probe() {
        if (!running || web == null) return;
        String js = "123".equals(key) ? SCRIPT_123 : ("xunlei".equals(key) ? SCRIPT_XUNLEI : null);
        if (js != null && !probing) {
            probing = true;
            try {
                web.evaluateJavascript(js, new android.webkit.ValueCallback<String>() {
                    @Override
                    public void onReceiveValue(String value) {
                        lastScriptRaw = value == null ? "" : value;
                        probing = false;
                    }
                });
            } catch (Throwable t) {
                probing = false;
            }
        }
        handler.postDelayed(probeTask, 700);
    }

    /** 由 Rust 调用：关闭登录窗口 */
    public static void close() {
        final WebLoginActivity a = current;
        if (a == null) return;
        a.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                try {
                    a.finish();
                } catch (Throwable t) {
                    // ignore
                }
            }
        });
    }

    @Override
    protected void onDestroy() {
        running = false;
        if (current == this) current = null;
        if (handler != null) handler.removeCallbacksAndMessages(null);
        super.onDestroy();
    }

    @Override
    public void finish() {
        running = false;
        current = null;
        if (handler != null) handler.removeCallbacksAndMessages(null);
        if (web != null) {
            try {
                web.stopLoading();
                web.destroy();
            } catch (Throwable t) {
                // ignore
            }
            web = null;
        }
        super.finish();
    }
}