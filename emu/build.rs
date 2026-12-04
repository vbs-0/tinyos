use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/tinyos.ico");
    println!("cargo:rerun-if-changed=tinyos.manifest");
    println!("cargo:rerun-if-changed=tinyos.rc");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // The shipped build uses the GNU toolchain (see Makefile), whose windres emits a COFF
    // resource object. Do not feed that object to MSVC's linker; CI's MSVC build runs without
    // the icon rather than risking a link failure.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu") {
        println!("cargo:warning=the TinyOS icon is embedded by the GNU toolchain build only");
        return;
    }

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by cargo"));
    let resource = out.join("tinyos.res.o");
    let candidates = ["windres", r"C:\mingw64\bin\windres.exe", r"C:\msys64\mingw64\bin\windres.exe"];
    let mut found = false;
    let mut last_error = String::new();
    for windres in candidates {
        match Command::new(windres)
            .args(["--input", "tinyos.rc", "--output", resource.to_str().expect("UTF-8 OUT_DIR"), "--output-format=coff"])
            .output()
        {
            Ok(output) if output.status.success() => {
                println!("cargo:rustc-link-arg-bins={}", resource.display());
                return;
            }
            Ok(output) => {
                found = true;
                last_error = format!("{windres}: {}", String::from_utf8_lossy(&output.stderr));
            }
            Err(error) => {
                last_error = format!("{windres}: {error}");
            }
        }
    }
    if found {
        panic!("could not compile the TinyOS icon resource ({last_error})");
    }
    // CI's MSVC image does not always have MinGW's windres. The GNU release build does, so the
    // shipped launcher has an icon; a toolchain without windres still builds, just without one.
    println!("cargo:warning=windres not found; building without the TinyOS icon ({last_error})");
}
