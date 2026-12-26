fn main() {
    println!("cargo::rerun-if-changed=assets/alibi.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/alibi.ico")
        .set("ProductName", "Alibi")
        .set("FileDescription", "Alibi")
        .compile()
        .expect("the icon goes into the program");
}
