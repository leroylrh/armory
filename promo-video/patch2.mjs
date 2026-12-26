// v2 叙事重排：本机软件为底盘，重点讲清「为什么做」——Komi Store 与云析 YunX 各管一摊，藏器把它们接成一条线
// 对 film-v2 各场景做时间轴与文案修补（原 film 不动）
import fs from 'node:fs';
import path from 'node:path';

const DIR = path.resolve('film-v2/compositions');
const read = (f) => fs.readFileSync(path.join(DIR, f), 'utf8');
const write = (f, s) => fs.writeFileSync(path.join(DIR, f), s, 'utf8');
let fail = 0;
function rep(t, file, from, to, count = 1) {
  const parts = t.split(from);
  if (parts.length - 1 !== count) {
    console.log(`  !! ${file}: expect ${count} of ${JSON.stringify(from.slice(0, 60))} got ${parts.length - 1}`);
    fail++;
    return t;
  }
  return parts.join(to);
}
function repRe(t, file, re, to, count = 1) {
  const m = t.match(new RegExp(re.source, re.flags.includes('g') ? re.flags : re.flags + 'g'));
  if (!m || m.length !== count) {
    console.log(`  !! ${file}: regex ${re} expect ${count} got ${m ? m.length : 0}`);
    fail++;
    return t;
  }
  return t.replace(re, to);
}

/* ---------------- S01：VO 起点 0.9 → 0.68，时长 7.0 ---------------- */
{
  let t = read('s01_hook.html');
  t = rep(t, 's01', 'duration: 0.55, ease: "expo.out" }, 0.92);', 'duration: 0.55, ease: "expo.out" }, 0.70);');
  t = rep(t, 's01', 'duration: 0.6, ease: "expo.out" }, 1.98);', 'duration: 0.6, ease: "expo.out" }, 1.76);');
  t = rep(t, 's01', 'duration: 0.55, ease: "power3.out" }, 2.4);', 'duration: 0.55, ease: "power3.out" }, 2.18);');
  t = rep(t, 's01', 'duration: 0.5, ease: "expo.out" }, 4.42);', 'duration: 0.5, ease: "expo.out" }, 4.20);');
  t = rep(t, 's01', 'duration: 0.72, ease: "power2.in" }, 6.42);', 'duration: 0.72, ease: "power2.in" }, 6.24);', 2);
  t = rep(t, 's01', '{ y: -46, duration: 6.4, ease: "sine.inOut" }, 0.6);', '{ y: -46, duration: 6.0, ease: "sine.inOut" }, 0.6);');
  t = rep(t, 's01', '{ x: 160, y: -90, duration: 7.0, ease: "sine.inOut" }, 0);', '{ x: 160, y: -90, duration: 6.8, ease: "sine.inOut" }, 0);');
  t = rep(t, 's01', 'tl.to("#s01-icon", { scale: 1.04, duration: 5.6, ease: "sine.inOut" }, 1.3);', 'tl.to("#s01-icon", { scale: 1.04, duration: 5.2, ease: "sine.inOut" }, 1.3);');
  write('s01_hook.html', t);
}

/* ---------------- S02：时长 12.0（旁白不变，起点 0.42） ---------------- */
{
  let t = read('s02_brand.html');
  t = rep(t, 's02', 'duration: 12, ease: "sine.inOut" }, 0);', 'duration: 12.2, ease: "sine.inOut" }, 0);', 2);
  t = rep(t, 's02', 'tl.to("#s02-orbit", { rotate: 360, duration: 12, ease: "none" }, 0);', 'tl.to("#s02-orbit", { rotate: 360, duration: 12.2, ease: "none" }, 0);');
  t = rep(t, 's02', 'duration: 0.6, ease: "power2.in" }, 11.15);', 'duration: 0.6, ease: "power2.in" }, 11.34);');
  t = rep(t, 's02', 'duration: 0.5, ease: "power2.in" }, 11.2);', 'duration: 0.5, ease: "power2.in" }, 11.38);');
  t = rep(t, 's02', 'filter: "blur(8px)", duration: 0.45, ease: "power2.in" }, 11.2);', 'filter: "blur(8px)", duration: 0.45, ease: "power2.in" }, 11.38);');
  write('s02_brand.html', t);
}

