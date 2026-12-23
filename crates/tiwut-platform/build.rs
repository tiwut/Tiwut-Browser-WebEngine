use std::env;
use std::path::PathBuf;
use std::process::Command;

fn compile_c_obj(src: &str, out_obj: &PathBuf, is_objc: bool) {
    let mut cmd = Command::new("clang");
    cmd.arg("-c")
        .arg(src)
        .arg("-o")
        .arg(out_obj)
        .arg("-O2")
        .arg("-fPIC")
        .arg("-Wall")
        .arg("-Wextra")
        .arg("-Werror=implicit-function-declaration");
    if is_objc {
        cmd.arg("-fobjc-arc");
    }
    let status = cmd.status().expect("failed to invoke clang");
    assert!(status.success(), "clang failed compiling {src}");
    println!("cargo:rerun-if-changed={src}");
}

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();

    let mut objs = Vec::new();
    let unix_obj = out_dir.join("unix_sys.o");
    compile_c_obj("src/unix_sys.c", &unix_obj, false);
    objs.push(unix_obj);

    if target_os == "macos" {
        for (src, name) in [
            ("src/macos_sandbox.m", "macos_sandbox.o"),
            ("src/macos_fonts.m", "macos_fonts.o"),
            ("src/macos_window.m", "macos_window.o"),
        ] {
            let obj = out_dir.join(name);
            compile_c_obj(src, &obj, true);
            objs.push(obj);
        }

        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=CoreGraphics");
        println!("cargo:rustc-link-lib=framework=CoreText");
        println!("cargo:rustc-link-lib=framework=CoreFoundation");
        println!("cargo:rustc-link-lib=framework=QuartzCore");
        println!("cargo:rustc-link-lib=framework=Metal");
        println!("cargo:rustc-link-lib=framework=ImageIO");
    }

    let archive = out_dir.join("libtiwut_platform_native.a");
    let _ = std::fs::remove_file(&archive);
    let mut ar = Command::new("ar");
    ar.arg("crs").arg(&archive);
    for obj in &objs {
        ar.arg(obj);
    }
    let status = ar.status().expect("failed to invoke ar");
    assert!(status.success(), "ar failed creating static archive");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=tiwut_platform_native");
}
