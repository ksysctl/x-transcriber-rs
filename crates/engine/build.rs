use std::{env, path::PathBuf, process::Command};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let vendor = manifest.join("../../vendor/whisper.cpp");
    let windows = env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows";
    println!("cargo:rerun-if-changed=cmake/CMakeLists.txt");
    println!("cargo:rerun-if-changed=shim/shim.cpp");
    for path in ["CMakeLists.txt", "src", "include", "ggml"] {
        println!("cargo:rerun-if-changed={}", vendor.join(path).display());
    }

    // The shim comes first on the link line. whole-archive keeps the symbol that
    // whisper and parakeet refer back to.
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .opt_level(2)
        .cpp_link_stdlib(None)
        .include(vendor.join("include"))
        .include(vendor.join("ggml/include"))
        .file("shim/shim.cpp")
        .link_lib_modifier("+whole-archive")
        .compile("xtshim");

    let mut config = cmake::Config::new(manifest.join("cmake"));
    config
        .profile("Release")
        .define("WHISPER_SRC", &vendor)
        .define("BUILD_SHARED_LIBS", "OFF")
        // Explicit, so cargo's size-optimised profile does not slow down the
        // kernels. -g0 overrides the -g that cargo-zigbuild adds: zig's clang
        // crashes emitting CodeView debug info for whisper.cpp.
        .define("CMAKE_C_FLAGS_RELEASE", "-O3 -DNDEBUG -g0")
        .define("CMAKE_CXX_FLAGS_RELEASE", "-O3 -DNDEBUG -g0")
        .define("GGML_NATIVE", "OFF")
        .define("GGML_SSE42", "ON")
        .define("GGML_AVX", "ON")
        .define("GGML_AVX2", "ON")
        .define("GGML_FMA", "ON")
        .define("GGML_F16C", "ON")
        .define("GGML_BMI2", "ON")
        .define("GGML_OPENMP", "OFF")
        .define("GGML_CCACHE", "OFF")
        .define("WHISPER_BUILD_TESTS", "OFF")
        .define("WHISPER_BUILD_EXAMPLES", "OFF")
        .define("WHISPER_BUILD_SERVER", "OFF")
        .build_target("xt_all");
    let out = config.build();

    println!(
        "cargo:rustc-link-search=native={}",
        out.join("build/xtlib").display()
    );
    for lib in ["whisper", "parakeet", "ggml", "ggml-cpu", "ggml-base"] {
        println!("cargo:rustc-link-lib=static={lib}");
    }

    if windows {
        // zig's libc++, linked statically by the zig linker driver.
        println!("cargo:rustc-link-lib=c++");
        println!("cargo:rustc-link-lib=advapi32");
    } else {
        // Static C++ and GCC runtimes: only glibc-family libraries remain.
        for archive in ["libstdc++.a", "libgcc_eh.a"] {
            println!(
                "cargo:rustc-link-search=native={}",
                gcc_dir(archive).display()
            );
        }
        println!("cargo:rustc-link-lib=static:-bundle=stdc++");
        println!("cargo:rustc-link-lib=static:-bundle=gcc_eh");
        println!("cargo:rustc-link-lib=static:-bundle=gcc");
        println!("cargo:rustc-link-lib=m");
        println!("cargo:rustc-link-lib=pthread");
    }
}

/// Directory holding one of the compiler's static runtime archives.
fn gcc_dir(archive: &str) -> PathBuf {
    let compiler = cc::Build::new().cpp(true).get_compiler();
    let output = Command::new(compiler.path())
        .arg(format!("-print-file-name={archive}"))
        .output()
        .expect("could not run the C++ compiler");
    let path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    assert!(
        path.is_absolute(),
        "{archive} not found by the C++ compiler"
    );
    path.parent().unwrap().to_path_buf()
}
