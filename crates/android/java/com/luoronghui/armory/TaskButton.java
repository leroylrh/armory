package com.luoronghui.armory;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PathMeasure;
import android.graphics.RectF;
import android.widget.Button;

/**
 * 任务入口按钮：有运行中的任务时，在按钮外圈绘制琥珀色总进度环。
 * 进度由 MainActivity 按所有运行中任务的 已完成字节 / 总字节 汇总后写入。
 */
public class TaskButton extends Button {
    /** < 0 表示当前没有运行中的任务，不绘制进度环。 */
    private float progress = -1f;

    public TaskButton(Context c) {
        super(c);
        setWillNotDraw(false);
        Ui.styleBtn(this, "任务", Ui.BTN_NORMAL);
    }

    public void setTaskProgress(float p) {
        float np = p < 0f ? -1f : Math.max(0f, Math.min(1f, p));
        if (Math.abs(np - progress) > 0.001f) {
            progress = np;
            invalidate();
        }
    }

    @Override
    protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        if (progress < 0f || getWidth() <= 0 || getHeight() <= 0) return;
        float sw = Ui.dp(2.4f);
        if (sw < 2f) sw = 2f;
        float inset = sw * 0.5f;
        RectF rect = new RectF(inset, inset, getWidth() - inset, getHeight() - inset);
        float rad = Math.min(Ui.dp(8f), Math.min(rect.width(), rect.height()) * 0.5f);
        Path full = new Path();
        full.addRoundRect(rect, rad, rad, Path.Direction.CW);
        PathMeasure pm = new PathMeasure(full, false);
        float len = pm.getLength();
        if (len <= 0f) return;
        // 进度极小时也画出一小段圆头琥珀弧，表示任务已开始
        float frac = Math.max(0.02f, Math.min(1f, progress));
        Path part = new Path();
        pm.getSegment(0f, len * frac, part, true);
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(sw);
        paint.setStrokeCap(Paint.Cap.ROUND);
        paint.setStrokeJoin(Paint.Join.ROUND);
        // 与桌面端 pal.warn 一致的琥珀语义色（浅色 #92400E / 深色 #FBBF24）
        paint.setColor(Ui.warnFg);
        canvas.drawPath(part, paint);
    }
}
