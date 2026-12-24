use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=LIBRETA_RELEASE_VERSION");
    let version = std::env::var("LIBRETA_RELEASE_VERSION")
        .ok()
        .or_else(|| {
            Command::new("git")
                .args(["describe", "--tags", "--always", "--match", "v*"])
                .output()
                .ok()
                .filter(|output| output.status.success())
                .and_then(|output| String::from_utf8(output.stdout).ok())
        })
        .unwrap_or_else(|| "unknown".to_string());
    println!(
        "cargo:rustc-env=LIBRETA_VERSION={}",
        version.trim().trim_start_matches('v')
    );

    if let Ok(output) = Command::new("git")
        .args(["rev-parse", "--git-path", "HEAD"])
        .output()
        && output.status.success()
    {
        let head_path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !head_path.is_empty() {
            println!("cargo:rerun-if-changed={head_path}");
        }
    }

    if let Ok(output) = Command::new("git")
        .args(["rev-parse", "--symbolic-full-name", "HEAD"])
        .output()
        && output.status.success()
    {
        let sym = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if sym.starts_with("refs/")
            && let Ok(ref_out) = Command::new("git")
                .args(["rev-parse", "--git-path", &sym])
                .output()
            && ref_out.status.success()
        {
            let ref_path = String::from_utf8_lossy(&ref_out.stdout).trim().to_string();
            if !ref_path.is_empty() {
                println!("cargo:rerun-if-changed={ref_path}");
            }
        }
    }
}
