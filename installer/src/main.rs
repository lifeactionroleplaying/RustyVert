//! Installer ohne Adminrechte. Die Setup-Datei ist dieses Programm mit angehängtem ZIP
//! (siehe build-installer.ps1); unter dem Namen uninstall.exe deinstalliert es.
// shortcut: ZIP-Entpacken über das tar von Windows 10/11.
#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Controls::{TaskDialogIndirect, TASKDIALOGCONFIG, TASKDIALOG_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_YESNO, MESSAGEBOX_STYLE};
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\RustyVert";
const NO_WINDOW: u32 = 0x0800_0000;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn ask(text: &str, style: MESSAGEBOX_STYLE) -> bool {
    // SAFETY: beide Texte leben bis nach dem Aufruf.
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("RustyVert"), style) == IDYES }
}

fn settings_file() -> Result<PathBuf> {
    Ok(env_dir("APPDATA")?.join(r"RustyVert\settings.toml"))
}

/// Die im Setup oder Programm gewählte Sprache, sonst Deutsch.
fn english() -> bool {
    settings_file().ok().and_then(|f| std::fs::read_to_string(f).ok()).is_some_and(|s| s.lines().any(|l| l.trim() == r#"language = "En""#))
}

fn tr(de: &'static str, en: &'static str) -> &'static str {
    if english() { en } else { de }
}

/// Sprache ins Programm übernehmen; alle anderen Einstellungen bleiben.
fn save_language(code: &str) -> Result<()> {
    let file = settings_file()?;
    let old = std::fs::read_to_string(&file).unwrap_or_default();
    let rest: String = old.lines().filter(|l| !l.trim_start().starts_with("language")).map(|l| format!("{l}\n")).collect();
    std::fs::create_dir_all(file.parent().ok_or("APPDATA")?)?;
    std::fs::write(&file, format!("language = \"{code}\"\n{rest}"))?;
    Ok(())
}

/// Installieren? Die Knöpfe wählen zugleich die Sprache; `None` heißt abgebrochen.
fn ask_language(dir: &Path) -> Result<Option<&'static str>> {
    const DE: i32 = 100;
    const EN: i32 = 101;
    let (title, german, english) = (HSTRING::from("RustyVert Setup"), HSTRING::from("Deutsch"), HSTRING::from("English"));
    let head = HSTRING::from("RustyVert installieren / Install RustyVert");
    let text = HSTRING::from(format!("Sprache wählen, um zu installieren.\nChoose a language to install.\n\n{}", dir.display()));
    let buttons = [
        TASKDIALOG_BUTTON { nButtonID: DE, pszButtonText: PCWSTR(german.as_ptr()) },
        TASKDIALOG_BUTTON { nButtonID: EN, pszButtonText: PCWSTR(english.as_ptr()) },
    ];
    let config = TASKDIALOGCONFIG {
        cbSize: std::mem::size_of::<TASKDIALOGCONFIG>() as u32,
        dwFlags: TDF_ALLOW_DIALOG_CANCELLATION,
        pszWindowTitle: PCWSTR(title.as_ptr()),
        pszMainInstruction: PCWSTR(head.as_ptr()),
        pszContent: PCWSTR(text.as_ptr()),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: if self::english() { EN } else { DE },
        ..Default::default()
    };
    let mut pressed = 0;
    // SAFETY: alle Texte und Knöpfe leben bis nach dem Aufruf.
    unsafe { TaskDialogIndirect(&config, Some(&mut pressed), None, None)? };
    Ok(match pressed {
        DE => Some("De"),
        EN => Some("En"),
        _ => None,
    })
}

fn env_dir(name: &str) -> Result<PathBuf> {
    Ok(std::env::var_os(name).filter(|v| !v.is_empty()).ok_or_else(|| format!("{name} fehlt"))?.into())
}

