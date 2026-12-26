import fs from 'node:fs';
import path from 'node:path';

const dir = path.resolve('film/compositions');
const edits = [];
const E = (file, from, to, all = false) => edits.push({ file, from, to, all });

// ---------- s02 ----------
E('s02_brand.html', `    .s02-h1 {
      position: absolute;
      left: 104px;`, `    .s02-h1 {
      position: absolute;
      left: -4px;`);
E('s02_brand.html', `    #s02-h1a {
      top: 268px;
    }`, `    #s02-h1a {
      top: 78px;
    }`);
E('s02_brand.html', `    #s02-h1b {
      top: 392px;
    }`, `    #s02-h1b {
      top: 202px;
    }`);
E('s02_brand.html', `    #s02-brush {
      position: absolute;
      left: 100px;
      top: 562px;`, `    #s02-brush {
      position: absolute;
      left: -8px;
      top: 382px;`);
E('s02_brand.html', `    #s02-sub {
      position: absolute;
      left: 112px;
      top: 648px;`, `    #s02-sub {
      position: absolute;
      left: 112px;
      top: 630px;`);
E('s02_brand.html', `    #s02-pills {
      position: absolute;
      left: 112px;
      top: 722px;`, `    #s02-pills {
      position: absolute;
      left: 112px;
      top: 708px;`);
E('s02_brand.html', `    #s02-trio {
      position: absolute;
      left: 112px;
      top: 800px;`, `    #s02-trio {
      position: absolute;
      left: 112px;
      top: 794px;`);
E('s02_brand.html', `<div class="s02-brand">`, `<div class="s02-brand" data-layout-ignore>`);
E('s02_brand.html', `<div class="s02-sec">`, `<div class="s02-sec" data-layout-ignore>`);
E('s02_brand.html', `<div class="s02-idx">`, `<div class="s02-idx" data-layout-ignore>`);

