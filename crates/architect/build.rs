//! Gives the program its icon, and the name that Task Manager shows.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=icon/architect.ico");
    let mut about = winresource::WindowsResource::new();
    about
        .set("FileDescription", "The Architect")
        .set("ProductName", "The Architect");
    about.set_icon("icon/architect.ico");
    about
        .compile()
        .expect("the resource compiler of the Windows SDK is needed");
}
