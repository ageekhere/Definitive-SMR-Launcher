use crate::{
    data::{atomic, name, read_ini, set_ini, Library, SLOTS},
    services::Services,
};
use anyhow::Result;
use std::fs;

#[test]
fn game_settings_and_map_switch_are_reversible() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("Rust");
    let legacy = temp.path().join("Project_File");
    let docs = temp.path().join("Documents");
    let game = temp.path().join("game");
    atomic(
        &legacy.join("config/config.ini"),
        b"[USERINFO]\r\noption3 = Dutch\r\n",
    )?;
    let lib = Library::new(root.clone(), legacy.clone(), docs.clone())?;
    assert_eq!(lib.value("option3", ""), "Dutch");
    atomic(&game.join("RailRoads.exe"), b"test executable fixture")?;
    let xml = game.join("Assets/XML/RRT_Difficulty.xml");
    atomic(&xml, b"original")?;
    lib.setting("gamepath", game.to_str().unwrap())?;
    lib.setting("customdifficulty", "1")?;
    assert_ne!(fs::read(&xml)?, b"original");
    lib.setting("customdifficulty", "1")?;
    lib.setting("customdifficulty", "0")?;
    assert_eq!(fs::read(xml)?, b"original");
    lib.setting("enableopenspy", "1")?;
    lib.setting("gametype", "Other")?;
    for exe in [
        "RailRoads_LAA_OpenSpy.exe",
        "RailRoads_Steam_LAA_OpenSpy.exe",
    ] {
        assert!(fs::metadata(game.join(exe))?.len() > 1_000_000);
    }
    let ini = docs.join("Settings.ini");
    atomic(
        &ini,
        b"[User Settings]\r\n; preserve me\r\n[Other]\r\nEditorEnabled = 9\r\n",
    )?;
    lib.setting("editor", "1")?;
    let content = fs::read_to_string(&ini)?;
    assert_eq!(read_ini(&content, "User Settings")["editorenabled"], "1");
    assert!(content.contains("; preserve me\r\n"));
    assert_eq!(read_ini(&content, "Other")["editorenabled"], "9");
    for (base, id) in [(&legacy, "First"), (&root, "Second")] {
        for slot in SLOTS {
            atomic(
                &base.join("maps").join(id).join(slot).join("content"),
                id.as_bytes(),
            )?;
        }
        atomic(&base.join("maps").join(id).join("mapIcon.jpg"), b"fixture")?;
    }
    assert_eq!(lib.maps().as_array().unwrap().len(), 2);
    lib.activate("First")?;
    fs::create_dir_all(docs.join("CustomAssets/Second"))?;
    assert!(lib.activate("Second").is_err());
    assert_eq!(fs::read(docs.join("UserMaps/First/content"))?, b"First");
    fs::remove_dir(docs.join("CustomAssets/Second"))?;
    lib.activate("Second")?;
    assert_eq!(lib.selected().as_deref(), Some("Second"));
    assert!(!docs.join("CustomAssets/First").exists());
    let prior_library = temp.path().join("OldMapLibrary");
    atomic(&prior_library.join("content"), b"leave target intact")?;
    junction::create(&prior_library, docs.join("UserMaps/OldLauncherLink"))?;
    junction::create(&prior_library, docs.join("CustomAssets/OldLauncherLink"))?;
    let broken = temp.path().join("MissingMap");
    fs::create_dir(&broken)?;
    junction::create(&broken, docs.join("UserMaps/BrokenLink"))?;
    fs::rename(&broken, temp.path().join("MovedMap"))?;
    atomic(
        &docs.join("CustomAssets/RealFolder/content"),
        b"keep game files",
    )?;
    lib.activate("Second")?;
    assert_eq!(
        lib.foreign_map_entries()?,
        vec![docs.join("CustomAssets/RealFolder")]
    );
    for slot in SLOTS {
        assert!(fs::symlink_metadata(docs.join(slot).join("OldLauncherLink")).is_err());
        assert!(docs.join(slot).join("Second/content").is_file());
    }
    assert!(fs::symlink_metadata(docs.join("UserMaps/BrokenLink")).is_err());
    assert_eq!(
        fs::read(prior_library.join("content"))?,
        b"leave target intact"
    );
    assert_eq!(
        fs::read(docs.join("CustomAssets/RealFolder/content"))?,
        b"keep game files"
    );
    let unrelated = temp.path().join("unrelated");
    fs::create_dir(&unrelated)?;
    junction::create(&unrelated, docs.join("UserMaps/Unrelated"))?;
    let old_root = temp.path().join("Definitive SMR Launcher/Data/maps");
    let old_map = old_root.join("First/UserMaps");
    let moved_link = docs.join("UserMaps/First");
    fs::create_dir_all(&old_map)?;
    junction::create(&old_map, &moved_link)?;
    fs::rename(&old_map, old_map.with_file_name("Moved"))?;
    let extra = lib.foreign_map_entries()?;
    assert!(!extra.contains(&moved_link));
    assert!(extra.contains(&docs.join("UserMaps/Unrelated")));
    assert!(extra.contains(&docs.join("CustomAssets/RealFolder")));
    lib.unload()?;
    assert!(docs.join("UserMaps/Unrelated").exists());
    assert!(!docs.join("UserMaps/Second").exists());
    assert_eq!(
        fs::read(legacy.join("maps/First/UserMaps/content"))?,
        b"First"
    );
    assert!(fs::read_to_string(legacy.join("config/config.ini"))?.contains("option3 = Dutch"));
    Ok(())
}
#[test]
fn offline_map_archive_installs_once() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let data = temp.path().join("Rust");
    let source = temp.path().join("source");
    atomic(&source.join("UserMaps/terrain.xml"), b"map data")?;
    atomic(&source.join("mapIcon.jpg"), b"thumbnail")?;
    let old = temp.path().join("Project_File");
    fs::create_dir_all(old.join("downloads"))?;
    sevenz_rust::compress_to_path(&source, old.join("downloads/Offline.7z"))?;
    let s = Services::new(Library::new(data.clone(), old, temp.path().join("docs"))?)?;
    assert_eq!(s.available(false)?[0]["local"], true);
    s.install("Offline", &|_| {})?;
    s.install("Offline", &|_| {})?;
    assert_eq!(
        fs::read(data.join("maps/Offline/UserMaps/terrain.xml"))?,
        b"map data"
    );
    assert_eq!(s.available(false)?.as_array().unwrap().len(), 0);
    Ok(())
}
#[test]
fn validates_windows_names_and_preserves_other_ini_sections() {
    for s in [
        "../game",
        "x:y",
        "con.txt",
        "..",
        "bad\\file",
        "NUL",
        "name.",
    ] {
        assert!(name(s).is_err());
    }
    assert!(name("A Tycoon's Tale").is_ok());
    let s = set_ini("[Other]\nvalue = 3\n", "USERINFO", "option4", "model.onnx");
    assert_eq!(read_ini(&s, "Other")["value"], "3");
    assert_eq!(read_ini(&s, "USERINFO")["option4"], "model.onnx");
}

#[test]
fn removing_voice_clears_selected_model_and_preserves_other_voices() -> anyhow::Result<()> {
    use crate::{
        data::{atomic, Library},
        services::Services,
    };
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("launcher");
    let lib = Library::new(
        root.clone(),
        temp.path().join("legacy"),
        temp.path().join("documents"),
    )?;
    let service = Services::new(lib)?;
    for id in ["one", "two"] {
        let folder = root.join("voices_data/voices").join(id);
        atomic(&folder.join(format!("{id}.onnx")), b"model")?;
        atomic(&folder.join(format!("{id}.onnx.json")), b"settings")?;
    }
    service.lib.set("option4", "one.onnx")?;
    service.delete_voice("one.onnx")?;
    assert!(!root.join("voices_data/voices/one").exists());
    assert!(service.lib.voices().contains_key("two.onnx"));
    assert_eq!(service.lib.value("option4", ""), "");
    assert!(service.delete_voice("../two.onnx").is_err());
    Ok(())
}
