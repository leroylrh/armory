package com.luoronghui.armory;

import android.view.View;
import org.json.JSONObject;

public abstract class Page {
    public final MainActivity act;
    public View view;
    protected Page(MainActivity act) { this.act = act; }
    public abstract View build();
    public void onShow() {}
    public void onTick(JSONObject t) {}
    public boolean onBack() { return false; }
    public void onOrientationChanged() {}
}
