//! Klassisches Kontextmenü und "Öffnen mit" unter HKCU (ohne Admin).

use anyhow::{Context, Result};
use rustyvert_core::{input_exts, kind_of, menu_targets, Kind, Language};
use std::path::Path;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

pub const APP_ID: &str = "RustyVert";
const PROG_ID: &str = "RustyVert.Image";
const CLASSES: &str = r"Software\Classes";

fn menu_key(ext: &str) -> String {
    format!(r"{CLASSES}\SystemFileAssociations\.{ext}\shell\RustyVert")
}

fn set(hkcu: &RegKey, path: &str, name: &str, value: &str) -> Result<()> {
    let (key, _) = hkcu.create_subkey(path).with_context(|| path.to_string())?;
    key.set_value(name, &value)?;
    Ok(())
}

fn delete_tree(hkcu: &RegKey, path: &str) -> Result<()> {
    match hkcu.delete_subkey_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).with_context(|| path.to_string()),
        _ => Ok(()),
    }
}

pub fn is_registered() -> bool {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(menu_key("png")).is_ok()
}

pub fn register(lang: Language) -> Result<()> {
    // Alte Einträge zuerst weg, damit Sprachwechsel und Updates sauber sind.
    // Gewählte Standard-Typen bleiben dabei erhalten.
    remove(true)?;
    let exe = std::env::current_exe()?;
    let exe = exe.to_string_lossy();
    // Ohne Anfuehrungszeichen: sonst bleibt das Icon im Menue leer.
    let icon = format!("{exe},0");
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    set(&hkcu, &format!(r"{CLASSES}\AppUserModelId\{APP_ID}"), "DisplayName", "RustyVert")?;
    let prog = format!(r"{CLASSES}\{PROG_ID}");
    set(&hkcu, &prog, "", "RustyVert")?;
    set(&hkcu, &format!(r"{prog}\DefaultIcon"), "", &icon)?;
    set(&hkcu, &format!(r"{prog}\shell\open\command"), "", &format!("\"{exe}\" open \"%1\""))?;
    let capabilities = r"Software\RustyVert\Capabilities";
    set(&hkcu, capabilities, "ApplicationName", "RustyVert")?;
    set(&hkcu, capabilities, "ApplicationDescription", "Converter und Viewer")?;
    set(&hkcu, r"Software\RegisteredApplications", APP_ID, capabilities)?;

    for ext in input_exts() {
        set(&hkcu, &format!(r"{CLASSES}\.{ext}\OpenWithProgids"), PROG_ID, "")?;
        set(&hkcu, &format!(r"{capabilities}\FileAssociations"), &format!(".{ext}"), PROG_ID)?;

        let menu = menu_key(ext);
        set(&hkcu, &menu, "MUIVerb", lang.tr("Mit RustyVert konvertieren", "Convert with RustyVert"))?;
        set(&hkcu, &menu, "Icon", &icon)?;
        set(&hkcu, &menu, "SubCommands", "")?;
        // Windows sortiert Untereinträge nach Schlüsselnamen.
        for (i, target) in menu_targets(Path::new(&format!("x.{ext}"))).iter().enumerate() {
            let item = format!(r"{menu}\shell\{i:02}{}", target.ext());
            let label = format!("{} {}", lang.tr("In", "To"), target.ext().to_uppercase());
            set(&hkcu, &item, "MUIVerb", &label)?;
            set(&hkcu, &format!(r"{item}\command"), "", &format!("\"{exe}\" convert --to {} \"%1\"", target.ext()))?;
        }
        if kind_of(Path::new(&format!("x.{ext}"))) == Some(Kind::Image) {
            let item = format!(r"{menu}\shell\90removebg");
            set(&hkcu, &item, "MUIVerb", lang.tr("Hintergrund entfernen", "Remove background"))?;
            set(&hkcu, &format!(r"{item}\command"), "", &format!("\"{exe}\" removebg \"%1\""))?;
        }
        let item = format!(r"{menu}\shell\99open");
        set(&hkcu, &item, "MUIVerb", lang.tr("Mit RustyVert öffnen", "Open with RustyVert"))?;
        set(&hkcu, &format!(r"{item}\command"), "", &format!("\"{exe}\" open \"%1\""))?;
    }
    notify_shell();
    Ok(())
}