/* ---------------- S03：重写为「为什么做 → 接成一条线 → 三大工作区」 ---------------- */
{
  let t = read('s03_three.html');
  t = rep(t, 's03', '      font-size: 104px;\n      font-weight: 900;', '      font-size: 80px;\n      font-weight: 900;');
  t = rep(t, 's03', '<div class="s03-sec" data-layout-ignore>03 / 12 · 三大工作区</div>', '<div class="s03-sec" data-layout-ignore>03 / 12 · 为什么做藏器</div>');
  // 追加样式
  const cssAdd = `
    #s03-h1a, #s03-h1a2 { top: 336px; }
    #s03-h1b, #s03-h1b2 { top: 428px; }
    #s03-h1a2, #s03-h1b2, #s03-note2, .s03-tab { opacity: 0; }
    #s03-h1b2 em { font-style: normal; color: #fbbf24; }
    #s03-note, #s03-note2 { top: 566px; font-size: 30px; }
  </style>`;
  t = rep(t, 's03', '  </style>', cssAdd);
  // 标记：把旧文本块整段换掉
  const a = t.indexOf('    <div id="s03-eyebrow">');
  const b = t.indexOf('    <div id="s03-stage">');
  if (a < 0 || b < 0) { console.log('  !! s03 anchor not found'); fail++; }
  const newBlock = `    <div id="s03-eyebrow"><i></i><span>为什么做藏器</span></div>
    <div id="s03-h1a" class="s03-h1">逛好物，下网盘</div>
    <div id="s03-h1b" class="s03-h1">各管一摊？</div>
    <div id="s03-note">Komi Store 与云析 YunX，各做一半</div>

    <div id="s03-h1a2" class="s03-h1">藏器把它们</div>
    <div id="s03-h1b2" class="s03-h1">接成<em>一条线</em></div>
    <div id="s03-note2">三大工作区，一屏直达 · 共用一个任务队列</div>

    <div id="s03-t1" class="s03-tab"><b>1</b><span>本机软件</span></div>
    <div id="s03-t2" class="s03-tab"><b>2</b><span>Komi Store</span></div>
    <div id="s03-t3" class="s03-tab"><b>3</b><span>YunX 下载</span></div>

`;
  t = t.slice(0, a) + newBlock + t.slice(b);
  const s0 = t.indexOf('  <script>'), s1 = t.indexOf('  </script>');
  const script = `  <script>
    const tl = gsap.timeline({ paused: true });
    tl.fromTo("#s03-glow", { x: 80, y: -40, opacity: 0.4 }, { x: -60, y: 30, opacity: 1, duration: 11.0, ease: "sine.inOut" }, 0);
    tl.fromTo("#s03-glow2", { x: -40 }, { x: 60, duration: 11.0, ease: "sine.inOut" }, 0);

    // 产品窗口入场
    tl.fromTo("#s03-win", { opacity: 0, scale: 1.1, filter: "blur(18px)" }, { opacity: 1, scale: 1, filter: "blur(0px)", duration: 0.7, ease: "expo.out" }, 0.02);
    tl.fromTo("#s03-scan", { y: -200, opacity: 0 }, { y: 680, opacity: 1, duration: 0.9, ease: "power2.inOut" }, 0.35);
    tl.to("#s03-scan", { opacity: 0, duration: 0.2 }, 1.25);

    // 第一拍：逛好物、下网盘，各管一摊
    tl.fromTo("#s03-eyebrow", { opacity: 0, x: -18, filter: "blur(8px)" }, { opacity: 1, x: 0, filter: "blur(0px)", duration: 0.45, ease: "expo.out" }, 0.28);
    tl.fromTo("#s03-h1a", { opacity: 0, y: 26, filter: "blur(12px)" }, { opacity: 1, y: 0, filter: "blur(0px)", duration: 0.5, ease: "expo.out" }, 0.5);
    tl.fromTo("#s03-note", { opacity: 0, y: 14 }, { opacity: 1, y: 0, duration: 0.42, ease: "expo.out" }, 0.95);
    tl.to("#s03-cam", { scale: 1.07, x: -24, y: -14, duration: 1.8, ease: "sine.inOut" }, 1.1);
    tl.fromTo("#s03-h1b", { opacity: 0, y: 26, filter: "blur(12px)" }, { opacity: 1, y: 0, filter: "blur(0px)", duration: 0.5, ease: "expo.out" }, 5.12);

    // 第二拍：藏器把它们接成一条线
    tl.to(["#s03-h1a", "#s03-h1b", "#s03-note"], { opacity: 0, x: -50, filter: "blur(10px)", duration: 0.32, ease: "power2.in" }, 6.22);
    tl.fromTo("#s03-h1a2", { opacity: 0, y: 26, filter: "blur(12px)" }, { opacity: 1, y: 0, filter: "blur(0px)", duration: 0.5, ease: "expo.out" }, 6.45);
    tl.fromTo("#s03-h1b2", { opacity: 0, y: 26, filter: "blur(12px)" }, { opacity: 1, y: 0, filter: "blur(0px)", duration: 0.5, ease: "expo.out" }, 6.72);
    tl.fromTo("#s03-note2", { opacity: 0, y: 14 }, { opacity: 1, y: 0, duration: 0.42, ease: "expo.out" }, 7.02);

    // 三大工作区页签依次弹出
    tl.fromTo("#s03-t1", { opacity: 0, y: -18, scale: 0.9 }, { opacity: 1, y: 0, scale: 1, duration: 0.4, ease: "back.out(1.6)" }, 8.18);
    tl.fromTo("#s03-t2", { opacity: 0, y: -18, scale: 0.9 }, { opacity: 1, y: 0, scale: 1, duration: 0.4, ease: "back.out(1.6)" }, 8.38);
    tl.fromTo("#s03-t3", { opacity: 0, y: -18, scale: 0.9 }, { opacity: 1, y: 0, scale: 1, duration: 0.4, ease: "back.out(1.6)" }, 8.58);
    tl.to("#s03-cam", { scale: 2.15, x: 120, y: 222, duration: 0.8, ease: "power2.inOut" }, 8.62);

    // 甩镜转场
    tl.to("#s03-cam", { x: -700, scale: 2.3, filter: "blur(12px)", opacity: 0, duration: 0.48, ease: "power3.in" }, 10.42);
    tl.to(["#s03-h1a2", "#s03-h1b2", "#s03-eyebrow", "#s03-note2"], { opacity: 0, x: -60, filter: "blur(10px)", duration: 0.4, ease: "power2.in" }, 10.45);
    tl.to(".s03-tab", { opacity: 0, duration: 0.3 }, 10.5);
    window.__timelines["s03"] = tl;
  </script>`;
  t = t.slice(0, s0) + script + t.slice(s1 + '  </script>'.length);
  write('s03_three.html', t);
}

