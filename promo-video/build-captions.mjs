// 由配音时间轴生成：烧录字幕子合成 compositions/captions.html 与旁挂 assets/captions.srt
import fs from 'node:fs';
import path from 'node:path';

const FILM = path.resolve('film');

// vo: [起始秒, 时长秒]（与 index.html 中 <audio> 的 data-start / data-duration 一致）
const SEGMENTS = [
  { vo: [0.9, 5.36], phrases: ['每台电脑里', '都藏着几十件趁手的兵器', '只是很难一眼看清'] },
  { vo: [7.6, 10.73], phrases: ['藏器 Armory', '君子藏器于身，待时而动', '一个只有八兆的 Rust 原生窗口', '把软件、好物和下载，全部收好'] },
  { vo: [19.35, 4.65], phrases: ['三大工作区，一屏直达', '本机软件 · Komi Store · YunX 下载'] },
  { vo: [25.55, 10.92], phrases: ['内置一百二十八条软件清单', '加上自动发现', '逐一配好真实图标、版本和状态', '不依赖 winget', '也能从注册表和安装路径里认出来'] },
  { vo: [37.75, 10.3], phrases: ['可更新的一键更新，缺失的一键安装', '八个常驻任务线程', '实时速度、进度、剩余时间', '随时暂停，断点续传'] },
  { vo: [49.45, 8.12], phrases: ['多线程分块下载，最多三十二线程', '九个 GitHub 镜像并发测速', '哪条快走哪条', '失败自动换道重试'] },
  { vo: [58.75, 5.98], phrases: ['八项开发环境变量', '一键体检、一键修复', '只补缺失，不破坏原有配置'] },
  { vo: [65.75, 12.25], phrases: ['Komi Store，逛遍 GitHub 宝藏软件', '按平台和分类筛选，看排行榜', '详情页自动挑好安装包', '简介、更新说明和 README', '一键译成中文'] },
  { vo: [79.45, 7.24], phrases: ['YunX 下载，八大网盘收进一个窗口', '网页登录，浏览、转存、下载', '分享链接粘进来就能解析'] },
  { vo: [87.95, 9.72], phrases: ['B 站、抖音、快手、小红书等七个平台', '视频图文，贴链接就能下', '复制分享链接，右下角还会悄悄提醒你'] },
  { vo: [99.05, 7.81], phrases: ['纯黑白灰阶，加一点琥珀', '最小化就收进托盘，后台下载不停', '新版本自动检测，一键升级'] },
  { vo: [108.35, 7.83], phrases: ['君子藏器于身，待时而动', '藏器 Armory，免费开源', '来 Gitee 下载，现在就把工具库收好'] },
];

// 发音权重：汉字 1，拉丁字母 / 数字 0.55，标点空格不计
function weight(text) {
  let w = 0;
  for (const ch of text) {
    if (/[\u4e00-\u9fff]/.test(ch)) w += 1;
    else if (/[A-Za-z0-9]/.test(ch)) w += 0.55;
  }
  return w;
}

const caps = [];
for (const seg of SEGMENTS) {
  const [voStart, voDur] = seg.vo;
  const ws = seg.phrases.map(weight);
  const total = ws.reduce((a, b) => a + b, 0);
  let acc = 0;
  seg.phrases.forEach((text, i) => {
    const s = voStart + (acc / total) * voDur;
    acc += ws[i];
    const e = voStart + (acc / total) * voDur;
    caps.push({ text, start: +s.toFixed(2), end: +e.toFixed(2) });
  });
}

// 去掉片段之间的微小间隙（下一段提前 0.04s 接上，避免字幕空一帧），首尾各留一点呼吸
for (let i = 0; i < caps.length; i++) {
  const c = caps[i];
  const nextStart = i + 1 < caps.length ? caps[i + 1].start : null;
  let end = c.end;
  if (nextStart !== null && nextStart - end < 0.12) end = nextStart;
  c.dispStart = +(c.start).toFixed(2);
  c.dispEnd = +(end - 0.02).toFixed(2);
}

