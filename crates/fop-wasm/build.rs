/// The stack of the module. That of JavaScript, on which local variables are, has about
/// 1 MB; it has to end first, because then an error can be caught.
const STACK_SIZE: usize = 8 * 1024 * 1024;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg-cdylib=-zstack-size={STACK_SIZE}");
    }
}