/* ---------------- S04：时长 8.6，旁白变短 ---------------- */
{
  let t = read('s04_local.html');
  t = rep(t, 's04', 'duration: 12.2, ease: "sine.inOut" }, 0);', 'duration: 8.6, ease: "sine.inOut" }, 0);', 2);
  t = rep(t, 's04', 'duration: 1.0, ease: "power2.inOut" }, 2.9);', 'duration: 0.9, ease: "power2.inOut" }, 2.05);');
  t = rep(t, 's04', 'duration: 0.5, ease: "back.out(1.6)" }, 2.72);', 'duration: 0.5, ease: "back.out(1.6)" }, 2.1);');
  t = rep(t, 's04', 'tl.to("#s04-badge", { y: -8, duration: 2.2, ease: "sine.inOut", yoyo: true, repeat: 3 }, 3.4);', 'tl.to("#s04-badge", { y: -8, duration: 1.5, ease: "sine.inOut", yoyo: true, repeat: 1 }, 2.6);');
  t = rep(t, 's04', 'duration: 0.45, ease: "expo.out" }, 4.2);', 'duration: 0.45, ease: "expo.out" }, 5.0);');
  t = rep(t, 's04', 'duration: 0.4, ease: "expo.out" }, 4.32);', 'duration: 0.4, ease: "expo.out" }, 5.1);');
  t = rep(t, 's04', 'stagger: 0.42, ease: "expo.out" }, 6.55);', 'stagger: 0.42, ease: "expo.out" }, 3.6);');
  t = rep(t, 's04', 'duration: 2.4, ease: "sine.inOut" }, 8.6);', 'duration: 1.3, ease: "sine.inOut" }, 5.6);');
  t = rep(t, 's04', 'tl.to("#s04-ring", { opacity: 0, duration: 0.5 }, 8.5);', 'tl.to("#s04-ring", { opacity: 0, duration: 0.5 }, 7.5);');
  t = rep(t, 's04', 'tl.to("#s04-ringtag", { opacity: 0, y: -8, duration: 0.4 }, 8.5);', 'tl.to("#s04-ringtag", { opacity: 0, y: -8, duration: 0.4 }, 7.5);');
  t = rep(t, 's04', 'duration: 0.62, ease: "power2.in" }, 11.5);', 'duration: 0.62, ease: "power2.in" }, 7.96);');
  t = rep(t, 's04', 'duration: 0.5, ease: "power2.in" }, 11.55);', 'duration: 0.5, ease: "power2.in" }, 8.0);');
  write('s04_local.html', t);
}

