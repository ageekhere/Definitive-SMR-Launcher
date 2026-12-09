use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

pub const REPO: &str = "ageekhere/Definitive-SMR-Launcher";

fn version(tag: &str) -> Option<(u32, u32, u32, u8)> {
    let number = tag
        .strip_prefix("version")
        .or_else(|| tag.strip_prefix('v'))
        .unwrap_or(tag);
    let suffix = number.bytes().last().filter(u8::is_ascii_lowercase);
    let number = if suffix.is_some() {
        &number[..number.len() - 1]
    } else {
        number
    };
    let mut fields = number.split('.');
    let major = fields.next()?.parse().ok()?;
    let minor = fields.next()?.parse().ok()?;
    let patch = fields.next().map_or(Some(0), |n| n.parse().ok())?;
    fields
        .next()
        .is_none()
        .then_some((major, minor, patch, suffix.unwrap_or(0)))
}

fn setup_asset(release: &Value, tag: &str) -> Option<(String, u64, String)> {
    let v = version(tag)?;
    let filename = format!(
        "Definitive-SMR-Launcher-Setup-{}.{}.{}-x64.exe",
        v.0, v.1, v.2
    );
    let expected_url = format!("https://github.com/{REPO}/releases/download/{tag}/{filename}");
    for asset in release["assets"].as_array()? {
        if asset["name"] != filename
            || asset["state"] != "uploaded"
            || asset["browser_download_url"] != expected_url
        {
            continue;
        }
        let Some(hash) = asset["digest"]
            .as_str()
            .and_then(|s| s.strip_prefix("sha256:"))
        else {
            continue;
        };
        let Some(size) = asset["size"].as_u64() else {
            continue;
        };
        if hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && (1..=512 * 1024 * 1024).contains(&size)
        {
            return Some((expected_url, size, hash.to_ascii_lowercase()));
        }
    }
    None
}

pub fn offer(release: &Value, installed: bool) -> Value {
    let Some(tag) = release["tag_name"].as_str() else {
        return Value::Null;
    };
    if !matches!((version(tag), version(env!("CARGO_PKG_VERSION"))), (Some(next), Some(current)) if next > current)
        || release["draft"] == true
        || release["prerelease"] == true
    {
        return Value::Null;
    }
    json!({"tag":tag,"canInstall":installed && setup_asset(release,tag).is_some()})
}

pub fn download_and_start(
    http: &ureq::Agent,
    release: &Value,
    install_dir: &Path,
    staging: &Path,
    progress: &dyn Fn(String),
) -> Result<()> {
    ensure!(
        offer(release, install_dir.join("installed.ini").is_file())["canInstall"] == true,
        "No verified installer is available for this version"
    );
    let tag = release["tag_name"]
        .as_str()
        .context("Missing release tag")?;
    let (url, size, hash) = setup_asset(release, tag).context("Missing installer metadata")?;
    fs::create_dir_all(staging)?;
    let mut file = tempfile::Builder::new()
        .prefix("setup-")
        .suffix(".exe")
        .tempfile_in(staging)?;
    let mut input = http
        .get(&url)
        .set("Accept-Encoding", "identity")
        .call()?
        .into_reader();
    let mut digest = Sha256::new();
    let mut bytes = 0u64;
    let mut percent = 0;
    let mut buf = [0u8; 65536];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        ensure!(bytes <= size, "Installer exceeds the release asset size");
        digest.update(&buf[..n]);
        file.write_all(&buf[..n])?;
        let next = bytes * 100 / size;
        if next != percent {
            percent = next;
            progress(format!("Downloading update… {percent}%"));
        }
    }
    ensure!(
        bytes == size && format!("{:x}", digest.finalize()) == hash,
        "Installer SHA-256 verification failed"
    );
    file.as_file().sync_all()?;
    let (file, path) = file.keep()?;
    drop(file);
    let child = std::process::Command::new(&path)
        .args([
            "/SP-",
            "/SILENT",
            "/NORESTART",
            "/CLOSEAPPLICATIONS",
            "/UPDATE",
        ])
        .arg(format!("/DIR={}", install_dir.display()))
        .spawn();
    if let Err(error) = child {
        let _ = fs::remove_file(path);
        return Err(error).context("Start the verified installer");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_only_newer_releases_and_accepts_only_matching_installer() {
        let tag = "v9.20.0";
        let file = "Definitive-SMR-Launcher-Setup-9.20.0-x64.exe";
        let mut release = json!({"tag_name":tag,"assets":[{
            "name":file,"state":"uploaded","size":42,"digest":format!("sha256:{}", "a".repeat(64)),
            "browser_download_url":format!("https://github.com/{REPO}/releases/download/{tag}/{file}")
        }]});
        assert_eq!(offer(&release, true)["canInstall"], true);
        assert_eq!(offer(&release, false)["canInstall"], false);
        release["assets"][0]["browser_download_url"] = json!("https://example.com/setup.exe");
        assert_eq!(offer(&release, true)["canInstall"], false);
        release["tag_name"] = json!("version1.13a");
        assert!(offer(&release, true).is_null());
        assert_eq!(version("v1.15"), version("v1.15.0"));
    }
}