pub fn unregister() -> Result<()> {
    remove(false)
}

/// RustyVert überall dort zum Standard machen, wo Windows noch keine eigene Wahl gespeichert hat.
/// Von dir (oder Windows) gewählte Apps sind geschützt und bleiben, ebenso Einträge anderer Programme unter HKCU.
pub fn set_default_where_free() -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    for ext in input_exts() {
        let (key, _) = hkcu.create_subkey(format!(r"{CLASSES}\.{ext}"))?;
        if key.get_value::<String, _>("").map_or(true, |v| v.is_empty()) {
            key.set_value("", &PROG_ID)?;
        }
    }
    notify_shell();
    Ok(())
}

fn remove(keep_defaults: bool) -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    for ext in input_exts() {
        delete_tree(&hkcu, &menu_key(ext))?;
        if !keep_defaults {
            if let Ok(key) = hkcu.open_subkey_with_flags(format!(r"{CLASSES}\.{ext}"), KEY_READ | KEY_WRITE) {
                if key.get_value::<String, _>("").is_ok_and(|v| v == PROG_ID) {
                    let _ = key.delete_value("");
                }
            }
        }
        // Nur unseren Wert entfernen, der Schlüssel gehört auch anderen Programmen.
        if let Ok(key) = hkcu.open_subkey_with_flags(format!(r"{CLASSES}\.{ext}\OpenWithProgids"), KEY_READ | KEY_WRITE) {
            let _ = key.delete_value(PROG_ID);
        }
    }
    delete_tree(&hkcu, &format!(r"{CLASSES}\{PROG_ID}"))?;
    delete_tree(&hkcu, &format!(r"{CLASSES}\AppUserModelId\{APP_ID}"))?;
    delete_tree(&hkcu, r"Software\RustyVert")?;
    if let Ok(key) = hkcu.open_subkey_with_flags(r"Software\RegisteredApplications", KEY_WRITE) {
        let _ = key.delete_value(APP_ID);
    }
    notify_shell();
    Ok(())
}

/// Seite "Standard-Apps" für RustyVert. Nicht über explorer.exe: der öffnet bei "?" die Dokumente.
pub fn open_default_apps() -> Result<()> {
    use windows::core::w;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let uri = w!("ms-settings:defaultapps?registeredAppUser=RustyVert");
    // SAFETY: konstante, nullterminierte Strings.
    let code = unsafe { ShellExecuteW(None, w!("open"), uri, None, None, SW_SHOWNORMAL) };
    // Laut Doku bedeuten Werte bis 32 einen Fehler.
    anyhow::ensure!(code.0 as usize > 32, "Windows-Einstellungen ließen sich nicht öffnen");
    Ok(())
}

/// Programm, das Windows derzeit für die Endung benutzt: (Anzeigename, ist es RustyVert?).
pub fn default_app(ext: &str) -> (Option<String>, bool) {
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_NONE, ASSOCSTR, ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME};
    let query = |what: ASSOCSTR| {
        let assoc = HSTRING::from(format!(".{ext}"));
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: Puffer und Länge passen zusammen.
        let result = unsafe { AssocQueryStringW(ASSOCF_NONE, what, &assoc, PCWSTR::null(), Some(PWSTR(buf.as_mut_ptr())), &mut len) };
        (result.is_ok() && len > 1).then(|| String::from_utf16_lossy(&buf[..len as usize - 1]))
    };
    let ours = query(ASSOCSTR_EXECUTABLE).is_some_and(|exe| exe.to_ascii_lowercase().ends_with(r"\rustyvert.exe"));
    (query(ASSOCSTR_FRIENDLYAPPNAME), ours)
}

fn notify_shell() {
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    // SAFETY: ohne Zeiger-Argumente erlaubt.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}