/* ---------------- S05：时长 9.9，旁白变短 ---------------- */
{
  let t = read('s05_jobs.html');
  t = rep(t, 's05', 'duration: 11.7, ease: "sine.inOut" }, 0);', 'duration: 9.9, ease: "sine.inOut" }, 0);', 2);
  t = rep(t, 's05', 'duration: 1.1, ease: "power2.inOut" }, 3.45);', 'duration: 1.0, ease: "power2.inOut" }, 2.3);');
  t = rep(t, 's05', 'duration: 0.45, ease: "expo.out" }, 3.75);', 'duration: 0.45, ease: "expo.out" }, 2.65);');
  t = rep(t, 's05', 'duration: 0.45, ease: "expo.out" }, 5.15);', 'duration: 0.45, ease: "expo.out" }, 3.75);');
  t = rep(t, 's05', 'duration: 0.45, ease: "expo.out" }, 7.5);', 'duration: 0.45, ease: "expo.out" }, 5.08);');
  t = rep(t, 's05', 'tl.to("#s05-c2", { scale: 1.04, duration: 0.35, ease: "power2.out", yoyo: true, repeat: 1 }, 8.0);', 'tl.to("#s05-c3", { scale: 1.04, duration: 0.35, ease: "power2.out", yoyo: true, repeat: 1 }, 6.0);');
  t = rep(t, 's05', 'duration: 0.56, ease: "power2.in" }, 11.14);', 'duration: 0.56, ease: "power2.in" }, 9.30);');
  t = rep(t, 's05', 'tl.to(".s05-chip", { opacity: 0, x: 30, duration: 0.4, ease: "power2.in" }, 11.12);', 'tl.to(".s05-chip", { opacity: 0, x: 30, duration: 0.4, ease: "power2.in" }, 9.30);');
  t = rep(t, 's05', 'duration: 0.46, ease: "power2.in" }, 11.16);', 'duration: 0.46, ease: "power2.in" }, 9.34);');
  write('s05_jobs.html', t);
}

/* ---------------- S07：时长 7.2，旁白不变（起点 +0.05） ---------------- */
{
  let t = read('s07_env.html');
  t = rep(t, 's07', 'duration: 7, ease: "sine.inOut" }, 0);', 'duration: 7.2, ease: "sine.inOut" }, 0);', 2);
  t = rep(t, 's07', 'opacity: 1, duration: 0.42, ease: "power3.out" }, 2.96);', 'opacity: 1, duration: 0.42, ease: "power3.out" }, 3.01);');
  t = rep(t, 's07', 'tl.to("#s07-cursor", { scale: 0.82, duration: 0.08, ease: "power2.in" }, 3.32);', 'tl.to("#s07-cursor", { scale: 0.82, duration: 0.08, ease: "power2.in" }, 3.37);');
  t = rep(t, 's07', 'tl.to("#s07-cursor", { scale: 1, duration: 0.16, ease: "power2.out" }, 3.42);', 'tl.to("#s07-cursor", { scale: 1, duration: 0.16, ease: "power2.out" }, 3.47);');
  t = rep(t, 's07', 'tl.to("#s07-btn-a", { scale: 0.94, duration: 0.09, ease: "power2.in" }, 3.32);', 'tl.to("#s07-btn-a", { scale: 0.94, duration: 0.09, ease: "power2.in" }, 3.37);');
  t = rep(t, 's07', 'tl.to("#s07-btn-a", { scale: 1, duration: 0.2, ease: "back.out(1.6)" }, 3.42);', 'tl.to("#s07-btn-a", { scale: 1, duration: 0.2, ease: "back.out(1.6)" }, 3.47);');
  t = rep(t, 's07', 'const t = 3.48 + i * 0.17;', 'const t = 3.53 + i * 0.17;');
  t = rep(t, 's07', 'tl.to("#s07-count-a", { opacity: 0, y: -14, duration: 0.2, ease: "power2.in" }, 4.0);', 'tl.to("#s07-count-a", { opacity: 0, y: -14, duration: 0.2, ease: "power2.in" }, 4.05);');
  t = rep(t, 's07', 'duration: 0.34, ease: "expo.out" }, 4.12);', 'duration: 0.34, ease: "expo.out" }, 4.17);');
  t = rep(t, 's07', 'tl.to("#s07-btn-a", { opacity: 0, y: -10, duration: 0.2 }, 4.02);', 'tl.to("#s07-btn-a", { opacity: 0, y: -10, duration: 0.2 }, 4.07);');
  t = rep(t, 's07', 'duration: 0.4, ease: "back.out(1.7)" }, 4.14);', 'duration: 0.4, ease: "back.out(1.7)" }, 4.19);');
  t = rep(t, 's07', 'tl.to("#s07-cursor", { x: 1500, y: 430, opacity: 0, duration: 0.5, ease: "power2.in" }, 4.7);', 'tl.to("#s07-cursor", { x: 1500, y: 430, opacity: 0, duration: 0.5, ease: "power2.in" }, 4.75);');
  t = rep(t, 's07', 'duration: 0.55, ease: "power2.in" }, 6.38);', 'duration: 0.55, ease: "power2.in" }, 6.56);');
  t = rep(t, 's07', 'duration: 0.45, ease: "power2.in" }, 6.42);', 'duration: 0.45, ease: "power2.in" }, 6.60);');
  write('s07_env.html', t);
}

