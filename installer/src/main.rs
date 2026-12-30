//! Installer ohne Adminrechte. Die Setup-Datei ist dieses Programm mit angehängtem ZIP
//! (siehe build-installer.ps1); unter dem Namen uninstall.exe deinstalliert es.
// shortcut: ZIP-Entpacken über das tar von Windows 10/11.
#![windows_subsystem = "windows"]

mod window;

use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use windows::core::{Interface, GUID, HSTRING};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_YESNO, MESSAGEBOX_STYLE};
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\RustyVert";
/// Liste der installierten Dateien; nur sie werden beim Deinstallieren gelöscht.
const LIST: &str = "installed.txt";
const NO_WINDOW: u32 = 0x0800_0000;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Clone)]
pub struct Choices {
    pub dir: PathBuf,
    pub english: bool,
    pub desktop: bool,
    pub start_menu: bool,
    pub context_menu: bool,
}

pub fn tr(english: bool, de: &'static str, en: &'static str) -> &'static str {
    if english { en } else { de }
}

fn ask(text: &str, style: MESSAGEBOX_STYLE) -> bool {
    // SAFETY: beide Texte leben bis nach dem Aufruf.
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("RustyVert"), style) == IDYES }
}

fn env_dir(name: &str) -> Result<PathBuf> {
    Ok(std::env::var_os(name).filter(|v| !v.is_empty()).ok_or_else(|| format!("{name} fehlt"))?.into())
}

fn settings_file() -> Result<PathBuf> {
    Ok(env_dir("APPDATA")?.join(r"RustyVert\settings.toml"))
}

/// Sprache ins Programm übernehmen; alle anderen Einstellungen bleiben.
fn save_language(english: bool) -> Result<()> {
    let file = settings_file()?;
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    let rest: String = old.lines().filter(|l| !l.trim_start().starts_with("language")).map(|l| format!("{l}\n")).collect();
    std::fs::create_dir_all(file.parent().ok_or("APPDATA")?)?;
    let code = if english { "En" } else { "De" };
    std::fs::write(&file, format!("language = \"{code}\"\n{rest}"))?;
    Ok(())
}

pub fn default_dir() -> PathBuf {
    let previous = RegKey::predef(HKEY_CURRENT_USER).open_subkey(UNINSTALL).and_then(|k| k.get_value::<String, _>("InstallLocation"));
    previous.map(PathBuf::from).unwrap_or_else(|_| env_dir("LOCALAPPDATA").unwrap_or_default().join(r"Programs\RustyVert"))
}

fn shortcut(folder: &GUID) -> Result<PathBuf> {
    // SAFETY: der Text wird kopiert und danach freigegeben.
    unsafe {
        let path = SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None)?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.0 as *const _));
        Ok(PathBuf::from(text?).join("RustyVert.lnk"))
    }
}

fn set_shortcut(folder: &GUID, wanted: bool, exe: &Path, dir: &Path) -> Result<()> {
    let file = shortcut(folder)?;
    if !wanted {
        let _ = std::fs::remove_file(file);
        return Ok(());
    }
    // SAFETY: COM ist auf diesem Thread offen, alle Texte leben bis nach den Aufrufen.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(file.as_os_str()), true)?;
    }
    Ok(())
}

fn run(program: &Path, args: &[&std::ffi::OsStr]) -> Result<Vec<u8>> {
    let out = Command::new(program).args(args).creation_flags(NO_WINDOW).output()?;
    out.status.success().then_some(out.stdout).ok_or_else(|| format!("{}: {}", program.display(), out.status).into())
}

/// Nur ein leerer Ordner oder eine frühere Installation, damit nichts Fremdes überschrieben wird.
fn check_target(dir: &Path, english: bool) -> Result<()> {
    if !dir.is_absolute() {
        return Err(tr(english, "Bitte einen vollständigen Ordnerpfad angeben.", "Please enter a full folder path.").into());
    }
    let used = std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some());
    if used && !dir.join(LIST).is_file() && !dir.join("uninstall.exe").is_file() {
        return Err(tr(english, "Der Ordner ist nicht leer. Bitte einen leeren oder neuen Ordner wählen.", "The folder is not empty. Please choose an empty or new folder.").into());
    }
    Ok(())
}

