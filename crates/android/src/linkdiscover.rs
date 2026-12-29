//! 本机软件「主页 / GitHub 自动发现」后台线程。
//!
//! 扫描完成后由 `LocalUi` 把尚未检查的非系统应用交给这里：
//! - 先按 `com.github.owner.repo` 包名校验 GitHub 仓库，再按应用名 / 包名保守搜索；
//! - GitHub 搜索接口限流较紧（未登录 10 次/分钟、登录后 30 次/分钟），串行请求并留间隔；
//! - 遇到限流按接口返回的等待时间退避重试，网络不可用则立即停止（未检查的条目下次重新扫描再试）；
//! - 结果逐条通过 channel 发回 UI 线程写回 `android_apps.json`，避免与界面线程并发写文件。

use armory_core::android_apps::{self, LinkGuess, LookupOutcome};
use eframe::egui;
use std::sync::mpsc::Sender;
use std::time::Duration;

pub struct Task {
    pub package: String,
    pub name: String,
}

pub enum Msg {
    /// 单个条目查询完成（`checked = true` 表示确定结论：找到或确定没有）
    Item { package: String, guess: LinkGuess, checked: bool },
    /// 限流重试耗尽 / 网络失败：本次自动发现提前暂停
    Failed(String),
}

pub fn run(tasks: Vec<Task>, token: String, tx: Sender<Msg>, ctx: egui::Context) {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .build();
    let token = token.trim().to_string();
    // GitHub 搜索限流：未登录 10 次/分钟、登录后 30 次/分钟，串行请求并留出间隔
    let interval = if token.is_empty() {
        Duration::from_millis(6300)
    } else {
        Duration::from_millis(2150)
    };
    let mut network_used = false;
    for task in tasks {
        if !android_apps::lookup_uses_network(&task.package, &task.name) {
            let msg = Msg::Item {
                package: task.package,
                guess: LinkGuess::default(),
                checked: true,
            };
            if tx.send(msg).is_err() {
                return;
            }
            ctx.request_repaint();
            continue;
        }
        if network_used {
            std::thread::sleep(interval);
        }
        network_used = true;
        let mut attempts = 0u8;
        loop {
            match android_apps::github_lookup(&agent, &task.package, &task.name, &token) {
                LookupOutcome::Found(guess) => {
                    let msg = Msg::Item {
                        package: task.package,
                        guess,
                        checked: true,
                    };
                    if tx.send(msg).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                    break;
                }
                LookupOutcome::NotFound => {
                    let msg = Msg::Item {
                        package: task.package,
                        guess: LinkGuess::default(),
                        checked: true,
                    };
                    if tx.send(msg).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                    break;
                }
                LookupOutcome::RateLimited { retry_after_secs } => {
                    attempts += 1;
                    if attempts >= 3 {
                        let _ = tx.send(Msg::Failed(
                            "GitHub 接口请求受限，稍后重新扫描可继续自动发现".into(),
                        ));
                        ctx.request_repaint();
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(retry_after_secs.clamp(2, 65)));
                }
                LookupOutcome::Failed => {
                    let _ = tx.send(Msg::Failed(
                        "无法访问 GitHub，自动发现已暂停；网络恢复后重新扫描即可继续".into(),
                    ));
                    ctx.request_repaint();
                    return;
                }
            }
        }
    }
}