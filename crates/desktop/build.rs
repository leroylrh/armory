fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon.ico");
        res.set("ProductName", "Armory");
        res.set("FileDescription", "Armory - local software inventory, one-click install & update");
        res.set("ProductVersion", "2.2.5");
        res.set("FileVersion", "2.2.5.0");
        // winresource 默认通过 `reg query` 查 Windows Kits 根目录定位 rc.exe；
        // 在受限环境（reg.exe 被安全策略拦截）会静默失败并选中相对路径 'bin\x64\rc.exe'，
        // rc 编译报 RC1107，图标与版本资源全部丢失。这里显式定位 rc.exe 兜底。
        if let Some(toolkit) = find_windows_kits_toolkit() {
            res.set_toolkit_path(toolkit.to_str().expect("toolkit path utf-8"));
        }
        // 不再静默吞错：资源编译失败必须让构建失败，避免发出无版本信息的 exe
        if let Err(e) = res.compile() {
            panic!("winresource compile failed: {e}");
        }
    }
}

/// 在 Windows Kits 安装目录里找最新版本的 rc.exe 所在目录（bin/<ver>/x64，rc.exe 直接位于其下）
fn find_windows_kits_toolkit() -> Option<std::path::PathBuf> {
    let root = std::path::Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut vers: Vec<std::path::PathBuf> = std::fs::read_dir(root)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().starts_with("10."))
                .unwrap_or(false)
        })
        .collect();
    vers.sort();
    let dir = vers.pop()?;
    let rc = dir.join("x64").join("rc.exe");
    rc.exists().then_some(dir.join("x64"))
}
