pub mod capture;
pub mod report;
pub mod send;

pub const BASECAMP_BIN: &str = "oc_basecamp";
pub const URL_ENV: &str = "OC_METRICS_URL";

pub fn bin(name: &str) -> std::path::PathBuf {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name(&name))
        .filter(|path| path.exists())
        .unwrap_or_else(|| std::path::PathBuf::from(name))
}

pub fn url() -> String {
    std::env::var(URL_ENV).unwrap_or_else(|_| oc_metrics::DEFAULT_URL.to_string())
}
