use crate::{
    data::{name, shell, Library},
    services::Services,
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    platform::windows::IconExtWindows,
    window::{Icon, WindowBuilder},
};
use wry::{http::Response, WebViewBuilder};
type Proxy = EventLoopProxy<Value>;
fn send(proxy: &Proxy, v: Value) {
    let _ = proxy.send_event(v);
}
fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().context("Missing command argument")
}
fn game_running(lib: &Library) -> Result<bool> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
    };
    if lib
        .launch_started
        .lock()
        .unwrap()
        .is_some_and(|start| start.elapsed().as_secs() < 5)
    {
        return Ok(true);
    }
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error()).context("Check whether Railroads is running");
    }
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut present = unsafe { Process32FirstW(snapshot, &mut entry) };
    let mut running = false;
    while present != 0 {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
        if [
            "RailRoads.exe",
            "RailRoads_LAA_OpenSpy.exe",
            "RailRoads_Steam_LAA_OpenSpy.exe",
        ]
        .iter()
        .any(|exe| name.eq_ignore_ascii_case(exe))
        {
            running = true;
            break;
        }
        present = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    let error = std::io::Error::last_os_error();
    unsafe { CloseHandle(snapshot) };
    if !running && error.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
        return Err(error).context("Check whether Railroads is running");
    }
    Ok(running)
}

