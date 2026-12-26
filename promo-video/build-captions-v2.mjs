// v2：由配音时间轴生成 film-v2 的烧录字幕 compositions/captions.html 与旁挂 assets/captions.srt
// 与 v1 的差别：旁白重写过，短语边界直接取自每段配音实测停顿（cues，单位：该段 wav 内部秒），不再均分时长
import fs from 'node:fs';
import path from 'node:path';

const FILM = path.resolve('film-v2');

// vo: [起始秒, 时长秒]（与 film-v2/index.html 中 <audio> 的 data-start / data-duration 一致）
// phrases：旧配音（未变）按发音权重均分；cues：新配音按实测停顿逐句对齐
const SEGMENTS = [
  { vo: [0.68, 5.36], phrases: ['每台电脑里', '都藏着几十件趁手的兵器', '只是很难一眼看清'] },
  { vo: [7.42, 10.73], phrases: ['藏器 Armory', '君子藏器于身，待时而动', '一个只有八兆的 Rust 原生窗口', '把软件、好物和下载，全部收好'] },
  {
    vo: [19.45, 9.73],
    cues: [
      ['逛 GitHub 好物，有 Komi Store', 0.0, 1.894],
      ['下网盘和视频，有云析 YunX', 2.18, 4.398],
      ['可它们各管一摊', 4.683, 5.728],
      ['所以藏器把它们接在一起', 6.013, 7.5],
      ['三大工作区，一屏直达', 7.713, 9.55],
    ],
  },
  {
    vo: [30.4, 7.36],
    cues: [
      ['一百二十八条软件清单', 0.0, 1.874],
      ['加上自动发现', 2.061, 3.049],
      ['不依赖 winget', 3.451, 4.422],
      ['注册表和安装路径也能认出来', 4.828, 7.2],
    ],
  },
  {
    vo: [39.0, 8.67],
    cues: [
      ['可更新的一键更新，缺失的一键安装', 0.344, 2.396],
      ['八个常驻线程', 2.552, 3.333],
      ['速度、进度、剩余时间', 3.641, 4.748],
      ['随时暂停', 4.979, 5.637],
      ['断点续传', 5.877, 7.3],
    ],
  },
  { vo: [48.9, 8.12], phrases: ['多线程分块下载，最多三十二线程', '九个 GitHub 镜像并发测速', '哪条快走哪条', '失败自动换道重试'] },
  { vo: [58.2, 5.98], phrases: ['八项开发环境变量', '一键体检、一键修复', '只补缺失，不破坏原有配置'] },
  {
    vo: [65.45, 12.83],
    cues: [
      ['Komi Store', 0.0, 0.759],
      ['按平台、分类、排行榜逛 GitHub', 1.249, 4.304],
      ['详情页自动挑好 Windows 安装包', 4.481, 6.91],
      ['一键装完就记进本机清单', 7.026, 8.99],
      ['简介、更新说明和 README', 9.307, 11.203],
      ['一键译成中文', 11.357, 12.7],
    ],
  },
  {
    vo: [79.5, 11.34],
    cues: [
      ['YunX 下载', 0.0, 0.825],
      ['八大网盘收进一个窗口', 1.109, 2.543],
      ['网页登录不用抓 Cookie', 3.044, 5.52],
      ['能逛目录、转存、下载', 5.777, 6.9],
      ['整个文件夹也能搬', 7.153, 9.142],
      ['分享链接粘进来自动解析', 9.142, 11.2],
    ],
  },
  {
    vo: [92.1, 7.77],
    cues: [
      ['B 站、抖音、快手、小红书等七个平台', 0.397, 3.512],
      ['贴链接就能下', 3.691, 4.408],
      ['复制链接', 4.549, 5.057],
      ['右下角悄悄提醒你', 5.337, 6.7],
    ],
  },
  {
    vo: [101.1, 7.38],
    cues: [
      ['黑白灰阶', 0.0, 1.076],
      ['加一点琥珀', 1.399, 2.318],
      ['最小化收进托盘', 2.978, 4.288],
      ['后台下载不停', 4.533, 5.734],
      ['自动检测更新', 6.208, 7.3],
    ],
  },
  { vo: [109.75, 7.83], phrases: ['君子藏器于身，待时而动', '藏器 Armory，免费开源', '来 Gitee 下载，现在就把工具库收好'] },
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
  if (seg.cues) {
    for (const [text, a, b] of seg.cues) {
      if (b <= a) throw new Error(`bad cue ${text}`);
      caps.push({ text, start: +(voStart + a).toFixed(2), end: +(voStart + b).toFixed(2) });
    }
    continue;
  }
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

// 去掉片段之间的微小间隙（下一段在 0.30s 内接上，避免字幕空一两帧），首尾各留一点呼吸
for (let i = 0; i < caps.length; i++) {
  const c = caps[i];
  const nextStart = i + 1 < caps.length ? caps[i + 1].start : null;
  let end = c.end;
  if (nextStart !== null && nextStart - end < 0.3) end = nextStart;
  c.dispStart = +c.start.toFixed(2);
  c.dispEnd = +(end - 0.02).toFixed(2);
}

const pad = (n) => String(n).padStart(2, '0');
const html = [];
html.push(`<!-- 由 build-captions-v2.mjs 生成：全片中文旁白字幕（单一 captions 轨道） -->`);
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
    background: rgba(15, 15, 14, 0.96);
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
  const text = c.text.replace(
    /(藏器 Armory|Komi Store|云析 YunX|YunX 下载|Gitee|一百二十八|三十二|八个|九个|八项|七大|七个平台|八个网盘|八大网盘|一键|免费开源|断点续传|自动发现|不用抓 Cookie)/g,
    '<span class="cap-hl">$1</span>'
  );
  html.push(`  <div id="${id}" class="clip cap" data-start="${c.dispStart.toFixed(2)}" data-duration="${dur.toFixed(2)}" data-track-index="0"><div class="cap-pill"><span class="cap-dot"></span><span>${text}</span></div></div>`);
});
html.push(`</div>`);
html.push(`<script>
  const tl = gsap.timeline({ paused: true });
  const CAPS = ${JSON.stringify(caps.map((c, i) => ({ id: `cap-${pad(i + 1)}`, s: c.dispStart, e: c.dispEnd })))};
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
fs.writeFileSync(path.resolve('out', 'armory-promo-v2-captions.srt'), srt, 'utf8');

// 自检：不重叠、不出 120s
for (let i = 0; i < caps.length; i++) {
  if (caps[i].dispEnd <= caps[i].dispStart) console.log('!! zero-len', caps[i]);
  if (i + 1 < caps.length && caps[i].dispEnd > caps[i + 1].dispStart) console.log('!! overlap', caps[i].text, '->', caps[i + 1].text);
  if (caps[i].dispEnd > 120) console.log('!! beyond 120', caps[i]);
}
console.log(`captions: ${caps.length} groups, last end ${caps[caps.length - 1].dispEnd}`);
for (const c of caps) console.log(`${c.dispStart.toFixed(2)} - ${c.dispEnd.toFixed(2)}  ${c.text}`);