/* ---------------- S08：时长 14.1，旁白重写（Komi 的优点 + 补的坑） ---------------- */
{
  let t = read('s08_komi.html');
  t = rep(t, 's08', '<div class="s08-brow" id="s08-br1"><b>01</b><span>按系统挑资产</span><small>.msi &gt; .exe &gt; .zip</small></div>', '<div class="s08-brow" id="s08-br1"><b>01</b><span>按系统挑资产</span><small>.msi &gt; .exe &gt; .zip</small></div>');
  t = rep(t, 's08', '<div class="s08-brow" id="s08-br2"><b>02</b><span>简介 · RELEASE · README</span><small>一键翻译</small></div>', '<div class="s08-brow" id="s08-br2"><b>02</b><span>装完就记入本机清单</span><small>以后照常更新</small></div>');
  t = rep(t, 's08', '<div class="s08-brow" id="s08-br3"><b>03</b><span>译文缓存命中</span><small>不重复消耗额度</small></div>', '<div class="s08-brow" id="s08-br3"><b>03</b><span>简介 · RELEASE · README</span><small>一键译成中文</small></div>');
  const i0 = t.indexOf('    const tl = gsap.timeline({ paused: true });');
  const i1 = t.indexOf('    window.__timelines["s08"] = tl;');
  if (i0 < 0 || i1 < 0) { console.log('  !! s08 script anchors'); fail++; }
  const script = `    const tl = gsap.timeline({ paused: true });

    // ---- A 世界：Komi Store 列表（浅色） ----
    tl.fromTo("#s08-a-blob1", { x: 60, y: -20, scale: 0.95 }, { x: -40, y: 30, scale: 1.05, duration: 5.0, ease: "sine.inOut" }, 0);
    tl.fromTo("#s08-a-blob2", { x: -30 }, { x: 40, duration: 5.0, ease: "sine.inOut" }, 0);
    tl.fromTo("#s08-a-win", { opacity: 0, x: 130, scale: 1.05, filter: "blur(16px)" }, { opacity: 1, x: 0, scale: 1, filter: "blur(0px)", duration: 0.72, ease: "expo.out" }, 0.02);
    tl.fromTo("#s08-a-eyebrow", { opacity: 0, x: -18, filter: "blur(8px)" }, { opacity: 1, x: 0, filter: "blur(0px)", duration: 0.42, ease: "expo.out" }, 0.3);
    tl.fromTo("#s08-a-h1a", { opacity: 0, y: 26, filter: "blur(12px)" }, { opacity: 1, y: 0, filter: "blur(0px)", duration: 0.5, ease: "expo.out" }, 0.5);
    tl.fromTo("#s08-a-h1b", { opacity: 0, y: 26, filter: "blur(12px)" }, { opacity: 1, y: 0, filter: "blur(0px)", duration: 0.5, ease: "expo.out" }, 0.78);
    tl.fromTo("#s08-a-sub", { opacity: 0, y: 14 }, { opacity: 1, y: 0, duration: 0.4, ease: "expo.out" }, 1.1);

    // 平台 / 分类 / 排行榜标签随旁白弹出
    tl.fromTo(".s08-tag", { opacity: 0, y: 16, scale: 0.92 }, { opacity: 1, y: 0, scale: 1, duration: 0.36, stagger: 0.16, ease: "back.out(1.6)" }, 1.65);
    tl.to("#s08-a-cam", { scale: 1.72, x: 8, y: -108, duration: 0.95, ease: "power2.inOut" }, 1.75);
    tl.to("#s08-a-cam", { x: -96, y: -128, duration: 0.95, ease: "sine.inOut" }, 3.15);

    // 颜色涌染：切入深色详情页
    tl.to("#s08-b", { opacity: 1, duration: 0.46, ease: "power2.inOut" }, 4.82);
    tl.set("#s08-a", { opacity: 0 }, 5.30);

    // ---- B 世界：详情页（深色） ----
    tl.fromTo("#s08-b-win", { opacity: 0, scale: 1.1, filter: "blur(18px)" }, { opacity: 1, scale: 1, filter: "blur(0px)", duration: 0.72, ease: "expo.out" }, 4.98);
    tl.fromTo("#s08-b-glow", { x: 50, y: -20 }, { x: -50, y: 30, duration: 9.0, ease: "sine.inOut" }, 4.9);
    tl.fromTo("#s08-b-eyebrow", { opacity: 0, x: -18, filter: "blur(8px)" }, { opacity: 1, x: 0, filter: "blur(0px)", duration: 0.4, ease: "expo.out" }, 5.12);
    tl.fromTo("#s08-b-h1a", { opacity: 0, y: 26, filter: "blur(12px)" }, { opacity: 1, y: 0, filter: "blur(0px)", duration: 0.5, ease: "expo.out" }, 5.3);
    tl.fromTo("#s08-b-h1b", { opacity: 0, y: 26, filter: "blur(12px)" }, { opacity: 1, y: 0, filter: "blur(0px)", duration: 0.5, ease: "expo.out" }, 9.8);

    // 三条要点：按系统挑资产 → 装完记入清单 → 一键译中文
    tl.fromTo("#s08-br1", { opacity: 0, x: -26, filter: "blur(6px)" }, { opacity: 1, x: 0, filter: "blur(0px)", duration: 0.42, ease: "expo.out" }, 5.36);
    tl.fromTo("#s08-br2", { opacity: 0, x: -26, filter: "blur(6px)" }, { opacity: 1, x: 0, filter: "blur(0px)", duration: 0.42, ease: "expo.out" }, 7.52);
    tl.fromTo("#s08-br3", { opacity: 0, x: -26, filter: "blur(6px)" }, { opacity: 1, x: 0, filter: "blur(0px)", duration: 0.42, ease: "expo.out" }, 9.82);

    // 镜头：安装包推荐行 → 安装按钮 → Release → README 译文
    tl.to("#s08-b-cam", { scale: 1.6, x: -430, y: -40, duration: 1.1, ease: "power2.inOut" }, 5.34);
    tl.to("#s08-b-cam", { scale: 1.72, x: -560, y: -60, duration: 1.4, ease: "power2.inOut" }, 7.6);
    tl.to("#s08-b-cam", { scale: 1.5, x: -520, y: -300, duration: 1.4, ease: "power2.inOut" }, 9.9);
    tl.to("#s08-b-cam", { scale: 1.56, x: -545, y: -338, duration: 1.4, ease: "sine.inOut" }, 11.95);

    // 离场
    tl.to("#s08-b", { scale: 1.05, filter: "blur(12px)", opacity: 0, duration: 0.56, ease: "power2.in" }, 13.5);
`;
  t = t.slice(0, i0) + script + t.slice(i1);
  write('s08_komi.html', t);
}

