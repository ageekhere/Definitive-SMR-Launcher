use anyhow::{bail, ensure, Context, Result};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub fn valid_wav(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0; 12];
    file.metadata().is_ok_and(|m| m.len() > 44)
        && file.read_exact(&mut header).is_ok()
        && &header[..4] == b"RIFF"
        && &header[8..] == b"WAVE"
}

pub fn synthesize(
    piper: &Path,
    model: &Path,
    text: &str,
    wav: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    let voice = model.file_stem().unwrap_or_default().to_string_lossy();
    ensure!(
        piper.is_file(),
        "Piper runtime is missing. Repair the launcher installation."
    );
    ensure!(
        model.is_file(),
        "Voice {voice} is missing its model. Reinstall the voice."
    );
    let config_path = model.with_extension("onnx.json");
    let config = fs::read(&config_path)
        .with_context(|| format!("Cannot read the config for {voice}. Reinstall the voice."))?;
    serde_json::from_slice::<serde_json::Value>(&config)
        .with_context(|| format!("The config for {voice} is invalid. Reinstall the voice."))?;
    ensure!(!cancelled(), "Cancelled");

    // File-backed streams avoid stalls when Piper stops reading input or emits many diagnostics.
    let mut input = tempfile::tempfile()?;
    input.write_all(text.as_bytes())?;
    input.write_all(b"\n")?;
    input.seek(SeekFrom::Start(0))?;
    let mut diagnostics = tempfile::tempfile()?;
    let mut child = Command::new(piper)
        .current_dir(piper.parent().context("Piper runtime has no directory")?)
        .args(["-B", "-X", "utf8", "-m", "piper_tts", "--model"])
        .arg(model)
        .arg("--output-file")
        .arg(wav)
        .creation_flags(0x08000000)
        .stdin(Stdio::from(input))
        .stdout(Stdio::null())
        .stderr(Stdio::from(diagnostics.try_clone()?))
        .spawn()
        .with_context(|| {
            format!("Could not start Piper for {voice}. Check the bundled runtime files.")
        })?;

    let started = Instant::now();
    let status = loop {
        let ended = if cancelled() {
            Some("Cancelled")
        } else if started.elapsed() >= Duration::from_secs(180) {
            Some("Piper timed out after 3 minutes")
        } else {
            None
        };
        if let Some(reason) = ended {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{reason}");
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(80)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error).context("Wait for Piper");
            }
        }
    };
    if !status.success() || !valid_wav(wav) {
        let detail = diagnostic_tail(&mut diagnostics).unwrap_or_default();
        let code = status.code().unwrap_or_default() as u32;
        let explanation = if detail.contains("is not a single codepoint") {
            "This voice uses a phoneme format that the bundled Piper runtime cannot read. Choose another voice."
        } else if code == 0xc0000135 {
            "A Piper runtime DLL is missing. Repair the launcher installation."
        } else if status.success() {
            "Piper did not produce usable audio. Try another voice."
        } else {
            "Piper could not synthesize this voice. Try reinstalling the voice or choosing another one."
        };
        if detail.is_empty() {
            bail!("{voice}: {explanation} (exit 0x{code:08X})");
        }
        bail!("{voice}: {explanation}\nPiper: {detail}");
    }
    Ok(())
}

fn diagnostic_tail(file: &mut File) -> std::io::Result<String> {
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(8192)))?;
    let mut bytes = Vec::new();
    file.take(8192).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text
        .lines()
        .rev()
        .find(|line| line.to_ascii_lowercase().contains("error"))
        .or_else(|| text.lines().rev().find(|line| !line.trim().is_empty()))
        .unwrap_or("")
        .trim()
        .chars()
        .take(650)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_installed_voices_when_fixture_is_supplied() -> Result<()> {
        let Some(piper) = std::env::var_os("DSMR_TEST_PIPER") else {
            return Ok(());
        };
        let Some(models) = std::env::var_os("DSMR_TEST_MODELS") else {
            return Ok(());
        };
        let dir = tempfile::tempdir()?;
        for model in std::env::split_paths(&models) {
            let voice = model.file_stem().unwrap().to_string_lossy();
            let wav = dir.path().join("sample.wav");
            let result = synthesize(
                Path::new(&piper),
                &model,
                "Welcome to the railroad. The next train departs from platform two.",
                &wav,
                || false,
            );
            result?;
            assert!(valid_wav(&wav));
            println!("{voice}: audio produced");
            fs::remove_file(&wav)?;
        }
        Ok(())
    }
}