// ---------- chrome ignore + z-index for other scenes ----------
for (const f of ['s03_three.html', 's04_local.html', 's05_jobs.html', 's06_engine.html', 's07_env.html', 's09_yunx.html', 's10_video.html', 's11_style.html']) {
  const s = fs.readFileSync(path.join(dir, f), 'utf8');
  let t = s;
  t = t.replace(/<div class="s0\d-brand">/g, (m) => m.replace('>', ' data-layout-ignore>'));
  t = t.replace(/<div class="s0\d-sec">/g, (m) => m.replace('>', ' data-layout-ignore>'));
  t = t.replace(/<div class="s0\d-idx">/g, (m) => m.replace('>', ' data-layout-ignore>'));
  if (f !== 's07_env.html') {
    // chrome stays above zoomed product windows
    t = t.replace(/(\.s0\d-brand \{\n      position: absolute;)/, (m) => m.replace('position: absolute;', 'position: absolute;\n      z-index: 30;'));
    t = t.replace(/(\.s0\d-sec \{\n      position: absolute;)/, (m) => m.replace('position: absolute;', 'position: absolute;\n      z-index: 30;'));
    t = t.replace(/(\.s0\d-idx \{\n      position: absolute;)/, (m) => m.replace('position: absolute;', 'position: absolute;\n      z-index: 30;'));
  }
  if (t !== s) fs.writeFileSync(path.join(dir, f), t, 'utf8');
}
// s08 chrome: both A and B
{
  const f = 's08_komi.html';
  let t = fs.readFileSync(path.join(dir, f), 'utf8');
  t = t.replace(/<div class="s08-brand">/g, '<div class="s08-brand" data-layout-ignore>');
  t = t.replace(/<div class="s08-sec">/g, '<div class="s08-sec" data-layout-ignore>');
  t = t.replace(/<div class="s08-idx">/g, '<div class="s08-idx" data-layout-ignore>');
  t = t.replace(/(\.s08-brand \{\n      position: absolute;)/, (m) => m.replace('position: absolute;', 'position: absolute;\n      z-index: 30;'));
  t = t.replace(/(\.s08-sec \{\n      position: absolute;)/, (m) => m.replace('position: absolute;', 'position: absolute;\n      z-index: 30;'));
  t = t.replace(/(\.s08-idx \{\n      position: absolute;)/, (m) => m.replace('position: absolute;', 'position: absolute;\n      z-index: 30;'));
  fs.writeFileSync(path.join(dir, f), t, 'utf8');
}

// ---------- s01 / s03 / s04 / s05 / s12 bg bleed ----------
E('s01_hook.html', `<div id="s01-bg">`, `<div id="s01-bg" data-layout-allow-overflow>`);
E('s03_three.html', `<div id="s03-bg">`, `<div id="s03-bg" data-layout-allow-overflow>`);
E('s04_local.html', `<div id="s04-bg">`, `<div id="s04-bg" data-layout-allow-overflow>`);
E('s05_jobs.html', `<div id="s05-bg">`, `<div id="s05-bg" data-layout-allow-overflow>`);
E('s12_end.html', `<div id="s12-bg">`, `<div id="s12-bg" data-layout-allow-overflow>`);

// ---------- s04: clip stage, move badge out ----------
E('s04_local.html', `    #s04-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
    }`, `    #s04-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
      overflow: hidden;
      border-radius: 18px;
      box-shadow: 0 60px 120px -30px rgba(0, 0, 0, 0.75), 0 0 0 1.5px rgba(245, 245, 242, 0.14);
    }`);
E('s04_local.html', `      box-shadow: 0 60px 120px -30px rgba(0, 0, 0, 0.75), 0 0 0 1.5px rgba(245, 245, 242, 0.14);
      background: #1a1a19;
    }
    #s04-win img {`, `      background: #1a1a19;
    }
    #s04-win img {`);
E('s04_local.html', `    #s04-badge {
      position: absolute;
      right: -26px;
      top: -30px;`, `    #s04-badge {
      position: absolute;
      right: 38px;
      top: 150px;
      z-index: 25;`);
E('s04_local.html', `        <div id="s04-ringtag">真实图标 · 版本 0.4.13 · 来源 注册表</div>
      </div>
      <div id="s04-badge">自动发现 <small>+28 条</small></div>
    </div>`, `        <div id="s04-ringtag">真实图标 · 版本 0.4.13 · 来源 注册表</div>
      </div>
    </div>
    <div id="s04-badge">自动发现 <small>+28 条</small></div>`);

// ---------- s05: clip stage, camera, chips ----------
E('s05_jobs.html', `    #s05-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
    }`, `    #s05-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
      overflow: hidden;
      border-radius: 18px;
      box-shadow: 0 60px 120px -30px rgba(0, 0, 0, 0.75), 0 0 0 1.5px rgba(245, 245, 242, 0.14);
    }`);
E('s05_jobs.html', `      box-shadow: 0 60px 120px -30px rgba(0, 0, 0, 0.75), 0 0 0 1.5px rgba(245, 245, 242, 0.14);
      background: #1a1a19;
    }
    #s05-win img {`, `      background: #1a1a19;
    }
    #s05-win img {`);
E('s05_jobs.html', `tl.to("#s05-cam", { scale: 1.55, x: -762, y: -198, duration: 1.1, ease: "power2.inOut" }, 3.45);`, `tl.to("#s05-cam", { scale: 1.55, x: -600, y: -252, duration: 1.1, ease: "power2.inOut" }, 3.45);`);
E('s05_jobs.html', `    #s05-c1 {
      top: 236px;
    }
    #s05-c2 {
      top: 344px;
      left: 760px;
    }
    #s05-c3 {
      top: 452px;
    }`, `    #s05-c1 {
      top: 300px;
    }
    #s05-c2 {
      top: 396px;
      left: 756px;
    }
    #s05-c3 {
      top: 492px;
    }`);

// ---------- s06: row metrics + contrast ----------
E('s06_engine.html', `    .s06-mrow {
      display: flex;
      align-items: center;
      gap: 14px;
      height: 27px;
    }`, `    .s06-mrow {
      display: flex;
      align-items: center;
      gap: 14px;
      height: 28px;
    }`);
E('s06_engine.html', `      font-size: 19px;
      font-weight: 600;
      color: #4c4a45;
      white-space: nowrap;
    }`, `      font-size: 19px;
      line-height: 1;
      font-weight: 600;
      color: #4c4a45;
      white-space: nowrap;
    }`);
E('s06_engine.html', `      font-size: 19px;
      font-weight: 700;
      color: #79766e;
      font-variant-numeric: tabular-nums;
    }`, `      font-size: 19px;
      line-height: 1;
      font-weight: 700;
      color: #6b6963;
      font-variant-numeric: tabular-nums;
    }`);
E('s06_engine.html', `    .s06-h1 em {
      font-style: normal;
      color: #d97706;
    }`, `    .s06-h1 em {
      font-style: normal;
      color: #b45309;
    }`);

// ---------- s07: contrast ----------
E('s07_env.html', `    #s07-h1 em {
      font-style: normal;
      color: #d97706;
    }`, `    #s07-h1 em {
      font-style: normal;
      color: #b45309;
    }`);
E('s07_env.html', `      line-height: 1.15;
      color: #79766e;
      white-space: nowrap;
    }`, `      line-height: 1.15;
      color: #6b6963;
      white-space: nowrap;
    }`);

// ---------- s08: clip stages, camera, contrast ----------
E('s08_komi.html', `    #s08-a-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
    }`, `    #s08-a-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
      overflow: hidden;
      border-radius: 18px;
      box-shadow: 0 60px 110px -34px rgba(23, 23, 23, 0.5), 0 0 0 1.5px rgba(23, 23, 23, 0.1);
    }`);
E('s08_komi.html', `    #s08-a-win {
      box-shadow: 0 60px 110px -34px rgba(23, 23, 23, 0.5), 0 0 0 1.5px rgba(23, 23, 23, 0.1);
    }`, ``);
E('s08_komi.html', `    #s08-b-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
    }`, `    #s08-b-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
      overflow: hidden;
      border-radius: 18px;
      box-shadow: 0 60px 120px -30px rgba(0, 0, 0, 0.8), 0 0 0 1.5px rgba(245, 245, 242, 0.14);
    }`);
E('s08_komi.html', `    #s08-b-win {
      box-shadow: 0 60px 120px -30px rgba(0, 0, 0, 0.8), 0 0 0 1.5px rgba(245, 245, 242, 0.14);
      background: #1a1a19;
    }`, `    #s08-b-win {
      background: #1a1a19;
    }`);
E('s08_komi.html', `tl.to("#s08-b-cam", { scale: 1.62, x: -760, y: -60, duration: 1.1, ease: "power2.inOut" }, 7.0);`, `tl.to("#s08-b-cam", { scale: 1.6, x: -430, y: -40, duration: 1.1, ease: "power2.inOut" }, 7.0);`);
E('s08_komi.html', `tl.to("#s08-b-cam", { scale: 1.55, x: -680, y: -300, duration: 1.5, ease: "power2.inOut" }, 8.9);`, `tl.to("#s08-b-cam", { scale: 1.5, x: -520, y: -300, duration: 1.5, ease: "power2.inOut" }, 8.9);`);
E('s08_komi.html', `    #s08-a-text .s08-h1 em {
      color: #d97706;
    }`, `    #s08-a-text .s08-h1 em {
      color: #b45309;
    }`);

// ---------- s09: clip stage, move badges out, camera, contrast ----------
E('s09_yunx.html', `    #s09-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
    }`, `    #s09-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
      overflow: hidden;
      border-radius: 18px;
      box-shadow: 0 60px 110px -34px rgba(23, 23, 23, 0.5), 0 0 0 1.5px rgba(23, 23, 23, 0.1);
    }`);
E('s09_yunx.html', `      box-shadow: 0 60px 110px -34px rgba(23, 23, 23, 0.5), 0 0 0 1.5px rgba(23, 23, 23, 0.1);
    }
    #s09-win img {`, `    }
    #s09-win img {`);
E('s09_yunx.html', `    #s09-badge1 {
      position: absolute;
      right: -22px;
      top: -28px;`, `    #s09-badge1 {
      position: absolute;
      right: 38px;
      top: 150px;
      z-index: 25;`);
E('s09_yunx.html', `    #s09-badge2 {
      position: absolute;
      left: -34px;
      top: 636px;`, `    #s09-badge2 {
      position: absolute;
      left: 766px;
      top: 812px;
      z-index: 25;`);
E('s09_yunx.html', `          <img src="assets/img/yunx_accounts.png" alt="YunX 下载网盘账号：八大网盘网页登录与账号管理" />
        </div>
      </div>
      <div id="s09-badge1"><span>网页登录</span><b>· 多账号 · 多设备</b></div>
      <div id="s09-badge2"><span>粘贴分享链接 → 自动识别平台与提取码</span></div>
    </div>`, `          <img src="assets/img/yunx_accounts.png" alt="YunX 下载网盘账号：八大网盘网页登录与账号管理" />
        </div>
      </div>
    </div>
    <div id="s09-badge1"><span>网页登录</span><b>· 多账号 · 多设备</b></div>
    <div id="s09-badge2"><span>粘贴分享链接 → 自动识别平台与提取码</span></div>`);
E('s09_yunx.html', `tl.to("#s09-cam", { scale: 1.6, x: -306, y: -14, duration: 1.1, ease: "power2.inOut" }, 3.3);`, `tl.to("#s09-cam", { scale: 1.55, x: -430, y: -110, duration: 1.1, ease: "power2.inOut" }, 3.3);`);
E('s09_yunx.html', `tl.to("#s09-cam", { scale: 1.55, x: -686, y: -405, duration: 1.3, ease: "power2.inOut" }, 5.55);`, `tl.to("#s09-cam", { scale: 1.5, x: -540, y: -330, duration: 1.3, ease: "power2.inOut" }, 5.55);`);
E('s09_yunx.html', `    #s09-h1a em {
      font-style: normal;
      color: #d97706;
    }`, `    #s09-h1a em {
      font-style: normal;
      color: #b45309;
    }`);

// ---------- s10: clip stage, toast position, contrast ----------
E('s10_video.html', `    #s10-stage {
      position: absolute;
      left: 64px;
      top: 178px;
      width: 1060px;
      height: 676px;
    }`, `    #s10-stage {
      position: absolute;
      left: 64px;
      top: 178px;
      width: 1060px;
      height: 676px;
      overflow: hidden;
      border-radius: 18px;
      box-shadow: 0 60px 110px -34px rgba(23, 23, 23, 0.5), 0 0 0 1.5px rgba(23, 23, 23, 0.1);
    }`);
E('s10_video.html', `      box-shadow: 0 60px 110px -34px rgba(23, 23, 23, 0.5), 0 0 0 1.5px rgba(23, 23, 23, 0.1);
    }
    #s10-win img {`, `    }
    #s10-win img {`);
E('s10_video.html', `    #s10-toast {
      position: absolute;
      left: 1190px;
      top: 614px;`, `    #s10-toast {
      position: absolute;
      left: 500px;
      top: 636px;
      z-index: 25;`);
E('s10_video.html', `    .s10-h1 em {
      font-style: normal;
      color: #d97706;
    }`, `    .s10-h1 em {
      font-style: normal;
      color: #b45309;
    }`);

// ---------- s11: clip stage, contrast ----------
E('s11_style.html', `    #s11-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
    }`, `    #s11-stage {
      position: absolute;
      left: 800px;
      top: 178px;
      width: 1060px;
      height: 676px;
      overflow: hidden;
      border-radius: 18px;
      box-shadow: 0 60px 110px -34px rgba(23, 23, 23, 0.5), 0 0 0 1.5px rgba(23, 23, 23, 0.1);
    }`);
E('s11_style.html', `      box-shadow: 0 60px 110px -34px rgba(23, 23, 23, 0.5), 0 0 0 1.5px rgba(23, 23, 23, 0.1);
    }
    #s11-win img {`, `    }
    #s11-win img {`);
E('s11_style.html', `    #s11-h1b em {
      font-style: normal;
      color: #d97706;
    }`, `    #s11-h1b em {
      font-style: normal;
      color: #b45309;
    }`);

// ---------- s12: spark tweens ----------
E('s12_end.html', `    sparks.forEach(([id, dx, dy], i) => {
      tl.fromTo(id, { x: 0, y: 0, opacity: 0, scale: 1.2 }, { x: dx, y: dy, opacity: 0, scale: 0.3, duration: 1.1, ease: "power2.out" }, 0.24 + i * 0.05);
      tl.set(id, { opacity: 0.95 }, 0.24 + i * 0.05 + 0.001);
      tl.set(id, { opacity: 0 }, 0.26 + i * 0.05);
      tl.to(id, { opacity: 0, duration: 0.9 }, 0.28 + i * 0.05);
    });`, `    sparks.forEach(([id, dx, dy], i) => {
      tl.fromTo(id, { x: 0, y: 0, opacity: 0.95, scale: 1.2 }, { x: dx, y: dy, opacity: 0, scale: 0.3, duration: 1.05, ease: "power2.out" }, 0.24 + i * 0.05);
    });`);

// ---------- apply ----------
const cache = new Map();
let fail = 0;
for (const e of edits) {
  const p = path.join(dir, e.file);
  if (!cache.has(p)) cache.set(p, fs.readFileSync(p, 'utf8'));
  const s = cache.get(p);
  if (!s.includes(e.from)) {
    console.log('MISS', e.file, JSON.stringify(e.from.slice(0, 80)));
    fail++;
    continue;
  }
  cache.set(p, s.replace(e.from, e.to));
}
for (const [p, s] of cache) fs.writeFileSync(p, s, 'utf8');
console.log('edits applied, misses =', fail);

// ---------- captions: entrance without opacity fade ----------
const cp = path.join(dir, 'captions.html');
let c = fs.readFileSync(cp, 'utf8');
c = c.replace(`tl.fromTo("#" + c.id + " .cap-pill", { opacity: 0, y: 14, scale: 0.95 }, { opacity: 1, y: 0, scale: 1, duration: 0.16, ease: "power3.out" }, c.s);`, `tl.fromTo("#" + c.id + " .cap-pill", { y: 12, scale: 0.95 }, { y: 0, scale: 1, duration: 0.16, ease: "power3.out" }, c.s);`);
fs.writeFileSync(cp, c, 'utf8');