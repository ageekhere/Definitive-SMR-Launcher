use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const SLOTS: [&str; 2] = ["UserMaps", "CustomAssets"];
pub const LANGS: [&str; 8] = [
    "English",
    "French",
    "German",
    "Italian",
    "Spanish",
    "Dutch",
    "Hindi",
    "Mandarin Chinese",
];

pub fn name(s: &str) -> Result<&str> {
    let device = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    ensure!(
        !s.is_empty()
            && !s.starts_with('.')
            && !s.ends_with([' ', '.'])
            && !s
                .chars()
                .any(|c| c.is_control() || r#"\/:"*?<>|"#.contains(c))
            && !matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            && !(device.len() == 4
                && (device.starts_with("COM") || device.starts_with("LPT"))
                && device.as_bytes()[3].is_ascii_digit()),
        "Invalid file name"
    );
    Ok(s)
}
pub fn entries(p: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(p).into_iter().flatten().flatten()
}
pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("Missing destination folder")?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.flush()?;
    tmp.persist(path)?;
    Ok(())
}
pub fn read_ini(text: &str, section: &str) -> BTreeMap<String, String> {
    let mut active = false;
    let mut values = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.starts_with('[') {
            active = line.eq_ignore_ascii_case(&format!("[{section}]"));
        } else if active && !line.starts_with([';', '#']) {
            if let Some((k, v)) = line.split_once('=') {
                values.insert(k.trim().to_lowercase(), v.trim().to_owned());
            }
        }
    }
    values
}
// Retain comments, line endings, unrelated options and sections in existing game settings.
pub fn set_ini(text: &str, section: &str, key: &str, val: &str) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let header = format!("[{section}]");
    if let Some(start) = lines.iter().position(|s| {
        s.trim_start_matches('\u{feff}')
            .trim()
            .eq_ignore_ascii_case(&header)
    }) {
        let end = (start + 1..lines.len())
            .find(|&i| lines[i].trim().starts_with('['))
            .unwrap_or(lines.len());
        let mut found = false;
        for line in &mut lines[start + 1..end] {
            if line
                .split_once('=')
                .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))
            {
                *line = format!("{key} = {val}");
                found = true;
            }
        }
        if !found {
            lines.insert(end, format!("{key} = {val}"));
        }
    } else {
        lines.push(header);
        lines.push(format!("{key} = {val}"));
    }
    lines.join(nl) + nl
}
fn seeds() -> &'static Value {
    static SEEDS: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    SEEDS.get_or_init(|| {
        serde_json::from_slice(include_bytes!("../assets/map_ratings_cache.json")).unwrap()
    })
}
fn map_details(path: &Path) -> (Option<u32>, Option<&'static str>) {
    use std::io::Read;

    let mut header = Vec::new();
    let Ok(file) = fs::File::open(path) else {
        return (None, None);
    };
    if file.take(8192).read_to_end(&mut header).is_err() {
        return (None, None);
    }
    let text = String::from_utf8_lossy(&header);
    let mut date = None;
    let mut mode = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if key.eq_ignore_ascii_case("Date Updated") {
            let parts: Vec<_> = value.split(['/', '-']).collect();
            if let [year, month, day] = parts.as_slice() {
                if year.len() == 4 && month.len() <= 2 && day.len() <= 2 {
                    if let (Ok(y), Ok(m), Ok(d)) = (
                        year.parse::<u32>(),
                        month.parse::<u32>(),
                        day.parse::<u32>(),
                    ) {
                        if y > 0 && (1..=12).contains(&m) && (1..=31).contains(&d) {
                            date = Some(y * 10_000 + m * 100 + d);
                        }
                    }
                }
            }
        } else if key.eq_ignore_ascii_case("Type") {
            mode = match value.to_ascii_lowercase().as_str() {
                "multiplayer" | "multi-player" | "multi player" => Some("y"),
                "singleplayer" | "single-player" | "single player" => Some("n"),
                _ => None,
            };
        }
        if date.is_some() && mode.is_some() {
            break;
        }
    }
    (date, mode)
}

