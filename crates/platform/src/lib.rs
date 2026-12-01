//! Delivered-platform guard asked by `ir`: native Windows x64 only.

pub fn support() -> Result<(), String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok(()),
        (os, arch) => Err(format!(
            "Unsupported host: {os}/{arch}. uml-viewer is delivered on native Windows x64"
        )),
    }
}

#[test]
fn windows_x64_is_supported() {
    assert_eq!(Ok(()), support());
}
