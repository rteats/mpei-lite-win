use std::{env, fs, path::PathBuf, process::Command};

fn main() {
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
