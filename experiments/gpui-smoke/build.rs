use std::{env, fs, path::PathBuf, process::Command};

const VERSION: &str = "MPEI_GPUI_RELEASE_VERSION";
const COMMIT: &str = "MPEI_GPUI_RELEASE_COMMIT";
const PUBLIC_KEY: &str = "MPEI_GPUI_UPDATE_PUBLIC_KEY_HEX";

fn configure_release_identity() {
    for name in [VERSION, COMMIT, PUBLIC_KEY] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var_os("CARGO_FEATURE_PUBLIC_SCHEDULE").is_none()
        || env::var_os("CARGO_FEATURE_SCHEDULE_UPDATE_TEST").is_some()
    {
        return;
    }
    let inputs = [VERSION, COMMIT, PUBLIC_KEY].map(env::var_os);
    if inputs.iter().all(Option::is_none) {
        return;
    }
    let [version, commit, public_key] = inputs.map(|value| {
        value
            .expect("Windows release builds require version, commit and public key")
            .into_string()
            .expect("release identity must be ASCII")
    });
    assert!(release_version(&version), "invalid release version");
    for (value, size) in [(&commit, 40), (&public_key, 64)] {
        assert!(
            value.len() == size
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "release commit and public key require lowercase hexadecimal"
        );
    }
    println!(
        "cargo:rustc-env=MPEI_GPUI_RELEASE_IDENTITY=MPEI-GPUI-RELEASE:{version}:{commit}:{public_key}:END"
    );
}

fn release_version(value: &str) -> bool {
    let parts: Vec<_> = value.split('.').collect();
    matches!(parts.as_slice(), [year, month, day, seq]
        if year.len() == 4 && month.len() == 2 && day.len() == 2
            && !seq.is_empty() && seq.len() <= 19 && !seq.starts_with('0')
            && parts.iter().all(|part| part.bytes().all(|b| b.is_ascii_digit())))
}

fn main() {
    configure_release_identity();
    println!("cargo:rerun-if-changed=fixtures/update-specimen.rs");
    println!("cargo:rerun-if-changed=build.rs");
    let compiler = env::var_os("RUSTC").expect("Cargo Rust compiler");
    let target = env::var("TARGET").expect("Cargo target");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    for (name, version) in [("old", "2026.12.07.1"), ("new", "2026.12.07.2")] {
        let path = out.join(format!("updater-{name}.exe"));
        let status = Command::new(&compiler)
            .args([
                "fixtures/update-specimen.rs",
                "--edition=2024",
                "--crate-name",
                "mpei_update_specimen",
                "--target",
                &target,
                "-C",
                "opt-level=s",
                "-C",
                "strip=symbols",
                "-C",
                "panic=abort",
                "-o",
            ])
            .arg(&path)
            .env("MPEI_SPECIMEN_VERSION", version)
            .status()
            .expect("compile the fixed update specimen");
        assert!(status.success(), "update specimen {name} did not compile");
        assert!(
            fs::metadata(path).expect("specimen metadata").len() < 1024 * 1024,
            "update specimen must fit in the disposable worker's bound"
        );
    }
}
