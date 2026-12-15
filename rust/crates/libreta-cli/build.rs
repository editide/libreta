use std::process::Command;

fn main() {
    let sha = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());

    let version = match sha {
        Some(hash) => format!("1.0.0+{hash}"),
        None => "1.0.0".to_string(),
    };
    println!("cargo:rustc-env=LIBRETA_VERSION={version}");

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