fn run(program: &Path, args: &[&std::ffi::OsStr]) -> Result<()> {
    let status = Command::new(program).args(args).creation_flags(NO_WINDOW).status()?;
    status.success().then_some(()).ok_or_else(|| format!("{} {} ({status}).", program.display(), tr("ist fehlgeschlagen", "failed")).into())
}

fn install(dir: &Path, shortcut: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let tar = env_dir("SystemRoot")?.join(r"System32\tar.exe");
    let me = std::env::current_exe()?;
    run(&tar, &["-xf".as_ref(), me.as_os_str(), "-C".as_ref(), dir.as_os_str()])
        .map_err(|e| format!("{}\n\n{e}", tr("Entpacken fehlgeschlagen. Läuft RustyVert noch? Dann bitte schließen.", "Unpacking failed. Is RustyVert still running? Then please close it.")))?;
    let exe = dir.join("rustyvert.exe");
    // SAFETY: COM für diesen Thread, alle Texte leben bis nach den Aufrufen.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(shortcut.as_os_str()), true)?;
    }
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(UNINSTALL)?;
    key.set_value("DisplayName", &"RustyVert")?;
    key.set_value("DisplayVersion", &env!("CARGO_PKG_VERSION"))?;
    key.set_value("DisplayIcon", &exe.as_os_str())?;
    key.set_value("InstallLocation", &dir.as_os_str())?;
    key.set_value("UninstallString", &format!("\"{}\"", dir.join("uninstall.exe").display()))?;
    key.set_value("NoModify", &1u32)?;
    key.set_value("NoRepair", &1u32)?;
    run(&exe, &["register".as_ref()])
}

/// Löscht nur `dir`; die Einstellungen unter %APPDATA% bleiben.
fn uninstall(dir: &Path, shortcut: &Path) -> Result<()> {
    let exe = dir.join("rustyvert.exe");
    if exe.exists() {
        // Umbenennen auf sich selbst klappt nur, wenn die Exe nicht läuft.
        std::fs::OpenOptions::new().write(true).open(&exe).map_err(|_| tr("Bitte zuerst RustyVert schließen.", "Please close RustyVert first."))?;
        run(&exe, &["unregister".as_ref()])?;
    }
    let _ = std::fs::remove_file(shortcut);
    let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(UNINSTALL);
    // Die laufende uninstall.exe kann sich nicht selbst löschen: cmd macht das kurz danach.
    Command::new("cmd")
        .raw_arg(format!("/c ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display()))
        .current_dir(std::env::temp_dir())
        .creation_flags(NO_WINDOW)
        .spawn()?;
    Ok(())
}

fn main() {
    let result = (|| -> Result<()> {
        let dir = env_dir("LOCALAPPDATA")?.join(r"Programs\RustyVert");
        let shortcut = env_dir("APPDATA")?.join(r"Microsoft\Windows\Start Menu\Programs\RustyVert.lnk");
        let me = std::env::current_exe()?;
        if me.file_name().is_some_and(|n| n.eq_ignore_ascii_case("uninstall.exe")) {
            // Gelöscht wird nur der eigene Installationsordner.
            if me.parent() == Some(dir.as_path()) && ask(tr("RustyVert deinstallieren?", "Uninstall RustyVert?"), MB_YESNO | MB_ICONQUESTION) {
                uninstall(&dir, &shortcut)?;
                ask(tr("RustyVert wurde entfernt.", "RustyVert was removed."), MB_ICONINFORMATION);
            }
        } else if let Some(code) = ask_language(&dir)? {
            // Vor dem Eintragen: Menütexte folgen der Sprache.
            save_language(code)?;
            install(&dir, &shortcut)?;
            ask(tr("Fertig. RustyVert steht im Startmenü und im Rechtsklick-Menü.", "Done. You will find RustyVert in the Start menu and the right-click menu."), MB_ICONINFORMATION);
        }
        Ok(())
    })();
    if let Err(e) = result {
        ask(&e.to_string(), MB_ICONERROR);
        std::process::exit(1);
    }
}