fn dispatch(s: &Services, op: &str, p: &Value, proxy: &Proxy) -> Result<Value> {
    let lib = &s.lib;
    let id = || string(p, "id");
    let progress = |msg: String| send(proxy, json!({"event":"progress","message":msg}));
    let result = match op {
        "init" => {
            json!({"version":env!("CARGO_PKG_VERSION"),"state":lib.snapshot(),"maps":lib.maps(),"selected":lib.selected(),"translations":serde_json::from_str::<Value>(include_str!("../assets/translation-languages.json"))?})
        }
        "snapshot" => lib.snapshot(),
        "gameRunning" => json!(game_running(lib)?),
        "maps" => lib.maps(),
        "foreignMapEntries" => json!(lib.foreign_map_entries()?),
        "stamp" => json!(
            [&lib.root, &lib.legacy].map(|p| fs::metadata(p.join("maps"))
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis()))
        ),
        "path" => {
            if let Some(path) = rfd::FileDialog::new()
                .set_title("Select Sid Meier’s Railroads game folder")
                .pick_folder()
            {
                let _guard = lib.change.lock().unwrap();
                ensure!(
                    !game_running(lib)?,
                    "Close Railroads before changing launcher settings or maps."
                );
                lib.setting("gamepath", &path.to_string_lossy())?;
            }
            lib.snapshot()
        }
        "setting" => {
            let _guard = lib.change.lock().unwrap();
            ensure!(
                !game_running(lib)?,
                "Close Railroads before changing launcher settings or maps."
            );
            lib.setting(string(p, "key")?, string(p, "value")?)?;
            lib.snapshot()
        }
        "activate" => {
            let _guard = lib.change.lock().unwrap();
            ensure!(
                !game_running(lib)?,
                "Close Railroads before changing launcher settings or maps."
            );
            lib.activate(id()?)?;
            json!(id()?)
        }
        "unload" => {
            let _guard = lib.change.lock().unwrap();
            ensure!(
                !game_running(lib)?,
                "Close Railroads before changing launcher settings or maps."
            );
            lib.unload()?;
            Value::Null
        }
        "launch" => {
            let _guard = lib.change.lock().unwrap();
            ensure!(
                !game_running(lib)?,
                "Close Railroads before changing launcher settings or maps."
            );
            lib.launch()?;
            *lib.launch_started.lock().unwrap() = Some(std::time::Instant::now());
            Value::Null
        }
        "info" => {
            let bytes =
                fs::read(lib.map(id()?)?.join("mapInfo.txt")).context("Read mapInfo.txt")?;
            json!(String::from_utf8(bytes.clone())
                .unwrap_or_else(|_| encoding_rs::WINDOWS_1252.decode(&bytes).0.into_owned())
                .trim_start_matches('\u{feff}'))
        }
        "translate" => json!(s.translate(string(p, "text")?, string(p, "lang")?)?),
        "index" => {
            s.index()?;
            lib.maps()
        }
        "servers" => s.servers()?,
        "release" => {
            let install_dir = std::env::current_exe()?;
            let installed = install_dir.with_file_name("installed.ini").is_file();
            let mut offer = crate::updater::offer(&s.release(p["refresh"] == true)?, installed);
            if p["refresh"] == true && offer.is_null() {
                offer = json!({"current":true});
            }
            offer
        }
        "applyUpdate" => {
            ensure!(
                !game_running(lib)?,
                "Close Railroads before updating the launcher."
            );
            let _maps = s
                .install_lock
                .try_lock()
                .map_err(|_| anyhow!("Wait for the map installation to finish"))?;
            let _voices = s
                .voice_lock
                .try_lock()
                .map_err(|_| anyhow!("Wait for the voice installation to finish"))?;
            let exe = std::env::current_exe()?;
            let dir = exe.parent().context("Missing installation directory")?;
            let release = s.release(true)?;
            crate::updater::download_and_start(
                &s.http,
                &release,
                dir,
                &lib.root.join("cache/updates"),
                &progress,
            )?;
            send(proxy, json!({"event":"updateExit"}));
            Value::Null
        }
        "rating" => s.rating(id()?)?,
        "open" => {
            let url = match string(p, "kind")? {
                "release" => "https://github.com/ageekhere/Definitive-SMR-Launcher/releases".into(),
                "repository" => format!("https://github.com/{}", crate::updater::REPO),
                "rating" => {
                    let id = id()?;
                    ensure!(
                        id.len() < 12 && id.bytes().all(|c| c.is_ascii_digit()),
                        "Invalid discussion"
                    );
                    format!("https://github.com/ageekhere/Definitive-SMR-Launcher/discussions/{id}")
                }
                _ => bail!("Unknown link"),
            };
            shell("open", &url, "", "")?;
            Value::Null
        }
        "available" => s.available(p["online"] == true)?,
        "install" => {
            ensure!(
                !game_running(lib)?,
                "Close Railroads before installing maps."
            );
            let _guard = s
                .install_lock
                .try_lock()
                .map_err(|_| anyhow!("Map installation already active"))?;
            s.cancel.store(false, Ordering::Relaxed);
            let mut errors = Vec::new();
            for v in p["ids"].as_array().context("Select at least one map")? {
                if s.cancel.load(Ordering::Relaxed) {
                    bail!("Cancelled")
                }
                let id = v.as_str().context("Invalid map")?;
                let notify = |msg: String| progress(format!("{id} — {msg}"));
                notify("Installing…".into());
                match s.install(id, &notify) {
                    Ok(()) => notify("Done".into()),
                    Err(e) => errors.push(format!("{id}: {e:#}")),
                }
            }
            ensure!(errors.is_empty(), "{}", errors.join("\n"));
            Value::Null
        }
        "cancel" => {
            s.cancel.store(true, Ordering::Relaxed);
            Value::Null
        }
        "voices" => s.voices()?,
        "voiceDate" => s.voice_date(id()?)?,
        "installVoice" => {
            s.install_voice(id()?, &progress)?;
            lib.snapshot()
        }
        "installedVoices" => json!(lib
            .voices()
            .into_iter()
            .filter(|(_, path)| path.starts_with(lib.root.join("voices_data/voices")))
            .map(|(name, _)| name)
            .collect::<Vec<_>>()),
        "deleteVoice" => {
            ensure!(
                !game_running(lib)?,
                "Close Railroads before deleting a voice."
            );
            s.delete_voice(string(p, "model")?)?;
            lib.snapshot()
        }
        "speech" => {
            let epoch = s.speech_epoch.fetch_add(1, Ordering::Relaxed) + 1;
            json!(s.speech(id()?, string(p, "text")?, epoch)?)
        }
        "stopSpeech" => {
            s.speech_epoch.fetch_add(1, Ordering::Relaxed);
            Value::Null
        }
        _ => bail!("Unknown launcher command"),
    };
    Ok(result)
}
fn asset(
    lib: Option<&Library>,
    uri: &wry::http::Uri,
) -> Result<(&'static str, Cow<'static, [u8]>)> {
    let path = uri.path();
    let query: std::collections::HashMap<_, _> =
        url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes()).collect();
    let arg = |k: &str| -> Result<&str> { name(query.get(k).context("Missing resource name")?) };
    match path {
        "/" | "/index.html" => Ok((
            "text/html; charset=utf-8",
            include_bytes!("ui.html").as_slice().into(),
        )),
        "/app.js" => Ok((
            "application/javascript; charset=utf-8",
            include_bytes!("ui.js").as_slice().into(),
        )),
        "/style.css" => Ok((
            "text/css; charset=utf-8",
            include_bytes!("ui.css").as_slice().into(),
        )),
        "/background3840x2160.jpg" => Ok((
            "image/jpeg",
            include_bytes!("../assets/background3840x2160.jpg")
                .as_slice()
                .into(),
        )),
        "/launcher-logo.png" => Ok((
            "image/png",
            include_bytes!("../assets/launcher-logo.png")
                .as_slice()
                .into(),
        )),
        "/map.jpg" => Ok((
            "image/jpeg",
            fs::read(
                lib.context("Launcher is still loading")?
                    .map(arg("id")?)?
                    .join("mapIcon.jpg"),
            )?
            .into(),
        )),
        "/audio.wav" => {
            let id = arg("id")?;
            let v = arg("voice")?;
            let p = Path::new("voices_data/mission_audio")
                .join(id)
                .join(v)
                .join(format!("{id}.wav"));
            Ok((
                "audio/wav",
                fs::read(lib.context("Launcher is still loading")?.find(&p))?.into(),
            ))
        }
        _ => bail!("Unknown resource"),
    }
}
pub fn run() -> Result<()> {
    let exe = std::env::current_exe()?;
    let parent = exe.parent().unwrap();
    let legacy = parent
        .ancestors()
        .map(|dir| dir.join("Project_File"))
        .find(|dir| dir.is_dir())
        .unwrap_or_else(|| parent.join("Project_File"));
    let old_data = directories::BaseDirs::new()
        .context("Windows local data folder unavailable")?
        .data_local_dir()
        .join("Definitive SMR Launcher")
        .join("Data");
    let root = parent.to_path_buf();
    ensure!(
        !root.starts_with(old_data.parent().unwrap()),
        "Move the launcher outside the old AppData folder before starting it."
    );
    fs::create_dir_all(root.join("cache"))?;
    let instance = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("cache/launcher.lock"))?;
    instance
        .try_lock()
        .context("This launcher is already open")?;

    let docs = directories::UserDirs::new()
        .and_then(|u| u.document_dir().map(PathBuf::from))
        .context("Windows Documents folder unavailable")?
        .join("My Games/Sid Meier's Railroads");
    let services = Arc::new(std::sync::OnceLock::<std::result::Result<Services, String>>::new());
    let event = EventLoopBuilder::<Value>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title(concat!(
            "Definitive SMR Launcher ",
            env!("CARGO_PKG_VERSION")
        ))
        .with_visible(false)
        .with_background_color((34, 34, 34, 255))
        .with_theme(Some(tao::window::Theme::Dark))
        .with_inner_size(LogicalSize::new(1280., 720.))
        .with_min_inner_size(LogicalSize::new(760., 550.))
        .with_window_icon(Icon::from_resource(1, None).ok())
        .build(&event)?;
    let proxy = event.create_proxy();
    let files = services.clone();
    let commands = services.clone();
    let mut context = wry::WebContext::new(Some(root.join("cache/WebView2")));
    let paths = Arc::new((root, old_data, legacy, docs));
    let web = WebViewBuilder::with_web_context(&mut context)
        .with_background_color((34, 34, 34, 255))
        .with_custom_protocol("smr".into(), move |_, req| {
            let (status, mime, bytes) = match asset(
                files.get().and_then(|s| s.as_ref().ok()).map(|s| &s.lib),
                req.uri(),
            ) {
                Ok((m, b)) => (200, m, b),
                Err(_) => (404, "text/plain", Cow::Borrowed(&b"Missing resource"[..])),
            };
            Response::builder()
                .status(status)
                .header("Content-Type", mime)
                .header("X-Content-Type-Options", "nosniff")
                .body(bytes)
                .unwrap()
        })
        .with_navigation_handler(|url| {
            url == "http://smr.localhost/" || url == "smr://localhost/" || url == "about:blank"
        })
        .with_new_window_req_handler(|_| false)
        .with_ipc_handler(move |req| {
            let Ok(msg) = serde_json::from_str::<Value>(req.body()) else {
                return;
            };
            if let Some(title) = msg["title"].as_str() {
                send(&proxy, json!({"event":"title","value":title}));
                return;
            }
            let Some(id) = msg["request"].as_u64() else {
                return;
            };
            if msg["op"] == "init" {
                send(&proxy, json!({"event":"showLauncher"}));
            }
            let services = commands.clone();
            let paths = paths.clone();
            let proxy = proxy.clone();
            std::thread::spawn(move || {
                let result = services
                    .get_or_init(|| {
                        let (root, old, legacy, docs) = &*paths;
                        let progress = |message: String| {
                            send(&proxy, json!({"event":"startupProgress","message":message}))
                        };
                        let initialize = || -> Result<Services> {
                            if root != old {
                                crate::migration::migrate(old, root, &progress)?;
                            }
                            progress("Loading maps and settings…".into());
                            Services::new(Library::new(root.clone(), legacy.clone(), docs.clone())?)
                        };
                        initialize().map_err(|error| format!("{error:#}"))
                    })
                    .as_ref()
                    .map_err(|error| anyhow!("{error}"))
                    .and_then(|services| {
                        dispatch(
                            services,
                            msg["op"].as_str().unwrap_or(""),
                            &msg["args"],
                            &proxy,
                        )
                    });
                let reply = match result {
                    Ok(value) => json!({"request":id,"value":value}),
                    Err(e) => json!({"request":id,"error":format!("{e:#}")}),
                };
                send(&proxy, reply);
            });
        })
        .with_url("smr://localhost/")
        .build(&window)?;
    event.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(v) if v["event"] == "showLauncher" => window.set_visible(true),
            Event::UserEvent(v) if v["event"] == "updateExit" => {
                if let Some(Ok(services)) = services.get() {
                    services.speech_epoch.fetch_add(1, Ordering::Relaxed);
                }
                *flow = ControlFlow::Exit;
            }
            Event::UserEvent(v) if v["event"] == "title" => {
                window.set_title(v["value"].as_str().unwrap_or("Definitive SMR Launcher"))
            }
            Event::UserEvent(v) => {
                let _ = web.evaluate_script(&format!("window.receive?.({v})"));
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => match services.get() {
                Some(Ok(s))
                    if s.install_lock.try_lock().is_err() || s.voice_lock.try_lock().is_err() =>
                {
                    let _ = web.evaluate_script("window.receive({event:'busy'})");
                }
                Some(Ok(s)) => {
                    s.speech_epoch.fetch_add(1, Ordering::Relaxed);
                    *flow = ControlFlow::Exit;
                }
                Some(Err(_)) => *flow = ControlFlow::Exit,
                None => {
                    let _ = web.evaluate_script(
                        "window.receive({event:'startupProgress',message:'Finishing startup…'})",
                    );
                }
            },
            _ => {}
        }
    })
}
