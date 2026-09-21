fn main() {
    println!("cargo:rerun-if-changed=assets/typheme.ico");
    #[cfg(windows)]
    embed_icon();
}

#[cfg(windows)]
fn embed_icon() {
    let Ok(sdk) = std::env::var("WindowsSdkDir").or_else(|_| {
        Ok::<_, std::env::VarError>(r"C:\Program Files (x86)\Windows Kits\10\".to_owned())
    }) else {
        return;
    };
    let rc = std::path::Path::new(&sdk)
        .join(r"bin\10.0.19041.0\x64\rc.exe");
    if !rc.exists() {
        return;
    }
    let icon = std::path::Path::new("assets/typheme.ico");
    if !icon.exists() {
        return;
    }
    let icon = std::fs::canonicalize(icon).unwrap_or_else(|_| icon.to_path_buf());
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("typheme.rc");
    let res_path = out_dir.join("typheme.res");
    let icon_rc = icon.display().to_string().replace('\\', "\\\\");
    std::fs::write(&rc_path, format!("1 ICON \"{icon_rc}\"\n")).expect("write rc");
    let status = std::process::Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&res_path)
        .arg(&rc_path)
        .status();
    if status.is_ok_and(|status| status.success()) {
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    }
}
