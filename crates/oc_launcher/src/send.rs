use std::time::Duration;

use oc_metrics::report::Report;

const TIMEOUT: Duration = Duration::from_secs(10);

pub fn send(url: &str, report: &Report) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(TIMEOUT)
        .build()
        .map_err(|e| e.to_string())?;
    client
        .post(url)
        .json(report)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|e| e.to_string())?;
    Ok(())
}
