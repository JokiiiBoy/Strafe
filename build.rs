//! Windows builds get the STRAFE icon and version info embedded in strafe.exe.

fn main() {
    println!("cargo:rerun-if-changed=packaging/strafe.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_resources();
    }
}

#[cfg(not(windows))]
fn embed_windows_resources() {
    // Cross-compiling from Linux: winresource is a Windows-only build
    // dependency here, so call llvm-rc ourselves when it's around.
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rc = out.join("strafe.rc");
    let ico = std::fs::canonicalize("packaging/strafe.ico").unwrap();
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let nums: Vec<&str> = version.split('.').collect();
    let comma = format!("{},{},{},0", nums[0], nums.get(1).unwrap_or(&"0"), nums.get(2).unwrap_or(&"0"));
    std::fs::write(
        &rc,
        format!(
            "1 ICON \"{}\"\n1 VERSIONINFO\nFILEVERSION {comma}\nPRODUCTVERSION {comma}\nBEGIN\n BLOCK \"StringFileInfo\"\n BEGIN\n  BLOCK \"040904b0\"\n  BEGIN\n   VALUE \"FileDescription\", \"STRAFE\"\n   VALUE \"ProductName\", \"STRAFE\"\n   VALUE \"FileVersion\", \"{version}\"\n   VALUE \"ProductVersion\", \"{version}\"\n   VALUE \"OriginalFilename\", \"strafe.exe\"\n  END\n END\n BLOCK \"VarFileInfo\"\n BEGIN\n  VALUE \"Translation\", 0x409, 1200\n END\nEND\n",
            ico.display().to_string().replace('\\', "/")
        ),
    )
    .unwrap();
    let res = out.join("strafe.res");
    let status = std::process::Command::new("llvm-rc").arg("/fo").arg(&res).arg(&rc).status();
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", res.display()),
        _ => println!("cargo:warning=llvm-rc not found: strafe.exe will have no icon"),
    }
}

#[cfg(windows)]
fn embed_windows_resources() {
    let mut res = winresource::WindowsResource::new();
    res.set_icon("packaging/strafe.ico").set("FileDescription", "STRAFE").set("ProductName", "STRAFE");
    if let Err(e) = res.compile() {
        println!("cargo:warning=couldn't embed the icon: {e}");
    }
}
