//! Build-time configuration for the in-app updater and the Windows binary.
//!
//! The public half of the release signing key is compiled in as
//! `ORBIT_UPDATE_PUBLIC_KEY` so every platform verifies the same EdDSA
//! signatures. Prefer the `ORBIT_UPDATE_PUBLIC_KEY` environment variable; when
//! it is absent, fall back to `SUPublicEDKey` in a bundled `Info.plist` (the
//! same key macOS tooling reads), and finally to an empty string, which leaves
//! the updater dormant.
//!
//! The optional post-quantum half (`ORBIT_UPDATE_MLDSA_PUBLIC_KEY`, base64 of a
//! raw ML-DSA-65 verifying key) is compiled in the same way. When it is absent
//! the updater verifies Ed25519 only, exactly as before; when it is present an
//! artifact must also carry a valid ML-DSA signature, so a release cannot be
//! downgraded to the classical signature alone.
//!
//! On Windows the binary also gets an embedded icon, version metadata, and the
//! per-monitor-DPI manifest (see [`embed_windows_resources`]).

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=ORBIT_UPDATE_PUBLIC_KEY");
    println!("cargo:rerun-if-env-changed=ORBIT_UPDATE_MLDSA_PUBLIC_KEY");
    track_locales();
    track_assets();

    let key = public_key();
    println!("cargo:rustc-env=ORBIT_UPDATE_PUBLIC_KEY={key}");

    let mldsa_key = mldsa_public_key();
    println!("cargo:rustc-env=ORBIT_UPDATE_MLDSA_PUBLIC_KEY={mldsa_key}");

    build_dev_computer_use();
    embed_windows_resources();
}

/// A bare `bacon run` has no outer .app. Build the same signed component in
/// Cargo's private output directory; release packaging signs its own copy.
fn build_dev_computer_use() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos")
        || std::env::var("PROFILE").as_deref() != Ok("debug")
    {
        return;
    }
    let builder = "../../scripts/build-computer-use.sh";
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
    println!("cargo:rerun-if-env-changed=ORBIT_DEV_SIGN_ID");
    for input in [
        builder,
        "../../contrib/orbit-computer-use-helper",
        "../../contrib/orbit-computer-use-extension",
    ] {
        println!("cargo:rerun-if-changed={input}");
    }
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        other => panic!("unsupported macOS target architecture: {other:?}"),
    };
    let helpers =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR")).join("Helpers");
    // Without the toolchain, build Orbit without the helper rather than failing
    // `cargo check` for every contributor: Orbit then reports computer use as
    // not installed. Remove any earlier copy so a stale helper is never loaded.
    // With the toolchain, a helper that fails to compile still fails the build.
    if let Err(missing) = swift_toolchain() {
        println!(
            "cargo:warning=computer use is not built: {missing}. Install Xcode 16+ (Swift 6, macOS 15 SDK) to include it."
        );
        let _ = std::fs::remove_dir_all(helpers.join("Orbit Computer Use.app"));
        return;
    }
    // An ad-hoc signature changes whenever the helper does, and macOS then
    // forgets its grants; the builder keeps an unchanged bundle as is. A real
    // identity (ORBIT_DEV_SIGN_ID, e.g. "Apple Development: …") keeps the grants
    // across helper edits. No timestamp: that needs the network.
    let identity = std::env::var("ORBIT_DEV_SIGN_ID")
        .ok()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| "-".into());
    let status = std::process::Command::new(builder)
        .arg(&helpers)
        .arg(arch)
        .arg(&identity)
        .env("VERSION", std::env::var("CARGO_PKG_VERSION").expect("Cargo sets CARGO_PKG_VERSION"))
        .env("ORBIT_SIGN_NO_TIMESTAMP", "1")
        // Debug builds are Orbit Pi Alpha: the helper gets its own bundle id so
        // its macOS grants never overwrite the release helper's (or theirs it).
        .env("ORBIT_HELPER_ALPHA", "1")
        .status()
        .expect("could not run the computer-use bundle builder");
    assert!(
        status.success(),
        "could not build the macOS computer-use component"
    );
}

/// Whether `xcrun` finds Swift 6+ and a macOS 15+ SDK; otherwise what is missing.
fn swift_toolchain() -> Result<(), String> {
    let run = |args: &[&str]| {
        std::process::Command::new("xcrun")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    // The leading number of the text after `marker`, e.g. 6 in "Swift version 6.1".
    let major = |text: &str, marker: &str| -> Option<u32> {
        let rest = &text[text.find(marker)? + marker.len()..];
        rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
    };
    let swift = run(&["--sdk", "macosx", "swiftc", "--version"])
        .ok_or("no Swift compiler (xcrun swiftc)")?;
    if major(&swift, "Swift version ").is_none_or(|v| v < 6) {
        return Err("Swift 6 or newer is required".into());
    }
    let sdk = run(&["--sdk", "macosx", "--show-sdk-version"]).ok_or("no macOS SDK")?;
    if major(&sdk, "").is_none_or(|v| v < 15) {
        return Err("the macOS 15 SDK or newer is required".into());
    }
    Ok(())
}

/// Make an added or edited asset rebuild the binary.
///
/// `include_dir!` reads `assets/` at compile time, and Cargo has no idea the
/// directory is an input: without this, dropping in a new icon and rebuilding
/// silently keeps the old set, so a path that resolves in a fresh clone does not
/// resolve here (and the reverse). One directory-level dependency covers
/// `dev-assets/` too — it is `include_dir!`-ed the same way on debug macOS
/// builds.
fn track_assets() {
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=dev-assets");
}

/// Make translation edits rebuild the binary.
///
/// `rust_i18n::i18n!` bakes `locales/*.yml` in at compile time but never tells
/// Cargo those files are inputs, so a locale-only change (a fixed translation,
/// or a key added after the last code change) is silently dropped and the
/// binary keeps serving the old strings — a key with no embedded value renders
/// its raw name. Hash the locale files into a `rustc-env` value: when the hash
/// changes, Cargo sees different build-script output and recompiles the crate,
/// re-running the macro against the current files.
fn track_locales() {
    use std::hash::{Hash, Hasher};

    println!("cargo:rerun-if-changed=locales");
    let root = PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is always set"),
    );
    let mut paths: Vec<PathBuf> = std::fs::read_dir(root.join("locales"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "yml"))
        .collect();
    paths.sort();

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for path in &paths {
        println!("cargo:rerun-if-changed={}", path.display());
        if let Ok(bytes) = std::fs::read(path) {
            bytes.hash(&mut hasher);
        }
    }
    println!("cargo:rustc-env=ORBIT_I18N_HASH={:016x}", hasher.finish());
}