/* ---------------- S09：时长 12.6，旁白重写（YunX 的优点 + 补的坑） ---------------- */
{
  let t = read('s09_yunx.html');
  const cssAdd = `
    #s09-badge3 {
      position: absolute;
      right: 38px;
      top: 232px;
      z-index: 25;
      display: flex;
      align-items: center;
      gap: 10px;
      height: 60px;
      padding: 0 24px;
      border-radius: 18px;
      background: rgba(255, 255, 255, 0.96);
      color: #171717;
      font-size: 25px;
      font-weight: 700;
      box-shadow: 0 22px 50px rgba(23, 23, 23, 0.2), inset 0 0 0 1.5px rgba(23, 23, 23, 0.08);
      white-space: nowrap;
      opacity: 0;
    }
    #s09-badge3 b { font-weight: 900; color: #b45309; margin-right: 2px; }
  </style>`;
  t = rep(t, 's09', '  </style>', cssAdd);
  t = rep(t, 's09', '<div id="s09-badge1"><span>网页登录</span><b>· 多账号 · 多设备</b></div>', '<div id="s09-badge1"><span>网页登录</span><b>· 不用抓 Cookie</b></div>');
  t = rep(t, 's09', '<div id="s09-badge2"><span>粘贴分享链接 → 自动识别平台与提取码</span></div>', '<div id="s09-badge2"><span>粘贴分享链接 → 自动识别平台与提取码</span></div>\n    <div id="s09-badge3"><b>整个文件夹</b>也能搬 · 按原目录结构保存</div>');
  const s0 = t.indexOf('  <script>'), s1 = t.indexOf('  </script>');
  const script = `  <script>
    const tl = gsap.timeline({ paused: true });
    tl.fromTo("#s09-blob1", { x: -50, y: -20 }, { x: 60, y: 30, duration: 12.6, ease: "sine.inOut" }, 0);
    tl.fromTo("#s09-blob2", { x: 30 }, { x: -40, duration: 12.6, ease: "sine.inOut" }, 0);

    // 窗口入场
    tl.fromTo("#s09-win", { opacity: 0, x: -110, scale: 1.05, filter: "blur(16px)" }, { opacity: 1, x: 0, scale: 1, filter: "blur(0px)", duration: 0.7, ease: "expo.out" }, 0.02);

    // 标题
    tl.fromTo("#s09-eyebrow", { opacity: 0, x: -18, filter: "blur(8px)" }, { opacity: 1, x: 0, filter: "blur(0px)", duration: 0.42, ease: "expo.out" }, 0.3);
    tl.fromTo("#s09-h1a", { opacity: 0, y: 26, filter: "blur(12px)" }, { opacity: 1, y: 0, filter: "blur(0px)", duration: 0.5, ease: "expo.out" }, 0.5);
    tl.fromTo("#s09-h1b", { opacity: 0, y: 26, filter: "blur(12px)" }, { opacity: 1, y: 0, filter: "blur(0px)", duration: 0.5, ease: "expo.out" }, 0.8);

    // 八大平台标签依次点亮
    tl.fromTo(".s09-pf", { opacity: 0, y: 18, scale: 0.9 }, { opacity: 1, y: 0, scale: 1, duration: 0.34, stagger: 0.1, ease: "back.out(1.7)" }, 1.5);

    // 网页登录：不用自己抓 Cookie
    tl.fromTo("#s09-sub", { opacity: 0, y: 14 }, { opacity: 1, y: 0, duration: 0.4, ease: "expo.out" }, 3.5);
    tl.fromTo("#s09-badge1", { opacity: 0, y: -22, scale: 0.9 }, { opacity: 1, y: 0, scale: 1, duration: 0.46, ease: "back.out(1.6)" }, 3.55);
    tl.to("#s09-cam", { scale: 1.55, x: -430, y: -110, duration: 1.0, ease: "power2.inOut" }, 3.6);

    // 能逛目录、转存、下载：镜头轻移；整个文件夹也能搬
    tl.to("#s09-cam", { scale: 1.62, x: -480, y: -150, duration: 1.0, ease: "sine.inOut" }, 5.7);
    tl.fromTo("#s09-badge3", { opacity: 0, y: -22, scale: 0.9 }, { opacity: 1, y: 0, scale: 1, duration: 0.46, ease: "back.out(1.6)" }, 7.3);

    // 分享链接自动解析
    tl.fromTo("#s09-badge2", { opacity: 0, y: 22, scale: 0.92 }, { opacity: 1, y: 0, scale: 1, duration: 0.46, ease: "back.out(1.6)" }, 9.3);
    tl.to("#s09-cam", { scale: 1.5, x: -540, y: -330, duration: 1.2, ease: "power2.inOut" }, 9.35);

    // 离场
    tl.to("#s09-stage", { scale: 1.06, filter: "blur(10px)", opacity: 0, duration: 0.5, ease: "power2.in" }, 12.0);
    tl.to(["#s09-eyebrow", "#s09-h1a", "#s09-h1b", "#s09-platforms", "#s09-sub"], { opacity: 0, x: 40, filter: "blur(8px)", duration: 0.46, ease: "power2.in" }, 12.02);
    tl.to(["#s09-badge1", "#s09-badge2", "#s09-badge3"], { opacity: 0, duration: 0.35, ease: "power2.in" }, 12.02);
    window.__timelines["s09"] = tl;
  </script>`;
  t = t.slice(0, s0) + script + t.slice(s1 + '  </script>'.length);
  write('s09_yunx.html', t);
}

