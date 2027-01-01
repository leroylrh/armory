//! 数据导出 / 导入与多端同步（参考 Joplin 的同步模型）
//!
//! 设计要点（对齐 Joplin synchronisation 的核心思路）：
//! - 离线优先：本地数据是唯一事实来源，同步目标只是“每个条目一个文件”的扁平存储
//!   （`info.json` + `items/<id-hash>.json` + `.sync.lock`）。
//! - 每个可同步对象是一条独立的 `SyncItem`（id / kind / updated_time / deleted / payload），
//!   删除以墓碑（`deleted = true`）记录并上传，确保删除能传播到其它设备且不会被旧副本复活。
//! - 每个同步目标单独保存一份同步状态 `sync_state.json`（对齐 Joplin 的 `sync_items` 表）：
//!   记录上次同步时每个条目的内容哈希与远端标记（ETag / mtime+size），
//!   用来判断“本地改了 / 远端改了 / 两边都改了”。
//! - 增量同步：只下载远端标记发生变化的条目；本地与远端内容一致时不做任何传输。
//! - 冲突处理：同一 id 两边都改且内容不同时，以远端为主写入本地，本机版本完整归档到
//!   `sync_conflicts.json`（不丢数据）；“改 vs 删”优先保留有内容的一侧。
//! - 同步目标：本地 / 同步盘文件夹、通用 WebDAV（Nextcloud、坚果云、ownCloud 等），
//!   或已登录的云盘账号（夸克 / UC / 百度 / 阿里云盘 / 123 / 移动 / 迅雷 / 城通 / 光鸭，
//!   复用 `crate::drive` 的列目录 / 上传 / 下载 / 删除接口，在网盘里维护同名目录）。
//! - 数据范围：本地发现的应用（含忽略名单）、Komi Store 收藏、YunX 收藏、云盘 / 视频账号 Cookie。

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::model::{CustomFile, Entry, Settings};
use crate::yunx::{FavItem, PanAccount, PanLogin};

pub const BUNDLE_FORMAT: &str = "armory-sync-bundle";
pub const BUNDLE_VERSION: u32 = 1;
const REMOTE_FORMAT: &str = "armory-sync";
/// 加密导出文件的格式标识（外层信封）
pub const EXPORT_FORMAT: &str = "armory-sync-export";
const EXPORT_VERSION: u32 = 1;
/// 同步目标中单个条目密文文件的格式标识
const ENC_ITEM_FORMAT: &str = "armory-sync-enc";
const ENC_ITEM_VERSION: u32 = 1;
const KDF_NAME: &str = "pbkdf2-hmac-sha256";
const KDF_ITERATIONS: u32 = 120_000;

// ---------------------------------------------------------------------------
// 本地同步数据变更标记：供 UI 层在数据落盘后安排防抖自动同步
// ---------------------------------------------------------------------------