fn public_key() -> String {
    if let Ok(value) = std::env::var("ORBIT_UPDATE_PUBLIC_KEY") {
        let value = value.trim().to_owned();
        if !value.is_empty() {
            return value;
        }
    }

    const PLIST: &str = "resources/Info.plist";
    const MARKER: &str = "<key>SUPublicEDKey</key>";
    if !std::path::Path::new(PLIST).exists() {
        return String::new();
    }
    println!("cargo:rerun-if-changed={PLIST}");

    let Ok(plist) = std::fs::read_to_string(PLIST) else {
        return String::new();
    };
    plist
        .split_once(MARKER)
        .and_then(|(_, rest)| rest.split_once("<string>"))
        .and_then(|(_, rest)| rest.split_once("</string>"))
        .map(|(value, _)| value.trim().to_owned())
        .unwrap_or_default()
}

/// The post-quantum verifying key, base64 of the raw ML-DSA-65 bytes.
///
/// Same precedence as [`public_key`]: the environment first, then
/// `ORBITMLDsaPublicKey` in the bundled `Info.plist`, then empty — which keeps
/// this build on the Ed25519-only path.
fn mldsa_public_key() -> String {
    if let Ok(value) = std::env::var("ORBIT_UPDATE_MLDSA_PUBLIC_KEY") {
        let value = value.trim().to_owned();
        if !value.is_empty() {
            return value;
        }
    }

    const PLIST: &str = "resources/Info.plist";
    const MARKER: &str = "<key>ORBITMLDsaPublicKey</key>";
    if !std::path::Path::new(PLIST).exists() {
        return String::new();
    }

    let Ok(plist) = std::fs::read_to_string(PLIST) else {
        return String::new();
    };
    plist
        .split_once(MARKER)
        .and_then(|(_, rest)| rest.split_once("<string>"))
        .and_then(|(_, rest)| rest.split_once("</string>"))
        .map(|(value, _)| value.trim().to_owned())
        .unwrap_or_default()
}

/// Embed the application icon, a `VERSIONINFO` block, and the DPI manifest into
/// `orbit-pi.exe`.
///
/// The resource script is generated into `OUT_DIR` so the version and the
/// absolute icon paths are baked in, and `embed-resource` compiles it with the
/// MSVC toolchain's `rc.exe` (which it locates itself). This is a no-op on
/// every non-Windows target: on macOS/Linux [`embed_resource::compile`] returns
/// `NotWindows`, which `manifest_optional()` accepts.
fn embed_windows_resources() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let root = PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is always set"),
    );
    let resources = root.join("resources");
    let icons = root.join("../../assets/icons");

    println!(
        "cargo:rerun-if-changed={}",
        icons.join("icon.ico").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        resources.join("windows.manifest").display()
    );

    // VERSIONINFO wants four comma-separated numbers; a bare `0.0.2` is not a
    // valid FOUR-part version, so zero-pad it.
    let mut parts = [0u16; 4];
    for (slot, part) in parts
        .iter_mut()
        .zip(env!("CARGO_PKG_VERSION").split(['.', '-']))
    {
        *slot = part.parse().unwrap_or(0);
    }
    let file_version = format!("{},{},{},{}", parts[0], parts[1], parts[2], parts[3]);
    let version = env!("CARGO_PKG_VERSION");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR is always set"));
    let script = out_dir.join("orbit-pi.rc");
    // The leading whitespace RC sees is the source indentation; the resource
    // compiler ignores it. Inline (rather than a checked-in `.rc`) so the
    // absolute icon paths and the package version need no macro plumbing.
    let body = format!(
        r#"// Generated by build.rs - Windows resources for orbit-pi.exe.
1 ICON "icon.ico"
1 24 "windows.manifest"

1 VERSIONINFO
FILEVERSION {file_version}
PRODUCTVERSION {file_version}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "Orbit"
            VALUE "FileDescription", "Orbit Pi - native workbench for the pi coding agent"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "orbit-pi"
            VALUE "LegalCopyright", "Apache-2.0"
            VALUE "OriginalFilename", "orbit-pi.exe"
            VALUE "ProductName", "Orbit Pi"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#,
        file_version = file_version,
        version = version,
    );
    std::fs::write(&script, body).expect("failed to write the generated Windows resource script");

    embed_resource::compile(
        &script,
        embed_resource::ParamsIncludeDirs([icons, resources]),
    )
    .manifest_optional()
    .expect("failed to embed Windows resources into orbit-pi.exe");
}
