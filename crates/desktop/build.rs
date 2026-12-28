fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon.ico");
        res.set("ProductName", "Armory");
        res.set("FileDescription", "Armory - local software inventory, one-click install & update");
        res.set("ProductVersion", "1.23.0");
        res.set("FileVersion", "1.23.0.0");
        let _ = res.compile();
    }
}