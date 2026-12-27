package com.luoronghui.armory;

import android.content.Intent;

/**
 * 继承系统 NativeActivity（原生渲染仍由 android-activity + eframe 驱动）。
 * 唯一目的：NativeActivity 不会转发 onNewIntent，这里把新 Intent 写回 getIntent()，
 * Rust 侧（share.rs）轮询 getIntent() 即可在应用驻留后台时收到新的分享 / 打开链接。
 */
public class MainActivity extends android.app.NativeActivity {
    @Override
    public void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        android.util.Log.i("ArmoryShare", "onNewIntent: " + intent);
    }
}