const pad = (n) => String(n).padStart(2, '0');
const html = [];
html.push(`<!-- 由 build-captions.mjs 生成：全片中文旁白字幕（单一 captions 轨道） -->`);
html.push(`<template>`);
html.push(`<style>
  #root {
    position: absolute;
    inset: 0;
    font-family: "MiSans", "Microsoft YaHei", sans-serif;
    pointer-events: none;
  }
  .cap {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 80px;
    display: flex;
    justify-content: center;
  }
  .cap-pill {
    display: inline-flex;
    align-items: center;
    gap: 18px;
    background: rgba(17, 17, 16, 0.9);
    color: #f7f7f5;
    font-size: 42px;
    font-weight: 600;
    letter-spacing: 0.02em;
    line-height: 1;
    padding: 20px 46px 22px;
    border-radius: 999px;
    box-shadow: 0 18px 50px rgba(0, 0, 0, 0.32), inset 0 0 0 1px rgba(255, 255, 255, 0.08);
    white-space: nowrap;
  }
  .cap-dot {
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: #fbbf24;
    flex: none;
  }
  .cap-hl {
    color: #fbbf24;
  }
</style>
<div id="root" data-composition-id="captions" data-width="1920" data-height="1080">`);
caps.forEach((c, i) => {
  const id = `cap-${pad(i + 1)}`;
  const dur = +(c.dispEnd - c.dispStart).toFixed(2);
  // 关键词用琥珀色点出
  const text = c.text.replace(/(藏器 Armory|Komi Store|YunX 下载|Gitee|128|三十二|八个|九个|八项|七大|七个平台|八个网盘|八大网盘|一键|免费开源|断点续传|自动发现)/g, '<span class="cap-hl">$1</span>');
  html.push(`  <div id="${id}" class="clip cap" data-start="${c.dispStart.toFixed(2)}" data-duration="${dur.toFixed(2)}" data-track-index="0"><div class="cap-pill"><span class="cap-dot"></span><span>${text}</span></div></div>`);
});
html.push(`</div>`);
html.push(`<script>
  const tl = gsap.timeline({ paused: true });
  const CAPS = ${JSON.stringify(caps.map((c, i) => ({ id: `cap-${pad(i + 1)}`, s: c.dispStart, e: c.dispEnd }))) };
  CAPS.forEach((c) => {
    tl.fromTo("#" + c.id + " .cap-pill", { opacity: 0, y: 14, scale: 0.95 }, { opacity: 1, y: 0, scale: 1, duration: 0.16, ease: "power3.out" }, c.s);
    tl.to("#" + c.id + " .cap-pill", { opacity: 0, duration: 0.08, ease: "power1.in" }, Math.max(c.s + 0.1, c.e - 0.08));
  });
  window.__timelines["captions"] = tl;
</script>
</template>
`);

fs.mkdirSync(path.join(FILM, 'compositions'), { recursive: true });
fs.writeFileSync(path.join(FILM, 'compositions', 'captions.html'), html.join('\n'), 'utf8');

// SRT 旁挂
const fmt = (t) => {
  const ms = Math.round(t * 1000);
  const h = Math.floor(ms / 3600000), m = Math.floor((ms % 3600000) / 60000), s = Math.floor((ms % 60000) / 1000), r = ms % 1000;
  return `${pad(h)}:${pad(m)}:${pad(s)},${String(r).padStart(3, '0')}`;
};
const srt = caps.map((c, i) => `${i + 1}\n${fmt(c.dispStart)} --> ${fmt(c.dispEnd)}\n${c.text}\n`).join('\n');
fs.mkdirSync(path.join(FILM, 'assets'), { recursive: true });
fs.writeFileSync(path.join(FILM, 'assets', 'captions.srt'), srt, 'utf8');

console.log(`captions: ${caps.length} groups, last end ${caps[caps.length - 1].dispEnd}`);