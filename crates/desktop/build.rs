use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-env-changed=MPEI_VERSION");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    let version = std::env::var("MPEI_VERSION").unwrap_or_else(|_| "0.1.0-dev".into());
    let commit = std::env::var("GITHUB_SHA")
        .ok()
        .or_else(|| {
            let git = |args: &[&str]| {
                let output = Command::new("git").args(args).output().ok()?;
                output
                    .status
                    .success()
                    .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            };
            for name in ["HEAD", "logs/HEAD", "packed-refs"] {
                if let Some(path) =
                    git(&["rev-parse", "--path-format=absolute", "--git-path", name])
                    && std::path::Path::new(&path).exists()
                {
                    println!("cargo:rerun-if-changed={path}");
                }
            }
            git(&["rev-parse", "HEAD"])
        })
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=MPEI_VERSION={version}");
    println!("cargo:rustc-env=MPEI_COMMIT={commit}");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let path = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("app.manifest");
        println!("cargo:rustc-link-arg-bin=mpei-lite-win=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=mpei-lite-win=/MANIFESTINPUT:{}",
            path.display()
        );
    }
}
