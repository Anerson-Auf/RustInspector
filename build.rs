fn main() {
    println!("cargo:rerun-if-changed=assets/inspector.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/inspector.ico")
        .set("ProductName", "RustInspector")
        .set("FileDescription", "RustInspector")
        .compile()
        .expect("Windows resource");
}