pub struct Library {
    pub root: PathBuf,
    pub legacy: PathBuf,
    pub docs: PathBuf,
    ini: Mutex<String>,
    pub ratings: Mutex<Value>,
    pub change: Mutex<()>,
    pub launch_started: Mutex<Option<std::time::Instant>>,
}
impl Library {
    pub fn new(root: PathBuf, legacy: PathBuf, docs: PathBuf) -> Result<Self> {
        let cfg = root.join("config/config.ini");
        if !cfg.exists() {
            let old = legacy.join("config/config.ini");
            atomic(
                &cfg,
                &if old.is_file() {
                    fs::read(old)?
                } else {
                    b"[USERINFO]\r\n".to_vec()
                },
            )?;
        }
        let ini = Mutex::new(fs::read_to_string(cfg)?);
        let ratings = Mutex::new(
            fs::read(root.join("cache/map-index.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or(serde_json::from_slice(include_bytes!(
                    "../assets/map_ratings_cache.json"
                ))?),
        );
        Ok(Self {
            root,
            legacy,
            docs,
            ini,
            ratings,
            change: Mutex::new(()),
            launch_started: Mutex::new(None),
        })
    }
    pub fn value(&self, k: &str, default: &str) -> String {
        read_ini(&self.ini.lock().unwrap(), "USERINFO")
            .remove(k)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| default.to_owned())
    }
    pub fn set(&self, k: &str, v: &str) -> Result<()> {
        ensure!(!v.contains(['\r', '\n']), "Invalid setting");
        let mut ini = self.ini.lock().unwrap();
        let next = set_ini(&ini, "USERINFO", k, v);
        atomic(&self.root.join("config/config.ini"), next.as_bytes())?;
        *ini = next;
        Ok(())
    }
    pub fn assets(&self) -> PathBuf {
        let local = self.root.join("assets");
        if local.is_dir() {
            return local;
        }
        std::env::current_exe()
            .ok()
            .and_then(|p| {
                p.ancestors()
                    .map(|dir| dir.join("assets"))
                    .find(|dir| dir.is_dir())
            })
            .unwrap_or(local)
    }
    pub fn find(&self, rel: &Path) -> PathBuf {
        let local = self.root.join(rel);
        if local.exists() {
            local
        } else {
            self.legacy.join(rel)
        }
    }
    pub fn map(&self, id: &str) -> Result<PathBuf> {
        let path = self.find(&Path::new("maps").join(name(id)?));
        ensure!(path.is_dir(), "Map folder is missing");
        Ok(path)
    }
    pub fn maps(&self) -> Value {
        let meta = self.ratings.lock().unwrap();
        let mut result = BTreeMap::new();
        for root in [&self.legacy, &self.root] {
            for e in entries(&root.join("maps")) {
                let id = e.file_name().to_string_lossy().into_owned();
                if name(&id).is_err() || !e.path().join("mapIcon.jpg").is_file() {
                    continue;
                }
                let discussion = meta[&id]["url"].as_str().unwrap_or("");
                let bundled: &Value = &seeds()[discussion];
                let score = bundled[6].as_str().and_then(|v| {
                    v.trim_start_matches('(')
                        .split('/')
                        .next()?
                        .parse::<f64>()
                        .ok()
                });
                let (updated, briefing_mode) = map_details(&e.path().join("mapInfo.txt"));
                let mode = meta[&id]["multiplayer"]
                    .as_str()
                    .filter(|mode| matches!(*mode, "y" | "n"))
                    .or(briefing_mode);
                result.insert(id.clone(), json!({"id":id,"meta":meta[&id],"score":score,"updated":updated,"playerMode":mode}));
            }
        }
        json!(result.into_values().collect::<Vec<_>>())
    }
    pub fn voices(&self) -> BTreeMap<String, PathBuf> {
        let mut models = BTreeMap::new();
        for root in [&self.legacy, &self.root] {
            let dir = root.join("voices_data/voices");
            for file in entries(&dir).flat_map(|e| {
                if e.path().is_dir() {
                    entries(&e.path()).map(|f| f.path()).collect()
                } else {
                    vec![e.path()]
                }
            }) {
                if file.extension().is_some_and(|s| s == "onnx")
                    && file.with_extension("onnx.json").is_file()
                {
                    models.insert(
                        file.file_name().unwrap().to_string_lossy().into_owned(),
                        file,
                    );
                }
            }
        }
        models
    }
    pub fn snapshot(&self) -> Value {
        let game = self.value("gamepath", "");
        let difficulty = Path::new(&game).join("Assets/XML/RRT_Difficulty.xml");
        let editor = fs::read(self.docs.join("Settings.ini")).unwrap_or_default();
        let lang = self.value("option3", "English");
        let catalog = self.assets().join("lang").join(format!(
            "{}.json",
            if LANGS.contains(&lang.as_str()) {
                lang.replace(' ', "_")
            } else {
                "English".into()
            }
        ));
        let labels: Value = fs::read(catalog)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| {
                serde_json::from_str(include_str!("../assets/lang/English.json")).unwrap()
            });
        json!({"game":game,"validGame":Path::new(&game).join("RailRoads.exe").is_file(),"edition":self.value("gametype","Steam"),
        "patch":self.value("enableopenspy","0")=="1","difficulty":fs::read(difficulty).is_ok_and(|b|b==include_bytes!("../assets/DSMRL_data/RRT_Difficulty.xml")),
        "editor":read_ini(&String::from_utf8_lossy(&editor),"User Settings").get("editorenabled").is_some_and(|v|v=="1"),
        "language":lang,"languages":LANGS,"labels":labels,"voice":self.value("option4",""),"voices":self.voices().keys().collect::<Vec<_>>(),
        "translation":self.value("option5","en")})
    }
    fn game(&self) -> Result<PathBuf> {
        let p = PathBuf::from(self.value("gamepath", ""));
        ensure!(
            p.is_absolute() && p.join("RailRoads.exe").is_file(),
            "Select the game folder containing RailRoads.exe"
        );
        Ok(p)
    }
    fn patch(&self, edition: &str) -> Result<&'static str> {
        let (file, data): (&str, &[u8]) = if edition == "Steam" {
            (
                "RailRoads_Steam_LAA_OpenSpy.exe",
                include_bytes!("../assets/exe/RailRoads_Steam_LAA_OpenSpy.exe"),
            )
        } else {
            (
                "RailRoads_LAA_OpenSpy.exe",
                include_bytes!("../assets/exe/RailRoads_LAA_OpenSpy.exe"),
            )
        };
        let path = self.game()?.join(file);
        if !fs::read(&path).is_ok_and(|b| b == data) {
            atomic(&path, data)?
        }
        Ok(file)
    }
    pub fn setting(&self, k: &str, v: &str) -> Result<()> {
        match k {
            "gamepath" => ensure!(
                Path::new(v).is_absolute() && Path::new(v).join("RailRoads.exe").is_file(),
                "This folder does not contain RailRoads.exe"
            ),
            "enableopenspy" if v == "1" => {
                self.patch(&self.value("gametype", "Steam"))?;
            }
            "gametype" => {
                ensure!(matches!(v, "Other" | "Steam"), "Invalid game edition");
                if self.value("enableopenspy", "0") == "1" {
                    self.patch(v)?;
                }
            }
            "customdifficulty" => {
                let xml = self.game()?.join("Assets/XML/RRT_Difficulty.xml");
                let backup = xml.with_file_name("RRT_DifficultyBK.xml");
                let custom = include_bytes!("../assets/DSMRL_data/RRT_Difficulty.xml");
                if v == "1" {
                    let original = fs::read(&xml).context("Read installed difficulty XML")?;
                    if original != custom && !backup.exists() {
                        atomic(&backup, &original)?
                    }
                    atomic(&xml, custom)?;
                } else {
                    atomic(
                        &xml,
                        &fs::read(&backup).context("Original difficulty backup is missing")?,
                    )?
                }
            }
            "editor" => {
                let file = self.docs.join("Settings.ini");
                let raw = fs::read(&file).context("Start the game once to create Settings.ini")?;
                let (s, _, legacy) = encoding_rs::UTF_8.decode(&raw);
                let text = if legacy {
                    encoding_rs::WINDOWS_1252.decode(&raw).0
                } else {
                    s
                };
                let next = set_ini(&text, "User Settings", "EditorEnabled", v);
                let bytes = if legacy {
                    encoding_rs::WINDOWS_1252.encode(&next).0.into_owned()
                } else {
                    next.into_bytes()
                };
                return atomic(&file, &bytes);
            }
            "option3" => ensure!(LANGS.contains(&v), "Unknown language"),
            "option4" => ensure!(self.voices().contains_key(v), "Unknown voice model"),
            "option5" => ensure!(
                v.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-') && v.len() <= 8,
                "Invalid language"
            ),
            "enableopenspy" if v == "0" => {}
            _ => bail!("Unknown setting"),
        }
        self.set(k, v)
    }
    pub fn launch(&self) -> Result<()> {
        let dir = self.game()?;
        let exe = if self.value("enableopenspy", "0") == "1" {
            self.patch(&self.value("gametype", "Steam"))?
        } else {
            "RailRoads.exe"
        };
        let lang = match self.value("option3", "English").as_str() {
            "French" => "fra",
            "German" => "deu",
            "Italian" => "ita",
            "Spanish" => "esp",
            "Dutch" => "nld",
            _ => "enu",
        };
        shell(
            "runas",
            &dir.join(exe).to_string_lossy(),
            &format!("/lang={lang}"),
            &dir.to_string_lossy(),
        )
    }
    fn managed_links(&self) -> Vec<(PathBuf, PathBuf)> {
        let mut out = Vec::new();
        for slot in SLOTS {
            for e in entries(&self.docs.join(slot)) {
                let p = e.path();
                if let Ok(target) = fs::read_link(&p) {
                    for root in [&self.root, &self.legacy] {
                        let expected = root.join("maps").join(e.file_name()).join(slot);
                        let clean = |p: &Path| {
                            p.to_string_lossy()
                                .trim_start_matches(r"\\?\")
                                .to_lowercase()
                        };
                        if clean(&target) == clean(&expected) {
                            out.push((p.clone(), expected));
                            break;
                        }
                    }
                }
            }
        }
        out
    }
    pub fn foreign_map_entries(&self) -> Result<Vec<PathBuf>> {
        let managed = self.managed_links();
        let mut foreign = Vec::new();
        for slot in SLOTS {
            let dir = self.docs.join(slot);
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error).with_context(|| format!("Read {}", dir.display())),
            };
            for entry in entries {
                let path = entry?.path();
                let moved_launcher_link = fs::read_link(&path).is_ok_and(|target| {
                    let Some(map_name) = path.file_name() else {
                        return false;
                    };
                    let suffix = Path::new("maps").join(map_name).join(slot);
                    let normalize =
                        |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
                    let normalized = normalize(&target);
                    let shape_matches = normalized.ends_with(&format!("\\{}", normalize(&suffix)));
                    let prior_appdata = normalized.ends_with(&format!(
                        "\\definitive smr launcher\\data\\{}",
                        normalize(&suffix)
                    ));
                    shape_matches
                        && (prior_appdata
                            || map_name.to_str().is_some_and(|id| self.map(id).is_ok()))
                });
                if !moved_launcher_link && !managed.iter().any(|(link, _)| link == &path) {
                    foreign.push(path);
                }
            }
        }
        foreign.sort();
        Ok(foreign)
    }

    pub fn unload(&self) -> Result<()> {
        for (p, _) in self.managed_links() {
            fs::remove_dir(p)?
        }
        Ok(())
    }
    pub fn activate(&self, id: &str) -> Result<()> {
        let map = self.map(id)?;
        let mut old_links = Vec::new();
        let mut next = Vec::new();
        for slot in SLOTS {
            let dir = self.docs.join(slot);
            let source = map.join(slot);
            if source.is_dir() {
                fs::create_dir_all(&dir)?;
                next.push((dir.join(id), source));
            }
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error).with_context(|| format!("Read {}", dir.display())),
            };
            for entry in entries {
                let path = entry?.path();
                // read_link identifies symbolic links and junctions without following their targets.
                if fs::read_link(&path).is_ok() {
                    old_links.push(path);
                }
            }
        }
        ensure!(
            !next.is_empty(),
            "Map contains neither UserMaps nor CustomAssets"
        );
        for (target, source) in &next {
            match fs::symlink_metadata(target) {
                Ok(_) => ensure!(
                    old_links.contains(target),
                    "A game folder already occupies {}",
                    target.display()
                ),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).with_context(|| format!("Inspect {}", target.display()))
                }
            }
            // Railroads uses modification times to establish custom asset priority.
            refresh_asset_times(source)?;
        }

        // Moving the link itself preserves its type and target, including broken links,
        // so the prior state can be restored if linking the new map fails.
        let staging = tempfile::Builder::new()
            .prefix(".smr-links-")
            .tempdir_in(&self.docs)?;
        let mut moved = Vec::new();
        let mut added = Vec::new();
        let result = (|| -> Result<()> {
            for (index, path) in old_links.iter().enumerate() {
                let parked = staging.path().join(index.to_string());
                fs::rename(path, &parked)
                    .with_context(|| format!("Clear map link {}", path.display()))?;
                moved.push((path, parked));
            }
            for (target, source) in &next {
                junction::create(source, target)
                    .with_context(|| format!("Link {}", target.display()))?;
                added.push(target);
            }
            Ok(())
        })();
        if let Err(error) = result {
            for target in added {
                let _ = fs::remove_dir(target);
            }
            let mut failures = Vec::new();
            for (original, parked) in moved.into_iter().rev() {
                if let Err(restore) = fs::rename(parked, original) {
                    failures.push(format!("{}: {restore}", original.display()));
                }
            }
            if !failures.is_empty() {
                let saved = staging.keep();
                return Err(error.context(format!(
                    "Some old links could not be restored and are saved in {}: {}",
                    saved.display(),
                    failures.join(", ")
                )));
            }
            return Err(error);
        }
        staging.close().context("Remove staged map links")
    }
    pub fn selected(&self) -> Option<String> {
        self.managed_links()
            .first()?
            .0
            .file_name()?
            .to_str()
            .map(str::to_owned)
    }
}
fn refresh_asset_times(dir: &Path) -> Result<()> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let now = std::time::SystemTime::now();
    let mut dirs = vec![dir.to_owned()];
    while let Some(parent) = dirs.pop() {
        for entry in fs::read_dir(parent)? {
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            if meta.file_attributes() & 0x400 != 0 {
                continue;
            }
            if meta.is_dir() {
                dirs.push(path);
            } else if meta.is_file() {
                fs::OpenOptions::new()
                    .access_mode(0x100)
                    .open(&path)
                    .and_then(|file| file.set_modified(now))
                    .with_context(|| format!("Update map asset timestamp {}", path.display()))?;
            }
        }
    }
    Ok(())
}
pub fn shell(verb: &str, file: &str, params: &str, dir: &str) -> Result<()> {
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            verb: *const u16,
            file: *const u16,
            args: *const u16,
            dir: *const u16,
            show: i32,
        ) -> isize;
    }
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let code = unsafe {
        ShellExecuteW(
            0,
            wide(verb).as_ptr(),
            wide(file).as_ptr(),
            wide(params).as_ptr(),
            wide(dir).as_ptr(),
            1,
        )
    };
    if code <= 32 {
        Err(anyhow!("Windows could not open {file} (code {code})"))
    } else {
        Ok(())
    }
}
