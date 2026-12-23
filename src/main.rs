#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod download;
mod jobs;
mod model;
mod selfupdate;
mod state;
mod theme;
mod ui;
mod util;

use eframe::egui;
use std::io::Write;
use std::sync::Arc;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--selftest") {
        run_selftest(&args);
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("软件管家 · Software Hub")
            .with_inner_size([1380.0, 880.0])
            .with_min_inner_size([1080.0, 700.0])
            .with_icon(Arc::new(egui::IconData {
                rgba: ui::ICON_RGBA.to_vec(),
                width: 256,
                height: 256,
            })),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "软件管家",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}

/// 无界面自检：`software-hub.exe --selftest [out.txt] [--with-download]`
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
    let cat: model::Catalog = match serde_json::from_str(include_str!("../assets/catalog.json")) {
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

    // 3.5) 自动发现：本机 winget list 里未被 128 条内置清单认领的条目
    let ignored = std::collections::HashSet::new();
    let extras = state::discover_extra(&cat.entries, &scan.rows, &ignored);
    log(format!("discover_extra: {} 条本机额外条目待自动加入（分类「自动发现」）", extras.len()));
    for r in extras.iter().take(20) {
        log(format!("  extra: {} | {} | ver={} avail={}", r.name, r.id, r.version, r.available));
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
        match download::download_multithread(&agent, &ordered, &dest, 8, &prog, &cancel) {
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
    let pick_names = ["notes.txt", "软件管家-1.2.0-x64.msi", "软件管家-Setup-1.2.0.exe", "source.zip"];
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

    log(format!("selftest done {}", util::now_full()));
    write_out(&out_path, &out);
}

fn write_out(path: &str, lines: &[String]) {
    if let Ok(mut f) = std::fs::File::create(path) {
        let _ = f.write_all(lines.join("\r\n").as_bytes());
        let _ = f.flush();
    }
}