pub fn support() -> Result<(), String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") | ("macos", "aarch64") => Ok(()),
        (os, arch) => Err(format!(
            "Unsupported host: {os}/{arch}. uml-viewer is delivered on native Windows x64 and macOS arm64"
        )),
    }
}

#[test]
fn current_supported_host_is_accepted() {
    assert_eq!(Ok(()), support());
}
