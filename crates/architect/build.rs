//! Gives the program the name that Task Manager shows.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let mut about = winresource::WindowsResource::new();
    about
        .set("FileDescription", "The Architect")
        .set("ProductName", "The Architect");
    about
        .compile()
        .expect("the resource compiler of the Windows SDK is needed");
}
