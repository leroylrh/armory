fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Software Hub");
        res.set("FileDescription", "Software Hub - one-click install & update");
        res.set("ProductVersion", "1.17.1");
        res.set("FileVersion", "1.17.1.0");
        let _ = res.compile();
    }
}