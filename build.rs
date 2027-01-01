fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app.ico");
        res.set("ProductName", "9Router Desktop");
        res.set("FileDescription", "9Router Standalone Desktop App");
        res.set("LegalCopyright", "9Router Desktop");
        if let Err(e) = res.compile() {
            println!("cargo:warning=failed to embed Windows icon resource: {e}");
        }
    }
}
