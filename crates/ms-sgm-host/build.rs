use std::env;
use std::path::PathBuf;

fn main() {
    // Re-run if the bridge sources change.
    println!("cargo:rerun-if-changed=../../cpp/src/ms_sgm_bridge.cpp");
    println!("cargo:rerun-if-changed=../../cpp/include/ms_sgm_bridge.h");
    println!("cargo:rerun-if-changed=../../cpp/include/emp-ag2pc/leaky_deltaot.h");
    println!("cargo:rerun-if-changed=../../cpp/include/emp-ag2pc/fpre.h");
    println!("cargo:rerun-if-changed=../../cpp/include/emp-ag2pc/2pc.h");
    println!("cargo:rerun-if-env-changed=MS_SGM_USE_EMP");
    println!("cargo:rerun-if-env-changed=EMP_PREFIX");

    // Only compile/link the C++ bridge when the `emp-ffi` feature is enabled.
    // Otherwise the Rust side provides pure-Rust stubs (feature `stub-crypto`).
    let emp_ffi = std::env::var("CARGO_FEATURE_EMP_FFI").is_ok();
    if !emp_ffi {
        eprintln!("note: emp-ffi feature disabled; skipping C++ bridge compilation (using Rust stubs).");
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let cpp_src = manifest_dir.join("../../cpp/src/ms_sgm_bridge.cpp");
    let cpp_include = manifest_dir.join("../../cpp/include");

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .file(&cpp_src)
        .include(&cpp_include)
        .flag_if_supported("-std=c++20")
        .flag_if_supported("-O2")
        .flag_if_supported("-Wall")
        .flag_if_supported("-Wextra");

    // When MS_SGM_USE_EMP=1 (and EMP headers/libs are installed), compile the
    // real EMP-backed bridge. Otherwise the bridge compiles in stub mode.
    let use_emp = env::var("MS_SGM_USE_EMP").ok().as_deref() == Some("1");
    if use_emp {
        build.define("MS_SGM_USE_EMP", Some("1"));

        // Resolve EMP install layout. Supported env vars:
        //   EMP_PREFIX=/opt/emp            (expects include/ and lib/ or lib64/)
        //   EMP_INCLUDE_DIR=/path/include  (overrides include path)
        //   EMP_LIB_DIR=/path/lib          (overrides lib path)
        let prefix = env::var("EMP_PREFIX").ok().map(PathBuf::from);
        let include_dir = env::var("EMP_INCLUDE_DIR").ok().map(PathBuf::from).or_else(|| {
            prefix.as_ref().map(|p| p.join("include"))
        });
        let lib_dir = env::var("EMP_LIB_DIR").ok().map(PathBuf::from).or_else(|| {
            prefix.as_ref().and_then(|p| {
                let lib64 = p.join("lib64");
                let lib = p.join("lib");
                if lib64.exists() { Some(lib64) } else if lib.exists() { Some(lib) } else { None }
            })
        });

        // Fallback: common system locations.
        let common_prefixes = ["/usr/local", "/usr", "/opt/emp", "/opt/emp-toolkit"];
        if let Some(inc) = include_dir {
            // Treat EMP headers as system headers to avoid third-party warning noise.
            build.flag_if_supported(format!("-isystem{}", inc.display()));
        } else {
            for p in common_prefixes {
                let inc = PathBuf::from(p).join("include/emp-tool/emp-tool.h");
                if inc.exists() {
                    build.flag_if_supported(format!("-isystem{}", PathBuf::from(p).join("include").display()));
                    break;
                }
            }
        }
        if let Some(ref lib) = lib_dir {
            println!("cargo:rustc-link-search=native={}", lib.display());
        } else {
            for p in common_prefixes {
                let lib = PathBuf::from(p).join("lib");
                let lib64 = PathBuf::from(p).join("lib64");
                if lib64.exists() {
                    println!("cargo:rustc-link-search=native={}", lib64.display());
                    break;
                } else if lib.exists() {
                    println!("cargo:rustc-link-search=native={}", lib.display());
                    break;
                }
            }
        }

        // Link EMP libraries (adjust via EMP_EXTRA_LIBS="relic;gmp;..." if needed).
        // emp-ag2pc is header-only in some layouts; link only if library exists.
        let ag2pc_lib_exists = lib_dir
            .as_ref()
            .map(|d| d.join("libemp-ag2pc.a").exists() || d.join("libemp-ag2pc.so").exists())
            .unwrap_or(false);
        if ag2pc_lib_exists {
            println!("cargo:rustc-link-lib=emp-ag2pc");
        }
        println!("cargo:rustc-link-lib=emp-tool");
        // emp-ot may be header-mostly in some layouts; link if present.
        let ot_lib_exists = lib_dir
            .as_ref()
            .map(|d| d.join("libemp-ot.a").exists() || d.join("libemp-ot.so").exists())
            .unwrap_or(true);
        if ot_lib_exists {
            println!("cargo:rustc-link-lib=emp-ot");
        }
        if let Ok(extra) = env::var("EMP_EXTRA_LIBS") {
            for lib in extra.split(|c: char| c == ';' || c == ',' || c.is_whitespace()) {
                let lib = lib.trim();
                if !lib.is_empty() {
                    println!("cargo:rustc-link-lib={}", lib);
                }
            }
        }
        println!("cargo:rustc-link-lib=crypto");
        println!("cargo:rustc-link-lib=ssl");
        println!("cargo:rustc-link-lib=gmp");
        println!("cargo:rustc-link-lib=pthread");
    } else {
        // Stub mode (default): no EMP crypto linked. Set MS_SGM_USE_EMP=1 for real backend.
    }

    // Target-specific crypto flags (for the bridge / HAL dispatch).
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if target_arch == "x86_64" {
        build.flag_if_supported("-maes");
        build.flag_if_supported("-mpclmul");
        build.flag_if_supported("-msse4.2");
        // VAES/AVX512 are optional; enable explicitly via env when targeting such CPUs.
        if env::var("MS_SGM_ENABLE_VAES512").ok().as_deref() == Some("1") {
            build.flag_if_supported("-mvaes");
            build.flag_if_supported("-mavx512f");
        }
    } else if target_arch == "aarch64" {
        build.flag_if_supported("-march=armv8-a+crypto");
    }

    build.compile("ms_sgm_bridge");
}
