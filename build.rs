//! Gives the exe its icon.

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=icon/icon.ico");
    winresource::WindowsResource::new().set_icon("icon/icon.ico").compile()
}
