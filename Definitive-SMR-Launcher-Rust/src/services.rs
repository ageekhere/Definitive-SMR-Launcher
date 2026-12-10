use crate::data::{atomic, entries, name, Library};
use anyhow::{anyhow, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use url::Url;

const ARCHIVE: &str = "sid-meiers-railroads-custom-maps-collection";
const HF: &str = "https://huggingface.co/rhasspy/piper-voices/resolve/main/";
const REPO: &str = "ageekhere/Definitive-SMR-Launcher";

pub struct Services {
    pub lib: Library,
    pub http: ureq::Agent,
    voice_list: Mutex<Value>,
    pub cancel: AtomicBool,
    pub install_lock: Mutex<()>,
    pub voice_lock: Mutex<()>,
    pub speech_lock: Mutex<()>,
    pub speech_epoch: std::sync::atomic::AtomicU64,
}
impl Services {
    pub fn new(lib: Library) -> Result<Self> {
        let http = ureq::AgentBuilder::new()
            .tls_connector(Arc::new(native_tls::TlsConnector::new()?))
            .timeout_connect(Duration::from_secs(12))
            .timeout_read(Duration::from_secs(55))
            .user_agent(concat!(
                "Definitive-SMR-Launcher/",
                env!("CARGO_PKG_VERSION")
            ))
            .build();
        Ok(Self {
            lib,
            http,
            voice_list: Mutex::new(Value::Null),
            cancel: AtomicBool::new(false),
            install_lock: Mutex::new(()),
            voice_lock: Mutex::new(()),
            speech_lock: Mutex::new(()),
            speech_epoch: 0.into(),
        })
    }
    fn json(&self, url: &str) -> Result<Value> {
        Ok(self.http.get(url).call()?.into_json()?)
    }
    pub fn index(&self) -> Result<()> {
        let p = self.lib.root.join("cache/map-index.json");
        if recent(&p, 3600) {
            return Ok(());
        }
        let v = self.json(&format!(
            "https://raw.githubusercontent.com/{REPO}/main/map_ratings/map_ratings_list.json"
        ))?;
        ensure!(
            v.as_object().is_some_and(|o| !o.is_empty()),
            "Empty map index"
        );
        atomic(&p, &serde_json::to_vec(&v)?)?;
        *self.lib.ratings.lock().unwrap() = v;
        Ok(())
    }
    pub fn servers(&self) -> Result<Value> {
        let index =
            self.json("https://openspy-website.nyc3.digitaloceanspaces.com/servers.json")?;
        let g = index
            .as_array()
            .context("Invalid server index")?
            .iter()
            .find(|g| g["gamename"] == "smrailroads");
        Ok(g.map(|g| json!([g["servers"], g["players"]]))
            .unwrap_or(json!([0, 0])))
    }
    pub fn release(&self, refresh: bool) -> Result<Value> {
        let p = self.lib.root.join("cache/latest-release.json");
        if !refresh && recent(&p, 3600) {
            return Ok(serde_json::from_slice(&fs::read(p)?)?);
        }
        let v = self.json(&format!(
            "https://api.github.com/repos/{REPO}/releases/latest"
        ))?;
        atomic(&p, &serde_json::to_vec(&v)?)?;
        Ok(v)
    }
    pub fn rating(&self, id: &str) -> Result<Value> {
        ensure!(
            !id.is_empty() && id.len() < 12 && id.bytes().all(|b| b.is_ascii_digit()),
            "Invalid discussion"
        );
        let path = self
            .lib
            .root
            .join("cache/ratings")
            .join(format!("{id}.json"));
        if recent(&path, 86400) {
            return Ok(serde_json::from_slice(&fs::read(path)?)?);
        }
        let html = self
            .http
            .get(&format!("https://github.com/{REPO}/discussions/{id}"))
            .call()?
            .into_string()?;
        let tags = regex::Regex::new("<[^>]*>")?;
        let plain = tags.replace_all(&html, " ");
        let votes = regex::Regex::new(r"(⭐{1,5}|Not Working)\s*(\d+)\s*%")?;
        let (mut sum, mut total) = (0u32, 0u32);
        for m in votes.captures_iter(&plain) {
            let w = m[2].parse::<u32>()?;
            sum += m[1].chars().filter(|&c| c == '⭐').count() as u32 * w;
            total += w;
        }
        let stars = if total == 0 {
            Value::Null
        } else {
            json!(sum as f64 / total as f64)
        };
        atomic(&path, &serde_json::to_vec(&stars)?)?;
        Ok(stars)
    }
    pub fn available(&self, online: bool) -> Result<Value> {
        let mut ids = BTreeSet::new();
        for root in [&self.lib.root, &self.lib.legacy] {
            for e in entries(&root.join("downloads")) {
                if let Some(s) = e.file_name().to_str().and_then(|f| f.strip_suffix(".7z")) {
                    if name(s).is_ok() {
                        ids.insert(s.to_owned());
                    }
                }
            }
        }
        let cache = self.lib.root.join("cache/archive.json");
        let files = if online {
            let v = self.json(&format!("https://archive.org/metadata/{ARCHIVE}"))?;
            let files = v["files"]
                .as_array()
                .context("Invalid Internet Archive response")?
                .iter()
                .filter_map(|f| f["name"].as_str())
                .filter_map(|s| s.strip_suffix(".7z"))
                .filter(|s| name(s).is_ok())
                .collect::<Vec<_>>();
            atomic(&cache, &serde_json::to_vec(&files)?)?;
            json!(files)
        } else {
            fs::read(cache)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or(json!([]))
        };
        for s in files
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if name(s).is_ok() {
                ids.insert(s.to_owned());
            }
        }
        Ok(json!(ids
            .into_iter()
            .filter(|s| self.lib.map(s).is_err())
            .map(|id| {
                let local = self
                    .lib
                    .find(&Path::new("downloads").join(format!("{id}.7z")))
                    .is_file();
                json!({"id":id,"local":local})
            })
            .collect::<Vec<_>>()))
    }
    fn download(
        &self,
        url: &str,
        dest: &Path,
        cancel: &AtomicBool,
        progress: &dyn Fn(String),
    ) -> Result<String> {
        let response = self.http.get(url).call()?;
        let size = response
            .header("Content-Length")
            .and_then(|s| s.parse::<u64>().ok());
        let mut input = response.into_reader();
        let mut tmp = tempfile::NamedTempFile::new_in(dest.parent().unwrap())?;
        let mut hash = md5::Context::new();
        let mut buf = [0; 65536];
        let mut count = 0;
        let mut last = Instant::now();
        loop {
            ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            tmp.write_all(&buf[..n])?;
            hash.consume(&buf[..n]);
            count += n as u64;
            if last.elapsed() > Duration::from_millis(160) {
                progress(if let Some(total) = size.filter(|x| *x > 0) {
                    format!("{}%", count * 100 / total)
                } else {
                    format!("{} KiB", count / 1024)
                });
                last = Instant::now();
            }
        }
        ensure!(size.is_none_or(|s| s == count), "Incomplete download");
        tmp.flush()?;
        tmp.persist(dest)?;
        Ok(format!("{:x}", hash.compute()))
    }
    pub fn install(&self, id: &str, progress: &dyn Fn(String)) -> Result<()> {
        name(id)?;
        if self.lib.map(id).is_ok() {
            return Ok(());
        }
        let filename = format!("{id}.7z");
        let mut archive = self.lib.find(&Path::new("downloads").join(&filename));
        if !archive.is_file() {
            let dir = self.lib.root.join("downloads");
            fs::create_dir_all(&dir)?;
            archive = dir.join(&filename);
            let mut url = Url::parse(&format!("https://archive.org/download/{ARCHIVE}/"))?;
            url.path_segments_mut()
                .unwrap()
                .pop_if_empty()
                .push(&filename);
            self.download(url.as_str(), &archive, &self.cancel, progress)?;
        }
        let maps = self.lib.root.join("maps");
        fs::create_dir_all(&maps)?;
        let stage = tempfile::Builder::new()
            .prefix(".install-")
            .tempdir_in(&maps)?;
        let flat = stage.path().join("contents");
        progress("Extracting…".into());
        extract(&archive, &flat, &self.cancel)?;
        let nested = flat.join(id);
        let src = if nested.is_dir() { nested } else { flat };
        ensure!(
            src.join("UserMaps").is_dir() || src.join("CustomAssets").is_dir(),
            "Archive has no map assets"
        );
        ensure!(!self.cancel.load(Ordering::Relaxed), "Cancelled");
        fs::rename(src, maps.join(id))?;
        Ok(())
    }
    pub fn translate(&self, text: &str, lang: &str) -> Result<String> {
        ensure!(
            lang.len() <= 8 && lang.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-'),
            "Invalid language"
        );
        let cache = self
            .lib
            .root
            .join("cache/translations")
            .join(format!("{lang}-{:x}.txt", md5::compute(text.as_bytes())));
        if let Ok(saved) = fs::read_to_string(&cache) {
            return Ok(saved);
        }
        let mut out = Vec::new();
        let chars: Vec<_> = text.chars().collect();
        for chunk in chars.chunks(1500) {
            let input: String = chunk.iter().collect();
            let v: Value = self
                .http
                .get("https://translate.googleapis.com/translate_a/single")
                .query("client", "gtx")
                .query("sl", "auto")
                .query("tl", lang)
                .query("dt", "t")
                .query("q", &input)
                .call()
                .map_err(|error| match error {
                    ureq::Error::Status(429, _) => {
                        anyhow!("Google Translate is temporarily rate-limiting requests.")
                    }
                    _ => anyhow!("Google Translate is unavailable."),
                })?
                .into_json()?;
            let sentences = v[0].as_array().context("Unexpected translation response")?;
            out.push(
                sentences
                    .iter()
                    .filter_map(|s| s[0].as_str())
                    .collect::<String>(),
            );
        }
        let translated = out.join("");
        atomic(&cache, translated.as_bytes())?;
        Ok(translated)
    }
    pub fn voices(&self) -> Result<Value> {
        let list = self.json(&format!("{HF}voices.json"))?;
        let installed = self.lib.voices();
        let mut rows = Vec::new();
        for (id, v) in list.as_object().context("Invalid voice catalogue")? {
            if name(id).is_err() {
                continue;
            }
            let Some(files) = v["files"].as_object() else {
                continue;
            };
            let Some((model, meta)) = files.iter().find(|(k, _)| k.ends_with(".onnx")) else {
                continue;
            };
            let file = model.rsplit('/').next().unwrap();
            let state = if let Some(p) = installed.get(file) {
                let mut ctx = md5::Context::new();
                std::io::copy(&mut fs::File::open(p)?, &mut ctx)?;
                if meta["md5_digest"].as_str() == Some(&format!("{:x}", ctx.compute())) {
                    "Installed"
                } else {
                    "Update available"
                }
            } else {
                "Install"
            };
            rows.push(json!({"id":id,"status":state,"lang":v["language"]["name_english"],"quality":v["quality"]}));
        }
        *self.voice_list.lock().unwrap() = list;
        Ok(json!(rows))
    }
    fn voice_files(&self, id: &str) -> Result<Vec<(String, String)>> {
        name(id)?;
        let list = self.voice_list.lock().unwrap();
        Ok(list[id]["files"]
            .as_object()
            .context("Unknown voice")?
            .iter()
            .filter(|(p, _)| p.ends_with(".onnx") || p.ends_with(".onnx.json"))
            .map(|(p, v)| (p.clone(), v["md5_digest"].as_str().unwrap_or("").into()))
            .collect())
    }
    pub fn voice_date(&self, id: &str) -> Result<Value> {
        let files = self.voice_files(id)?;
        let model = files
            .iter()
            .find(|(p, _)| p.ends_with(".onnx"))
            .context("Missing model")?;
        let cache = self
            .lib
            .root
            .join("cache/voice-dates")
            .join(format!("{id}.json"));
        if recent(&cache, 86400) {
            return Ok(serde_json::from_slice(&fs::read(cache)?)?);
        }
        let result: Value = self
            .http
            .post("https://huggingface.co/api/models/rhasspy/piper-voices/paths-info/main")
            .send_json(json!({"paths":[model.0],"expand":true}))?
            .into_json()?;
        let date = result[0]["lastCommit"]["date"].clone();
        if !date.is_null() {
            atomic(&cache, &serde_json::to_vec(&date)?)?
        }
        Ok(date)
    }
    pub fn delete_voice(&self, filename: &str) -> Result<()> {
        let _voice = self
            .voice_lock
            .try_lock()
            .map_err(|_| anyhow!("Wait for the voice operation to finish"))?;
        let _speech = self
            .speech_lock
            .try_lock()
            .map_err(|_| anyhow!("Stop narration before deleting a voice"))?;
        name(filename)?;
        let model = self
            .lib
            .voices()
            .remove(filename)
            .context("Voice is not installed")?;
        let home = self.lib.root.join("voices_data/voices");
        let config = model.with_extension("onnx.json");
        ensure!(
            model.starts_with(&home),
            "This voice belongs to the legacy launcher"
        );
        let canonical_home = home.canonicalize()?;
        for path in [&model, &config] {
            ensure!(
                fs::symlink_metadata(path)?.file_type().is_file()
                    && path.canonicalize()?.starts_with(&canonical_home),
                "Voice file is outside the installed library"
            );
        }
        let stage = tempfile::Builder::new()
            .prefix(".deleted-voice-")
            .tempdir_in(&self.lib.root)?;
        let old_model = stage.path().join("model");
        let old_config = stage.path().join("config");
        fs::rename(&model, &old_model)?;
        let result = (|| -> Result<()> {
            fs::rename(&config, &old_config)?;
            let active = self.lib.value("option4", "");
            if active.eq_ignore_ascii_case(filename)
                || filename
                    .strip_suffix(".onnx")
                    .is_some_and(|id| active.eq_ignore_ascii_case(id))
            {
                self.lib.set("option4", "")?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            let restore = fs::rename(&old_model, &model).and_then(|()| {
                if old_config.exists() {
                    fs::rename(&old_config, &config)
                } else {
                    Ok(())
                }
            });
            if let Err(restore) = restore {
                let backup = stage.keep();
                return Err(error.context(format!(
                    "Voice restore failed ({restore}); backup at {}",
                    backup.display()
                )));
            }
            return Err(error);
        }
        stage.close()?;
        if let Some(folder) = model.parent().filter(|p| *p != home) {
            let _ = fs::remove_dir(folder);
        }
        Ok(())
    }

    pub fn install_voice(&self, id: &str, progress: &dyn Fn(String)) -> Result<()> {
        let _guard = self
            .voice_lock
            .try_lock()
            .map_err(|_| anyhow!("A voice is being installed"))?;
        let files = self.voice_files(id)?;
        ensure!(files.len() == 2, "Missing model or voice config");
        let voices = self.lib.root.join("voices_data/voices");
        fs::create_dir_all(&voices)?;
        let stage = tempfile::Builder::new()
            .prefix(".voice-")
            .tempdir_in(&voices)?;
        let ready = stage.path().join("ready");
        fs::create_dir(&ready)?;
        for (p, expected) in &files {
            let filename = name(p.rsplit('/').next().unwrap())?;
            let hash = self.download(
                &format!("{HF}{p}?download=true"),
                &ready.join(filename),
                &AtomicBool::new(false),
                progress,
            )?;
            ensure!(
                expected.eq_ignore_ascii_case(&hash),
                "Voice checksum mismatch"
            );
        }
        let dest = voices.join(id);
        let backup = stage.path().join("previous");
        if dest.exists() {
            fs::rename(&dest, &backup)?
        }
        if let Err(e) = fs::rename(&ready, &dest) {
            if backup.exists() {
                fs::rename(backup, &dest)?
            }
            return Err(e.into());
        }
        self.lib.set("option4", &format!("{id}.onnx"))?;
        Ok(())
    }
    pub fn speech(&self, id: &str, text: &str, epoch: u64) -> Result<String> {
        let _guard = self.speech_lock.lock().unwrap();
        name(id)?;
        let model_name = self.lib.value("option4", "");
        let mut models = self.lib.voices();
        let model = models
            .remove(&model_name)
            .or_else(|| {
                models
                    .iter()
                    .find(|(k, _)| {
                        k.trim_end_matches(".onnx")
                            .eq_ignore_ascii_case(&model_name)
                    })
                    .map(|(_, p)| p.clone())
            })
            .or_else(|| models.into_values().next())
            .context("Select an installed voice")?;
        let voice = name(
            model
                .parent()
                .and_then(Path::file_name)
                .and_then(|s| s.to_str())
                .context("Invalid voice folder")?,
        )?;
        let rel = Path::new("voices_data/mission_audio").join(id).join(voice);
        let target = self.lib.root.join(&rel);
        let wav = format!("{id}.wav");
        let transcript = format!("{id}.txt");
        let body = text
            .split_once("\nType:")
            .and_then(|(_, s)| s.split_once('\n').map(|(_, b)| b))
            .unwrap_or(text)
            .trim();
        ensure!(!body.is_empty(), "The briefing is empty");
        for dir in [self.lib.root.join(&rel), self.lib.legacy.join(&rel)] {
            if crate::piper::valid_wav(&dir.join(&wav))
                && fs::read_to_string(dir.join(&transcript)).is_ok_and(|s| s.trim() == body)
            {
                return Ok(voice.into());
            }
        }
        fs::create_dir_all(&target)?;
        let tmp = tempfile::Builder::new()
            .suffix(".wav")
            .tempfile_in(&target)?
            .into_temp_path();
        let piper = self.lib.assets().join("piper/python.exe");
        crate::piper::synthesize(&piper, &model, body, &tmp, || {
            epoch != self.speech_epoch.load(Ordering::Relaxed)
        })?;
        tmp.persist(target.join(wav))?;
        atomic(&target.join(transcript), body.as_bytes())?;
        Ok(voice.into())
    }
}
fn recent(path: &Path, secs: u64) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|d| d.as_secs() < secs)
}
pub fn extract(archive: &Path, dir: &Path, cancel: &AtomicBool) -> Result<()> {
    sevenz_rust::decompress_file_with_extract_fn(archive, dir, |entry, input, _| {
        use sevenz_rust::Error;
        if entry.is_directory() && matches!(entry.name(), "" | "." | "./") {
            return Ok(true);
        }
        let rel = entry.name().trim_end_matches(['/', '\\']);
        let mut path = PathBuf::from(dir);
        for part in rel.split(['/', '\\']) {
            if part == "." {
                continue;
            }
            name(part.trim_start_matches('.'))
                .map_err(|_| Error::other(format!("Invalid archive entry: {}", entry.name())))?;
            path.push(part);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::other("Cancelled"));
        }
        if entry.is_directory() {
            fs::create_dir_all(path)?;
        } else {
            fs::create_dir_all(path.parent().unwrap())?;
            let mut out = fs::File::create_new(path)?;
            let mut buf = [0; 65536];
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(Error::other("Cancelled"));
                }
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
            }
        }
        Ok(true)
    })?;
    Ok(())
}
