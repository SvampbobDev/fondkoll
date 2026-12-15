//! Embeds the program icon (`assets/icon/fondkoll.ico`) and version details in
//! the Windows executable, so Explorer, shortcuts and the taskbar show it.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon/fondkoll.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icon/fondkoll.ico");
        res.set("FileDescription", "Fondkoll");
        res.set("ProductName", "Fondkoll");
        if let Err(e) = res.compile() {
            // A build without the resource compiler still works, just without the icon.
            println!("cargo:warning=program icon not embedded: {e}");
        }
    }
}
