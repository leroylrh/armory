package com.luoronghui.armory;

import android.app.Activity;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.ViewGroup;
import android.webkit.CookieManager;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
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

    /** 桌面版 Chrome UA：网盘移动端网页会只显示「下载 App」而不给登录入口，必须用桌面 UA 打开官方网页版 */
    private static final String DESKTOP_UA =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

    
    private static final String SCRIPT_123 =
        "(function(){try{return String(localStorage.getItem('authorToken')||'');}catch(e){return '';}})()";

    private static final String SCRIPT_ALIYUN =
        "(function(){try{" +
        "var pick='';" +
        "function scan(st){if(!st)return '';try{var d0=st.getItem('token');if(d0){var d=JSON.parse(d0);if(d&&d.refresh_token)return d0;}}catch(e){}try{for(var i=0;i<st.length;i++){var k=st.key(i);if(!k)continue;var s=st.getItem(k);if(!s||s.indexOf('refresh_token')<0)continue;try{var v=JSON.parse(s);if(v&&v.refresh_token)return s;}catch(e){}}}catch(e){}return '';}" +
        "try{pick=scan(localStorage);}catch(e){}" +
        "if(!pick){try{pick=scan(sessionStorage);}catch(e){}}" +
        "if(!pick)return '';" +
        "var obj=JSON.parse(pick);if(!obj||typeof obj!=='object'||!obj.refresh_token)return '';" +
        "return JSON.stringify(obj);" +
        "}catch(e){return '';}})()";

    private static final String SCRIPT_CHENGTONG =
        "(function(){try{" +
        "var t=sessionStorage.getItem('token');if(!t)return '';" +
        "return JSON.stringify({kind:'ctweb',token:t,refresh_token:sessionStorage.getItem('refresh_token')||'',expires_ms:parseInt(sessionStorage.getItem('access_token_expiry')||'0',10)||0});" +
        "}catch(e){return '';}})()";

    private static final String SCRIPT_GUANGYA =
        "(function(){try{" +
        "var pick=null,keyUsed='';" +
        "try{var sub=localStorage.getItem('current_sub');if(sub){var kk='credentials_'+'aMe-8VSlkrbQXpUR'+'@'+sub;var ss=localStorage.getItem(kk);if(ss){var vv=JSON.parse(ss);if(vv&&vv.access_token){pick=vv;keyUsed=kk;}}}}catch(e){}" +
        "if(!pick){for(var i=0;i<localStorage.length;i++){var k=localStorage.key(i);if(!k||k.indexOf('credentials_')!==0)continue;var s=localStorage.getItem(k);if(!s||s.indexOf('access_token')<0)continue;try{var v=JSON.parse(s);if(v&&v.access_token&&String(v.access_token).length>10){pick=v;keyUsed=k;}}catch(e){}}}" +
        "if(!pick)return '';" +
        "var client='aMe-8VSlkrbQXpUR';" +
        "var rest=keyUsed.slice('credentials_'.length);var at=rest.indexOf('@');if(at>=0)rest=rest.slice(0,at);" +
        "if(rest)client=rest;" +
        "var out={access_token:pick.access_token,refresh_token:pick.refresh_token||'',client_id:client};" +
        "try{var dev=localStorage.getItem('swangpan_web_device_id');if(dev)out.device_id=dev;}catch(e){}" +
        "return JSON.stringify(out);" +
        "}catch(e){return '';}})()";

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
            s.setJavaScriptCanOpenWindowsAutomatically(true);
            // 关键：用桌面版 UA + 宽视口打开网页版登录页，避免移动站只提示去下载 App
            s.setUserAgentString(DESKTOP_UA);
            s.setUseWideViewPort(true);
            s.setLoadWithOverviewMode(true);
            s.setSupportZoom(true);
            s.setBuiltInZoomControls(true);
            s.setDisplayZoomControls(false);
            CookieManager cm = CookieManager.getInstance();
            cm.setAcceptCookie(true);
            cm.setAcceptThirdPartyCookies(web, true);
        } catch (Throwable t) {
            // ignore
        }
        web.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                return openExternally(request.getUrl());
            }

            @Override
            public void onPageFinished(WebView view, String pageUrl) {
                super.onPageFinished(view, pageUrl);
                // 页面脚本可能稍后才撑开宽度（如登录面板 iframe 渲染完），延迟再复检一次
                applyDesktopViewport(view);
                view.postDelayed(new Runnable() {
                    @Override
                    public void run() {
                        applyDesktopViewport(web);
                    }
                }, 1500);
            }
        });
        web.setWebChromeClient(new WebChromeClient());
        web.loadUrl(url == null ? "about:blank" : url);
        handler.postDelayed(probeTask, 1000);
    }

    /**
     * 桌面网页版按 1200+ px 设计，而 WebView 开了 useWideViewPort 后：
     * - 没有 viewport meta 的页面布局宽度固定 980px，右侧内容（如天翼云盘的扫码登录面板）会被裁到屏幕外；
     * - 带 viewport width=device-width 但样式仍按桌面最小宽度排版的页面（如 123 云盘登录页）内容会溢出右侧。
     * 统一按「页面实际内容宽度」设置 viewport，让 WebView 把整页等比缩放适配屏幕。
     * 不再对根元素做 CSS zoom：root zoom 会把 iframe 与固定宽度面板挤坏，导致二维码只露出一条。
     */
    private void applyDesktopViewport(final WebView view) {
        if (view == null) return;
        view.post(new Runnable() {
            @Override
            public void run() {
                if (!running || web == null) return;
                try {
                    view.evaluateJavascript(
                        "(function(){try{" +
                        "var d=document.documentElement;" +
                        "var iw=window.innerWidth;" +
                        "var sw=Math.max(d.scrollWidth,document.body?document.body.scrollWidth:0);" +
                        "var m=document.querySelector('meta[name=\"viewport\"]');" +
                        "if(sw>iw+8){" +
                        "var w=Math.max(sw,iw);" +
                        "if(!m){m=document.createElement('meta');m.name='viewport';m.content='width='+w;(document.head||d).appendChild(m);}" +
                        "else{var sc=iw/w;m.content='width='+w+', initial-scale='+sc+', minimum-scale='+sc;}" +
                        "return;}" +
                        "if(!m){m=document.createElement('meta');m.name='viewport';m.content='width=1440';(document.head||d).appendChild(m);}" +
                        "}catch(e){}})()",
                        null);
                } catch (Throwable t) {
                    // ignore
                }
            }
        });
    }

    /** 非 http(s) 的唤起协议（支付宝 / 微信 / 网盘 App scheme 等）交给系统处理，其余继续留在 WebView 内 */
    private boolean openExternally(Uri uri) {
        if (uri == null) return false;
        String scheme = uri.getScheme();
        if (scheme == null) return false;
        String s = scheme.toLowerCase();
        if ("http".equals(s) || "https".equals(s) || "about".equals(s) || "data".equals(s) || "javascript".equals(s)) {
            return false;
        }
        try {
            startActivity(new Intent(Intent.ACTION_VIEW, uri));
        } catch (Throwable t) {
            // 未安装对应 App 时忽略
        }
        return true;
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
        String js = "123".equals(key) ? SCRIPT_123
            : ("xunlei".equals(key) ? SCRIPT_XUNLEI
            : ("aliyun".equals(key) ? SCRIPT_ALIYUN
            : ("guangya".equals(key) ? SCRIPT_GUANGYA
            : ("chengtong".equals(key) ? SCRIPT_CHENGTONG : null))));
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