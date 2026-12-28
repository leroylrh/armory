#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod appicon;
mod clipboard;
mod jobs;
mod selfupdate;
mod state;
mod theme;
mod ui;
mod weblogin;
#[cfg(windows)]
mod winmenu;

// 共享核心：保持与原先 `crate::xxx` 路径兼容，桌面模块无需改动引用
pub use armory_core::{download, drive, komi, model, sync, util, video, yunx};

use eframe::egui;
use std::io::Write;
use std::sync::Arc;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--selftest") {
        run_selftest(&args);
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--video-test") {
        // 调试 / 自检：不打开界面，直接解析一个视频分享链接并输出结果
        let input = args.get(pos + 1).cloned().unwrap_or_default();
        match video::parse_text(&input) {
            Ok(r) => {
                println!("OK platform={} title={}", r.platform.label(), r.title);
                println!("author={} cover={}", r.author, r.cover);
                println!("url={}", r.url);
                println!("notice={}", r.notice);
                for (i, m) in r.medias.iter().enumerate() {
                    let u: String = m.url.chars().take(140).collect();
                    println!(
                        "media[{}] kind={:?} quality={} file={} size={} hls={} url={}",
                        i, m.kind, m.quality, m.file_name, m.size, m.is_hls, u
                    );
                }
                if let Ok(dir) = std::env::var("VIDEO_TEST_OUT") {
                    let mut out = format!("title={}\nauthor={}\nurl={}\ncover={}\n", r.title, r.author, r.url, r.cover);
                    for m in &r.medias {
                        out.push_str(&format!("{}\n{}\n{}\n", m.file_name, m.quality, m.url));
                    }
                    let _ = std::fs::write(dir, out);
                }
            }
            Err(e) => {
                println!("ERR {}", e);
                if let Ok(dir) = std::env::var("VIDEO_TEST_OUT") {
                    let _ = std::fs::write(dir, format!("ERR {}", e));
                }
            }
        }
        return Ok(());
    }
    if let Some(pos) = args.iter().position(|a| a == "--video-download-test") {
        // 调试 / 自检：解析并实际下载第一个媒体（仅用于验证下载链路）
        let input = args.get(pos + 1).cloned().unwrap_or_default();
        let out_dir = args
            .iter()
            .position(|a| a == "--out-dir")
            .and_then(|i| args.get(i + 1))
            .cloned()
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("video_dl_test"));
        let _ = std::fs::create_dir_all(&out_dir);
        let res = (|| -> Result<String, String> {
            let r = video::parse_text(&input)?;
            let m = r.medias.first().ok_or_else(|| "没有可下载媒体".to_string())?;
            let dest = out_dir.join(&m.file_name);
            let _ = std::fs::remove_file(&dest);
            let prog = download::DlProgress::new();
            let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let opts = model::DownloadOpts::default();
            if m.is_hls {
                video::download_hls(&m.url, &m.headers, &dest, &prog, &cancel, &opts)?;
            } else {
                let agent = download::new_agent();
                let cands = download::candidates_for(&m.url, &[]);
                yunx::download_resume_opts(&agent, &cands, &dest, 4, &prog, &cancel, &m.headers, &opts)?;
            }
            let size = std::fs::metadata(&dest).map(|x| x.len()).unwrap_or(0);
            let mut head = [0u8; 16];
            let mut f = std::fs::File::open(&dest).map_err(|e| e.to_string())?;
            use std::io::Read;
            let n = f.read(&mut head).unwrap_or(0);
            let hex: String = head[..n].iter().map(|b| format!("{:02x}", b)).collect();
            Ok(format!(
                "OK file={} size={} head={}",
                dest.display(),
                size,
                hex
            ))
        })();
        match res {
            Ok(s) => println!("{}", s),
            Err(e) => println!("ERR {}", e),
        }
        return Ok(());
    }
    if args.iter().any(|a| a == "--check-update") {
        // 调试 / 自检用：不开界面，用应用自身的检查更新逻辑查询最新版本并写入文本文件
        let via_html = args.iter().any(|a| a == "--check-update-html");
        let checked = if via_html {
            selfupdate::check_latest_via_html()
        } else {
            let token = std::fs::read_to_string(util::appdata_dir().join("settings.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<model::Settings>(&s).ok())
                .map(|s| s.gitee_token)
                .unwrap_or_default();
            selfupdate::check_latest(&token)
        };
        let text = match checked {
            Ok(info) => format!(
                "OK tag={} version={} source={} name={}\nhtml={}\nassets={}\n{}\nbody_len={}\n---body---\n{}",
                info.tag,
                info.version,
                info.source,
                info.name,
                info.html_url,
                info.assets.len(),
                info.assets
                    .iter()
                    .map(|a| format!("- {} | {}", a.name, a.url))
                    .collect::<Vec<_>>()
                    .join("\n"),
                info.body.chars().count(),
                info.body
            ),
            Err(e) => format!("ERR {}", e),
        };
        let out = args
            .iter()
            .position(|a| a == "--out")
            .and_then(|i| args.get(i + 1))
            .cloned()
            .unwrap_or_else(|| util::appdata_dir().join("update_check.txt").to_string_lossy().into_owned());
        let _ = std::fs::write(&out, text);
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("藏器 · Armory")
            .with_inner_size([1380.0, 880.0])
            .with_min_inner_size([1080.0, 700.0])
            .with_drag_and_drop(true)
            .with_icon(Arc::new(egui::IconData {
                rgba: ui::ICON_RGBA.to_vec(),
                width: 256,
                height: 256,
            })),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "藏器",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}

/// 无界面自检：`software-hub.exe --selftest [out.txt] [--with-download]`（可执行文件名沿用软件名，便于旧版本原地升级）
fn run_selftest(args: &[String]) {
    let out_path = args
        .iter()
        .skip_while(|a| *a != "--selftest")
        .nth(1)
        .filter(|a| !a.starts_with("--"))
        .map(|s| s.to_string())
        .unwrap_or_else(|| util::appdata_dir().join("selftest.txt").to_string_lossy().to_string());
    let with_dl = args.iter().any(|a| a == "--with-download");
    let mut out: Vec<String> = Vec::new();
    let mut log = |s: String| {
        out.push(s);
    };

    log(format!("selftest start {}", util::now_full()));
    // 1) catalog
    let cat: model::Catalog = match serde_json::from_str(include_str!("../../../assets/catalog.json")) {
        Ok(c) => c,
        Err(e) => {
            log(format!("catalog parse FAILED: {}", e));
            write_out(&out_path, &out);
            return;
        }
    };
    log(format!(
        "catalog: entries={} envItems={} categories={} github={} gh_asset={}",
        cat.entries.len(),
        cat.env_items.len(),
        cat.categories.len(),
        cat.entries.iter().filter(|e| !e.github.is_empty()).count(),
        cat.entries.iter().filter(|e| !e.gh_asset.is_empty()).count()
    ));

    // 2) winget list 解析
    if let Some((code, text)) = state::run_capture(
        "winget",
        &["list", "--disable-interactivity", "--accept-source-agreements"],
    ) {
        let rows = state::parse_winget_list(&text);
        log(format!("winget list: exit={} parsed_rows={}", code, rows.len()));
        for r in rows.iter().take(6) {
            log(format!("  row: name={:?} id={} ver={} avail={}", r.name, r.id, r.version, r.available));
        }
        let up = rows.iter().filter(|r| !r.available.is_empty()).count();
        log(format!("  rows_with_upgrade={}", up));
    } else {
        log("winget list: FAILED to run".into());
    }

    // 3) 全量扫描
    let t0 = std::time::Instant::now();
    let scan = state::scan_all(&cat.entries, &cat.env_items);
    let installed = scan.snaps.values().filter(|s| s.installed).count();
    let upd = scan.snaps.values().filter(|s| s.updatable()).count();
    let missing = cat.entries.iter().filter(|e| e.optional && !scan.snaps.get(&e.id).map(|s| s.installed).unwrap_or(false)).count();
    log(format!(
        "scan_all: {:.2}s winget_ok={} reg_apps={} path_dirs={} installed={} updatable={} optional_missing={}",
        t0.elapsed().as_secs_f32(),
        scan.winget_ok,
        scan.reg_count,
        scan.path_dir_count,
        installed,
        upd,
        missing
    ));
    for e in &cat.entries {
        if let Some(s) = scan.snaps.get(&e.id) {
            if s.installed && e.winget.is_empty() == false && s.via != "winget" {
                log(format!("  NOTE {} installed via {} (winget id {})", e.name, s.via, e.winget));
            }
        }
    }
    let not_detected: Vec<String> = cat
        .entries
        .iter()
        .filter(|e| !scan.snaps.get(&e.id).map(|s| s.installed).unwrap_or(false))
        .map(|e| format!("{}({})", e.name, e.id))
        .collect();
    log(format!("未检测到({}): {}", not_detected.len(), not_detected.join(", ")));
    // 3.1) 本机软件卡片图标来源（注册表 DisplayIcon / 开始菜单快捷方式 / 条目路径 / PATH 里的 exe）
    {
        let inst = |id: &str| scan.snaps.get(id).map(|s| s.installed).unwrap_or(false);
        let inst_total = cat.entries.iter().filter(|e| inst(&e.id)).count();
        let inst_with_icon = cat.entries.iter().filter(|e| inst(&e.id) && scan.icons.contains_key(&e.id)).count();
        log(format!(
            "app icons: resolved={} installed={} total_resolved={}",
            inst_with_icon,
            inst_total,
            scan.icons.len()
        ));
        let verbose = args.iter().any(|a| a == "--icons");
        for e in &cat.entries {
            let Some(src) = scan.icons.get(&e.id) else { continue };
            if verbose {
                log(format!("  icon {} => {}|{}", e.id, src.path, src.index));
            }
            let probe = appicon::extract_rgba(src, 48);
            let ok = probe.is_some();
            if verbose || !ok {
                log(format!(
                    "  icon {} => {}|{} extract={}",
                    e.id,
                    src.path,
                    src.index,
                    probe.map(|(w, h, px)| format!("{}x{} alpha={}", w, h, px.chunks_exact(4).filter(|p| p[3] > 0).count())).unwrap_or_else(|| "FAILED".into())
                ));
            }
        }
        if verbose {
            for e in &cat.entries {
                if inst(&e.id) && !scan.icons.contains_key(&e.id) {
                    log(format!("  icon {} => (none, installed)", e.id));
                }
            }
        }
    }
    for st in &scan.env {
        log(format!(
            "  env {} [{}] tool_installed={} ok={} | {}",
            st.id,
            st.name,
            st.tool_installed,
            st.ok,
            st.vars
                .iter()
                .map(|v| format!("{}={} ({})", v.name, v.expect, if v.ok { "ok" } else { "MISSING" }))
                .chain(st.paths.iter().map(|p| format!("PATH:{} ({})", p.raw, if p.ok { "ok" } else { "MISSING" })))
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }

    // 3.5) 自动发现：本机 winget list 里未被内置清单认领的条目
    let ignored = std::collections::HashSet::new();
    let extras = state::discover_extra(&cat.entries, &scan.rows, &ignored);
    log(format!("discover_extra: {} 条本机额外条目待自动加入（分类「自动发现」）", extras.len()));
    for r in extras.iter().take(20) {
        log(format!("  extra: {} | {} | ver={} avail={}", r.name, r.id, r.version, r.available));
    }
    let arp_extras = state::discover_extra_arp(&cat.entries, &scan.reg_apps, &scan.rows, &ignored);
    log(format!(
        "discover_extra_arp: {} 条注册表卸载项额外条目待自动加入（分类「自动发现」）",
        arp_extras.len()
    ));
    for r in arp_extras.iter().take(40) {
        log(format!("  arp-extra: {} | id={} | ver={}", r.name, r.id, r.version));
    }
    if let Some(first_arp) = arp_extras.first() {
        let mut ig: std::collections::HashSet<String> = std::collections::HashSet::new();
        ig.insert(first_arp.id.to_lowercase());
        let after = state::discover_extra_arp(&cat.entries, &scan.reg_apps, &scan.rows, &ig);
        log(format!(
            "discover_extra_arp ignored self-check: ignore {} -> {} 条（期望 {} 条）",
            first_arp.id,
            after.len(),
            arp_extras.len().saturating_sub(1)
        ));
    }
    if let Some(first) = extras.first() {
        let mut ig: std::collections::HashSet<String> = std::collections::HashSet::new();
        ig.insert(first.id.to_lowercase());
        let after = state::discover_extra(&cat.entries, &scan.rows, &ig);
        log(format!(
            "discover_extra ignored self-check: ignore {} -> {} 条（期望 {} 条）",
            first.id,
            after.len(),
            extras.len().saturating_sub(1)
        ));
    }

    // 4) 下载相关
    if with_dl {
        let mirrors: Vec<String> = model::DEFAULT_MIRRORS.iter().map(|s| s.to_string()).collect();
        let t1 = std::time::Instant::now();
        let probes = download::probe_mirrors(&mirrors);
        log(format!("probe_mirrors: {:.2}s", t1.elapsed().as_secs_f32()));
        for p in &probes {
            log(format!(
                "  probe {} ok={} {}ms {} {}",
                p.label,
                p.ok,
                p.ms,
                util::fmt_speed(p.bps),
                p.err
            ));
        }
        let agent = download::new_agent();
        match download::gh_latest_asset(&agent, "https://github.com/localsend/localsend", r"(?i)LocalSend-.*-windows-x86-64\.exe$") {
            Ok(a) => log(format!("gh_latest_asset localsend: {} ({}) tag={}", a.name, util::fmt_bytes(a.size), a.tag)),
            Err(e) => log(format!("gh_latest_asset localsend FAILED: {}", e)),
        }
        // 小文件多线程下载测试：ripgrep 探测文件（约 2.6MB）
        let cands_all = download::candidates_for(download::TEST_URL, &mirrors);
        log(format!("candidates: {}", cands_all.join(" | ")));
        let ordered = download::order_candidates(&agent, cands_all);
        log(format!("ordered: {}", ordered.join(" | ")));
        let dest = std::env::temp_dir().join("softwarehub_selftest_dl.zip");
        let prog = download::DlProgress::new();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let t2 = std::time::Instant::now();
        match download::download_multithread(&agent, &ordered, &dest, 8, &prog, &cancel, &[]) {
            Ok(_) => {
                let sz = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                log(format!(
                    "download_multithread: OK size={} in {:.2}s avg={} msg={}",
                    sz,
                    t2.elapsed().as_secs_f32(),
                    util::fmt_speed(sz as f64 / t2.elapsed().as_secs_f64().max(0.001)),
                    prog.msg()
                ));
                let _ = std::fs::remove_file(&dest);
            }
            Err(e) => log(format!("download_multithread FAILED: {}", e)),
        }
    }

    // 4.5) 可选：本地 Range 服务自检分片下载 / 取消后断点续传（设置环境变量 SH_SELFTEST_LOCAL_URL）
    if let Ok(local_url) = std::env::var("SH_SELFTEST_LOCAL_URL") {
        let url = local_url.trim().to_string();
        let agent = download::new_agent();
        let dest = std::env::temp_dir().join("softwarehub_selftest_local.bin");
        let mpath = std::path::PathBuf::from(format!("{}.shxmeta", dest.display()));
        let _ = std::fs::remove_file(&dest);
        let _ = std::fs::remove_file(&mpath);
        let prog = download::DlProgress::new();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let opts = model::DownloadOpts {
            retry_count: 1,
            speed_limit_bps: 256 * 1024,
            buffer_size: 32 * 1024,
            keep_awake: true,
        };
        let c2 = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(600));
            c2.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let t0 = std::time::Instant::now();
        let first = yunx::download_resume_opts(&agent, std::slice::from_ref(&url), &dest, 4, &prog, &cancel, &[], &opts);
        let meta_first = mpath.exists();
        let done_first = prog.done.load(std::sync::atomic::Ordering::Relaxed);
        log(format!(
            "local download first(cancel): ok={} meta_kept={} done={} in {:.2}s msg={}",
            first.is_ok(),
            meta_first,
            util::fmt_bytes(done_first),
            t0.elapsed().as_secs_f32(),
            prog.msg()
        ));
        let prog2 = download::DlProgress::new();
        let cancel2 = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let opts2 = model::DownloadOpts {
            retry_count: 2,
            speed_limit_bps: 0,
            buffer_size: 32 * 1024,
            keep_awake: false,
        };
        let t1 = std::time::Instant::now();
        match yunx::download_resume_opts(&agent, &[url], &dest, 8, &prog2, &cancel2, &[], &opts2) {
            Ok(_) => {
                let sz = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                let mut h: u64 = 0xcbf2_9ce4_8422_2325;
                if let Ok(bytes) = std::fs::read(&dest) {
                    for b in bytes {
                        h ^= b as u64;
                        h = h.wrapping_mul(0x0000_0100_0000_01b3);
                    }
                }
                log(format!(
                    "local download resume: OK size={} fnv={:016x} in {:.2}s meta_left={} msg={}",
                    util::fmt_bytes(sz),
                    h,
                    t1.elapsed().as_secs_f32(),
                    mpath.exists(),
                    prog2.msg()
                ));
            }
            Err(e) => log(format!("local download resume FAILED: {}", e)),
        }
        let _ = std::fs::remove_file(&dest);
        let _ = std::fs::remove_file(&mpath);

        // 任务队列「暂停 / 全部暂停 / 全部开始 / 删除」状态机自检（用 ping 模拟耗时任务，不涉及下载）
        {
            let rescan = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let js = jobs::Jobs::new(2, rescan);
            let line = "ping -n 12 127.0.0.1 >nul".to_string();
            let j1 = js.submit("selftest-job-1", "cmd", jobs::Payload::Cmd { line: line.clone() }, None);
            let j2 = js.submit("selftest-job-2", "cmd", jobs::Payload::Cmd { line }, None);
            let tw = std::time::Instant::now();
            while !(j1.status() == jobs::JobStatus::Running && j2.status() == jobs::JobStatus::Running) && tw.elapsed().as_secs() < 5 {
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            let before = (j1.status(), j2.status());
            let np = js.pause_all();
            let tw = std::time::Instant::now();
            while !(j1.status() == jobs::JobStatus::Paused && j2.status() == jobs::JobStatus::Paused) && tw.elapsed().as_secs() < 6 {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let paused = (j1.status(), j2.status(), j1.summary.lock().unwrap().clone());
            let nr = js.resume_all();
            let tw = std::time::Instant::now();
            while !(j1.status().is_finished() && j2.status().is_finished()) && tw.elapsed().as_secs() < 20 {
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
            let done = (j1.status(), j2.status());
            let removed = js.remove(&j1, false);
            let left = js.list.lock().unwrap().len();
            log(format!(
                "jobs pause/resume: before={:?} pause_all={} paused={:?} resume_all={} after={:?} remove={} left={}",
                before, np, paused, nr, done, removed, left
            ));
        }
    }

    // 5) 主题
    let sl = theme::system_is_light();
    let (d1, _p1) = theme::resolve("system", sl);
    let (d2, _p2) = theme::resolve("light", sl);
    let (d3, _p3) = theme::resolve("dark", sl);
    log(format!("theme: sys_light={} system->dark={} light->dark={} dark->dark={}", sl, d1, d2, d3));

    // 6) 自更新（Gitee Release 检查）
    log(format!(
        "selfupdate: parse_ver(v1.2.3-beta)={:?} is_newer(1.2.0,1.1.0)={} is_newer(v1.1.0,1.1.0)={} is_newer(1.0.9,1.1.0)={}",
        selfupdate::parse_ver("v1.2.3-beta"),
        selfupdate::is_newer("1.2.0", "1.1.0"),
        selfupdate::is_newer("v1.1.0", "1.1.0"),
        selfupdate::is_newer("1.0.9", "1.1.0")
    ));
    let pick_names = ["notes.txt", "Armory-1.2.0-x64.msi", "Armory-Setup-1.2.0.exe", "source.zip"];
    let fake: Vec<selfupdate::Asset> = pick_names
        .iter()
        .map(|n| selfupdate::Asset { name: n.to_string(), url: String::new(), size: 1 })
        .collect();
    log(format!("selfupdate: pick_asset={:?}", selfupdate::pick_asset(&fake).map(|a| a.name.clone())));
    let t3 = std::time::Instant::now();
    match selfupdate::check_latest("") {
        Ok(r) => log(format!(
            "selfupdate check: {:.2}s tag={} version={} source={} newer_than_current={} assets={} url={}",
            t3.elapsed().as_secs_f32(),
            r.tag,
            r.version,
            r.source,
            selfupdate::is_newer(&r.version, ui::VERSION),
            r.assets.iter().map(|a| format!("{} ({})", a.name, util::fmt_bytes(a.size))).collect::<Vec<_>>().join(", "),
            r.html_url
        )),
        Err(e) => log(format!("selfupdate check FAILED: {}", e)),
    }

    // 6.5) 内嵌 Komi Store / YunX
    {
        let samples = [
            "https://pan.quark.cn/s/abc123def456 提取码：AbCd",
            "链接: https://pan.baidu.com/s/1xyz?pwd=1234 提取码: 1234",
            "https://www.icloud.com/shortcuts/xx https://lanzou.com/abc",
            "https://github.com/localsend/localsend/releases/download/v1.16.0/LocalSend-1.16.0-windows-x86-64.exe",
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
            "https://www.bilibili.com/video/BV1xx411c7mD",
            "https://example.com/files/tool.zip",
        ];
        for s in &samples {
            let p = yunx::detect(s);
            log(format!(
                "yunx detect: platform={:?} url={} pass={} pwd_id={}",
                p.platform,
                p.url.chars().take(64).collect::<String>(),
                if p.passcode.is_empty() { "-" } else { p.passcode.as_str() },
                p.pwd_id
            ));
        }
        let assets = [
            ("app-x64.msi", 10u64),
            ("app-arm64.exe", 10),
            ("app-linux-x64.tar.gz", 10),
            ("app-setup.exe", 10),
            ("app.exe.sha256", 10),
            ("source.zip", 10),
            ("app-osx.zip", 10),
        ];
        let fake: Vec<komi::Asset> = assets
            .iter()
            .map(|(n, sz)| komi::Asset { name: n.to_string(), url: String::new(), size: *sz })
            .collect();
        log(format!("komi pick_asset: {:?}", komi::pick_asset(&fake).map(|i| fake[i].name.clone())));
        let tr_agent = komi::agent();
        match komi::translate(&tr_agent, "A modern GUI client based on Tauri, designed to run on Windows and macOS") {
            Ok(t) => log(format!("komi translate: OK {}", t)),
            Err(e) => log(format!("komi translate FAILED: {}", e)),
        }
        log(format!("yunx login: cookie_len_at_load={} (只在填写并保存后有值)", yunx::cookie().len()));
        let ag = komi::agent();
        let t4 = std::time::Instant::now();
        match komi::search(&ag, "topic:windows stars:>300 archived:false", "", "stars") {
            Ok(repos) => {
                log(format!("komi search: {:.2}s count={}", t4.elapsed().as_secs_f32(), repos.len()));
                for r in repos.iter().take(6) {
                    log(format!("  komi repo: {} ★{} lang={} | {}", r.full_name, r.stars, r.language, r.description.chars().take(40).collect::<String>()));
                }
                for r in repos.iter().take(6) {
                    match komi::latest_release(&ag, &r.full_name, "") {
                        Ok(rel) => {
                            let idx = komi::pick_asset(&rel.assets);
                            log(format!(
                                "  komi release: {} tag={} assets={} picked={}",
                                r.full_name,
                                rel.display_ver(),
                                rel.assets.len(),
                                idx.map(|i| rel.assets[i].name.clone()).unwrap_or_else(|| "-".into())
                            ));
                            if let Some(i) = idx {
                                let a = &rel.assets[i];
                                match download::probe_size(&ag, &a.url, &[]) {
                                    Ok(ri) => {
                                        log(format!("    probe asset: {} size={} range={}", a.name, util::fmt_bytes(ri.total), ri.ranges));
                                        if with_dl {
                                            let dest = std::env::temp_dir().join("softwarehub_selftest_resume.bin");
                                            let _ = std::fs::remove_file(&dest);
                                            let _ = std::fs::remove_file(format!("{}.shxmeta", dest.display()));
                                            let prog = download::DlProgress::new();
                                            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
                                            let t5 = std::time::Instant::now();
                                            match yunx::download_resume(&ag, &[a.url.clone()], &dest, 8, &prog, &cancel, &[]) {
                                                Ok(_) => {
                                                    let sz = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                                                    log(format!(
                                                        "    yunx resume download: OK size={} in {:.2}s avg={} meta_left={}",
                                                        sz,
                                                        t5.elapsed().as_secs_f32(),
                                                        util::fmt_speed(sz as f64 / t5.elapsed().as_secs_f64().max(0.001)),
                                                        std::path::Path::new(&format!("{}.shxmeta", dest.display())).exists()
                                                    ));
                                                    let _ = std::fs::remove_file(&dest);
                                                }
                                                Err(e) => log(format!("    yunx resume download FAILED: {}", e)),
                                            }
                                        }
                                    }
                                    Err(e) => log(format!("    probe asset FAILED: {}", e)),
                                }
                            }
                        }
                        Err(e) => log(format!("  komi release: {} FAILED {}", r.full_name, e)),
                    }
                }
            }
            Err(e) => log(format!("komi search FAILED: {}", e)),
        }
        // 分页（第 2 页）
        match komi::search_page(&ag, "topic:windows stars:>300 archived:false", "", "stars", 2) {
            Ok((repos, more)) => log(format!("komi page2: count={} has_more={}", repos.len(), more)),
            Err(e) => log(format!("komi page2 FAILED: {}", e)),
        }
        // 历史 Release 列表
        match komi::releases(&ag, "microsoft/PowerToys", "", 12) {
            Ok(v) => log(format!("komi releases: count={} first={} last={}", v.len(), v.first().map(|r| r.display_ver()).unwrap_or_default(), v.last().map(|r| r.display_ver()).unwrap_or_default())),
            Err(e) => log(format!("komi releases FAILED: {}", e)),
        }
        // README
        match komi::fetch_readme(&ag, "microsoft/PowerToys", "") {
            Ok(t) => log(format!("komi readme: OK {} chars", t.chars().count())),
            Err(e) => log(format!("komi readme FAILED: {}", e)),
        }
    }

    log(format!("selftest done {}", util::now_full()));
    write_out(&out_path, &out);
}

fn write_out(path: &str, lines: &[String]) {
    if let Ok(mut f) = std::fs::File::create(path) {
        let _ = f.write_all(lines.join("\r\n").as_bytes());
        let _ = f.flush();
    }
}