static DATA_TOUCHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 本地同步数据（发现的应用 / 忽略名单 / Komi 收藏 / YunX 收藏 / 账号 Cookie）落盘后打标记
pub fn mark_data_touched() {
    DATA_TOUCHED.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// 取走数据变更标记（读后清零）：true 表示自上次取走后有同步数据被写入
pub fn take_data_touched() -> bool {
    DATA_TOUCHED.swap(false, std::sync::atomic::Ordering::SeqCst)
}
const KDF_ITER_MIN: u32 = 1_000;
const KDF_ITER_MAX: u32 = 5_000_000;
const SALT_LEN: usize = 16;
const KEY_LEN: usize = 32;
const EXPORT_AAD: &str = "armory-sync-export-v1";
const KEYCHECK_AAD: &str = "armory-sync-keycheck-v1";
const KEYCHECK_PLAIN: &[u8] = b"armory-sync-key-check";
const ITEM_AAD_PREFIX: &str = "armory-sync-item-v1:";

// ---------------------------------------------------------------------------
// 加密（参考 Joplin 端到端加密：密钥由用户密码 + 随机盐经 KDF 派生，条目逐条 AEAD 加密）
// ---------------------------------------------------------------------------

/// 由密码 + 盐派生的 AES-256-GCM 密钥（PBKDF2-HMAC-SHA256）
#[derive(Clone)]
struct Cipher {
    key: [u8; KEY_LEN],
}

impl Cipher {
    fn derive(password: &str, salt: &[u8], iterations: u32) -> Result<Self, String> {
        if iterations < KDF_ITER_MIN || iterations > KDF_ITER_MAX {
            return Err("加密参数异常（KDF 迭代次数超出允许范围）".into());
        }
        let mut key = [0u8; KEY_LEN];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            NonZeroU32::new(iterations).unwrap(),
            salt,
            password.as_bytes(),
            &mut key,
        );
        Ok(Cipher { key })
    }

    fn new_salt() -> Result<[u8; SALT_LEN], String> {
        let mut salt = [0u8; SALT_LEN];
        SystemRandom::new()
            .fill(&mut salt)
            .map_err(|_| "系统随机数生成失败".to_string())?;
        Ok(salt)
    }

    /// 每次加密都使用新的随机 12 字节 nonce，附 AEAD 认证标签；返回 (nonce_b64, data_b64)
    fn seal(&self, aad: &str, plaintext: &[u8]) -> Result<(String, String), String> {
        let mut nonce_bytes = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce_bytes)
            .map_err(|_| "系统随机数生成失败".to_string())?;
        let unbound = UnboundKey::new(&AES_256_GCM, &self.key).map_err(|_| "初始化加密失败".to_string())?;
        let key = LessSafeKey::new(unbound);
        let mut buf = plaintext.to_vec();
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(aad.as_bytes()),
            &mut buf,
        )
        .map_err(|_| "加密失败".to_string())?;
        Ok((B64.encode(nonce_bytes), B64.encode(&buf)))
    }

    /// 解密并校验 AAD / 认证标签；密码错误或数据被改动时返回统一的友好错误
    fn open(&self, aad: &str, nonce_b64: &str, data_b64: &str) -> Result<Vec<u8>, String> {
        let nonce_vec = B64
            .decode(nonce_b64.trim())
            .map_err(|_| "密文格式错误（nonce）".to_string())?;
        if nonce_vec.len() != NONCE_LEN {
            return Err("密文格式错误（nonce 长度）".into());
        }
        let mut nonce_bytes = [0u8; NONCE_LEN];
        nonce_bytes.copy_from_slice(&nonce_vec);
        let mut buf = B64
            .decode(data_b64.trim())
            .map_err(|_| "密文格式错误（data）".to_string())?;
        let unbound = UnboundKey::new(&AES_256_GCM, &self.key).map_err(|_| "初始化解密失败".to_string())?;
        let key = LessSafeKey::new(unbound);
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(aad.as_bytes()),
                &mut buf,
            )
            .map_err(|_| "解密失败：密码不正确或数据已损坏".to_string())?;
        Ok(plain.to_vec())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct EncEnvelope {
    format: String,
    v: u32,
    nonce: String,
    data: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct ExportEnvelope {
    format: String,
    v: u32,
    kdf: String,
    iterations: u32,
    salt: String,
    nonce: String,
    data: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct RemoteE2ee {
    enabled: bool,
    kdf: String,
    iterations: u32,
    salt: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct KeyCheck {
    nonce: String,
    data: String,
}

/// 同步目标根目录的 `info.json`：记录格式版本与加密参数（盐 / KDF 迭代次数 / 密码校验密文）
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct RemoteInfo {
    format: String,
    version: u32,
    created_by: String,
    e2ee: Option<RemoteE2ee>,
    key_check: Option<KeyCheck>,
}

fn item_aad(file: &str) -> String {
    format!("{}{}", ITEM_AAD_PREFIX, file)
}

/// 将单个同步条目序列化后加密为信封 JSON（AAD 绑定文件名，防止条目被调包）
fn encrypt_item(cipher: &Cipher, file: &str, item: &SyncItem) -> Result<String, String> {
    let plain = serde_json::to_string(item).map_err(|e| e.to_string())?;
    let (nonce, data) = cipher.seal(&item_aad(file), plain.as_bytes())?;
    let env = EncEnvelope {
        format: ENC_ITEM_FORMAT.into(),
        v: ENC_ITEM_VERSION,
        nonce,
        data,
    };
    serde_json::to_string(&env).map_err(|e| e.to_string())
}

/// 加密打包条目集合（云盘目标：一次同步只上传单个加密文件，避免逐条目多请求上传）
fn encrypt_pack(cipher: &Cipher, file: &str, items: &[SyncItem]) -> Result<String, String> {
    let plain = serde_json::to_string(items).map_err(|e| e.to_string())?;
    let (nonce, data) = cipher.seal(&item_aad(file), plain.as_bytes())?;
    let env = EncEnvelope {
        format: ENC_ITEM_FORMAT.into(),
        v: ENC_ITEM_VERSION,
        nonce,
        data,
    };
    serde_json::to_string(&env).map_err(|e| e.to_string())
}

fn decrypt_pack(cipher: &Cipher, file: &str, text: &str) -> Result<Vec<SyncItem>, String> {
    let v: Value = serde_json::from_str(text)
        .map_err(|e| format!("远端同步包 {} 格式损坏：{}", file, e))?;
    if v.get("format").and_then(|x| x.as_str()) != Some(ENC_ITEM_FORMAT) {
        return Err("同步目标中存在未加密的旧版条目：请改用新的空同步目录，或清空目标中的 items 目录后重新同步".into());
    }
    let env: EncEnvelope =
        serde_json::from_value(v).map_err(|e| format!("远端同步包 {} 密文格式损坏：{}", file, e))?;
    if env.v > ENC_ITEM_VERSION {
        return Err(format!(
            "远端同步包 {} 使用了更新版本的加密格式（v{}），请升级应用",
            file, env.v
        ));
    }
    let plain = cipher
        .open(&item_aad(file), &env.nonce, &env.data)
        .map_err(|e| format!("解密远端同步包 {} 失败：{}", file, e))?;
    let items: Vec<SyncItem> = serde_json::from_slice(&plain)
        .map_err(|e| format!("远端同步包 {} 解密后内容损坏：{}", file, e))?;
    Ok(items)
}

/// 解密远端条目信封；遇到旧版明文条目直接报错，避免把明文数据当新数据继续传播
fn decrypt_item(cipher: &Cipher, file: &str, text: &str) -> Result<Option<SyncItem>, String> {
    let v: Value = serde_json::from_str(text)
        .map_err(|e| format!("远端条目 {} 格式损坏：{}", file, e))?;
    if v.get("format").and_then(|x| x.as_str()) != Some(ENC_ITEM_FORMAT) {
        return Err(
            "同步目标中存在未加密的旧版条目：请改用新的空同步目录，或清空目标中的 items 目录后重新同步"
                .into(),
        );
    }
    let env: EncEnvelope =
        serde_json::from_value(v).map_err(|e| format!("远端条目 {} 密文格式损坏：{}", file, e))?;
    if env.v > ENC_ITEM_VERSION {
        return Err(format!(
            "远端条目 {} 使用了更新版本的加密格式（v{}），请升级应用",
            file, env.v
        ));
    }
    let plain = cipher
        .open(&item_aad(file), &env.nonce, &env.data)
        .map_err(|e| format!("解密远端条目 {} 失败：{}", file, e))?;
    let it: SyncItem = serde_json::from_slice(&plain)
        .map_err(|e| format!("远端条目 {} 解密后内容损坏：{}", file, e))?;
    Ok(Some(it))
}

// ---------------------------------------------------------------------------
// 基础工具
// ---------------------------------------------------------------------------

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 128 位 FNV 变体哈希（十六进制）：用于条目内容指纹与文件名（避免路径里的 `/ : ?` 等非法字符）
pub fn hash_str(s: &str) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for b in s.bytes() {
        h1 ^= b as u64;
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 = h2.rotate_left(5) ^ (b as u64);
        h2 = h2.wrapping_mul(0x9e37_79b1_85eb_ca87);
    }
    format!("{:016x}{:016x}", h1, h2)
}

fn local_stamp(ms: i64) -> String {
    let s = ms / 1000 + 8 * 3600;
    let days = s.div_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let secs = s.rem_euclid(86400);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        y,
        m,
        d,
        secs / 3600,
        (secs % 3600) / 60
    )
}

// ---------------------------------------------------------------------------
// 数据模型
// ---------------------------------------------------------------------------

/// 一条可同步 / 可导出的记录（Joplin 的 “item”）
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SyncItem {
    pub id: String,
    /// app / ignore / komi / fav / cookie / secret
    pub kind: String,
    pub title: String,
    /// 最后修改时间（Unix 毫秒）
    pub updated_time: i64,
    /// 墓碑：本机或远端已删除该条目
    pub deleted: bool,
    #[serde(default)]
    pub is_conflict: bool,
    #[serde(default)]
    pub payload: Value,
}

impl SyncItem {
    fn tombstone(id: &str, kind: &str, title: &str, updated_time: i64) -> Self {
        SyncItem {
            id: id.to_string(),
            kind: kind.to_string(),
            title: title.to_string(),
            updated_time,
            deleted: true,
            is_conflict: false,
            payload: Value::Null,
        }
    }
}

/// 条目内容哈希（不含 updated_time / title：它们只是元数据，真正的内容由 payload + deleted 决定）
pub fn item_hash(it: &SyncItem) -> String {
    let canon = serde_json::json!({
        "id": it.id,
        "kind": it.kind,
        "deleted": it.deleted,
        "payload": it.payload,
    });
    hash_str(&canon.to_string())
}

/// 条目在同步目标里的文件名：由条目 id 稳定哈希得到
pub fn item_file(id: &str) -> String {
    format!("{}.json", hash_str(&format!("item:{}", id)))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemState {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub file: String,
    /// 远端标记：WebDAV 的 ETag / 最后修改时间，或本地文件夹的 mtime:size
    pub marker: String,
    /// 上次同步时的内容哈希（对齐 Joplin 的 sync_time + 条目内容的等价物）
    pub hash: String,
    pub updated_time: i64,
    pub deleted: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TargetState {
    pub items: BTreeMap<String, ItemState>,
    pub last_sync_ms: i64,
    pub last_summary: String,
    /// 云盘打包同步目标当前使用的 pack 文件名（内容寻址，用于判断是否需要下载）
    #[serde(default)]
    pub pack_file: String,
}

/// 同步状态按同步目标隔离（对齐 Joplin：sync_items 以 sync_target 为作用域）
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncState {
    pub targets: BTreeMap<String, TargetState>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ConflictRecord {
    pub time_ms: i64,
    pub item_id: String,
    pub kind: String,
    pub reason: String,
    /// 本机版本（可能为 None：本地已删除、远端修改）
    pub local: Option<SyncItem>,
    /// 保留为主版本的一侧来源：remote / local
    pub kept: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Bundle {
    pub format: String,
    pub version: u32,
    pub exported_at: i64,
    pub app_version: String,
    pub items: Vec<SyncItem>,
}

#[derive(Clone, Debug, Default)]
pub struct SyncConfig {
    /// folder | webdav | pan
    pub kind: String,
    pub folder: String,
    pub url: String,
    pub user: String,
    pub pass: String,
    /// pan：云盘平台 key（quark / uc / baidu / aliyun / 123 / 139 / xunlei / chengtong / guangya）
    pub pan_platform: String,
    /// pan：网盘中存放同步数据的文件夹名（空 = 默认 ArmorySync）
    pub pan_dir: String,
    /// 导出 / 同步加密密码（AES-256-GCM）
    pub password: String,
}

/// 默认的云盘同步文件夹名
pub const DEFAULT_PAN_DIR: &str = "ArmorySync";

/// 可作为原生同步目标的云盘平台（需同时支持列目录 / 新建文件夹 / 上传 / 下载 / 删除）
pub fn pan_sync_platforms() -> &'static [(&'static str, &'static str)] {
    &[
        ("quark", "夸克网盘"),
        ("uc", "UC 网盘"),
        ("baidu", "百度网盘"),
        ("aliyun", "阿里云盘"),
        ("123", "123 云盘"),
        ("139", "移动云盘"),
        ("xunlei", "迅雷云盘"),
        ("chengtong", "城通网盘"),
        ("guangya", "光鸭云盘"),
    ]
}

/// 平台 key 是否支持作为原生同步目标
pub fn is_pan_sync_platform(key: &str) -> bool {
    let k = key.trim().to_ascii_lowercase();
    pan_sync_platforms().iter().any(|(p, _)| *p == k)
}

/// 云盘同步文件夹名：去掉首尾空白与路径分隔符，空则回退默认值
pub fn pan_dir_name(raw: &str) -> String {
    let s: String = raw
        .trim()
        .trim_matches(|c| c == '/' || c == '\\')
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || (c as u32) < 0x20 { '_' } else { c })
        .collect();
    let s = s.trim().trim_matches('.').trim().to_string();
    if s.is_empty() {
        DEFAULT_PAN_DIR.to_string()
    } else {
        s
    }
}

impl SyncConfig {
    pub fn from_settings(s: &Settings) -> Self {
        SyncConfig {
            kind: if s.sync_kind.trim().is_empty() {
                "folder".into()
            } else {
                s.sync_kind.trim().to_string()
            },
            folder: s.sync_folder.trim().to_string(),
            url: s.sync_webdav_url.trim().to_string(),
            user: s.sync_webdav_user.trim().to_string(),
            pass: s.sync_webdav_pass.clone(),
            pan_platform: s.sync_pan_platform.trim().to_ascii_lowercase(),
            pan_dir: pan_dir_name(&s.sync_pan_dir),
            password: s.sync_password.clone(),
        }
    }

    pub fn is_webdav(&self) -> bool {
        self.kind == "webdav"
    }

    pub fn is_pan(&self) -> bool {
        self.kind == "pan"
    }

    pub fn target_key(&self) -> String {
        if self.is_webdav() {
            format!(
                "webdav|{}|{}",
                self.url.trim().trim_end_matches('/').to_ascii_lowercase(),
                self.user.trim().to_ascii_lowercase()
            )
        } else if self.is_pan() {
            format!(
                "pan|{}|{}",
                self.pan_platform.trim().to_ascii_lowercase(),
                pan_dir_name(&self.pan_dir).to_ascii_lowercase()
            )
        } else {
            format!("folder|{}", expand_folder(&self.folder).to_ascii_lowercase())
        }
    }

    pub fn is_configured(&self) -> bool {
        if self.password.trim().is_empty() {
            return false;
        }
        if self.is_webdav() {
            !self.url.trim().is_empty()
        } else if self.is_pan() {
            let key = self.pan_platform.trim().to_ascii_lowercase();
            is_pan_sync_platform(&key)
                && crate::drive::platform_of_key(&key).map(crate::drive::is_logged).unwrap_or(false)
        } else {
            !self.folder.trim().is_empty()
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.password.trim().is_empty() {
            return Err("请先在「设置 → 同步与备份」中设置加密密码（备份与同步条目均加密存储）".into());
        }
        if self.is_webdav() {
            let u = self.url.trim();
            if u.is_empty() {
                return Err("请填写 WebDAV 地址".into());
            }
            if !u.starts_with("http://") && !u.starts_with("https://") {
                return Err("WebDAV 地址需以 http:// 或 https:// 开头".into());
            }
            Ok(())
        } else if self.is_pan() {
            let key = self.pan_platform.trim().to_ascii_lowercase();
            if key.is_empty() {
                return Err("请选择同步用的云盘".into());
            }
            let Some(p) = crate::drive::platform_of_key(&key).filter(|_| is_pan_sync_platform(&key)) else {
                return Err(format!("不支持将该云盘作为同步目标：{}", key));
            };
            // 后台线程首次同步时内存态可能尚未载入：先从 pan_login.json 同步主账号 Cookie
            let _ = crate::yunx::load_login();
            if !crate::drive::is_logged(p) {
                return Err(format!("请先在「账号」页登录{}，再使用云盘同步", p.label()));
            }
            Ok(())
        } else {
            if self.folder.trim().is_empty() {
                return Err("请选择同步文件夹".into());
            }
            Ok(())
        }
    }
}

fn expand_folder(raw: &str) -> String {
    let s = crate::util::expand_vars(raw.trim().trim_matches('"'));
    let mut out = s;
    while out.ends_with('\\') && out.len() > 3 {
        out.pop();
    }
    out
}

// ---------------------------------------------------------------------------
// 同步状态 / 冲突归档的读写
// ---------------------------------------------------------------------------

fn state_path() -> PathBuf {
    crate::util::appdata_dir().join("sync_state.json")
}

fn conflicts_path() -> PathBuf {
    crate::util::appdata_dir().join("sync_conflicts.json")
}

fn device_path() -> PathBuf {
    crate::util::appdata_dir().join("sync_device.txt")
}

pub fn load_state() -> SyncState {
    fs::read_to_string(state_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_state(s: &SyncState) {
    if let Ok(txt) = serde_json::to_string_pretty(s) {
        let _ = fs::write(state_path(), txt);
    }
}

fn device_id() -> String {
    let p = device_path();
    if let Ok(s) = fs::read_to_string(&p) {
        let t = s.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "device".into());
    let id = format!("{}-{}", name, &hash_str(&format!("{}-{}", name, now_ms()))[..8]);
    let _ = fs::write(&p, &id);
    id
}

fn archive_conflicts(list: &[ConflictRecord]) {
    if list.is_empty() {
        return;
    }
    let mut all: Vec<ConflictRecord> = fs::read_to_string(conflicts_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    all.extend(list.iter().cloned());
    let keep = all.len().saturating_sub(100);
    all.drain(..keep);
    if let Ok(txt) = serde_json::to_string_pretty(&all) {
        let _ = fs::write(conflicts_path(), txt);
    }
}

pub fn conflicts_file() -> PathBuf {
    conflicts_path()
}

// ---------------------------------------------------------------------------
// 本地数据 <-> SyncItem
// ---------------------------------------------------------------------------

fn read_custom() -> CustomFile {
    fs::read_to_string(crate::util::appdata_dir().join("custom.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_custom_file(cf: &CustomFile) {
    if let Ok(txt) = serde_json::to_string_pretty(cf) {
        let _ = fs::write(crate::util::appdata_dir().join("custom.json"), txt);
        mark_data_touched();
    }
}

/// 读取 pan_login.json 并完成旧版字段迁移（不触碰内存 Cookie，供后台线程安全读取）
fn read_login_raw() -> PanLogin {
    let mut l: PanLogin = fs::read_to_string(crate::util::appdata_dir().join("pan_login.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    l.migrate_legacy();
    l
}

fn cookie_cred_hash(platform: &str, cookie: &str) -> String {
    hash_str(&format!("{}|{}", platform, cookie.trim()))[..24].to_string()
}

fn cookie_item_id(platform: &str, cookie: &str) -> String {
    format!("cookie:{}:{}", platform, cookie_cred_hash(platform, cookie))
}

fn state_for_new_item(it: &SyncItem, prev: &TargetState, now: i64) -> SyncItem {
    let mut out = it.clone();
    if let Some(st) = prev.items.get(&it.id) {
        if !st.deleted && st.hash == item_hash(it) {
            out.updated_time = st.updated_time;
            return out;
        }
    }
    out.updated_time = now;
    out
}

/// GitHub / Gitee 令牌条目（写入 settings.json 的 github_token / gitee_token）
pub const SECRET_PROVIDERS: [(&str, &str); 2] = [("github", "GitHub"), ("gitee", "Gitee")];

fn secret_provider_label(provider: &str) -> Option<&'static str> {
    SECRET_PROVIDERS
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(provider.trim()))
        .map(|(_, label)| *label)
}

fn secret_title(provider: &str) -> String {
    match secret_provider_label(provider) {
        Some(label) => format!("{} 密钥", label),
        None => format!("{} 密钥", provider),
    }
}

/// 读取本机 settings.json（只读，不触发任何保存）
fn read_settings_raw() -> Settings {
    fs::read_to_string(crate::util::appdata_dir().join("settings.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn settings_token_field(provider: &str) -> Option<&'static str> {
    match provider.trim().to_ascii_lowercase().as_str() {
        "github" => Some("github_token"),
        "gitee" => Some("gitee_token"),
        _ => None,
    }
}

/// 读取 settings.json 中某个令牌字段的当前值
fn settings_json_token(field: &str) -> String {
    fs::read_to_string(crate::util::appdata_dir().join("settings.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get(field).and_then(|x| x.as_str()).map(|s| s.trim().to_string()))
        .unwrap_or_default()
}

/// 只更新 settings.json 里对应的令牌字段，保留其它设置不动。
/// 返回是否实际写入了新值。
fn set_settings_token(provider: &str, token: &str) -> bool {
    let Some(field) = settings_token_field(provider) else {
        return false;
    };
    let path = crate::util::appdata_dir().join("settings.json");
    let mut obj = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let cur = obj.get(field).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let token = token.trim();
    if cur == token {
        return false;
    }
    obj.insert(field.to_string(), Value::String(token.to_string()));
    if let Ok(txt) = serde_json::to_string_pretty(&Value::Object(obj)) {
        let _ = fs::write(&path, txt);
        return true;
    }
    false
}

/// 把本机所有可同步数据为条目表（纯函数，便于单元测试）
pub fn build_local_items(
    custom: &CustomFile,
    komi: &crate::komi::KomiFile,
    favs: &[FavItem],
    login: &PanLogin,
    settings: &Settings,
    prev: &TargetState,
    now: i64,
) -> BTreeMap<String, SyncItem> {
    let mut out = BTreeMap::new();
    // 1) 本地发现的应用（自动发现条目）：
    //    Windows 存放在 custom.json，Android 存放在 android_apps.json，
    //    同步 id 分别使用 `app:<id>` 与 `app:android:<package>`，两平台数据互相独立。
    let android = cfg!(target_os = "android");
    let custom_entries: Vec<Entry> = if android { Vec::new() } else { custom.entries.clone() };
    for e in custom_entries.iter().filter(|e| e.auto) {
        let id = format!("app:{}", e.id);
        // `synced` 是本机用于「扫描不到也不移除」的本地标记，不属于同步内容：序列化前归一化为 false
        let mut norm = e.clone();
        norm.synced = false;
        let mut it = SyncItem {
            id: id.clone(),
            kind: "app".into(),
            title: e.name.clone(),
            updated_time: 0,
            deleted: false,
            is_conflict: false,
            payload: serde_json::to_value(&norm).unwrap_or(Value::Null),
        };
        it = state_for_new_item(&it, prev, now);
        out.insert(id, it);
    }
    // 2) 被忽略的自动发现条目（不再自动加回）
    let ignored: Vec<String> = if android { Vec::new() } else { custom.ignored.clone() };
    for ig in &ignored {
        let id = format!("ignore:{}", ig.trim().to_lowercase());
        if id == "ignore:" {
            continue;
        }
        let it = SyncItem {
            id: id.clone(),
            kind: "ignore".into(),
            title: ig.clone(),
            updated_time: 0,
            deleted: false,
            is_conflict: false,
            payload: serde_json::json!({ "id": ig }),
        };
        out.insert(id.clone(), state_for_new_item(&it, prev, now));
    }
    if android {
        let af = crate::android_apps::load();
        for e in &af.entries {
            let pkg = e.package.trim();
            if pkg.is_empty() {
                continue;
            }
            let id = format!("app:android:{}", pkg);
            let norm = crate::android_apps::sync_norm(e);
            let it = SyncItem {
                id: id.clone(),
                kind: "app".into(),
                title: e.name.clone(),
                updated_time: 0,
                deleted: false,
                is_conflict: false,
                payload: serde_json::to_value(&norm).unwrap_or(Value::Null),
            };
            out.insert(id, state_for_new_item(&it, prev, now));
        }
        for ig in &af.ignored {
            let key = ig.trim();
            if key.is_empty() {
                continue;
            }
            let id = format!("ignore:android:{}", key);
            let it = SyncItem {
                id: id.clone(),
                kind: "ignore".into(),
                title: key.to_string(),
                updated_time: 0,
                deleted: false,
                is_conflict: false,
                payload: serde_json::json!({ "id": key }),
            };
            out.insert(id, state_for_new_item(&it, prev, now));
        }
    }
    // 3) Komi Store 收藏
    for r in &komi.favorites {
        let key = r.full_name.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        let id = format!("komi:{}", key);
        let it = SyncItem {
            id: id.clone(),
            kind: "komi".into(),
            title: r.full_name.clone(),
            updated_time: 0,
            deleted: false,
            is_conflict: false,
            payload: serde_json::to_value(r).unwrap_or(Value::Null),
        };
        out.insert(id.clone(), state_for_new_item(&it, prev, now));
    }
    // 4) YunX 收藏
    for f in favs {
        let url = f.url.trim();
        if url.is_empty() {
            continue;
        }
        let id = format!("fav:{}", url);
        let it = SyncItem {
            id: id.clone(),
            kind: "fav".into(),
            title: if f.title.trim().is_empty() {
                url.to_string()
            } else {
                f.title.clone()
            },
            updated_time: 0,
            deleted: false,
            is_conflict: false,
            payload: serde_json::to_value(f).unwrap_or(Value::Null),
        };
        out.insert(id.clone(), state_for_new_item(&it, prev, now));
    }
    // 5) 云盘账号 + 视频账号 Cookie
    for (platform, list) in &login.accounts {
        for a in list {
            let ck = a.cookie.trim();
            if ck.is_empty() {
                continue;
            }
            let id = cookie_item_id(platform, ck);
            let title = format!(
                "{} · {}",
                platform_label(platform),
                {
                    let n = a.display_name();
                    if n.is_empty() {
                        "账号".to_string()
                    } else {
                        n
                    }
                }
            );
            // 账号行 id 是本机生成的本地主键，不参与同步内容（否则同一账号在不同设备上的 hash 会一直不一致）
            let mut norm_acc = a.clone();
            norm_acc.id.clear();
            norm_acc.cookie = ck.to_string();
            let it = SyncItem {
                id: id.clone(),
                kind: "cookie".into(),
                title,
                updated_time: 0,
                deleted: false,
                is_conflict: false,
                payload: serde_json::json!({ "platform": platform, "account": norm_acc }),
            };
            out.entry(id).or_insert_with(|| state_for_new_item(&it, prev, now));
        }
    }
    // 6) GitHub / Gitee 密钥（只同步已填写的令牌）
    for (provider, token) in [
        ("github", settings.github_token.trim()),
        ("gitee", settings.gitee_token.trim()),
    ] {
        if token.is_empty() {
            continue;
        }
        let id = format!("secret:{}", provider);
        let it = SyncItem {
            id: id.clone(),
            kind: "secret".into(),
            title: secret_title(provider),
            updated_time: 0,
            deleted: false,
            is_conflict: false,
            payload: serde_json::json!({ "provider": provider, "token": token }),
        };
        out.insert(id, state_for_new_item(&it, prev, now));
    }
    out
}

fn platform_label(key: &str) -> String {
    match key {
        "quark" => "夸克网盘".into(),
        "uc" => "UC 网盘".into(),
        "baidu" => "百度网盘".into(),
        "123" => "123 云盘".into(),
        "115" => "115 网盘".into(),
        "xunlei" => "迅雷云盘".into(),
        "139" => "移动云盘".into(),
        "lanzou" => "蓝奏云".into(),
        "guangya" => "光鸭云盘".into(),
        "video_bilibili" => "哔哩哔哩".into(),
        "video_xhs" => "小红书".into(),
        "video_pixiv" => "Pixiv".into(),
        other => other.to_string(),
    }
}

fn collect_local_items(prev: &TargetState, now: i64) -> BTreeMap<String, SyncItem> {
    let custom = read_custom();
    let komi = crate::komi::load();
    let favs = crate::yunx::load_favs();
    let login = read_login_raw();
    let settings = read_settings_raw();
    build_local_items(&custom, &komi, &favs, &login, &settings, prev, now)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CookiePayload {
    platform: String,
    account: PanAccount,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct IgnorePayload {
    id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SecretPayload {
    provider: String,
    token: String,
}

/// 把远端 / 导入的条目应用到本地数据文件（不负责写同步状态）
pub fn apply_items(
    applies: &[SyncItem],
    deletes: &[String],
    conflicts: &[ConflictRecord],
    _now: i64,
) -> Result<(), String> {
    apply_custom_changes(applies, deletes)?;
    apply_komi_changes(applies, deletes)?;
    apply_fav_changes(applies, deletes)?;
    apply_cookie_changes(applies, deletes)?;
    apply_secret_changes(applies, deletes)?;
    archive_conflicts(conflicts);
    Ok(())
}

/// 应用 GitHub / Gitee 密钥条目：写入或清空 settings.json 中对应的令牌字段
fn apply_secret_changes(applies: &[SyncItem], deletes: &[String]) -> Result<(), String> {
    for it in applies.iter().filter(|i| !i.deleted && i.kind == "secret") {
        let p: SecretPayload = serde_json::from_value(it.payload.clone())
            .map_err(|e| format!("密钥条目 {} 无法解析：{}", it.id, e))?;
        let provider = if p.provider.trim().is_empty() {
            it.id.strip_prefix("secret:").unwrap_or("").to_string()
        } else {
            p.provider.trim().to_ascii_lowercase()
        };
        let token = p.token.replace(['\r', '\n'], " ").trim().to_string();
        if token.is_empty() || settings_token_field(&provider).is_none() {
            continue;
        }
        set_settings_token(&provider, &token);
    }
    for id in deletes {
        if let Some(provider) = id.strip_prefix("secret:") {
            set_settings_token(provider, "");
        }
    }
    Ok(())
}

fn apply_custom_changes(applies: &[SyncItem], deletes: &[String]) -> Result<(), String> {
    if cfg!(target_os = "android") {
        return apply_android_app_changes(applies, deletes);
    }
    let mut cf = read_custom();
    let mut dirty = false;
    for it in applies.iter().filter(|i| !i.deleted) {
        if it.kind == "app" {
            if is_android_app_id(&it.id) {
                continue;
            }
            let mut e: Entry = serde_json::from_value(it.payload.clone())
                .map_err(|e| format!("条目 {} 的数据无法解析：{}", it.id, e))?;
            e.custom = true;
            e.auto = true;
            e.synced = true;
            if let Some(pos) = cf.entries.iter().position(|x| x.id == e.id) {
                cf.entries[pos] = e;
            } else {
                cf.entries.push(e);
            }
            dirty = true;
        } else if it.kind == "ignore" {
            if is_android_ignore_id(&it.id) {
                continue;
            }
            let p: IgnorePayload = serde_json::from_value(it.payload.clone())
                .map_err(|e| format!("条目 {} 的数据无法解析：{}", it.id, e))?;
            let id = p.id.trim().to_string();
            if !id.is_empty() && !cf.ignored.iter().any(|x| x.eq_ignore_ascii_case(&id)) {
                cf.ignored.push(id);
                dirty = true;
            }
        }
    }
    for id in deletes {
        if id.starts_with("app:android:") || id.starts_with("ignore:android:") {
            continue;
        }
        if let Some(rest) = id.strip_prefix("app:") {
            let before = cf.entries.len();
            cf.entries.retain(|x| !(x.id == rest && x.auto));
            if cf.entries.len() != before {
                dirty = true;
            }
        } else if let Some(rest) = id.strip_prefix("ignore:") {
            let before = cf.ignored.len();
            cf.ignored.retain(|x| !x.eq_ignore_ascii_case(rest));
            if cf.ignored.len() != before {
                dirty = true;
            }
        }
    }
    // 自动发现分类：远端带来的条目可能还没有本机分类
    if dirty && cf.entries.iter().any(|e| e.auto && e.category == "auto-discovered")
        && !cf.categories.iter().any(|c| c.id == "auto-discovered")
    {
        cf.categories.push(crate::model::Category {
            id: "auto-discovered".into(),
            name: "自动发现".into(),
            icon: "自".into(),
            desc: "从 winget list 与注册表卸载项自动发现 / 同步的本机条目".into(),
        });
    }
    if dirty {
        save_custom_file(&cf);
    }
    Ok(())
}

fn is_android_app_id(id: &str) -> bool {
    id.starts_with("app:android:")
}

fn is_android_ignore_id(id: &str) -> bool {
    id.starts_with("ignore:android:")
}

/// 本机软件（app / ignore）条目是否属于其它平台：同步时各平台只看自己的命名空间，
/// 避免 Windows 与 Android 的本机应用数据互相覆盖或误删。
fn is_foreign_app_item(id: &str, kind: &str) -> bool {
    if kind != "app" && kind != "ignore" {
        return false;
    }
    let android = is_android_app_id(id) || is_android_ignore_id(id);
    if cfg!(target_os = "android") {
        !android
    } else {
        android
    }
}

fn apply_android_app_changes(applies: &[SyncItem], deletes: &[String]) -> Result<(), String> {
    for it in applies.iter().filter(|i| !i.deleted) {
        if it.kind == "app" {
            let id = it.id.as_str();
            if !is_android_app_id(id) {
                continue;
            }
            let mut e: crate::android_apps::AndroidApp = serde_json::from_value(it.payload.clone())
                .map_err(|err| format!("条目 {} 的数据无法解析：{}", it.id, err))?;
            if e.package.trim().is_empty() {
                if let Some(pkg) = id.strip_prefix("app:android:") {
                    e.package = pkg.to_string();
                }
            }
            if e.package.trim().is_empty() {
                continue;
            }
            crate::android_apps::apply_remote(&e);
        } else if it.kind == "ignore" {
            if !is_android_ignore_id(&it.id) {
                continue;
            }
            // Android 端暂不使用忽略名单，保留接口以兼容未来扩展
        }
    }
    for id in deletes {
        if let Some(rest) = id.strip_prefix("app:android:") {
            crate::android_apps::apply_remote_delete(rest);
        }
    }
    Ok(())
}

fn apply_komi_changes(applies: &[SyncItem], deletes: &[String]) -> Result<(), String> {
    let mut kf = crate::komi::load();
    let mut dirty = false;
    for it in applies.iter().filter(|i| !i.deleted && i.kind == "komi") {
        let repo: crate::komi::Repo = serde_json::from_value(it.payload.clone())
            .map_err(|e| format!("Komi 收藏 {} 无法解析：{}", it.id, e))?;
        if repo.full_name.trim().is_empty() {
            continue;
        }
        if let Some(pos) = kf
            .favorites
            .iter()
            .position(|r| r.full_name.eq_ignore_ascii_case(&repo.full_name))
        {
            kf.favorites[pos] = repo;
        } else {
            kf.favorites.insert(0, repo);
        }
        dirty = true;
    }
    for id in deletes {
        if let Some(rest) = id.strip_prefix("komi:") {
            let before = kf.favorites.len();
            kf.favorites
                .retain(|r| !r.full_name.eq_ignore_ascii_case(rest));
            if kf.favorites.len() != before {
                dirty = true;
            }
        }
    }
    if dirty {
        crate::komi::save(&kf);
    }
    Ok(())
}

fn apply_fav_changes(applies: &[SyncItem], deletes: &[String]) -> Result<(), String> {
    let mut favs = crate::yunx::load_favs();
    let mut dirty = false;
    for it in applies.iter().filter(|i| !i.deleted && i.kind == "fav") {
        let f: FavItem = serde_json::from_value(it.payload.clone())
            .map_err(|e| format!("YunX 收藏 {} 无法解析：{}", it.id, e))?;
        if f.url.trim().is_empty() {
            continue;
        }
        if let Some(pos) = favs.iter().position(|x| x.url == f.url) {
            favs[pos] = f;
        } else {
            favs.insert(0, f);
        }
        dirty = true;
    }
    for id in deletes {
        if let Some(rest) = id.strip_prefix("fav:") {
            let before = favs.len();
            favs.retain(|f| f.url != rest);
            if favs.len() != before {
                dirty = true;
            }
        }
    }
    if dirty {
        crate::yunx::save_favs(&favs);
    }
    Ok(())
}

/// 把同步 / 导入的账号信息合并进本地已有账号行（已确认指向同一账号）。
/// 返回是否有字段发生变化：Cookie 取登录时间较新的那份，其余展示字段以同步内容为准（空值不覆盖本地已有值）。
fn merge_cookie_account(ex: &mut PanAccount, acct: &PanAccount) -> bool {
    let mut changed = false;
    if !acct.nickname.trim().is_empty() && ex.nickname != acct.nickname {
        ex.nickname = acct.nickname.clone();
        changed = true;
    }
    if ex.remark != acct.remark {
        ex.remark = acct.remark.clone();
        changed = true;
    }
    if !acct.account.trim().is_empty() && ex.account != acct.account {
        ex.account = acct.account.clone();
        changed = true;
    }
    if acct.login_at > ex.login_at {
        if ex.cookie != acct.cookie {
            ex.cookie = acct.cookie.clone();
            changed = true;
        }
        if ex.login_at != acct.login_at {
            ex.login_at = acct.login_at;
            changed = true;
        }
        if !acct.via.is_empty() && ex.via != acct.via {
            ex.via = acct.via.clone();
            changed = true;
        }
    }
    changed
}

fn apply_cookie_changes(applies: &[SyncItem], deletes: &[String]) -> Result<(), String> {
    let mut login = read_login_raw();
    let mut dirty = false;
    for it in applies.iter().filter(|i| !i.deleted && i.kind == "cookie") {
        let p: CookiePayload = serde_json::from_value(it.payload.clone())
            .map_err(|e| format!("Cookie 条目 {} 无法解析：{}", it.id, e))?;
        let platform = p.platform.trim().to_string();
        let mut acct = p.account;
        acct.cookie = acct.cookie.replace(['\r', '\n'], " ").trim().to_string();
        if platform.is_empty() || acct.cookie.is_empty() {
            continue;
        }
        let list = login.accounts.entry(platform.clone()).or_default();
        // 同一账号在不同设备上可能持有不同的会话 Cookie：按账号身份匹配并合并，不能只比 Cookie 完全相同
        if let Some(pos) = list.iter().position(|a| crate::yunx::account_matches(a, &acct)) {
            if merge_cookie_account(&mut list[pos], &acct) {
                dirty = true;
            }
        } else {
            let mut id = acct.id.trim().to_string();
            if id.is_empty() || list.iter().any(|a| a.id == id) {
                id = format!(
                    "{}-{}",
                    platform,
                    &cookie_cred_hash(&platform, &acct.cookie)[..10]
                );
            }
            let mut used = id.clone();
            let mut n = 1;
            while list.iter().any(|a| a.id == used) {
                used = format!("{}-{}", id, n);
                n += 1;
            }
            acct.id = used.clone();
            list.push(acct);
            let primary_ok = login
                .primary
                .get(&platform)
                .map(|pid| list.iter().any(|a| a.id == *pid))
                .unwrap_or(false);
            if !primary_ok {
                login.primary.insert(platform.clone(), used);
            }
            dirty = true;
        }
    }
    for id in deletes {
        if let Some(rest) = id.strip_prefix("cookie:") {
            let Some((platform, h)) = rest.rsplit_once(':') else {
                continue;
            };
            if let Some(list) = login.accounts.get_mut(platform) {
                let before = list.len();
                list.retain(|a| cookie_cred_hash(platform, &a.cookie) != h);
                if list.len() != before {
                    dirty = true;
                    let pid = login.primary.get(platform).cloned().unwrap_or_default();
                    let still_ok = list.iter().any(|a| a.id == pid);
                    if list.is_empty() {
                        login.accounts.remove(platform);
                        login.primary.remove(platform);
                    } else if !still_ok {
                        let first = list[0].id.clone();
                        login.primary.insert(platform.to_string(), first);
                    }
                }
            }
        }
    }
    if dirty {
        crate::yunx::save_login(&login);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 同步计划（纯逻辑，对齐 Joplin 的三方比较：base / local / remote）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct RemoteEntry {
    pub item: SyncItem,
    pub hash: String,
    pub marker: String,
}

#[derive(Clone, Debug)]
pub struct NextState {
    pub hash: String,
    pub deleted: bool,
    pub updated_time: i64,
    pub kind: String,
    pub title: String,
}

#[derive(Clone, Debug)]
pub struct Resolution {
    pub id: String,
    pub upload: Option<SyncItem>,
    /// 远端当前有效版本：需要应用到本地
    pub apply: Option<SyncItem>,
    pub delete_local: bool,
    pub conflict: Option<ConflictRecord>,
    /// 同步完成后应记录的状态；None = 移除状态（远端文件已不存在）
    pub next: Option<NextState>,
    /// 已知的远端标记（未上传时使用）
    pub marker: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SyncPlan {
    pub resolutions: Vec<Resolution>,
    pub conflicts: Vec<ConflictRecord>,
    pub push_active: usize,
    pub push_deleted: usize,
    pub pull_active: usize,
    pub delete_local: usize,
}

fn seed_from_item(it: &SyncItem) -> NextState {
    NextState {
        hash: item_hash(it),
        deleted: it.deleted,
        updated_time: it.updated_time,
        kind: it.kind.clone(),
        title: it.title.clone(),
    }
}

fn seed_from_remote(re: &RemoteEntry) -> NextState {
    NextState {
        hash: re.hash.clone(),
        deleted: re.item.deleted,
        updated_time: re.item.updated_time,
        kind: re.item.kind.clone(),
        title: re.item.title.clone(),
    }
}

fn seed_from_state(st: &ItemState) -> NextState {
    NextState {
        hash: st.hash.clone(),
        deleted: st.deleted,
        updated_time: st.updated_time,
        kind: st.kind.clone(),
        title: st.title.clone(),
    }
}

pub fn plan_sync(
    local: &BTreeMap<String, SyncItem>,
    state: &TargetState,
    remote: &BTreeMap<String, RemoteEntry>,
    now: i64,
) -> SyncPlan {
    let mut ids: BTreeSet<String> = BTreeSet::new();
    ids.extend(local.keys().cloned());
    ids.extend(remote.keys().cloned());
    ids.extend(state.items.keys().cloned());

    let mut plan = SyncPlan::default();
    for id in ids {
        let l = local.get(&id);
        let re = remote.get(&id);
        let st = state.items.get(&id);

        let base: Option<String> = st.map(|s| {
            if s.deleted {
                "D".to_string()
            } else {
                s.hash.clone()
            }
        });
        let lr: Option<String> = match l {
            Some(it) => Some(item_hash(it)),
            None => {
                if st.is_some() {
                    Some("D".into())
                } else {
                    None
                }
            }
        };
        let rr: Option<String> = match re {
            Some(r) => Some(if r.item.deleted {
                "D".into()
            } else {
                r.hash.clone()
            }),
            None => {
                if st.is_some() {
                    Some("D".into())
                } else {
                    None
                }
            }
        };

        let mut res = Resolution {
            id: id.clone(),
            upload: None,
            apply: None,
            delete_local: false,
            conflict: None,
            next: None,
            marker: re.map(|r| r.marker.clone()),
        };
        let mut set_conflict = |plan: &mut SyncPlan, res: &mut Resolution, reason: &str, kept: &str| {
            let rec = ConflictRecord {
                time_ms: now,
                item_id: id.clone(),
                kind: l
                    .map(|x| x.kind.clone())
                    .or_else(|| re.map(|x| x.item.kind.clone()))
                    .or_else(|| st.map(|x| x.kind.clone()))
                    .unwrap_or_default(),
                reason: reason.into(),
                local: l.cloned(),
                kept: kept.into(),
            };
            plan.conflicts.push(rec.clone());
            res.conflict = Some(rec);
        };

        if st.is_none() {
            // 从未同步过：没有 base
            match (l, re) {
                (None, None) => continue,
                (None, Some(r)) => {
                    if r.item.deleted {
                        // 新的墓碑：无需记录，也无需写入本地
                        continue;
                    }
                    res.apply = Some(r.item.clone());
                    res.next = Some(seed_from_remote(r));
                    plan.pull_active += 1;
                }
                (Some(lit), None) => {
                    res.upload = Some(lit.clone());
                    res.next = Some(seed_from_item(lit));
                    plan.push_active += 1;
                }
                (Some(lit), Some(r)) => {
                    if r.item.deleted {
                        // 远端墓碑 vs 本机存在：保留本机数据（不丢数据）
                        res.upload = Some(lit.clone());
                        res.next = Some(seed_from_item(lit));
                        plan.push_active += 1;
                    } else if item_hash(lit) == r.hash {
                        res.next = Some(seed_from_remote(r));
                    } else {
                        // 两端各自新建了同一条目且内容不同：远端为主，本机版本归档
                        res.apply = Some(r.item.clone());
                        res.next = Some(seed_from_remote(r));
                        plan.pull_active += 1;
                        set_conflict(&mut plan, &mut res, "两端都新建了同一条目且内容不同，已保留远端版本并归档本机版本", "remote");
                    }
                }
            }
        } else {
            let base_s = base.clone().unwrap_or_default();
            let local_changed = lr.as_deref() != Some(base_s.as_str());
            let remote_changed = rr.as_deref() != Some(base_s.as_str());
            match (local_changed, remote_changed) {
                (false, false) => {
                    res.next = st.map(seed_from_state);
                    if let Some(r) = re {
                        if !r.item.deleted && l.is_some() {
                            // 内容哈希相同，使用同样的哈希记录即可
                        }
                    }
                }
                (true, false) => {
                    if let Some(lit) = l {
                        res.upload = Some(lit.clone());
                        res.next = Some(seed_from_item(lit));
                        plan.push_active += 1;
                    } else if let Some(stt) = st {
                        let tomb = SyncItem::tombstone(&id, &stt.kind, &stt.title, now);
                        res.upload = Some(tomb.clone());
                        res.next = Some(seed_from_item(&tomb));
                        plan.push_deleted += 1;
                    }
                }
                (false, true) => match re {
                    Some(r) if r.item.deleted => {
                        if l.is_some() {
                            res.delete_local = true;
                            plan.delete_local += 1;
                        }
                        res.next = Some(seed_from_remote(r));
                    }
                    Some(r) => {
                        res.apply = Some(r.item.clone());
                        res.next = Some(seed_from_remote(r));
                        plan.pull_active += 1;
                    }
                    None => {
                        // 远端文件不存在（被外部删除）：本机未改，跟随删除
                        if l.is_some() {
                            res.delete_local = true;
                            plan.delete_local += 1;
                        }
                        res.next = None;
                    }
                },
                (true, true) => {
                    let both_active = l.is_some() && re.map(|r| !r.item.deleted).unwrap_or(false);
                    if both_active {
                        let lit = l.unwrap();
                        let r = re.unwrap();
                        if item_hash(lit) == r.hash {
                            res.next = Some(seed_from_remote(r));
                        } else {
                            // 两边都修改：远端为主、写入本地；本机版本归档（对齐 Joplin 的冲突副本，但不破坏本模块的唯一键）
                            res.apply = Some(r.item.clone());
                            res.next = Some(seed_from_remote(r));
                            plan.pull_active += 1;
                            set_conflict(&mut plan, &mut res, "两端都修改了同一条目，已保留远端版本并归档本机版本", "remote");
                        }
                    } else if l.is_some() && (re.is_none() || re.map(|r| r.item.deleted).unwrap_or(false)) {
                        // 本机有修改，远端被删除 / 文件丢失：保留本机修改并重新上传
                        let lit = l.unwrap();
                        res.upload = Some(lit.clone());
                        res.next = Some(seed_from_item(lit));
                        plan.push_active += 1;
                        set_conflict(&mut plan, &mut res, "远端已删除但本机仍有修改，已保留本机修改并重新上传", "local");
                    } else if l.is_none() && re.map(|r| !r.item.deleted).unwrap_or(false) {
                        // 本机已删除，远端有修改：保留远端修改（不丢数据）
                        let r = re.unwrap();
                        res.apply = Some(r.item.clone());
                        res.next = Some(seed_from_remote(r));
                        plan.pull_active += 1;
                        set_conflict(&mut plan, &mut res, "本机已删除但远端仍有修改，已恢复远端版本", "remote");
                    } else if let Some(r) = re {
                        // 两边都是墓碑
                        res.next = Some(seed_from_remote(r));
                    } else {
                        // 两边都已删除
                        res.next = None;
                    }
                }
            }
        }

        // 根据最终动作设置墓碑上传的 next.hash（由 upload 内容计算）
        if let Some(up) = &res.upload {
            res.next = Some(seed_from_item(up));
        }
        if res.upload.is_none() && res.apply.is_none() && !res.delete_local && res.next.is_none() && st.is_some() {
            // 两边都删除 / 远端文件消失：保持移除状态
        }
        plan.resolutions.push(res);
    }
    plan
}

// ---------------------------------------------------------------------------
// 同步目标：本地文件夹 / WebDAV
// ---------------------------------------------------------------------------

struct WebDavRemote {
    base: String,
    user: String,
    pass: String,
    agent: ureq::Agent,
}

impl WebDavRemote {
    fn new(url: &str, user: &str, pass: &str) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(30))
            .timeout_write(Duration::from_secs(30))
            .user_agent("Armory-Sync/1.0")
            .build();
        WebDavRemote {
            base: url.trim().trim_end_matches('/').to_string(),
            user: user.trim().to_string(),
            pass: pass.to_string(),
            agent,
        }
    }

    fn auth(&self) -> String {
        format!(
            "Basic {}",
            b64_encode(format!("{}:{}", self.user, self.pass).as_bytes())
        )
    }

    fn url(&self, rel: &str) -> String {
        format!("{}/{}", self.base, rel.trim_start_matches('/'))
    }

    fn req(&self, method: &str, url: &str) -> ureq::Request {
        self.agent
            .request(method, url)
            .set("Authorization", &self.auth())
    }

    fn status_err(&self, what: &str, e: ureq::Error) -> String {
        match e {
            ureq::Error::Status(code, resp) => {
                let body: String = resp.into_string().unwrap_or_default();
                let snippet: String = body.chars().take(120).collect();
                if code == 401 || code == 403 {
                    format!("{}：HTTP {}（账号或应用密码不正确 / 无权限）", what, code)
                } else if code == 404 {
                    format!("{}：HTTP 404（路径不存在）", what)
                } else if code == 405 {
                    format!(
                        "{}：HTTP 405（目标不支持该操作，请确认同步文件夹已存在且有写入权限）",
                        what
                    )
                } else if snippet.trim().is_empty() {
                    format!("{}：HTTP {}", what, code)
                } else {
                    format!("{}：HTTP {} {}", what, code, snippet.trim())
                }
            }
            other => format!("{}：网络请求失败（{}）", what, other),
        }
    }

    fn mkcol(&self, rel: &str) -> Result<(), String> {
        let url = self.collection_url(rel);
        match self.req("MKCOL", &url).call() {
            Ok(_) => Ok(()),
            // 405：集合通常已存在；301/302：部分服务器对已存在集合重定向，稍后统一用 PROPFIND 校验
            Err(ureq::Error::Status(c, _)) if c == 405 || c == 301 || c == 302 => Ok(()),
            Err(ureq::Error::Status(409, _)) => Err(format!(
                "无法创建目录 {}：上级目录不存在，请先在网盘中新建该文件夹",
                url
            )),
            Err(e) => Err(self.status_err("创建 WebDAV 目录", e)),
        }
    }

    fn collection_url(&self, rel: &str) -> String {
        let mut u = self.url(rel);
        if !u.ends_with('/') {
            u.push('/');
        }
        u
    }

    /// 用 PROPFIND Depth 0 确认集合（目录）确实存在；有些服务器（如 NAS 共享根目录）会拒绝在根下新建顶层目录
    fn collection_exists(&self, rel: &str) -> Result<bool, String> {
        let url = self.collection_url(rel);
        let body = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/></d:prop></d:propfind>"#;
        match self
            .req("PROPFIND", &url)
            .set("Depth", "0")
            .set("Content-Type", "application/xml; charset=utf-8")
            .send_string(body)
        {
            Ok(_) => Ok(true),
            Err(ureq::Error::Status(404, _)) => Ok(false),
            // 极简服务器可能未实现 PROPFIND：无法确认时按存在处理，避免误报
            Err(ureq::Error::Status(405, _)) | Err(ureq::Error::Status(501, _)) => Ok(true),
            Err(e) => Err(self.status_err("检查 WebDAV 目录", e)),
        }
    }

    fn ensure_layout(&self) -> Result<(), String> {
        self.mkcol("")?;
        if !self.collection_exists("")? {
            return Err(format!(
                "同步目录不存在且服务器拒绝创建 {}：请先在网盘中手动新建该文件夹，或者把地址改到已有文件夹下的子目录（例如 .../joplin/armory）",
                self.collection_url("")
            ));
        }
        self.mkcol("items")?;
        if !self.collection_exists("items")? {
            return Err(format!(
                "无法创建同步子目录 {}：请检查该目录是否有写入权限",
                self.collection_url("items")
            ));
        }
        Ok(())
    }

    fn read_info(&self) -> Result<Option<RemoteInfo>, String> {
        let url = self.url("info.json");
        match self.req("GET", &url).call() {
            Ok(resp) => {
                let text = resp.into_string().map_err(|e| format!("读取同步信息失败：{}", e))?;
                let info: RemoteInfo = serde_json::from_str(&text)
                    .map_err(|e| format!("远端 info.json 格式损坏：{}", e))?;
                Ok(Some(info))
            }
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(e) => Err(self.status_err("读取 WebDAV info.json", e)),
        }
    }

    fn write_info(&self, info: &RemoteInfo) -> Result<(), String> {
        let url = self.url("info.json");
        let body = serde_json::to_string_pretty(info).map_err(|e| e.to_string())?;
        match self
            .req("PUT", &url)
            .set("Content-Type", "application/json")
            .send_string(&body)
        {
            Ok(_) => Ok(()),
            Err(e) => Err(self.status_err("写入 WebDAV 同步信息", e)),
        }
    }

    fn list_items(&self) -> Result<HashMap<String, String>, String> {
        let url = format!("{}/items/", self.base);
        let body = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:getetag/><d:getlastmodified/><d:getcontentlength/></d:prop></d:propfind>"#;
        let resp = self
            .req("PROPFIND", &url)
            .set("Depth", "1")
            .set("Content-Type", "application/xml; charset=utf-8")
            .send_string(body);
        let resp = match resp {
            Ok(r) => r,
            Err(ureq::Error::Status(404, _)) => return Ok(HashMap::new()),
            Err(e) => return Err(self.status_err("读取 WebDAV 目录列表", e)),
        };
        let xml = resp.into_string().map_err(|e| format!("读取 WebDAV 列表失败：{}", e))?;
        let mut out = HashMap::new();
        for (href, marker) in parse_propfind(&xml) {
            let h = href.trim();
            if h.is_empty() || h.ends_with('/') {
                continue;
            }
            let fname = h.rsplit('/').next().unwrap_or("").to_string();
            if !fname.ends_with(".json") || fname == "info.json" {
                continue;
            }
            out.insert(fname, marker);
        }
        Ok(out)
    }

    fn get_item(&self, file: &str, cipher: &Cipher) -> Result<Option<SyncItem>, String> {
        let url = self.url(&format!("items/{}", file));
        match self.req("GET", &url).call() {
            Ok(resp) => {
                let text = resp.into_string().map_err(|e| format!("读取远端条目失败：{}", e))?;
                decrypt_item(cipher, file, &text)
            }
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(e) => Err(self.status_err("下载远端条目", e)),
        }
    }

    fn put_item(&self, file: &str, item: &SyncItem, cipher: &Cipher) -> Result<String, String> {
        let url = self.url(&format!("items/{}", file));
        let body = encrypt_item(cipher, file, item)?;
        match self
            .req("PUT", &url)
            .set("Content-Type", "application/json")
            .send_string(&body)
        {
            Ok(resp) => {
                let etag = resp.header("etag").unwrap_or("").trim().trim_matches('"').to_string();
                if !etag.is_empty() {
                    Ok(format!("e:{}", etag))
                } else {
                    Ok(String::new())
                }
            }
            Err(e) => Err(self.status_err("上传条目到 WebDAV", e)),
        }
    }

    fn delete_file(&self, rel: &str) -> Result<(), String> {
        let url = self.url(rel);
        match self.req("DELETE", &url).call() {
            Ok(_) => Ok(()),
            Err(ureq::Error::Status(404, _)) => Ok(()),
            Err(e) => Err(self.status_err("删除 WebDAV 文件", e)),
        }
    }
}

fn b64_encode(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(T[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(T[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// 解析 WebDAV PROPFIND 的 207 多状态响应，返回 (href, 标记)
fn parse_propfind(xml: &str) -> Vec<(String, String)> {
    let lower = xml.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(open) = find_tag(&lower, "response", pos, false) {
        let body_start = match lower[open..].find('>') {
            Some(i) => open + i + 1,
            None => break,
        };
        let close = find_tag(&lower, "response", body_start, true).unwrap_or(lower.len());
        let block = &xml[body_start..close.min(xml.len())];
        let href = extract_tag_text(block, "href").unwrap_or_default();
        let etag = extract_tag_text(block, "getetag").unwrap_or_default();
        let lm = extract_tag_text(block, "getlastmodified").unwrap_or_default();
        let len = extract_tag_text(block, "getcontentlength").unwrap_or_default();
        let marker = if !etag.trim().is_empty() {
            format!("e:{}", etag.trim().trim_matches('"'))
        } else if !lm.trim().is_empty() {
            format!("t:{}|{}", lm.trim(), len.trim())
        } else {
            String::new()
        };
        out.push((href, marker));
        pos = close + 1;
        if pos >= lower.len() {
            break;
        }
    }
    out
}

fn find_tag(lower: &str, name: &str, from: usize, closing: bool) -> Option<usize> {
    let bytes = lower.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        let rel = lower[i..].find('<')?;
        let p = i + rel;
        let mut j = p + 1;
        if j >= bytes.len() {
            return None;
        }
        let is_close = bytes[j] == b'/';
        if is_close {
            if !closing {
                i = j + 1;
                continue;
            }
            j += 1;
        } else {
            if closing {
                i = j;
                continue;
            }
            if bytes[j] == b'!' || bytes[j] == b'?' {
                i = j + 1;
                continue;
            }
        }
        let start = j;
        while j < bytes.len()
            && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b':' || bytes[j] == b'_' || bytes[j] == b'-')
        {
            j += 1;
        }
        let tag = &lower[start..j];
        let local = tag.rsplit(':').next().unwrap_or(tag);
        if local == name
            && (j >= bytes.len() || matches!(bytes[j], b'>' | b' ' | b'\t' | b'\r' | b'\n' | b'/'))
        {
            return Some(p);
        }
        i = j.max(p + 1);
    }
    None
}

fn extract_tag_text(block: &str, name: &str) -> Option<String> {
    let lower = block.to_ascii_lowercase();
    let open = find_tag(&lower, name, 0, false)?;
    let gt = lower[open..].find('>')? + open;
    if lower[open..gt].trim_end().ends_with('/') {
        return Some(String::new());
    }
    let close = find_tag(&lower, name, gt + 1, true).unwrap_or(lower.len());
    let start = gt + 1;
    let end = if close > start {
        block[start..close].rfind('<').map(|i| start + i).unwrap_or(close)
    } else {
        start
    };
    Some(block[start..end.min(block.len())].trim().to_string())
}

struct FolderRemote {
    root: PathBuf,
}

impl FolderRemote {
    fn new(folder: &str) -> Self {
        FolderRemote {
            root: PathBuf::from(expand_folder(folder)),
        }
    }

    fn items_dir(&self) -> PathBuf {
        self.root.join("items")
    }

    fn ensure_layout(&self) -> Result<(), String> {
        fs::create_dir_all(self.items_dir())
            .map_err(|e| format!("无法创建同步文件夹 {}：{}", self.items_dir().display(), e))
    }

    fn read_info(&self) -> Result<Option<RemoteInfo>, String> {
        let p = self.root.join("info.json");
        match fs::read_to_string(&p) {
            Ok(s) => {
                let info: RemoteInfo = serde_json::from_str(&s)
                    .map_err(|e| format!("同步目录 info.json 格式损坏：{}", e))?;
                Ok(Some(info))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("读取同步目录 info.json 失败：{}", e)),
        }
    }

    fn write_info(&self, info: &RemoteInfo) -> Result<(), String> {
        let p = self.root.join("info.json");
        let body = serde_json::to_string_pretty(info).map_err(|e| e.to_string())?;
        fs::write(&p, body).map_err(|e| format!("写入同步目录 info.json 失败：{}", e))
    }

    fn list_items(&self) -> Result<HashMap<String, String>, String> {
        let dir = self.items_dir();
        let mut out = HashMap::new();
        let rd = match fs::read_dir(&dir) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(format!("无法读取同步文件夹：{}", e)),
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !name.ends_with(".json") {
                continue;
            }
            let marker = match fs::read_to_string(&path) {
                // 文件夹目标直接以内容哈希作为标记：比 mtime + 大小更可靠（同一毫秒内同大小修改也能识别）
                Ok(s) => format!("c:{}", hash_str(&s)),
                Err(_) => continue,
            };
            out.insert(name.to_string(), marker);
        }
        Ok(out)
    }

    fn marker_of(&self, file: &str) -> String {
        let p = self.items_dir().join(file);
        match fs::read_to_string(&p) {
            Ok(s) => format!("c:{}", hash_str(&s)),
            Err(_) => String::new(),
        }
    }

    fn get_item(&self, file: &str, cipher: &Cipher) -> Result<Option<SyncItem>, String> {
        let p = self.items_dir().join(file);
        match fs::read_to_string(&p) {
            Ok(s) => decrypt_item(cipher, file, &s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("读取远端条目 {} 失败：{}", file, e)),
        }
    }

    fn put_item(&self, file: &str, item: &SyncItem, cipher: &Cipher) -> Result<String, String> {
        let dir = self.items_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("无法创建同步目录：{}", e))?;
        let p = dir.join(file);
        let tmp = dir.join(format!("{}.tmp", file));
        let body = encrypt_item(cipher, file, item)?;
        fs::write(&tmp, body).map_err(|e| format!("写入同步目录失败：{}", e))?;
        if p.exists() {
            let _ = fs::remove_file(&p);
        }
        fs::rename(&tmp, &p).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("写入同步目录失败：{}", e)
        })?;
        Ok(self.marker_of(file))
    }

    fn delete_file(&self, rel: &str) -> Result<(), String> {
        let p = self.root.join(rel);
        match fs::remove_file(&p) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("删除同步文件失败：{}", e)),
        }
    }
}

// ---------------------------------------------------------------------------
// 云盘同步目标：复用 drive 模块的网盘接口，把已登录云盘当同步盘用
// ---------------------------------------------------------------------------

/// 云盘同步所需的最小操作集：真实实现走 drive 模块，测试用内存后端
trait PanBackend: Send + Sync {
    fn list(&self, dir: &str) -> Result<Vec<crate::drive::Entry>, String>;
    fn mkdir(&self, parent: &str, name: &str) -> Result<(), String>;
    fn upload(&self, dir: &str, local: &Path, name: &str) -> Result<(), String>;
    fn download(&self, e: &crate::drive::Entry) -> Result<Vec<u8>, String>;
    fn delete(&self, e: &crate::drive::Entry) -> Result<(), String>;
}

/// 走 `crate::drive` 的真实云盘后端（使用账号页该平台的主账号登录态）
#[derive(Clone)]
struct DrivePanBackend {
    platform: crate::yunx::Platform,
}

impl PanBackend for DrivePanBackend {
    fn list(&self, dir: &str) -> Result<Vec<crate::drive::Entry>, String> {
        crate::drive::drive_list(self.platform, dir)
    }

    fn mkdir(&self, parent: &str, name: &str) -> Result<(), String> {
        crate::drive::drive_mkdir(self.platform, parent, name)
    }

    fn upload(&self, dir: &str, local: &Path, name: &str) -> Result<(), String> {
        crate::drive::drive_upload(self.platform, dir, local, name, &mut |_| {}, &|| false)
    }

    fn download(&self, e: &crate::drive::Entry) -> Result<Vec<u8>, String> {
        let spec = crate::drive::drive_download(self.platform, e)?;
        let agent = crate::download::new_agent();
        let resp = crate::download::get_with(&agent, &spec.url, &spec.headers)
            .call()
            .map_err(|x| format!("下载云盘同步文件「{}」失败：{}", e.name, x))?;
        use std::io::Read;
        let mut buf = Vec::new();
        resp.into_reader()
            .read_to_end(&mut buf)
            .map_err(|x| format!("读取云盘同步文件「{}」失败：{}", e.name, x))?;
        Ok(buf)
    }

    fn delete(&self, e: &crate::drive::Entry) -> Result<(), String> {
        crate::drive::drive_delete(self.platform, e)
    }
}

/// 云盘里已解析出的目录 id
#[derive(Clone, Debug, Default)]
struct PanDirs {
    root_id: String,
    items_id: String,
}

/// 云盘同步锁文件名（不用点开头，避免部分网盘过滤隐藏文件）
const PAN_LOCK_FILE: &str = "armory-sync.lock";

/// 远端条目标记：文件 id + 大小 + 修改时间（重新上传后 id 变化，标记随之变化）
fn pan_marker(e: &crate::drive::Entry) -> String {
    format!("p:{}|{}|{}", e.id, e.size, e.mtime)
}

/// 上传用临时文件（云端上传接口需要本地文件路径；并发上传时保证唯一）
fn pan_tmp_path(name: &str) -> Result<PathBuf, String> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = crate::util::appdata_dir().join("sync_tmp");
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建同步临时目录：{}", e))?;
    let safe: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(dir.join(format!("{}-{}-{}-{}", now_ms(), std::process::id(), seq, safe)))
}

struct PanRemote {
    backend: std::sync::Arc<dyn PanBackend>,
    label: String,
    root_name: String,
    dirs: std::cell::RefCell<PanDirs>,
    /// 云盘根目录的目录列表（仅用于定位同步文件夹，避免重复 list 根目录）
    root_listing: std::cell::RefCell<HashMap<String, crate::drive::Entry>>,
    root_entries: std::cell::RefCell<HashMap<String, crate::drive::Entry>>,
    item_entries: std::cell::RefCell<HashMap<String, crate::drive::Entry>>,
}

impl PanRemote {
    fn new(platform_key: &str, dir: &str) -> Result<Self, String> {
        let key = platform_key.trim().to_ascii_lowercase();
        let Some(p) = crate::drive::platform_of_key(&key).filter(|_| is_pan_sync_platform(&key)) else {
            return Err(if key.is_empty() {
                "请选择同步用的云盘".into()
            } else {
                format!("不支持将该云盘作为同步目标：{}", key)
            });
        };
        // 同步可能在后台线程执行：先把 pan_login.json 里的主账号 Cookie 载入内存态
        let _ = crate::yunx::load_login();
        Ok(PanRemote::with_backend(
            std::sync::Arc::new(DrivePanBackend { platform: p }),
            p.label(),
            dir,
        ))
    }

    fn with_backend(backend: std::sync::Arc<dyn PanBackend>, label: &str, dir: &str) -> Self {
        PanRemote {
            backend,
            label: label.to_string(),
            root_name: pan_dir_name(dir),
            dirs: Default::default(),
            root_listing: Default::default(),
            root_entries: Default::default(),
            item_entries: Default::default(),
        }
    }

    fn ensure_layout(&self) -> Result<(), String> {
        if !self.dirs.borrow().items_id.is_empty() {
            return Ok(());
        }
        let root_id = self.ensure_dir("", &self.root_name)?;
        let items_id = self.ensure_dir(&root_id, "items")?;
        *self.dirs.borrow_mut() = PanDirs {
            root_id,
            items_id,
        };
        self.refresh_root()?;
        self.refresh_items()?;
        Ok(())
    }

    /// 在 `parent` 下找名为 `name` 的目录，没有则创建；返回目录 id（百度为路径）
    fn ensure_dir(&self, parent: &str, name: &str) -> Result<String, String> {
        let list = if parent.is_empty() {
            let l = self.backend.list("")?;
            *self.root_listing.borrow_mut() = l
                .iter()
                .filter(|e| e.is_dir)
                .map(|e| (e.name.clone(), e.clone()))
                .collect();
            l
        } else {
            let l = self.backend.list(parent)?;
            // parent 为同步根目录时，这份列表可直接缓存为 root_entries，省去后续重复 list
            if !self.dirs.borrow().root_id.is_empty() && parent == self.dirs.borrow().root_id {
                *self.root_entries.borrow_mut() = l
                    .iter()
                    .filter(|e| !e.is_dir)
                    .map(|e| (e.name.clone(), e.clone()))
                    .collect();
            }
            l
        };
        if let Some(e) = list.iter().find(|e| e.is_dir && e.name == name) {
            return Ok(e.id.clone());
        }
        if let Err(e) = self.backend.mkdir(parent, name) {
            // 创建失败时可能是同名目录已存在（并发 / 平台返回重名错误）：回读确认
            let again = self.backend.list(parent).unwrap_or_default();
            if let Some(d) = again.iter().find(|e| e.is_dir && e.name == name) {
                return Ok(d.id.clone());
            }
            return Err(e);
        }
        let list = self.backend.list(parent)?;
        list.iter()
            .find(|e| e.is_dir && e.name == name)
            .map(|e| e.id.clone())
            .ok_or_else(|| format!("在{}创建目录「{}」后未找到，请稍后重试", self.label, name))
    }

    fn refresh_root(&self) -> Result<HashMap<String, crate::drive::Entry>, String> {
        let root_id = self.dirs.borrow().root_id.clone();
        if root_id.is_empty() {
            return Err("云盘同步目录尚未初始化".into());
        }
        let list = self.backend.list(&root_id)?;
        let map: HashMap<String, crate::drive::Entry> = list
            .into_iter()
            .filter(|e| !e.is_dir)
            .map(|e| (e.name.clone(), e))
            .collect();
        *self.root_entries.borrow_mut() = map.clone();
        Ok(map)
    }

    fn refresh_items(&self) -> Result<HashMap<String, crate::drive::Entry>, String> {
        let items_id = self.dirs.borrow().items_id.clone();
        if items_id.is_empty() {
            return Err("云盘同步目录尚未初始化".into());
        }
        let list = self.backend.list(&items_id)?;
        let map: HashMap<String, crate::drive::Entry> = list
            .into_iter()
            .filter(|e| !e.is_dir)
            .map(|e| (e.name.clone(), e))
            .collect();
        *self.item_entries.borrow_mut() = map.clone();
        Ok(map)
    }

    fn read_info(&self) -> Result<Option<RemoteInfo>, String> {
        let cached = self.root_entries.borrow().clone();
        let entries = if cached.is_empty() {
            self.refresh_root()?
        } else {
            cached
        };
        let Some(e) = entries.get("info.json").cloned() else {
            return Ok(None);
        };
        let bytes = self.backend.download(&e)?;
        let text = String::from_utf8_lossy(&bytes).to_string();
        let info: RemoteInfo = serde_json::from_str(&text)
            .map_err(|e| format!("远端 info.json 格式损坏：{}", e))?;
        Ok(Some(info))
    }

    fn write_info(&self, info: &RemoteInfo) -> Result<(), String> {
        let body = serde_json::to_string_pretty(info).map_err(|e| e.to_string())?;
        self.put_file(false, "info.json", body.as_bytes())?;
        Ok(())
    }

    /// 上传一个文件到云盘目录；`old` 为同名旧文件（需要先删后传）
    /// 纯后端操作，不触碰 PanRemote 的 RefCell 缓存，可供并发线程调用
    fn upload_one(
        backend: &dyn PanBackend,
        label: &str,
        dir_id: &str,
        name: &str,
        data: &[u8],
        old: Option<&crate::drive::Entry>,
    ) -> Result<(), String> {
        if let Some(e) = old {
            backend
                .delete(e)
                .map_err(|x| format!("{}删除旧文件「{}」失败：{}", label, name, x))?;
        }
        let tmp = pan_tmp_path(name)?;
        if let Err(e) = fs::write(&tmp, data) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("写入同步临时文件失败：{}", e));
        }
        let up = backend.upload(dir_id, &tmp, name);
        let _ = fs::remove_file(&tmp);
        if let Err(err) = up {
            // 本地目录缓存过时时云端可能仍有同名文件：回读目录删除后重试一次
            let low = err.to_ascii_lowercase();
            if low.contains("exist") || err.contains("同名") || err.contains("已存在") || err.contains("重复") {
                if let Ok(list) = backend.list(dir_id) {
                    if let Some(e) = list.into_iter().find(|e| !e.is_dir && e.name == name) {
                        backend.delete(&e)?;
                        let tmp = pan_tmp_path(name)?;
                        if let Err(e) = fs::write(&tmp, data) {
                            let _ = fs::remove_file(&tmp);
                            return Err(format!("写入同步临时文件失败：{}", e));
                        }
                        let r = backend.upload(dir_id, &tmp, name);
                        let _ = fs::remove_file(&tmp);
                        return r;
                    }
                }
            }
            return Err(err);
        }
        Ok(())
    }

    /// 上传（覆盖）云盘目录里的一个文件；不逐条回读目录，标记由收尾时的 list_items 统一刷新
    fn put_file(&self, in_items: bool, name: &str, data: &[u8]) -> Result<String, String> {
        let (dir_id, cache) = if in_items {
            (self.dirs.borrow().items_id.clone(), &self.item_entries)
        } else {
            (self.dirs.borrow().root_id.clone(), &self.root_entries)
        };
        if dir_id.is_empty() {
            return Err("云盘同步目录尚未初始化".into());
        }
        // 仅当缓存显示同名文件存在时，刷新一次目录拿最新 id 再删；否则零列目录请求
        let old = if cache.borrow().contains_key(name) {
            let list = self.backend.list(&dir_id)?;
            let map: HashMap<String, crate::drive::Entry> = list
                .into_iter()
                .filter(|e| !e.is_dir)
                .map(|e| (e.name.clone(), e))
                .collect();
            *cache.borrow_mut() = map;
            cache.borrow().get(name).cloned()
        } else {
            None
        };
        PanRemote::upload_one(
            self.backend.as_ref(),
            &self.label,
            &dir_id,
            name,
            data,
            old.as_ref(),
        )?;
        cache.borrow_mut().remove(name);
        Ok(format!("u:{}", hash_str(&String::from_utf8_lossy(data))))
    }

    /// 并发上传一批条目（默认 4 线程）：复用已有目录快照，避免逐条列目录
    fn upload_batch(&self, jobs: &[(String, Vec<u8>)], threads: usize) -> Vec<Result<String, String>> {
        if jobs.is_empty() {
            return Vec::new();
        }
        let items_id = self.dirs.borrow().items_id.clone();
        if items_id.is_empty() {
            return vec![Err("云盘同步目录尚未初始化".into()); jobs.len()];
        }
        let snapshot = self.item_entries.borrow().clone();
        let n = threads.clamp(1, 6).min(jobs.len());
        let chunk = (jobs.len() + n - 1) / n;
        let backend = self.backend.clone();
        let label = self.label.clone();
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(n);
            for part in jobs.chunks(chunk) {
                let backend = backend.clone();
                let label = label.clone();
                let items_id = items_id.clone();
                let snapshot = snapshot.clone();
                handles.push(scope.spawn(move || {
                    let mut out = Vec::with_capacity(part.len());
                    for (file, data) in part {
                        if data.is_empty() {
                            out.push(Err(format!("加密条目 {} 失败", file)));
                            continue;
                        }
                        let r = PanRemote::upload_one(
                            backend.as_ref(),
                            &label,
                            &items_id,
                            file,
                            data,
                            snapshot.get(file.as_str()),
                        )
                        .map(|()| format!("u:{}", hash_str(&String::from_utf8_lossy(data))));
                        out.push(r);
                    }
                    out
                }));
            }
            let mut results = Vec::with_capacity(jobs.len());
            for h in handles {
                results.extend(h.join().unwrap_or_else(|_| vec![Err("同步上传线程异常退出".into())]));
            }
            results
        })
    }

    fn list_items(&self) -> Result<HashMap<String, String>, String> {
        let map = self.refresh_items()?;
        let mut out = HashMap::new();
        for (name, e) in map {
            if !name.ends_with(".json") || name.eq_ignore_ascii_case("info.json") {
                continue;
            }
            out.insert(name, pan_marker(&e));
        }
        Ok(out)
    }

    fn get_item(&self, file: &str, cipher: &Cipher) -> Result<Option<SyncItem>, String> {
        let cached = self.item_entries.borrow().get(file).cloned();
        let e = match cached {
            Some(e) => e,
            None => {
                self.refresh_items()?;
                let again = self.item_entries.borrow().get(file).cloned();
                match again {
                    Some(e) => e,
                    None => return Ok(None),
                }
            }
        };
        let bytes = self.backend.download(&e)?;
        let text = String::from_utf8_lossy(&bytes).to_string();
        decrypt_item(cipher, file, &text)
    }

    fn put_item(&self, file: &str, item: &SyncItem, cipher: &Cipher) -> Result<String, String> {
        let body = encrypt_item(cipher, file, item)?;
        self.put_file(true, file, body.as_bytes())
    }

    fn delete_file(&self, rel: &str) -> Result<(), String> {
        let rel = rel.trim_start_matches('/');
        if let Some(file) = rel.strip_prefix("items/") {
            self.refresh_items()?;
            let old = self.item_entries.borrow_mut().remove(file);
            if let Some(e) = old {
                self.backend.delete(&e)?;
            }
            Ok(())
        } else {
            let entries = self.refresh_root()?;
            if let Some(e) = entries.get(rel).cloned() {
                self.backend.delete(&e)?;
                self.root_entries.borrow_mut().remove(rel);
            }
            Ok(())
        }
    }

    fn lock(&self, device: &str) -> Result<LockHandle, String> {
        self.ensure_layout()?;
        let now = now_ms();
        let fresh_ms = 15 * 60 * 1000i64;
        let entries = self.refresh_root()?;
        if let Some(e) = entries.get(PAN_LOCK_FILE).cloned() {
            if let Ok(bytes) = self.backend.download(&e) {
                let txt = String::from_utf8_lossy(&bytes);
                if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                    let t = v.get("time_ms").and_then(|x| x.as_i64()).unwrap_or(0);
                    let d = v.get("device").and_then(|x| x.as_str()).unwrap_or("");
                    if now - t < fresh_ms && d != device {
                        return Err(format!(
                            "同步云盘正被另一台设备（{}）同步，请稍后再试",
                            d
                        ));
                    }
                }
            }
        }
        let body = serde_json::json!({ "device": device, "time_ms": now }).to_string();
        self.put_file(false, PAN_LOCK_FILE, body.as_bytes())?;
        let root_id = self.dirs.borrow().root_id.clone();
        Ok(LockHandle {
            target: LockTarget::Pan {
                backend: self.backend.clone(),
                root_id,
            },
        })
    }

    /// 云盘打包模式：读取远端全部条目（单个 pack 文件 + 兼容旧版单条目文件）
    fn pan_read_all(&self, cipher: &Cipher, _state: &TargetState) -> Result<(Vec<SyncItem>, String), String> {
        let listing = self.list_items()?;
        let entries = self.item_entries.borrow().clone();
        let mut out = Vec::new();
        // 若旧 pack 因清理失败暂时残留，只取修改时间最新的一个，避免读到过期数据
        let mut packs: Vec<&crate::drive::Entry> = entries
            .values()
            .filter(|e| e.name.starts_with("pack-") && e.name.ends_with(".json"))
            .collect();
        packs.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| b.name.cmp(&a.name)));
        let pack_file = packs.first().map(|e| e.name.clone()).unwrap_or_default();
        if let Some(e) = packs.first() {
            let bytes = self.backend.download(e)?;
            out.extend(decrypt_pack(cipher, &e.name, &String::from_utf8_lossy(&bytes))?);
        }
        // 兼容旧版逐条目文件（首次迁移时全部读回，之后会被清理）
        for (file, _marker) in &listing {
            if !file.ends_with(".json") || file.eq_ignore_ascii_case("info.json") || file.starts_with("pack-") {
                continue;
            }
            if let Some(e) = entries.get(file) {
                let bytes = self.backend.download(e)?;
                if let Some(it) = decrypt_item(cipher, file, &String::from_utf8_lossy(&bytes))? {
                    out.push(it);
                }
            }
        }
        Ok((out, pack_file))
    }

    /// 云盘打包模式：把全部条目打包为一个加密文件上传（内容寻址，无变更零上传），
    /// 成功后清理旧 pack 与旧版单条目文件
    fn pan_write_pack(
        &self,
        cipher: &Cipher,
        items: &[SyncItem],
        current_pack: &str,
    ) -> Result<String, String> {
        let items_id = self.dirs.borrow().items_id.clone();
        if items_id.is_empty() {
            return Err("云盘同步目录尚未初始化".into());
        }
        let plain = serde_json::to_string(items).map_err(|e| e.to_string())?;
        let file = format!("pack-{}.json", &hash_str(&plain)[..16]);
        let listing = self.refresh_items()?;
        // 内容寻址：云端已有同内容 pack（含本机状态丢失的场景）即零上传
        if (!current_pack.is_empty() && file == current_pack) || listing.contains_key(&file) {
            return Ok(file);
        }
        let body = encrypt_pack(cipher, &file, items)?;
        PanRemote::upload_one(self.backend.as_ref(), &self.label, &items_id, &file, body.as_bytes(), None)?;
        // 先上传成功再删旧文件，避免中途失败导致远端数据丢失
        let listing = self.refresh_items()?;
        for (name, e) in listing {
            if name == file || name == "info.json" || !name.ends_with(".json") {
                continue;
            }
            // 尽力清理：单个旧文件删除失败不阻断本次同步，下次同步会继续清理
            let _ = self.backend.delete(&e);
        }
        Ok(file)
    }
}

enum Target {
    Folder(FolderRemote),
    WebDav(WebDavRemote),
    Pan(PanRemote),
}

struct LockHandle {
    target: LockTarget,
}

enum LockTarget {
    Folder(PathBuf),
    WebDav { url: String, auth: String },
    Pan {
        backend: std::sync::Arc<dyn PanBackend>,
        root_id: String,
    },
}

impl Drop for LockHandle {
    fn drop(&mut self) {
        match &self.target {
            LockTarget::Folder(p) => {
                let _ = fs::remove_file(p);
            }
            LockTarget::WebDav { url, auth } => {
                if let Ok(ag) = ureq::AgentBuilder::new()
                    .timeout_connect(Duration::from_secs(5))
                    .timeout_read(Duration::from_secs(8))
                    .build()
                    .request("DELETE", url)
                    .set("Authorization", auth)
                    .call()
                {
                    let _ = ag;
                }
            }
            LockTarget::Pan { backend, root_id } => {
                if let Ok(list) = backend.list(root_id) {
                    if let Some(e) = list.into_iter().find(|e| !e.is_dir && e.name == PAN_LOCK_FILE) {
                        let _ = backend.delete(&e);
                    }
                }
            }
        }
    }
}

impl Target {
    fn from_config(cfg: &SyncConfig) -> Result<Self, String> {
        cfg.validate()?;
        if cfg.is_webdav() {
            Ok(Target::WebDav(WebDavRemote::new(
                &cfg.url, &cfg.user, &cfg.pass,
            )))
        } else if cfg.is_pan() {
            Ok(Target::Pan(PanRemote::new(&cfg.pan_platform, &cfg.pan_dir)?))
        } else {
            Ok(Target::Folder(FolderRemote::new(&cfg.folder)))
        }
    }

    fn ensure_layout(&self) -> Result<(), String> {
        match self {
            Target::Folder(f) => f.ensure_layout(),
            Target::WebDav(w) => w.ensure_layout(),
            Target::Pan(p) => p.ensure_layout(),
        }
    }

    fn read_info(&self) -> Result<Option<RemoteInfo>, String> {
        match self {
            Target::Folder(f) => f.read_info(),
            Target::WebDav(w) => w.read_info(),
            Target::Pan(p) => p.read_info(),
        }
    }

    fn write_info(&self, info: &RemoteInfo) -> Result<(), String> {
        match self {
            Target::Folder(f) => f.write_info(info),
            Target::WebDav(w) => w.write_info(info),
            Target::Pan(p) => p.write_info(info),
        }
    }

    /// 准备加密同步：首次使用生成随机盐与密码校验密文；后续用同一密码派生密钥并校验。
    /// 目标中若已有旧版未加密条目则拒绝继续，防止明文与密文混用。
    fn prepare(&self, password: &str) -> Result<Cipher, String> {
        if password.trim().is_empty() {
            return Err("请先在「设置 → 同步与备份」中设置加密密码".into());
        }
        self.ensure_layout()?;
        if let Some(info) = self.read_info()? {
            if let (Some(e2ee), Some(kc)) = (
                info.e2ee.as_ref().filter(|e| e.enabled),
                info.key_check.as_ref(),
            ) {
                if e2ee.kdf != KDF_NAME {
                    return Err(format!(
                        "同步目标使用了不支持的密钥派生算法：{}",
                        e2ee.kdf
                    ));
                }
                let salt = B64
                    .decode(e2ee.salt.trim())
                    .map_err(|_| "同步目标加密参数损坏（salt）".to_string())?;
                let cipher = Cipher::derive(password, &salt, e2ee.iterations)?;
                let plain = cipher
                    .open(KEYCHECK_AAD, &kc.nonce, &kc.data)
                    .map_err(|_| "同步密码不正确（无法解密远端同步数据）".to_string())?;
                if plain != KEYCHECK_PLAIN {
                    return Err("同步密码不正确（无法解密远端同步数据）".into());
                }
                return Ok(cipher);
            }
        }
        if !self.list_items()?.is_empty() {
            return Err(
                "同步目标中已有未加密的旧版条目：请改用新的空同步目录，或清空目标里的 items 目录后重新同步"
                    .into(),
            );
        }
        let salt = Cipher::new_salt()?;
        let cipher = Cipher::derive(password, &salt, KDF_ITERATIONS)?;
        let (nonce, data) = cipher.seal(KEYCHECK_AAD, KEYCHECK_PLAIN)?;
        let info = RemoteInfo {
            format: REMOTE_FORMAT.into(),
            version: 2,
            created_by: "Armory".into(),
            e2ee: Some(RemoteE2ee {
                enabled: true,
                kdf: KDF_NAME.into(),
                iterations: KDF_ITERATIONS,
                salt: B64.encode(salt),
            }),
            key_check: Some(KeyCheck { nonce, data }),
        };
        self.write_info(&info)?;
        Ok(cipher)
    }

    fn list_items(&self) -> Result<HashMap<String, String>, String> {
        match self {
            Target::Folder(f) => f.list_items(),
            Target::WebDav(w) => w.list_items(),
            Target::Pan(p) => p.list_items(),
        }
    }

    fn get_item(&self, file: &str, cipher: &Cipher) -> Result<Option<SyncItem>, String> {
        match self {
            Target::Folder(f) => f.get_item(file, cipher),
            Target::WebDav(w) => w.get_item(file, cipher),
            Target::Pan(p) => p.get_item(file, cipher),
        }
    }

    fn put_item(&self, file: &str, item: &SyncItem, cipher: &Cipher) -> Result<String, String> {
        match self {
            Target::Folder(f) => f.put_item(file, item, cipher),
            Target::WebDav(w) => w.put_item(file, item, cipher),
            Target::Pan(p) => p.put_item(file, item, cipher),
        }
    }

    fn pan_read_all(
        &self,
        cipher: &Cipher,
        state: &TargetState,
    ) -> Result<(Vec<SyncItem>, String), String> {
        match self {
            Target::Pan(p) => p.pan_read_all(cipher, state),
            _ => Err("仅云盘目标支持打包读取".into()),
        }
    }

    fn pan_write_pack(
        &self,
        cipher: &Cipher,
        items: &[SyncItem],
        current_pack: &str,
    ) -> Result<String, String> {
        match self {
            Target::Pan(p) => p.pan_write_pack(cipher, items, current_pack),
            _ => Err("仅云盘目标支持打包写入".into()),
        }
    }

    /// 批量上传条目：云盘目标并发执行，其余目标保持串行
    fn put_items_batch(
        &self,
        items: &[(String, SyncItem)],
        cipher: &Cipher,
    ) -> Vec<Result<String, String>> {
        if items.is_empty() {
            return Vec::new();
        }
        if let Target::Pan(p) = self {
            let jobs: Vec<(String, Vec<u8>)> = items
                .iter()
                .map(|(f, it)| {
                    let body = encrypt_item(cipher, f, it).unwrap_or_default();
                    (f.clone(), body.into_bytes())
                })
                .collect();
            return p.upload_batch(&jobs, 4);
        }
        items
            .iter()
            .map(|(f, it)| self.put_item(f, it, cipher))
            .collect()
    }

    fn delete_file(&self, rel: &str) -> Result<(), String> {
        match self {
            Target::Folder(f) => f.delete_file(rel),
            Target::WebDav(w) => w.delete_file(rel),
            Target::Pan(p) => p.delete_file(rel),
        }
    }

    fn lock(&self, device: &str) -> Result<LockHandle, String> {
        let now = now_ms();
        let fresh_ms = 15 * 60 * 1000i64;
        match self {
            Target::Pan(p) => p.lock(device),
            Target::Folder(f) => {
                let p = f.root.join(".sync.lock");
                if let Ok(txt) = fs::read_to_string(&p) {
                    if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                        let t = v.get("time_ms").and_then(|x| x.as_i64()).unwrap_or(0);
                        let d = v.get("device").and_then(|x| x.as_str()).unwrap_or("");
                        if now - t < fresh_ms && d != device {
                            return Err(format!(
                                "同步目录正被另一台设备（{}）同步，请稍后再试",
                                d
                            ));
                        }
                    }
                    let _ = fs::remove_file(&p);
                }
                let body = serde_json::json!({ "device": device, "time_ms": now }).to_string();
                match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
                    Ok(mut file) => {
                        use std::io::Write;
                        let _ = file.write_all(body.as_bytes());
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        return Err("另一台设备正在同步，请稍后再试".into());
                    }
                    Err(e) => return Err(format!("无法创建同步锁：{}", e)),
                }
                Ok(LockHandle {
                    target: LockTarget::Folder(p),
                })
            }
            Target::WebDav(w) => {
                let url = w.url(".sync.lock");
                if let Ok(resp) = w.req("GET", &url).call() {
                    if let Ok(txt) = resp.into_string() {
                        if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                            let t = v.get("time_ms").and_then(|x| x.as_i64()).unwrap_or(0);
                            let d = v.get("device").and_then(|x| x.as_str()).unwrap_or("");
                            if now - t < fresh_ms && d != device {
                                return Err(format!(
                                    "同步目录正被另一台设备（{}）同步，请稍后再试",
                                    d
                                ));
                            }
                        }
                    }
                }
                let body = serde_json::json!({ "device": device, "time_ms": now }).to_string();
                match w
                    .req("PUT", &url)
                    .set("Content-Type", "application/json")
                    .send_string(&body)
                {
                    Ok(_) => Ok(LockHandle {
                        target: LockTarget::WebDav {
                            url,
                            auth: w.auth(),
                        },
                    }),
                    Err(e) => Err(w.status_err("创建远端同步锁", e)),
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 同步主流程
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct SyncReport {
    pub pushed: usize,
    pub pulled: usize,
    pub deleted_local: usize,
    pub removed_remote: usize,
    pub conflicts: usize,
    pub unchanged: usize,
    pub errors: Vec<String>,
    pub duration_ms: i64,
}

impl SyncReport {
    pub fn summary(&self) -> String {
        let mut s = format!(
            "上传 {} · 下载 {} · 本地删除 {} · 上传删除 {} · 冲突 {}",
            self.pushed, self.pulled, self.deleted_local, self.removed_remote, self.conflicts
        );
        if !self.errors.is_empty() {
            s.push_str(&format!(" · 失败 {}", self.errors.len()));
        }
        s
    }
}

pub fn last_summary(cfg: &SyncConfig) -> Option<String> {
    let state = load_state();
    let ts = state.targets.get(&cfg.target_key())?;
    if ts.last_sync_ms <= 0 {
        return None;
    }
    Some(format!(
        "上次同步：{} · {}",
        local_stamp(ts.last_sync_ms),
        ts.last_summary
    ))
}

/// 执行一次同步（阻塞，调用方放后台线程）
pub fn sync_now(cfg: &SyncConfig) -> Result<SyncReport, String> {
    let started = now_ms();
    let target = Target::from_config(cfg)?;
    let key = cfg.target_key();
    let mut all_state = load_state();
    let tstate = all_state.targets.get(&key).cloned().unwrap_or_default();
    let now = now_ms();

    let local = collect_local_items(&tstate, now);
    let cipher = target.prepare(&cfg.password)?;
    let device = device_id();
    let _guard = target.lock(&device)?;

    // 1) 列出远端条目（云盘目标：单个打包文件，避免逐条目多请求上传）
    let pan_pack = matches!(target, Target::Pan(_));
    let mut remote: BTreeMap<String, RemoteEntry> = BTreeMap::new();
    let mut cur_pack = String::new();
    let mut fetch_bytes = 0usize;
    if pan_pack {
        let (items, pack) = target.pan_read_all(&cipher, &tstate)?;
        cur_pack = pack;
        let marker = if cur_pack.is_empty() {
            String::new()
        } else {
            format!("pack:{}", cur_pack)
        };
        for it in items {
            fetch_bytes += 1;
            remote.insert(
                it.id.clone(),
                RemoteEntry {
                    hash: item_hash(&it),
                    marker: marker.clone(),
                    item: it,
                },
            );
        }
    } else {
        let listing = target.list_items()?;
        let state_by_file: HashMap<&str, &ItemState> = tstate
            .items
            .values()
            .map(|s| (s.file.as_str(), s))
            .collect();
        for (file, marker) in &listing {
            if let Some(st) = state_by_file.get(file.as_str()) {
                if !st.marker.is_empty() && *marker == st.marker {
                    // 远端未变化：无需下载，用状态里的信息占位
                    remote.insert(
                        st.id.clone(),
                        RemoteEntry {
                            item: SyncItem {
                                id: st.id.clone(),
                                kind: st.kind.clone(),
                                title: st.title.clone(),
                                updated_time: st.updated_time,
                                deleted: st.deleted,
                                is_conflict: false,
                                payload: Value::Null,
                            },
                            hash: st.hash.clone(),
                            marker: marker.clone(),
                        },
                    );
                    continue;
                }
            }
            if let Some(it) = target.get_item(file, &cipher)? {
                fetch_bytes += 1;
                let h = item_hash(&it);
                remote.insert(
                    it.id.clone(),
                    RemoteEntry {
                        item: it,
                        hash: h,
                        marker: marker.clone(),
                    },
                );
            }
        }
    }
    // 保留所有命名空间的条目供 pack 写回，避免跨端条目丢失
    let all_remote = remote.clone();

    // 2) 三方比较，生成同步计划（只处理当前平台的本机软件命名空间）
    remote.retain(|id, re| !is_foreign_app_item(id, &re.item.kind));
    let mut plan_state = tstate.clone();
    plan_state
        .items
        .retain(|id, st| !is_foreign_app_item(id, &st.kind));
    let local: BTreeMap<String, SyncItem> = local
        .into_iter()
        .filter(|(id, it)| !is_foreign_app_item(id, &it.kind))
        .collect();
    let plan = plan_sync(&local, &plan_state, &remote, now);
    let mut report = SyncReport {
        conflicts: plan.conflicts.len(),
        ..Default::default()
    };
    let mut errors: Vec<String> = Vec::new();
    let mut new_items: BTreeMap<String, ItemState> = BTreeMap::new();

    // 3) 先执行上传（云盘目标：全量条目打包成单文件上传；其它目标逐条目上传）
    let upload_jobs: Vec<(String, SyncItem)> = plan
        .resolutions
        .iter()
        .filter_map(|r| r.upload.as_ref().map(|up| (item_file(&up.id), up.clone())))
        .collect();
    let mut upload_ok: HashMap<String, bool> = HashMap::new();
    if pan_pack {
        let mut final_items: BTreeMap<String, SyncItem> = all_remote
            .into_iter()
            .map(|(id, re)| (id, re.item))
            .collect();
        for (_, up) in &upload_jobs {
            final_items.insert(up.id.clone(), up.clone());
        }
        let list: Vec<SyncItem> = final_items.into_values().collect();
        match target.pan_write_pack(&cipher, &list, &cur_pack) {
            Ok(new_pack) => {
                cur_pack = new_pack;
                let marker = format!("pack:{}", cur_pack);
                for (file, up) in &upload_jobs {
                    upload_ok.insert(up.id.clone(), true);
                    if up.deleted {
                        report.removed_remote += 1;
                    } else {
                        report.pushed += 1;
                    }
                    let _ = file;
                    new_items.insert(
                        up.id.clone(),
                        ItemState {
                            id: up.id.clone(),
                            kind: up.kind.clone(),
                            title: up.title.clone(),
                            file: item_file(&up.id),
                            marker: marker.clone(),
                            hash: item_hash(up),
                            updated_time: up.updated_time,
                            deleted: up.deleted,
                        },
                    );
                }
            }
            Err(e) => {
                for (_, up) in &upload_jobs {
                    upload_ok.insert(up.id.clone(), false);
                    errors.push(format!("上传 {} 失败：{}", up.id, e));
                }
            }
        }
    } else {
        let upload_results = target.put_items_batch(&upload_jobs, &cipher);
        for (res, result) in plan
            .resolutions
            .iter()
            .filter(|r| r.upload.is_some())
            .zip(upload_results.into_iter())
        {
            let Some(up) = &res.upload else { continue };
            let file = item_file(&up.id);
            match result {
                Ok(marker) => {
                    upload_ok.insert(res.id.clone(), true);
                    if up.deleted {
                        report.removed_remote += 1;
                    } else {
                        report.pushed += 1;
                    }
                    let mut marker = marker;
                    if marker.is_empty() {
                        marker = format!("h:{}", item_hash(up));
                    }
                    new_items.insert(
                        up.id.clone(),
                        ItemState {
                            id: up.id.clone(),
                            kind: up.kind.clone(),
                            title: up.title.clone(),
                            file,
                            marker,
                            hash: item_hash(up),
                            updated_time: up.updated_time,
                            deleted: up.deleted,
                        },
                    );
                }
                Err(e) => {
                    upload_ok.insert(res.id.clone(), false);
                    errors.push(format!("上传 {} 失败：{}", res.id, e));
                }
            }
        }
    }

    // 4) 应用远端变更到本地数据文件
    let applies: Vec<SyncItem> = plan
        .resolutions
        .iter()
        .filter_map(|r| r.apply.clone())
        .collect();
    let deletes: Vec<String> = plan
        .resolutions
        .iter()
        .filter(|r| r.delete_local)
        .map(|r| r.id.clone())
        .collect();
    report.pulled = applies.len();
    report.deleted_local = deletes.len();
    apply_items(&applies, &deletes, &plan.conflicts, now)?;

    // 5) 更新同步状态（仅记录成功完成的条目）
    let mut next_state = tstate.clone();
    for res in &plan.resolutions {
        if res.upload.is_some() {
            if upload_ok.get(&res.id).copied().unwrap_or(false) {
                if let Some(st) = new_items.get(&res.id) {
                    next_state.items.insert(res.id.clone(), st.clone());
                }
            }
            continue;
        }
        if res.apply.is_some() || res.delete_local {
            if let Some(n) = &res.next {
                let file = next_state
                    .items
                    .get(&res.id)
                    .map(|s| s.file.clone())
                    .unwrap_or_else(|| item_file(&res.id));
                let marker = res
                    .marker
                    .clone()
                    .or_else(|| next_state.items.get(&res.id).map(|s| s.marker.clone()))
                    .unwrap_or_default();
                next_state.items.insert(
                    res.id.clone(),
                    ItemState {
                        id: res.id.clone(),
                        kind: n.kind.clone(),
                        title: n.title.clone(),
                        file,
                        marker,
                        hash: n.hash.clone(),
                        updated_time: n.updated_time,
                        deleted: n.deleted,
                    },
                );
            } else {
                next_state.items.remove(&res.id);
            }
        } else if let Some(n) = &res.next {
            if let Some(st) = next_state.items.get_mut(&res.id) {
                st.hash = n.hash.clone();
                st.deleted = n.deleted;
                st.updated_time = n.updated_time;
                st.kind = n.kind.clone();
                st.title = n.title.clone();
                if let Some(m) = &res.marker {
                    st.marker = m.clone();
                }
            } else {
                next_state.items.insert(
                    res.id.clone(),
                    ItemState {
                        id: res.id.clone(),
                        kind: n.kind.clone(),
                        title: n.title.clone(),
                        file: item_file(&res.id),
                        marker: res.marker.clone().unwrap_or_default(),
                        hash: n.hash.clone(),
                        updated_time: n.updated_time,
                        deleted: n.deleted,
                    },
                );
            }
        } else if res.next.is_none() && res.apply.is_none() && !res.delete_local && res.upload.is_none() {
            // 两边都删除：移除状态
            next_state.items.remove(&res.id);
        } else {
            report.unchanged += 1;
        }
    }

    next_state.pack_file = cur_pack;
    // 6) 刷新远端标记（WebDAV 上传后列表可能有延迟，统一最多重试 2 次，避免逐条等待）
    let mut list2 = if pan_pack { None } else { target.list_items().ok() };
    if let Some(list2) = list2 {
        for st in next_state.items.values_mut() {
            if let Some(m) = list2.get(&st.file) {
                st.marker = m.clone();
            }
        }
    }

    let duration_ms = now_ms() - started;
    report.duration_ms = duration_ms;
    report.errors = errors.clone();
    next_state.last_sync_ms = now;
    next_state.last_summary = report.summary();
    all_state.targets.insert(key, next_state);
    save_state(&all_state);

    let _ = fetch_bytes;
    if errors.is_empty() {
        Ok(report)
    } else {
        Err(format!(
            "同步部分失败（成功上传 {} / 下载 {}）：{}",
            report.pushed + report.removed_remote,
            report.pulled,
            errors.first().cloned().unwrap_or_default()
        ))
    }
}

/// 测试同步目标是否可用（不修改同步状态 / 数据）
pub fn test_target(cfg: &SyncConfig) -> Result<String, String> {
    let target = Target::from_config(cfg)?;
    let cipher = target.prepare(&cfg.password)?;
    let list = target.list_items()?;
    let probe = format!("armory-probe-{}.json", hash_str(&format!("{}", now_ms()))[..10].to_string());
    let it = SyncItem {
        id: "probe".into(),
        kind: "probe".into(),
        title: "probe".into(),
        updated_time: now_ms(),
        deleted: false,
        is_conflict: false,
        payload: serde_json::json!({"ok": true}),
    };
    target.put_item(&probe, &it, &cipher)?;
    let _ = target.delete_file(&format!("items/{}", probe));
    Ok(format!("连接成功：目标已有 {} 个条目（加密已启用）", list.len()))
}

// ---------------------------------------------------------------------------
// 导出 / 导入
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct ExportSummary {
    pub path: PathBuf,
    pub total: usize,
    pub apps: usize,
    pub ignores: usize,
    pub komi: usize,
    pub favs: usize,
    pub cookies: usize,
    /// GitHub / Gitee 密钥条目数
    pub secrets: usize,
}

pub fn export_to_folder(folder: &Path, password: &str) -> Result<ExportSummary, String> {
    if password.trim().is_empty() {
        return Err("请先在「设置 → 同步与备份」中设置加密密码（导出文件会加密保存）".into());
    }
    fs::create_dir_all(folder).map_err(|e| format!("无法创建导出目录：{}", e))?;
    let now = now_ms();
    let empty = TargetState::default();
    let items_map = collect_local_items(&empty, now);
    let items: Vec<SyncItem> = items_map.into_values().filter(|i| !i.deleted).collect();
    let mut sum = ExportSummary {
        path: folder.join(format!("Armory-Sync-{}.json", crate::util::stamp())),
        total: items.len(),
        ..Default::default()
    };
    for it in &items {
        match it.kind.as_str() {
            "app" => sum.apps += 1,
            "ignore" => sum.ignores += 1,
            "komi" => sum.komi += 1,
            "fav" => sum.favs += 1,
            "cookie" => sum.cookies += 1,
            "secret" => sum.secrets += 1,
            _ => {}
        }
    }
    let bundle = Bundle {
        format: BUNDLE_FORMAT.into(),
        version: BUNDLE_VERSION,
        exported_at: now,
        app_version: crate::VERSION.to_string(),
        items,
    };
    let plain = serde_json::to_vec_pretty(&bundle).map_err(|e| format!("生成导出文件失败：{}", e))?;
    // 整份备份用密码派生密钥加密后写入，文件内不保留任何 Cookie / 收藏明文
    let salt = Cipher::new_salt()?;
    let cipher = Cipher::derive(password, &salt, KDF_ITERATIONS)?;
    let (nonce, data) = cipher.seal(EXPORT_AAD, &plain)?;
    let envelope = ExportEnvelope {
        format: EXPORT_FORMAT.into(),
        v: EXPORT_VERSION,
        kdf: KDF_NAME.into(),
        iterations: KDF_ITERATIONS,
        salt: B64.encode(salt),
        nonce,
        data,
    };
    let body = serde_json::to_string_pretty(&envelope).map_err(|e| format!("生成导出文件失败：{}", e))?;
    fs::write(&sum.path, body).map_err(|e| format!("写入导出文件失败：{}", e))?;
    Ok(sum)
}

impl ExportSummary {
    pub fn summary(&self) -> String {
        format!(
            "已导出 {} 条（本地发现应用 {} · 忽略 {} · Komi 收藏 {} · YunX 收藏 {} · Cookie 账号 {} · GitHub / Gitee 密钥 {}）→ {}",
            self.total,
            self.apps,
            self.ignores,
            self.komi,
            self.favs,
            self.cookies,
            self.secrets,
            self.path.display()
        )
    }
}

#[derive(Clone, Debug, Default)]
pub struct ImportReport {
    pub total: usize,
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub skipped: usize,
}

impl ImportReport {
    pub fn summary(&self) -> String {
        format!(
            "已导入 {} 条：新增 {} · 更新 {} · 已存在 {} · 跳过 {}",
            self.total, self.added, self.updated, self.unchanged, self.skipped
        )
    }
}

/// 读取导出的备份文件并与本机数据合并（新增 / 同 id 覆盖更新，不删除本机已有数据）
pub fn import_file(path: &Path, password: &str) -> Result<ImportReport, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("读取导入文件失败：{}", e))?;
    let root: Value = serde_json::from_str(&text)
        .map_err(|e| format!("导入文件不是有效的 JSON 备份：{}", e))?;
    let fmt = root.get("format").and_then(|x| x.as_str()).unwrap_or("");
    let bundle: Bundle = if fmt == EXPORT_FORMAT {
        if password.trim().is_empty() {
            return Err("该备份文件已加密，请先在「设置 → 同步与备份」中填写加密密码".into());
        }
        let env: ExportEnvelope = serde_json::from_value(root)
            .map_err(|e| format!("加密备份文件格式损坏：{}", e))?;
        if env.v > EXPORT_VERSION {
            return Err(format!(
                "备份文件加密格式 v{} 高于当前支持的 v{}，请升级藏器后再导入",
                env.v, EXPORT_VERSION
            ));
        }
        if env.kdf != KDF_NAME {
            return Err(format!("备份文件使用了不支持的加密算法：{}", env.kdf));
        }
        let salt = B64
            .decode(env.salt.trim())
            .map_err(|_| "加密备份文件损坏（salt）".to_string())?;
        let cipher = Cipher::derive(password, &salt, env.iterations)?;
        let plain = cipher
            .open(EXPORT_AAD, &env.nonce, &env.data)
            .map_err(|_| "解密失败：密码不正确或备份文件已损坏".to_string())?;
        serde_json::from_slice(&plain)
            .map_err(|e| format!("解密后的备份内容损坏：{}", e))?
    } else if fmt == BUNDLE_FORMAT {
        // 兼容旧版未加密的明文备份（仅允许读取，新的导出始终加密）
        serde_json::from_value(root).map_err(|e| format!("导入文件不是有效的 JSON 备份：{}", e))?
    } else {
        return Err("不是藏器的同步备份文件（format 字段不匹配）".into());
    };
    if bundle.format != BUNDLE_FORMAT {
        return Err("不是藏器的同步备份文件（format 字段不匹配）".into());
    }
    if bundle.version > BUNDLE_VERSION {
        return Err(format!(
            "备份文件版本 v{} 高于当前支持的 v{}，请升级藏器后再导入",
            bundle.version, BUNDLE_VERSION
        ));
    }
    let mut report = ImportReport::default();
    let mut cf = read_custom();
    let mut kf = crate::komi::load();
    let mut favs = crate::yunx::load_favs();
    let mut login = read_login_raw();
    let mut dirty_custom = false;
    let mut dirty_komi = false;
    let mut dirty_fav = false;
    let mut dirty_login = false;

    for it in &bundle.items {
        if it.deleted {
            report.skipped += 1;
            continue;
        }
        report.total += 1;
        match it.kind.as_str() {
            "app" => {
                let mut e: Entry = serde_json::from_value(it.payload.clone())
                    .map_err(|e| format!("备份条目 {} 无法解析：{}", it.id, e))?;
                e.custom = true;
                e.auto = true;
                e.synced = true;
                if let Some(pos) = cf.entries.iter().position(|x| x.id == e.id) {
                    let same = serde_json::to_value(&cf.entries[pos]).ok() == serde_json::to_value(&e).ok();
                    if same {
                        report.unchanged += 1;
                    } else {
                        cf.entries[pos] = e;
                        report.updated += 1;
                        dirty_custom = true;
                    }
                } else {
                    cf.entries.push(e);
                    report.added += 1;
                    dirty_custom = true;
                }
            }
            "ignore" => {
                let p: IgnorePayload = serde_json::from_value(it.payload.clone())
                    .map_err(|e| format!("备份条目 {} 无法解析：{}", it.id, e))?;
                let id = p.id.trim().to_string();
                if id.is_empty() {
                    report.skipped += 1;
                } else if cf.ignored.iter().any(|x| x.eq_ignore_ascii_case(&id)) {
                    report.unchanged += 1;
                } else {
                    cf.ignored.push(id);
                    report.added += 1;
                    dirty_custom = true;
                }
            }
            "komi" => {
                let repo: crate::komi::Repo = serde_json::from_value(it.payload.clone())
                    .map_err(|e| format!("备份条目 {} 无法解析：{}", it.id, e))?;
                if repo.full_name.trim().is_empty() {
                    report.skipped += 1;
                } else if let Some(pos) = kf
                    .favorites
                    .iter()
                    .position(|r| r.full_name.eq_ignore_ascii_case(&repo.full_name))
                {
                    let same = serde_json::to_value(&kf.favorites[pos]).ok() == serde_json::to_value(&repo).ok();
                    if same {
                        report.unchanged += 1;
                    } else {
                        kf.favorites[pos] = repo;
                        report.updated += 1;
                        dirty_komi = true;
                    }
                } else {
                    kf.favorites.insert(0, repo);
                    report.added += 1;
                    dirty_komi = true;
                }
            }
            "fav" => {
                let f: FavItem = serde_json::from_value(it.payload.clone())
                    .map_err(|e| format!("备份条目 {} 无法解析：{}", it.id, e))?;
                if f.url.trim().is_empty() {
                    report.skipped += 1;
                } else if let Some(pos) = favs.iter().position(|x| x.url == f.url) {
                    let same = serde_json::to_value(&favs[pos]).ok() == serde_json::to_value(&f).ok();
                    if same {
                        report.unchanged += 1;
                    } else {
                        favs[pos] = f;
                        report.updated += 1;
                        dirty_fav = true;
                    }
                } else {
                    favs.insert(0, f);
                    report.added += 1;
                    dirty_fav = true;
                }
            }
            "cookie" => {
                let p: CookiePayload = serde_json::from_value(it.payload.clone())
                    .map_err(|e| format!("备份条目 {} 无法解析：{}", it.id, e))?;
                let platform = p.platform.trim().to_string();
                let mut acct = p.account;
                acct.cookie = acct.cookie.replace(['\r', '\n'], " ").trim().to_string();
                if platform.is_empty() || acct.cookie.is_empty() {
                    report.skipped += 1;
                    continue;
                }
                let list = login.accounts.entry(platform.clone()).or_default();
                if let Some(ex) = list.iter_mut().find(|a| crate::yunx::account_matches(a, &acct)) {
                    if merge_cookie_account(ex, &acct) {
                        report.updated += 1;
                        dirty_login = true;
                    } else {
                        report.unchanged += 1;
                    }
                } else {
                    let mut id = acct.id.trim().to_string();
                    if id.is_empty() || list.iter().any(|a| a.id == id) {
                        id = format!(
                            "{}-{}",
                            platform,
                            &cookie_cred_hash(&platform, &acct.cookie)[..10]
                        );
                    }
                    let mut used = id.clone();
                    let mut n = 1;
                    while list.iter().any(|a| a.id == used) {
                        used = format!("{}-{}", id, n);
                        n += 1;
                    }
                    acct.id = used.clone();
                    list.push(acct);
                    let primary_ok = login
                        .primary
                        .get(&platform)
                        .map(|pid| list.iter().any(|a| a.id == *pid))
                        .unwrap_or(false);
                    if !primary_ok {
                        login.primary.insert(platform, used);
                    }
                    report.added += 1;
                    dirty_login = true;
                }
            }
            "secret" => {
                let p: SecretPayload = serde_json::from_value(it.payload.clone())
                    .map_err(|e| format!("备份条目 {} 无法解析：{}", it.id, e))?;
                let provider = if p.provider.trim().is_empty() {
                    it.id.strip_prefix("secret:").unwrap_or("").to_string()
                } else {
                    p.provider.trim().to_ascii_lowercase()
                };
                let token = p.token.replace(['\r', '\n'], " ").trim().to_string();
                let Some(field) = settings_token_field(&provider) else {
                    report.skipped += 1;
                    continue;
                };
                if token.is_empty() {
                    report.skipped += 1;
                    continue;
                }
                let cur = settings_json_token(field);
                if cur == token {
                    report.unchanged += 1;
                } else if set_settings_token(&provider, &token) {
                    if cur.is_empty() {
                        report.added += 1;
                    } else {
                        report.updated += 1;
                    }
                } else {
                    report.unchanged += 1;
                }
            }
            _ => report.skipped += 1,
        }
    }
    if dirty_custom {
        if cf.entries.iter().any(|e| e.auto && e.category == "auto-discovered")
            && !cf.categories.iter().any(|c| c.id == "auto-discovered")
        {
            cf.categories.push(crate::model::Category {
                id: "auto-discovered".into(),
                name: "自动发现".into(),
                icon: "自".into(),
                desc: "从 winget list 与注册表卸载项自动发现 / 同步的本机条目".into(),
            });
        }
        save_custom_file(&cf);
    }
    if dirty_komi {
        crate::komi::save(&kf);
    }
    if dirty_fav {
        crate::yunx::save_favs(&favs);
    }
    if dirty_login {
        crate::yunx::save_login(&login);
    }
    Ok(report)
}

// ---------------------------------------------------------------------------
// 单元测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// APPDATA 是进程级环境变量：涉及 appdata 的测试必须串行
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn item(id: &str, kind: &str, payload: Value, t: i64) -> SyncItem {
        SyncItem {
            id: id.into(),
            kind: kind.into(),
            title: id.into(),
            updated_time: t,
            deleted: false,
            is_conflict: false,
            payload,
        }
    }

    fn to_map(items: Vec<SyncItem>) -> BTreeMap<String, SyncItem> {
        items.into_iter().map(|i| (i.id.clone(), i)).collect()
    }

    fn remote_from(local: &BTreeMap<String, SyncItem>) -> BTreeMap<String, RemoteEntry> {
        local
            .iter()
            .map(|(id, it)| {
                (
                    id.clone(),
                    RemoteEntry {
                        item: it.clone(),
                        hash: item_hash(it),
                        marker: "m1".into(),
                    },
                )
            })
            .collect()
    }

    #[test]
    fn platform_app_namespaces_are_isolated() {
        // 非 Android（Windows）平台：Android 命名空间被视为其它平台，不参与本机计划
        assert!(is_foreign_app_item("app:android:com.example.app", "app"));
        assert!(is_foreign_app_item("ignore:android:com.example.app", "ignore"));
        assert!(!is_foreign_app_item("app:auto-winget-id", "app"));
        assert!(!is_foreign_app_item("ignore:some-id", "ignore"));
        // 非本机软件类型不受平台隔离影响
        assert!(!is_foreign_app_item("app:android:com.example.app", "komi"));
        assert!(!is_foreign_app_item("komi:owner/repo", "komi"));
    }

    fn apply_plan_to_state(plan: &SyncPlan, state: &mut TargetState) {
        for r in &plan.resolutions {
            if r.upload.is_some() {
                if let Some(n) = &r.next {
                    state.items.insert(
                        r.id.clone(),
                        ItemState {
                            id: r.id.clone(),
                            kind: n.kind.clone(),
                            title: n.title.clone(),
                            file: item_file(&r.id),
                            marker: "m".into(),
                            hash: n.hash.clone(),
                            updated_time: n.updated_time,
                            deleted: n.deleted,
                        },
                    );
                }
            } else if let Some(n) = &r.next {
                state.items.insert(
                    r.id.clone(),
                    ItemState {
                        id: r.id.clone(),
                        kind: n.kind.clone(),
                        title: n.title.clone(),
                        file: item_file(&r.id),
                        marker: "m".into(),
                        hash: n.hash.clone(),
                        updated_time: n.updated_time,
                        deleted: n.deleted,
                    },
                );
            } else if r.next.is_none() && (r.apply.is_some() || r.delete_local || r.upload.is_some()) {
                state.items.remove(&r.id);
            }
        }
    }

    #[test]
    fn hash_and_names_are_stable() {
        let a = item("komi:owner/repo", "komi", serde_json::json!({"x": 1}), 1);
        let b = item("komi:owner/repo", "komi", serde_json::json!({"x": 1}), 999);
        assert_eq!(item_hash(&a), item_hash(&b));
        let c = item("komi:owner/repo", "komi", serde_json::json!({"x": 2}), 1);
        assert_ne!(item_hash(&a), item_hash(&c));
        assert!(item_file("komi:owner/repo").ends_with(".json"));
        assert!(!item_file("fav:https://a/b?c=1").contains('/'));
    }

    #[test]
    fn new_local_item_is_uploaded_and_second_sync_is_noop() {
        let local = to_map(vec![item("komi:a/b", "komi", serde_json::json!({"n": "b"}), 10)]);
        let state = TargetState::default();
        let remote = BTreeMap::new();
        let plan = plan_sync(&local, &state, &remote, 100);
        assert_eq!(plan.push_active, 1);
        assert_eq!(plan.resolutions.len(), 1);
        assert!(plan.resolutions[0].upload.is_some());

        let mut st = state;
        apply_plan_to_state(&plan, &mut st);
        let remote = remote_from(&local);
        let plan2 = plan_sync(&local, &st, &remote, 200);
        assert_eq!(plan2.push_active, 0);
        assert_eq!(plan2.pull_active, 0);
        assert_eq!(plan2.conflicts.len(), 0);
    }

    #[test]
    fn new_remote_item_is_pulled() {
        let remote_item = item("fav:https://x/y", "fav", serde_json::json!({"url": "https://x/y"}), 10);
        let remote = to_map(vec![remote_item.clone()]);
        let re = remote_from(&remote);
        let plan = plan_sync(&BTreeMap::new(), &TargetState::default(), &re, 100);
        assert_eq!(plan.pull_active, 1);
        assert_eq!(plan.resolutions[0].apply.as_ref().unwrap().id, "fav:https://x/y");
    }

    #[test]
    fn local_delete_uploads_tombstone() {
        let local = to_map(vec![item("komi:a/b", "komi", serde_json::json!({"n": "b"}), 10)]);
        let mut st = TargetState::default();
        let plan = plan_sync(&local, &st, &BTreeMap::new(), 100);
        apply_plan_to_state(&plan, &mut st);
        // 本地删除该收藏
        let plan2 = plan_sync(&BTreeMap::new(), &st, &remote_from(&local), 200);
        assert_eq!(plan2.push_deleted, 1);
        let up = plan2.resolutions[0].upload.as_ref().unwrap();
        assert!(up.deleted);
    }

    #[test]
    fn remote_tombstone_deletes_local() {
        let local = to_map(vec![item("komi:a/b", "komi", serde_json::json!({"n": "b"}), 10)]);
        let mut st = TargetState::default();
        let plan = plan_sync(&local, &st, &BTreeMap::new(), 100);
        apply_plan_to_state(&plan, &mut st);
        let mut tomb = item("komi:a/b", "komi", Value::Null, 300);
        tomb.deleted = true;
        let remote = BTreeMap::from([(
            "komi:a/b".to_string(),
            RemoteEntry {
                hash: item_hash(&tomb),
                item: tomb,
                marker: "m2".into(),
            },
        )]);
        let plan2 = plan_sync(&local, &st, &remote, 400);
        assert_eq!(plan2.delete_local, 1);
        assert!(plan2.resolutions[0].delete_local);
    }

    #[test]
    fn both_modified_conflict_keeps_remote_and_archives_local() {
        let base = to_map(vec![item("komi:a/b", "komi", serde_json::json!({"v": 1}), 10)]);
        let mut st = TargetState::default();
        let plan = plan_sync(&base, &st, &BTreeMap::new(), 100);
        apply_plan_to_state(&plan, &mut st);
        let local = to_map(vec![item("komi:a/b", "komi", serde_json::json!({"v": 2}), 200)]);
        let remote_item = item("komi:a/b", "komi", serde_json::json!({"v": 3}), 250);
        let remote = BTreeMap::from([(
            "komi:a/b".to_string(),
            RemoteEntry {
                hash: item_hash(&remote_item),
                item: remote_item,
                marker: "m2".into(),
            },
        )]);
        let plan2 = plan_sync(&local, &st, &remote, 300);
        assert_eq!(plan2.conflicts.len(), 1);
        let r = &plan2.resolutions[0];
        assert_eq!(r.apply.as_ref().unwrap().payload["v"], 3);
        assert_eq!(r.conflict.as_ref().unwrap().local.as_ref().unwrap().payload["v"], 2);
        assert!(r.upload.is_none());
    }

    #[test]
    fn local_edit_survives_remote_delete() {
        let base = to_map(vec![item("fav:u", "fav", serde_json::json!({"url": "u", "title": "a"}), 10)]);
        let mut st = TargetState::default();
        let plan = plan_sync(&base, &st, &BTreeMap::new(), 100);
        apply_plan_to_state(&plan, &mut st);
        let local = to_map(vec![item("fav:u", "fav", serde_json::json!({"url": "u", "title": "b"}), 200)]);
        let mut tomb = item("fav:u", "fav", Value::Null, 250);
        tomb.deleted = true;
        let remote = BTreeMap::from([(
            "fav:u".to_string(),
            RemoteEntry {
                hash: item_hash(&tomb),
                item: tomb,
                marker: "m2".into(),
            },
        )]);
        let plan2 = plan_sync(&local, &st, &remote, 300);
        assert!(plan2.resolutions[0].upload.is_some());
        assert_eq!(plan2.conflicts.len(), 1);
    }

    #[test]
    fn propfind_parses_namespace_and_etag() {
        let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:">
  <d:response><d:href>/dav/sync/items/</d:href><d:propstat><d:prop><d:getetag>"abc"</d:getetag></d:prop></d:propstat></d:response>
  <d:response><d:href>/dav/sync/items/deadbeef.json</d:href><d:propstat><d:prop><d:getetag>"etag-1"</d:getetag><d:getlastmodified>Sun, 27 Dec 2026 01:00:00 GMT</d:getlastmodified></d:prop></d:propstat></d:response>
</d:multistatus>"#;
        let out = parse_propfind(xml);
        assert_eq!(out.len(), 2);
        assert!(out[0].0.ends_with("/items/"));
        assert_eq!(out[1].0, "/dav/sync/items/deadbeef.json");
        assert_eq!(out[1].1, "e:etag-1");
    }

    #[test]
    fn base64_matches_known_values() {
        assert_eq!(b64_encode(b"user:pass"), "dXNlcjpwYXNz");
        assert_eq!(b64_encode(b"a"), "YQ==");
        assert_eq!(b64_encode(b"ab"), "YWI=");
    }

    #[test]
    fn full_sync_two_devices_via_folder_target() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let orig_appdata = std::env::var_os("APPDATA");
        let base = std::env::temp_dir().join(format!(
            "armory-sync-e2e-{}",
            hash_str(&format!("{}", now_ms()))[..10].to_string()
        ));
        let dev_a = base.join("appdata-a");
        let dev_b = base.join("appdata-b");
        let target_dir = base.join("target");
        fs::create_dir_all(&dev_a).unwrap();
        fs::create_dir_all(&dev_b).unwrap();

        // ---- 设备 A：准备四类本地数据 ----
        std::env::set_var("APPDATA", &dev_a);
        let custom = CustomFile {
            entries: vec![Entry {
                id: "auto-vendor.app".into(),
                name: "Demo App".into(),
                category: "auto-discovered".into(),
                desc: "自动发现".into(),
                auto: true,
                custom: true,
                ..Default::default()
            }],
            categories: vec![],
            ignored: vec!["other.app".into()],
        };
        save_custom_file(&custom);
        let mut kf = crate::komi::KomiFile::default();
        kf.favorites.push(crate::komi::Repo {
            full_name: "owner/repo".into(),
            name: "repo".into(),
            description: "desc".into(),
            html_url: "https://github.com/owner/repo".into(),
            stars: 12,
            language: "Rust".into(),
            topics: vec!["windows".into()],
            pushed_at: "2026-12-01T00:00:00Z".into(),
            ..Default::default()
        });
        crate::komi::save(&kf);
        let favs = vec![FavItem {
            url: "https://pan.quark.cn/s/abc".into(),
            title: "测试收藏".into(),
            platform: "夸克网盘".into(),
            passcode: "1234".into(),
            time: "2026-12-27 10:00:00".into(),
        }];
        crate::yunx::save_favs(&favs);
        let mut login = PanLogin::default();
        login.add_account("quark", "__pus=a; __puus=b", false, "web", "13800000000");
        login.update_meta("quark", "quark", "昵称A", "13800000000");
        login.add_account(crate::video::COOKIE_BILIBILI, "SESSDATA=x; bili_jct=y", false, "cookie", "");
        crate::yunx::save_login(&login);

        let cfg = SyncConfig {
            kind: "folder".into(),
            folder: target_dir.to_string_lossy().to_string(),
            password: "device-pass".into(),
            ..Default::default()
        };
        // 目标目录里不应出现任何明文 Cookie / 标题 / 网址
        let rep_a = sync_now(&cfg).expect("A sync");
        assert_eq!(rep_a.pushed, 6, "应上传 app/ignore/komi/fav/2 个 cookie 共 6 条");
        assert!(rep_a.errors.is_empty());
        for ent in fs::read_dir(target_dir.join("items")).unwrap().flatten() {
            let txt = fs::read_to_string(ent.path()).unwrap();
            assert!(txt.contains(ENC_ITEM_FORMAT), "远端条目应为密文信封");
            assert!(!txt.contains("SESSDATA"), "远端不应出现 Cookie 明文");
            assert!(!txt.contains("owner/repo"), "远端不应出现收藏明文");
            assert!(!txt.contains("1234"), "远端不应出现提取码明文");
        }
        let info_txt = fs::read_to_string(target_dir.join("info.json")).unwrap();
        assert!(info_txt.contains("pbkdf2-hmac-sha256"));
        assert!(!info_txt.contains("device-pass"));

        // 错误密码：拒绝同步且不破坏远端
        let wrong = SyncConfig {
            password: "wrong-pass".into(),
            ..cfg.clone()
        };
        let err = sync_now(&wrong).expect_err("错误密码必须失败");
        assert!(err.contains("密码不正确"), "err={err}");

        // ---- 设备 B：空数据首次同步 → 全部下载 ----
        std::env::set_var("APPDATA", &dev_b);
        let rep_b = sync_now(&cfg).expect("B sync");
        assert_eq!(rep_b.pushed, 0);
        assert_eq!(rep_b.pulled, 6, "应用 6 条有效条目（含 2 个 Cookie 账号）");
        let cf_b = read_custom();
        assert!(cf_b.entries.iter().any(|e| e.id == "auto-vendor.app" && e.synced && e.auto));
        assert!(cf_b.ignored.iter().any(|x| x.eq_ignore_ascii_case("other.app")));
        let kf_b = crate::komi::load();
        assert_eq!(kf_b.favorites.len(), 1);
        assert_eq!(kf_b.favorites[0].full_name, "owner/repo");
        let fav_b = crate::yunx::load_favs();
        assert_eq!(fav_b.len(), 1);
        assert_eq!(fav_b[0].passcode, "1234");
        let login_b = crate::yunx::load_login();
        assert_eq!(login_b.get("quark"), "__pus=a; __puus=b");
        assert_eq!(login_b.get(crate::video::COOKIE_BILIBILI), "SESSDATA=x; bili_jct=y");
        assert_eq!(login_b.accounts_of("quark")[0].nickname, "昵称A");

        // B 再次同步：完全无变化（内容哈希一致）
        let rep_b2 = sync_now(&cfg).expect("B resync");
        assert_eq!((rep_b2.pushed, rep_b2.pulled, rep_b2.removed_remote), (0, 0, 0));

        // B 修改 YunX 收藏标题并删除 Komi 收藏 → 同步上传；A 同步后跟随变化
        let mut fav_b = crate::yunx::load_favs();
        fav_b[0].title = "新标题".into();
        crate::yunx::save_favs(&fav_b);
        let mut kf_b = crate::komi::load();
        kf_b.favorites.clear();
        crate::komi::save(&kf_b);
        let rep_b3 = sync_now(&cfg).expect("B edit sync");
        assert_eq!(rep_b3.pushed, 1);
        assert_eq!(rep_b3.removed_remote, 1);

        std::env::set_var("APPDATA", &dev_a);
        let rep_a2 = sync_now(&cfg).expect("A resync");
        assert_eq!(rep_a2.pulled, 1);
        assert_eq!(rep_a2.deleted_local, 1);
        let fav_a = crate::yunx::load_favs();
        assert_eq!(fav_a[0].title, "新标题");
        assert!(crate::komi::load().favorites.is_empty());

        // 还原环境变量并清理
        match orig_appdata {
            Some(v) => std::env::set_var("APPDATA", v),
            None => std::env::remove_var("APPDATA"),
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn sync_merges_same_account_with_different_cookie() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let orig_appdata = std::env::var_os("APPDATA");
        let base = std::env::temp_dir().join(format!(
            "armory-sync-dedupe-{}",
            hash_str(&format!("{}", now_ms()))[..10].to_string()
        ));
        let dev = base.join("appdata");
        fs::create_dir_all(&dev).unwrap();
        std::env::set_var("APPDATA", &dev);

        let mut login = PanLogin::default();
        login.add_account("quark", "__pus=local-cookie", false, "web", "13800000000");
        login.update_meta("quark", "quark", "昵称A", "13800000000");
        login.accounts.get_mut("quark").unwrap()[0].login_at = 10;
        crate::yunx::save_login(&login);

        // 远端/另一台设备上是同一账号，但会话 Cookie 不同
        let remote = PanAccount {
            id: "quark-remote".into(),
            cookie: "__pus=remote-cookie".into(),
            nickname: "昵称A".into(),
            account: "13800000000".into(),
            login_at: 100,
            via: "web".into(),
            ..Default::default()
        };
        let it = item(
            "cookie:quark:remotehash",
            "cookie",
            serde_json::json!({ "platform": "quark", "account": remote }),
            100,
        );
        apply_items(&[it], &[], &[], 100).unwrap();
        let after = crate::yunx::load_login();
        assert_eq!(after.account_count("quark"), 1, "同一账号不应变成两个账号");
        assert_eq!(after.get("quark"), "__pus=remote-cookie", "较新的会话 Cookie 应覆盖旧 Cookie");

        // 本地已有重复行时，读取 / 保存也会自动收敛
        let mut dup = after.clone();
        dup.accounts.get_mut("quark").unwrap().push(PanAccount {
            id: "quark-dup".into(),
            cookie: "__pus=another-cookie".into(),
            account: "13800000000".into(),
            login_at: 50,
            ..Default::default()
        });
        crate::yunx::save_login(&dup);
        assert_eq!(crate::yunx::load_login().account_count("quark"), 1);

        match orig_appdata {
            Some(v) => std::env::set_var("APPDATA", v),
            None => std::env::remove_var("APPDATA"),
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn export_then_import_merges_without_duplicates() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let orig_appdata = std::env::var_os("APPDATA");
        let base = std::env::temp_dir().join(format!(
            "armory-export-e2e-{}",
            hash_str(&format!("{}", now_ms()))[..10].to_string()
        ));
        let dev_a = base.join("appdata-a");
        let dev_b = base.join("appdata-b");
        let export_dir = base.join("export");
        fs::create_dir_all(&dev_a).unwrap();
        fs::create_dir_all(&dev_b).unwrap();

        std::env::set_var("APPDATA", &dev_a);
        let custom = CustomFile {
            entries: vec![Entry {
                id: "auto-demo.app".into(),
                name: "Demo".into(),
                category: "auto-discovered".into(),
                auto: true,
                custom: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        save_custom_file(&custom);
        let mut kf = crate::komi::KomiFile::default();
        kf.favorites.push(crate::komi::Repo {
            full_name: "a/b".into(),
            name: "b".into(),
            ..Default::default()
        });
        crate::komi::save(&kf);
        crate::yunx::save_favs(&[FavItem {
            url: "https://example.com/s/1".into(),
            title: "分享".into(),
            platform: "夸克网盘".into(),
            passcode: "abcd".into(),
            time: "2026-12-27 10:00:00".into(),
        }]);
        let mut login = PanLogin::default();
        login.add_account("baidu", "BDUSS=test-cookie", false, "cookie", "");
        login.update_meta("baidu", "baidu", "百度用户", "");
        crate::yunx::save_login(&login);

        let sum = export_to_folder(&export_dir, "export-pass").expect("export");
        assert_eq!((sum.apps, sum.komi, sum.favs, sum.cookies), (1, 1, 1, 1));
        assert!(sum.path.exists());
        let raw = fs::read_to_string(&sum.path).unwrap();
        assert!(raw.contains(EXPORT_FORMAT), "导出文件应为加密信封");
        assert!(!raw.contains("BDUSS=test-cookie"), "导出文件不应包含 Cookie 明文");
        assert!(!raw.contains("https://example.com/s/1"), "导出文件不应包含收藏明文");
        assert!(!raw.contains("auto-demo.app"), "导出文件不应包含应用明文");

        // 空密码导出应失败
        assert!(export_to_folder(&export_dir, "  ").is_err());

        std::env::set_var("APPDATA", &dev_b);
        // 错误密码导入必须明确失败，且不写入任何数据
        let wrong = import_file(&sum.path, "bad-pass").expect_err("错误密码应失败");
        assert!(wrong.contains("密码不正确"), "err={wrong}");
        assert!(read_custom().entries.is_empty());
        // 未加密的旧备份仍可读取（兼容）
        let rep = import_file(&sum.path, "export-pass").expect("import");
        assert_eq!((rep.total, rep.added, rep.updated, rep.unchanged), (4, 4, 0, 0));
        assert!(read_custom().entries.iter().any(|e| e.id == "auto-demo.app" && e.synced));
        assert_eq!(crate::komi::load().favorites.len(), 1);
        assert_eq!(crate::yunx::load_favs().len(), 1);
        let login_b = crate::yunx::load_login();
        assert_eq!(login_b.get("baidu"), "BDUSS=test-cookie");
        assert_eq!(login_b.accounts_of("baidu")[0].nickname, "百度用户");

        // 再次导入同一份备份：全部保持不变，不产生重复
        let rep2 = import_file(&sum.path, "export-pass").expect("import again");
        assert_eq!((rep2.added, rep2.updated, rep2.unchanged), (0, 0, 4));
        assert_eq!(read_custom().entries.len(), 1);
        assert_eq!(crate::komi::load().favorites.len(), 1);
        assert_eq!(crate::yunx::load_favs().len(), 1);
        assert_eq!(crate::yunx::load_login().accounts_of("baidu").len(), 1);

        match orig_appdata {
            Some(v) => std::env::set_var("APPDATA", v),
            None => std::env::remove_var("APPDATA"),
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn secrets_sync_and_export_roundtrip() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let orig_appdata = std::env::var_os("APPDATA");
        let base = std::env::temp_dir().join(format!(
            "armory-sync-secret-e2e-{}",
            hash_str(&format!("{}", now_ms()))[..10].to_string()
        ));
        let dev_a = base.join("appdata-a");
        let dev_b = base.join("appdata-b");
        let dev_c = base.join("appdata-c");
        let target_dir = base.join("target");
        let export_dir = base.join("export");
        for d in [&dev_a, &dev_b, &dev_c] {
            fs::create_dir_all(d).unwrap();
        }

        // ---- 设备 A：settings.json 中填写了 GitHub / Gitee 密钥 ----
        std::env::set_var("APPDATA", &dev_a);
        let sa = Settings {
            theme: "dark".into(),
            github_token: "ghp_secret_1".into(),
            gitee_token: "gitee-secret-1".into(),
            ..Default::default()
        };
        fs::write(
            crate::util::appdata_dir().join("settings.json"),
            serde_json::to_string_pretty(&sa).unwrap(),
        )
        .unwrap();
        let cfg = SyncConfig {
            kind: "folder".into(),
            folder: target_dir.to_string_lossy().to_string(),
            password: "device-pass".into(),
            ..Default::default()
        };
        let rep_a = sync_now(&cfg).expect("A sync");
        assert_eq!(rep_a.pushed, 2, "应上传 GitHub / Gitee 两条密钥");
        for ent in fs::read_dir(target_dir.join("items")).unwrap().flatten() {
            let txt = fs::read_to_string(ent.path()).unwrap();
            assert!(!txt.contains("ghp_secret_1"), "远端不应出现 GitHub 密钥明文");
            assert!(!txt.contains("gitee-secret-1"), "远端不应出现 Gitee 密钥明文");
        }

        // ---- 设备 B：已有其它设置，同步后只补入密钥，不覆盖其它字段 ----
        std::env::set_var("APPDATA", &dev_b);
        let sb = Settings {
            theme: "light".into(),
            concurrency: 7,
            ..Default::default()
        };
        fs::write(
            crate::util::appdata_dir().join("settings.json"),
            serde_json::to_string_pretty(&sb).unwrap(),
        )
        .unwrap();
        let rep_b = sync_now(&cfg).expect("B sync");
        assert_eq!(rep_b.pulled, 2);
        let rb = read_settings_raw();
        assert_eq!(rb.github_token, "ghp_secret_1");
        assert_eq!(rb.gitee_token, "gitee-secret-1");
        assert_eq!(rb.theme, "light");
        assert_eq!(rb.concurrency, 7);

        // ---- B 更换 Gitee 密钥 → A 同步后跟随更新 ----
        set_settings_token("gitee", "gitee-secret-2");
        let rep_b2 = sync_now(&cfg).expect("B edit sync");
        assert_eq!(rep_b2.pushed, 1);
        std::env::set_var("APPDATA", &dev_a);
        let rep_a2 = sync_now(&cfg).expect("A pull");
        assert_eq!(rep_a2.pulled, 1);
        let ra = read_settings_raw();
        assert_eq!(ra.gitee_token, "gitee-secret-2");
        assert_eq!(ra.theme, "dark", "同步密钥不应覆盖其它设置");

        // ---- A 清空 GitHub 密钥 → 墓碑同步，B 端随之清空 ----
        set_settings_token("github", "");
        sync_now(&cfg).expect("A clear sync");
        std::env::set_var("APPDATA", &dev_b);
        sync_now(&cfg).expect("B apply clear");
        let rb2 = read_settings_raw();
        assert!(rb2.github_token.is_empty());
        assert_eq!(rb2.gitee_token, "gitee-secret-2");

        // ---- 导出 / 导入：密钥随加密备份迁移 ----
        let sum = export_to_folder(&export_dir, "export-pass").expect("export");
        assert_eq!(sum.secrets, 1);
        assert!(sum.summary().contains("GitHub / Gitee 密钥 1"));
        let raw = fs::read_to_string(&sum.path).unwrap();
        assert!(!raw.contains("gitee-secret-2"), "导出文件不应包含密钥明文");

        std::env::set_var("APPDATA", &dev_c);
        let sc = Settings {
            theme: "system".into(),
            concurrency: 3,
            ..Default::default()
        };
        fs::write(
            crate::util::appdata_dir().join("settings.json"),
            serde_json::to_string_pretty(&sc).unwrap(),
        )
        .unwrap();
        let rep = import_file(&sum.path, "export-pass").expect("import");
        assert_eq!((rep.total, rep.added), (1, 1));
        let rc = read_settings_raw();
        assert_eq!(rc.gitee_token, "gitee-secret-2");
        assert_eq!(rc.theme, "system");
        assert_eq!(rc.concurrency, 3);
        let rep2 = import_file(&sum.path, "export-pass").expect("import again");
        assert_eq!((rep2.added, rep2.updated, rep2.unchanged), (0, 0, 1));

        match orig_appdata {
            Some(v) => std::env::set_var("APPDATA", v),
            None => std::env::remove_var("APPDATA"),
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn folder_target_roundtrip() {
        let dir = std::env::temp_dir().join(format!("armory-sync-test-{}", hash_str(&format!("{}", now_ms()))[..10].to_string()));
        let target = FolderRemote::new(&dir.to_string_lossy());
        let tgt = Target::Folder(FolderRemote::new(&dir.to_string_lossy()));
        let cipher = tgt.prepare("roundtrip-pass").unwrap();
        // 同一密码再次准备应成功（通过 key_check 校验），错误密码应失败
        assert!(tgt.prepare("roundtrip-pass").is_ok());
        let err = tgt.prepare("other-pass").err().unwrap();
        assert!(err.contains("密码不正确"), "err={err}");
        let it = item("fav:https://example.com/a", "fav", serde_json::json!({"url":"https://example.com/a"}), 42);
        let file = item_file(&it.id);
        let marker = target.put_item(&file, &it, &cipher).unwrap();
        assert!(!marker.is_empty());
        let raw = fs::read_to_string(dir.join("items").join(&file)).unwrap();
        assert!(!raw.contains("https://example.com/a"));
        assert!(decrypt_item(&cipher, &file, &raw).unwrap().is_some());
        // 换到别的文件名（AAD 不匹配）或错误密钥不能解密
        assert!(decrypt_item(&cipher, "other.json", &raw).is_err());
        let wrong_cipher = Cipher::derive("other-pass", &[7u8; SALT_LEN], KDF_ITERATIONS).unwrap();
        assert!(decrypt_item(&wrong_cipher, &file, &raw).is_err());
        let list = target.list_items().unwrap();
        assert!(list.contains_key(&file));
        let got = target.get_item(&file, &cipher).unwrap().unwrap();
        assert_eq!(got.id, it.id);
        assert_eq!(item_hash(&got), item_hash(&it));
        target.delete_file(&format!("items/{}", file)).unwrap();
        assert!(target.get_item(&file, &cipher).unwrap().is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 内存版云盘后端：模拟「同名文件已存在时上传失败」「新上传生成新 id / 新时间」的云盘行为
    #[derive(Default)]
    struct MockPanState {
        next_id: u64,
        clock: i64,
        entries: HashMap<String, crate::drive::Entry>,
        children: HashMap<String, Vec<String>>,
        files: HashMap<String, Vec<u8>>,
        uploads: u64,
    }

    struct MockPanBackend {
        st: std::sync::Mutex<MockPanState>,
    }

    impl MockPanBackend {
        fn new() -> std::sync::Arc<Self> {
            std::sync::Arc::new(MockPanBackend {
                st: std::sync::Mutex::new(MockPanState::default()),
            })
        }

        fn read_all(&self, name: &str) -> Vec<Vec<u8>> {
            let st = self.st.lock().unwrap_or_else(|e| e.into_inner());
            st.entries
                .values()
                .filter(|e| !e.is_dir && e.name == name)
                .filter_map(|e| st.files.get(&e.id).cloned())
                .collect()
        }
    }

    impl PanBackend for MockPanBackend {
        fn list(&self, dir: &str) -> Result<Vec<crate::drive::Entry>, String> {
            let st = self.st.lock().unwrap_or_else(|e| e.into_inner());
            let mut out = Vec::new();
            for id in st.children.get(dir).cloned().unwrap_or_default() {
                if let Some(e) = st.entries.get(&id) {
                    out.push(e.clone());
                }
            }
            Ok(out)
        }

        fn mkdir(&self, parent: &str, name: &str) -> Result<(), String> {
            let mut st = self.st.lock().unwrap_or_else(|e| e.into_inner());
            if st
                .children
                .get(parent)
                .map(|ids| ids.iter().any(|id| st.entries.get(id).map(|e| e.is_dir && e.name == name).unwrap_or(false)))
                .unwrap_or(false)
            {
                return Err(format!("同名目录已存在：{}", name));
            }
            st.next_id += 1;
            let id = format!("d{}", st.next_id);
            let e = crate::drive::Entry {
                id: id.clone(),
                parent: parent.to_string(),
                name: name.to_string(),
                size: 0,
                is_dir: true,
                token: String::new(),
                mtime: 0,
            };
            st.entries.insert(id.clone(), e);
            st.children.entry(parent.to_string()).or_default().push(id);
            Ok(())
        }

        fn upload(&self, dir: &str, local: &Path, name: &str) -> Result<(), String> {
            let data = fs::read(local).map_err(|e| e.to_string())?;
            let mut st = self.st.lock().unwrap_or_else(|e| e.into_inner());
            let exists = st
                .children
                .get(dir)
                .map(|ids| ids.iter().any(|id| st.entries.get(id).map(|e| !e.is_dir && e.name == name).unwrap_or(false)))
                .unwrap_or(false);
            if exists {
                return Err(format!("同名文件已存在：{}", name));
            }
            st.next_id += 1;
            st.clock += 1;
            st.uploads += 1;
            let id = format!("f{}", st.next_id);
            let e = crate::drive::Entry {
                id: id.clone(),
                parent: dir.to_string(),
                name: name.to_string(),
                size: data.len() as u64,
                is_dir: false,
                token: String::new(),
                mtime: st.clock,
            };
            st.entries.insert(id.clone(), e);
            st.files.insert(id.clone(), data);
            st.children.entry(dir.to_string()).or_default().push(id);
            Ok(())
        }

        fn download(&self, e: &crate::drive::Entry) -> Result<Vec<u8>, String> {
            self.st
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .files
                .get(&e.id)
                .cloned()
                .ok_or_else(|| format!("文件不存在：{}", e.name))
        }

        fn delete(&self, e: &crate::drive::Entry) -> Result<(), String> {
            let mut st = self.st.lock().unwrap_or_else(|e| e.into_inner());
            st.entries.remove(&e.id);
            st.files.remove(&e.id);
            if let Some(list) = st.children.get_mut(&e.parent) {
                list.retain(|x| x != &e.id);
            }
            Ok(())
        }
    }

    #[test]
    fn pan_target_roundtrip_with_mock_backend() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let orig_appdata = std::env::var_os("APPDATA");
        let base = std::env::temp_dir().join(format!(
            "armory-sync-pan-{}",
            hash_str(&format!("{}", now_ms()))[..10].to_string()
        ));
        let dev = base.join("appdata");
        fs::create_dir_all(&dev).unwrap();
        std::env::set_var("APPDATA", &dev);

        let backend = MockPanBackend::new();
        let tgt = Target::Pan(PanRemote::with_backend(backend.clone(), "测试云盘", ""));

        // 首次准备：自动建 ArmorySync/items 与 info.json，密码校验生效
        let cipher = tgt.prepare("pan-pass").unwrap();
        assert!(tgt.prepare("pan-pass").is_ok());
        let err = tgt.prepare("wrong-pass").err().unwrap();
        assert!(err.contains("密码不正确"), "err={err}");
        let dirs: Vec<String> = backend.st.lock().unwrap_or_else(|e| e.into_inner()).entries.values().filter(|e| e.is_dir).map(|e| e.name.clone()).collect();
        assert!(dirs.contains(&"ArmorySync".to_string()), "dirs={dirs:?}");
        assert!(dirs.contains(&"items".to_string()), "dirs={dirs:?}");
        assert!(!backend.read_all("info.json").is_empty(), "应写入 info.json");

        // 上传条目：远端是密文，标记非空，列表可读回
        let it = item("fav:https://example.com/a", "fav", serde_json::json!({"url":"https://example.com/a"}), 42);
        let file = item_file(&it.id);
        let marker = tgt.put_item(&file, &it, &cipher).unwrap();
        assert!(marker.starts_with("u:"), "marker={marker}");
        let list = tgt.list_items().unwrap();
        assert_eq!(list.len(), 1);
        assert!(list.get(&file).unwrap().starts_with("p:"), "list={list:?}");
        let raw = backend.read_all(&file);
        assert_eq!(raw.len(), 1);
        assert!(!String::from_utf8_lossy(&raw[0]).contains("https://example.com/a"), "远端不应出现明文");
        let got = tgt.get_item(&file, &cipher).unwrap().unwrap();
        assert_eq!(got.id, it.id);
        assert_eq!(item_hash(&got), item_hash(&it));

        // 覆盖同一条目：旧文件先删后传，不产生同名副本，标记随之更新
        let it2 = item(&it.id, "fav", serde_json::json!({"url":"https://example.com/a","v":2}), 43);
        let marker2 = tgt.put_item(&file, &it2, &cipher).unwrap();
        assert_ne!(marker, marker2);
        assert_eq!(tgt.list_items().unwrap().len(), 1);
        assert_eq!(backend.read_all(&file).len(), 1, "覆盖后云端只应保留一个同名文件");
        let got2 = tgt.get_item(&file, &cipher).unwrap().unwrap();
        assert_eq!(got2.updated_time, 43);

        // 同步锁：另一台设备在锁有效期内被拒绝，释放后可获取
        let g1 = tgt.lock("dev-a").unwrap();
        let err = tgt.lock("dev-b").err().unwrap();
        assert!(err.contains("另一台设备"), "err={err}");
        drop(g1);
        assert!(tgt.lock("dev-b").is_ok());
        assert!(backend.read_all(PAN_LOCK_FILE).is_empty(), "锁释放后应删除锁文件");

        // 删除条目
        tgt.delete_file(&format!("items/{}", file)).unwrap();
        assert!(tgt.get_item(&file, &cipher).unwrap().is_none());
        assert!(tgt.list_items().unwrap().is_empty());

        match orig_appdata {
            Some(v) => std::env::set_var("APPDATA", v),
            None => std::env::remove_var("APPDATA"),
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn pan_upload_batch_concurrent() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let orig_appdata = std::env::var_os("APPDATA");
        let base = std::env::temp_dir().join(format!(
            "armory-sync-pan-batch-{}",
            hash_str(&format!("{}", now_ms()))[..10].to_string()
        ));
        let dev = base.join("appdata");
        fs::create_dir_all(&dev).unwrap();
        std::env::set_var("APPDATA", &dev);

        let backend = MockPanBackend::new();
        let tgt = Target::Pan(PanRemote::with_backend(backend.clone(), "测试云盘", ""));
        let cipher = tgt.prepare("pan-pass").unwrap();
        let mut batch = Vec::new();
        for i in 0..8 {
            let it = item(
                &format!("fav:https://example.com/batch/{}", i),
                "fav",
                serde_json::json!({"url": format!("https://example.com/batch/{}", i)}),
                100 + i,
            );
            batch.push((item_file(&it.id), it));
        }
        let bodies: Vec<(String, Vec<u8>)> = batch
            .iter()
            .map(|(f, it)| (f.clone(), encrypt_item(&cipher, f, it).unwrap().into_bytes()))
            .collect();
        let results = match &tgt {
            Target::Pan(p) => p.upload_batch(&bodies, 4),
            _ => unreachable!(),
        };
        assert_eq!(results.len(), 8);
        assert!(results.iter().all(|r| r.is_ok()), "results={results:?}");
        let list = tgt.list_items().unwrap();
        assert_eq!(list.len(), 8);
        for (f, it) in &batch {
            assert!(list.contains_key(f), "缺少并发上传条目 {}", f);
            let got = tgt.get_item(f, &cipher).unwrap().unwrap();
            assert_eq!(got.id, it.id);
            assert_eq!(backend.read_all(f).len(), 1, "并发上传不应产生同名副本");
        }
        // 覆盖其中 3 条（并发）：先删后传，不产生副本
        let mut again = Vec::new();
        for (f, it) in batch.iter().take(3) {
            let it2 = item(&it.id, "fav", serde_json::json!({"url": "updated", "n": it.updated_time}), 200);
            again.push((f.clone(), it2));
        }
        let bodies2: Vec<(String, Vec<u8>)> = again
            .iter()
            .map(|(f, it)| (f.clone(), encrypt_item(&cipher, f, it).unwrap().into_bytes()))
            .collect();
        let results2 = match &tgt {
            Target::Pan(p) => p.upload_batch(&bodies2, 4),
            _ => unreachable!(),
        };
        assert!(results2.iter().all(|r| r.is_ok()), "results2={results2:?}");
        assert_eq!(tgt.list_items().unwrap().len(), 8);
        for (f, _) in &again {
            assert_eq!(backend.read_all(f).len(), 1, "覆盖后云端只应保留一个同名文件");
        }

        match orig_appdata {
            Some(v) => std::env::set_var("APPDATA", v),
            None => std::env::remove_var("APPDATA"),
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn pan_pack_migration_and_noop_upload() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let orig_appdata = std::env::var_os("APPDATA");
        let base = std::env::temp_dir().join(format!(
            "armory-sync-pan-pack-{}",
            hash_str(&format!("{}", now_ms()))[..10].to_string()
        ));
        let dev = base.join("appdata");
        fs::create_dir_all(&dev).unwrap();
        std::env::set_var("APPDATA", &dev);

        let backend = MockPanBackend::new();
        let tgt = Target::Pan(PanRemote::with_backend(backend.clone(), "测试云盘", ""));
        let cipher = tgt.prepare("pan-pass").unwrap();
        let mut all = Vec::new();
        for i in 0..5 {
            let it = item(
                &format!("fav:https://example.com/pack/{}", i),
                "fav",
                serde_json::json!({"url": format!("https://example.com/pack/{}", i)}),
                10 + i,
            );
            tgt.put_item(&item_file(&it.id), &it, &cipher).unwrap();
            all.push(it);
        }
        assert_eq!(backend.st.lock().unwrap().uploads, 6, "info.json + 旧版逐条目上传 5 次");

        let (read, _) = tgt.pan_read_all(&cipher, &TargetState::default()).unwrap();
        assert_eq!(read.len(), 5);
        let uploads_before = backend.st.lock().unwrap().uploads;
        let pack = tgt.pan_write_pack(&cipher, &read, "").unwrap();
        assert!(pack.starts_with("pack-") && pack.ends_with(".json"), "pack={pack}");
        assert_eq!(backend.st.lock().unwrap().uploads, uploads_before + 1, "迁移只上传 1 个文件");
        let files: Vec<String> = tgt.list_items().unwrap().keys().cloned().collect();
        assert_eq!(files, vec![pack.clone()], "旧单条目文件应全部清理，仅保留 1 个 pack");
        assert!(!String::from_utf8_lossy(&backend.read_all(&pack)[0]).contains("example.com/pack"), "pack 不应含明文");

        // 内容未变：零上传
        let (read2, cur) = tgt.pan_read_all(&cipher, &TargetState::default()).unwrap();
        assert_eq!(cur, pack);
        assert_eq!(read2.len(), 5);
        let uploads_before = backend.st.lock().unwrap().uploads;
        let pack2 = tgt.pan_write_pack(&cipher, &read2, &cur).unwrap();
        assert_eq!(pack2, pack);
        assert_eq!(backend.st.lock().unwrap().uploads, uploads_before, "无变更必须零上传");

        // 修改一条：新 pack 替换旧 pack，仍只有 1 个文件
        let mut read3 = read2;
        read3[0].updated_time = 999;
        let pack3 = tgt.pan_write_pack(&cipher, &read3, &pack).unwrap();
        assert_ne!(pack3, pack);
        assert_eq!(backend.st.lock().unwrap().uploads, uploads_before + 1);
        assert_eq!(tgt.list_items().unwrap().len(), 1);
        let (read4, cur4) = tgt.pan_read_all(&cipher, &TargetState::default()).unwrap();
        assert_eq!(cur4, pack3);
        assert_eq!(read4.len(), 5);

        match orig_appdata {
            Some(v) => std::env::set_var("APPDATA", v),
            None => std::env::remove_var("APPDATA"),
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn pan_sync_config_key_and_validation() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let orig_appdata = std::env::var_os("APPDATA");
        let base = std::env::temp_dir().join(format!(
            "armory-sync-pan-cfg-{}",
            hash_str(&format!("{}", now_ms()))[..10].to_string()
        ));
        let dev = base.join("appdata");
        fs::create_dir_all(&dev).unwrap();
        std::env::set_var("APPDATA", &dev);

        // 平台白名单与目录名归一化
        assert!(is_pan_sync_platform("quark"));
        assert!(is_pan_sync_platform(" QUARK "));
        assert!(!is_pan_sync_platform("115"), "115 不支持上传，不应作为同步目标");
        assert!(!is_pan_sync_platform("lanzou"), "蓝奏云不支持下载直链，不应作为同步目标");
        assert!(!is_pan_sync_platform("webdav"), "WebDAV 走独立目标类型");
        assert_eq!(pan_dir_name(""), DEFAULT_PAN_DIR);
        assert_eq!(pan_dir_name("  /我的同步/ "), "我的同步");
        assert_eq!(pan_dir_name("a:b"), "a_b");

        let cfg = SyncConfig {
            kind: "pan".into(),
            pan_platform: "Quark".into(),
            pan_dir: "".into(),
            password: "p".into(),
            ..Default::default()
        };
        assert!(cfg.is_pan());
        assert!(!cfg.is_webdav());
        assert_eq!(cfg.target_key(), format!("pan|quark|{}", DEFAULT_PAN_DIR.to_ascii_lowercase()));

        let other = SyncConfig {
            pan_dir: "另一个目录".into(),
            ..cfg.clone()
        };
        assert_ne!(cfg.target_key(), other.target_key(), "不同同步目录必须隔离同步状态");

        // 未登录：validate 给出明确提示；登录后通过
        crate::yunx::save_login(&PanLogin::default());
        let err = cfg.validate().err().unwrap();
        assert!(err.contains("请先在「账号」页登录"), "err={err}");
        assert!(!cfg.is_configured(), "未登录时不应触发自动同步");
        let mut login = PanLogin::default();
        login.add_account("quark", "__pus=test; __puus=test", false, "web", "13800000000");
        crate::yunx::save_login(&login);
        assert!(cfg.validate().is_ok());
        assert!(cfg.is_configured());

        // 不支持的平台
        let bad = SyncConfig {
            pan_platform: "115".into(),
            ..cfg.clone()
        };
        assert!(bad.validate().is_err());
        assert!(!bad.is_configured());

        // 加密密码必填
        let no_pass = SyncConfig {
            password: String::new(),
            ..cfg.clone()
        };
        assert!(no_pass.validate().is_err());
        assert!(!no_pass.is_configured());

        // 未知平台构造目标失败
        let err = PanRemote::new("", "").err().unwrap();
        assert!(err.contains("请选择同步用的云盘"), "err={err}");
        let err = PanRemote::new("115", "").err().unwrap();
        assert!(err.contains("不支持"), "err={err}");

        match orig_appdata {
            Some(v) => std::env::set_var("APPDATA", v),
            None => std::env::remove_var("APPDATA"),
        }
        let _ = fs::remove_dir_all(&base);
    }
}