pub fn install(c: &Choices) -> Result<()> {
    let (dir, en) = (&c.dir, c.english);
    check_target(dir, en)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}\n{e}", tr(en, "Ordner kann nicht angelegt werden (fehlen Rechte?).", "Cannot create the folder (missing permission?).")))?;
    let tar = env_dir("SystemRoot")?.join(r"System32\tar.exe");
    let me = std::env::current_exe()?;
    let list = run(&tar, &["-tf".as_ref(), me.as_os_str()])?;
    // Zuerst die Liste, damit auch ein abgebrochenes Entpacken entfernt werden kann.
    std::fs::write(dir.join(LIST), list)?;
    run(&tar, &["-xf".as_ref(), me.as_os_str(), "-C".as_ref(), dir.as_os_str()])
        .map_err(|e| format!("{}\n\n{e}", tr(en, "Entpacken fehlgeschlagen. Läuft RustyVert noch? Dann bitte schließen.", "Unpacking failed. Is RustyVert still running? Then please close it.")))?;
    let exe = dir.join("rustyvert.exe");
    // Vor dem Eintragen: Menütexte folgen der Sprache.
    save_language(en)?;
    // SAFETY: einmal je Thread; ein zweiter Aufruf schadet nicht.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    set_shortcut(&FOLDERID_Desktop, c.desktop, &exe, dir)?;
    set_shortcut(&FOLDERID_Programs, c.start_menu, &exe, dir)?;
    run(&exe, &[if c.context_menu { "register" } else { "unregister" }.as_ref()])?;
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(UNINSTALL)?;
    key.set_value("DisplayName", &"RustyVert")?;
    key.set_value("DisplayVersion", &env!("CARGO_PKG_VERSION"))?;
    key.set_value("DisplayIcon", &exe.as_os_str())?;
    key.set_value("InstallLocation", &dir.as_os_str())?;
    key.set_value("UninstallString", &format!("\"{}\"", dir.join("uninstall.exe").display()))?;
    key.set_value("NoModify", &1u32)?;
    key.set_value("NoRepair", &1u32)?;
    Ok(())
}

/// Löscht die aufgelisteten Dateien und danach leer gewordene Unterordner, sonst nichts.
fn remove_listed(dir: &Path, list: &str, keep: &str) {
    let mut folders = Vec::new();
    for line in list.lines() {
        let relative = Path::new(line.trim().trim_start_matches("./"));
        // Keine Pfade, die aus dem Ordner herausführen.
        if relative.as_os_str().is_empty() || !relative.components().all(|c| matches!(c, Component::Normal(_))) || relative == Path::new(keep) {
            continue;
        }
        let path = dir.join(relative);
        if path.is_dir() {
            folders.push(path);
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
    folders.sort_by_key(|f| std::cmp::Reverse(f.components().count()));
    for folder in folders {
        let _ = std::fs::remove_dir(folder);
    }
}

/// Die Einstellungen unter %APPDATA% bleiben.
fn uninstall(dir: &Path, english: bool) -> Result<()> {
    let list = std::fs::read_to_string(dir.join(LIST))?;
    let exe = dir.join("rustyvert.exe");
    if exe.exists() {
        // Zum Schreiben öffnen klappt nur, wenn die Exe nicht läuft.
        std::fs::OpenOptions::new().write(true).open(&exe).map_err(|_| tr(english, "Bitte zuerst RustyVert schließen.", "Please close RustyVert first."))?;
        run(&exe, &["unregister".as_ref()])?;
    }
    for folder in [&FOLDERID_Desktop, &FOLDERID_Programs] {
        let _ = std::fs::remove_file(shortcut(folder)?);
    }
    let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(UNINSTALL);
    remove_listed(dir, &list, "uninstall.exe");
    let _ = std::fs::remove_file(dir.join(LIST));
    // Die laufende uninstall.exe kann sich nicht selbst löschen: cmd macht das kurz danach.
    // rmdir ohne /s entfernt den Ordner nur, wenn er leer ist.
    Command::new("cmd")
        .raw_arg(format!("/c ping -n 3 127.0.0.1 >nul & del /f /q \"{0}\\uninstall.exe\" & rmdir \"{0}\"", dir.display()))
        .current_dir(std::env::temp_dir())
        .creation_flags(NO_WINDOW)
        .spawn()?;
    Ok(())
}

fn main() {
    let english = rustyvert_core::Settings::load().language == rustyvert_core::Language::En;
    let result = (|| -> Result<()> {
        let me = std::env::current_exe()?;
        if !me.file_name().is_some_and(|n| n.eq_ignore_ascii_case("uninstall.exe")) {
            return window::show(english).map_err(|e| e.to_string().into());
        }
        let dir = me.parent().ok_or("?")?;
        if ask(tr(english, "RustyVert deinstallieren?", "Uninstall RustyVert?"), MB_YESNO | MB_ICONQUESTION) {
            uninstall(dir, english)?;
            ask(tr(english, "RustyVert wurde entfernt.", "RustyVert was removed."), MB_ICONINFORMATION);
        }
        Ok(())
    })();
    if let Err(e) = result {
        ask(&e.to_string(), MB_ICONERROR);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_only_listed_files_and_refuses_foreign_folders() {
        let root = std::env::temp_dir().join(format!("rustyvert-setup-test-{}", std::process::id()));
        let dir = root.join("app");
        std::fs::create_dir_all(dir.join("ai")).unwrap();
        for file in ["app/a.dll", "app/ai/model", "app/own.txt", "outside.txt"] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        assert!(check_target(&dir, true).is_err(), "nicht leer und keine Installation");
        remove_listed(&dir, "./\n./ai/\n./a.dll\n./ai/model\n../outside.txt\n", "uninstall.exe");
        assert!(!dir.join("a.dll").exists() && !dir.join("ai").exists());
        assert!(dir.join("own.txt").exists() && root.join("outside.txt").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}