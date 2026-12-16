//! Downloading a model file the first time it is needed.

use anyhow::{anyhow, bail, Result};
use std::io::{Read, Write};
use std::path::Path;

/// Download `url` to `path`, unless the file is already there. `what` names it in error messages
/// ("the speech model"). `progress` is called with bytes received and bytes expected.
pub fn download(url: &str, path: &Path, what: &str, progress: &dyn Fn(u64, u64)) -> Result<()> {
    // Only one download at a time; a second caller waits here and then finds the file.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());

    if path.exists() {
        return Ok(());
    }
    let dir = path.parent().ok_or_else(|| anyhow!("model path has no folder"))?;
    std::fs::create_dir_all(dir).map_err(|e| anyhow!("creating {}: {e}", dir.display()))?;

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .ip_family(ureq::config::IpFamily::Ipv4Only)
        .timeout_connect(Some(std::time::Duration::from_secs(20)))
        .build()
        .into();
    let response = agent.get(url).call().map_err(|e| anyhow!("downloading {what}: {e}"))?;
    let total = response.body().content_length().unwrap_or(0);
    let mut reader = response.into_body().into_with_config().limit(u64::MAX).reader();

    // Written under another name first, so a download that was cut off is never taken for a model.
    let part = path.with_extension("part");
    let mut file = std::fs::File::create(&part).map_err(|e| anyhow!("creating {}: {e}", part.display()))?;
    let mut buffer = vec![0u8; 1 << 18];
    let (mut done, mut reported) = (0u64, 0u64);
    loop {
        let n = reader.read(&mut buffer).map_err(|e| anyhow!("downloading {what}: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n]).map_err(|e| anyhow!("saving {what}: {e}"))?;
        done += n as u64;
        if done - reported >= 4 << 20 {
            reported = done;
            progress(done, total);
        }
    }
    file.flush().map_err(|e| anyhow!("saving {what}: {e}"))?;
    drop(file);
    if total > 0 && done != total {
        let _ = std::fs::remove_file(&part);
        bail!("the download of {what} stopped early ({done} of {total} bytes)");
    }
    std::fs::rename(&part, path).map_err(|e| anyhow!("saving {what}: {e}"))?;
    Ok(())
}
