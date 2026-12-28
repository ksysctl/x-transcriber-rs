fn main() {
    // The widget style follows the OS we build FOR, not the one we build on.
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let style = if target_os == "windows" {
        "fluent"
    } else {
        "cosmic"
    };
    let config = slint_build::CompilerConfiguration::new().with_style(style.into());
    slint_build::compile_with_config("ui/main.slint", config).expect("the UI file must compile");
}