/* ---------------- S10：时长 9.0，旁白略短 ---------------- */
{
  let t = read('s10_video.html');
  t = rep(t, 's10', 'duration: 11.1, ease: "sine.inOut" }, 0);', 'duration: 9.0, ease: "sine.inOut" }, 0);', 2);
  t = rep(t, 's10', 'duration: 1.3, ease: "power2.inOut" }, 3.4);', 'duration: 1.1, ease: "power2.inOut" }, 3.15);');
  t = rep(t, 's10', 'duration: 0.55, ease: "back.out(1.5)" }, 6.08);', 'duration: 0.55, ease: "back.out(1.5)" }, 4.1);');
  t = rep(t, 's10', 'tl.fromTo("#s10-toast-tag", { opacity: 0, y: 10 }, { opacity: 1, y: 0, duration: 0.36, ease: "expo.out" }, 6.42);', 'tl.fromTo("#s10-toast-tag", { opacity: 0, y: 10 }, { opacity: 1, y: 0, duration: 0.36, ease: "expo.out" }, 4.95);');
  t = rep(t, 's10', 'duration: 0.9, ease: "power2.inOut" }, 7.1);', 'duration: 0.9, ease: "power2.inOut" }, 5.6);');
  t = rep(t, 's10', 'tl.to("#s10-toast-sheen", { opacity: 0, duration: 0.2 }, 8.05);', 'tl.to("#s10-toast-sheen", { opacity: 0, duration: 0.2 }, 6.55);');
  t = rep(t, 's10', 'tl.to("#s10-toast", { y: -8, duration: 1.8, ease: "sine.inOut", yoyo: true, repeat: 1 }, 7.0);', 'tl.to("#s10-toast", { y: -8, duration: 1.3, ease: "sine.inOut", yoyo: true, repeat: 1 }, 5.5);');
  t = rep(t, 's10', 'duration: 0.5, ease: "power2.in" }, 10.56);', 'duration: 0.5, ease: "power2.in" }, 8.46);');
  t = rep(t, 's10', 'tl.to("#s10-toast", { opacity: 0, x: 60, filter: "blur(8px)", duration: 0.45, ease: "power2.in" }, 10.58);', 'tl.to("#s10-toast", { opacity: 0, x: 60, filter: "blur(8px)", duration: 0.45, ease: "power2.in" }, 8.5);');
  t = rep(t, 's10', 'duration: 0.46, ease: "power2.in" }, 10.6);', 'duration: 0.46, ease: "power2.in" }, 8.5);');
  write('s10_video.html', t);
}

