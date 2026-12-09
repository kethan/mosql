// The in-process libcurl backend links the system's libcurl.
//
// The development image carries the runtime library but not the
// development symlink, so the exact file name is given to the linker
// when the symlink is missing. `curl-config` is asked first, because a
// machine that has the development package knows better.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_LIBCURL").is_none() {
        return;
    }
    if let Ok(out) = std::process::Command::new("curl-config")
        .arg("--libs")
        .output()
    {
        if out.status.success() {
            for flag in String::from_utf8_lossy(&out.stdout).split_whitespace() {
                if let Some(lib) = flag.strip_prefix("-l") {
                    println!("cargo:rustc-link-lib=dylib={lib}");
                    return;
                }
            }
        }
    }
    // No development package: link the runtime library by its exact name.
    println!("cargo:rustc-link-arg=-l:libcurl.so.4");
}