/* ---------------- S11：时长 8.6，旁白略短 ---------------- */
{
  let t = read('s11_style.html');
  t = rep(t, 's11', 'duration: 9.2, ease: "sine.inOut" }, 0);', 'duration: 8.6, ease: "sine.inOut" }, 0);', 2);
  t = rep(t, 's11', 'duration: 6.6, ease: "sine.inOut" }, 0.8);', 'duration: 6.2, ease: "sine.inOut" }, 0.8);');
  t = rep(t, 's11', 'duration: 0.36, stagger: 0.16, ease: "back.out(1.7)" }, 1.25);', 'duration: 0.36, stagger: 0.16, ease: "back.out(1.7)" }, 1.15);');
  t = rep(t, 's11', 'duration: 0.42, ease: "expo.out" }, 2.72);', 'duration: 0.42, ease: "expo.out" }, 3.42);');
  t = rep(t, 's11', 'duration: 0.5, ease: "back.out(1.5)" }, 2.92);', 'duration: 0.5, ease: "back.out(1.5)" }, 3.56);');
  t = rep(t, 's11', 'tl.fromTo("#s11-tray-live i", { scale: 0.6, opacity: 0.4 }, { scale: 1.25, opacity: 1, duration: 0.6, ease: "sine.inOut", yoyo: true, repeat: 5 }, 3.3);', 'tl.fromTo("#s11-tray-live i", { scale: 0.6, opacity: 0.4 }, { scale: 1.25, opacity: 1, duration: 0.5, ease: "sine.inOut", yoyo: true, repeat: 3 }, 3.95);');
  t = rep(t, 's11', 'duration: 0.42, ease: "expo.out" }, 5.86);', 'duration: 0.42, ease: "expo.out" }, 6.6);');
  t = rep(t, 's11', 'duration: 0.48, ease: "back.out(1.6)" }, 5.94);', 'duration: 0.48, ease: "back.out(1.6)" }, 6.68);');
  t = rep(t, 's11', 'duration: 0.5, ease: "power2.in" }, 8.66);', 'duration: 0.5, ease: "power2.in" }, 8.06);');
  t = rep(t, 's11', 'duration: 0.42, ease: "power2.in" }, 8.66);', 'duration: 0.42, ease: "power2.in" }, 8.06);');
  t = rep(t, 's11', 'duration: 0.46, ease: "power2.in" }, 8.7);', 'duration: 0.46, ease: "power2.in" }, 8.1);');
  write('s11_style.html', t);
}

/* ---------------- S12：时长 10.7（旁白不变），淡出提前到 9.7 ---------------- */
{
  let t = read('s12_end.html');
  t = rep(t, 's12', 'tl.to("#s12-glow", { y: -40, duration: 10.5, ease: "sine.inOut" }, 1.2);', 'tl.to("#s12-glow", { y: -40, duration: 9.6, ease: "sine.inOut" }, 1.2);');
  t = rep(t, 's12', 'tl.fromTo("#s12-glow2", { x: -80 }, { x: 120, duration: 11.5, ease: "sine.inOut" }, 0);', 'tl.fromTo("#s12-glow2", { x: -80 }, { x: 120, duration: 10.7, ease: "sine.inOut" }, 0);');
  t = rep(t, 's12', 'tl.to("#s12-fade", { opacity: 1, duration: 0.9, ease: "power2.inOut" }, 11.15);', 'tl.to("#s12-fade", { opacity: 1, duration: 1.0, ease: "power2.inOut" }, 9.7);');
  write('s12_end.html', t);
}

console.log(fail === 0 ? 'ALL REPLACEMENTS OK' : `FAILED: ${fail}`);
process.exit(fail === 0 ? 0 : 1);