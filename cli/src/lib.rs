//! Kommandozeile, Benachrichtigungen und Registrierung in Windows.

pub mod shell;

use clap::{Parser, Subcommand};
use rustyvert_core::{self as core, Settings, Target};
use std::path::PathBuf;
use windows::core::HSTRING;
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

#[derive(Parser)]
#[command(name = "rustyvert", version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Datei im Viewer öffnen
    file: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Dateien oder Ordner konvertieren
    Convert {
        #[arg(long)]
        to: String,
        #[arg(long)]
        out_dir: Option<PathBuf>,
        #[arg(long)]
        quality: Option<u8>,
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Hintergrund entfernen (PNG, mit --webp als WebP)
    Removebg {
        #[arg(long)]
        webp: bool,
        #[arg(long)]
        out_dir: Option<PathBuf>,
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Datei im Viewer öffnen
    Open { file: PathBuf },
    /// Dateien ins Konverter-Fenster laden
    Add { files: Vec<PathBuf> },
    /// Kontextmenü und "Öffnen mit" eintragen
    Register,
    /// Einträge wieder entfernen
    Unregister,
}

pub enum Outcome {
    /// Konverter-Fenster mit diesen Dateien.
    Converter(Vec<PathBuf>),
    /// Eigenes Viewer-Fenster.
    Viewer(PathBuf),
    Exit(i32),
}

pub fn run() -> Outcome {
    // Ohne eigenes Konsolenfenster: Ausgaben an die aufrufende Konsole hängen.
    // SAFETY: keine Zeiger; Fehler (keine Konsole) sind egal.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            let _ = e.print();
            return Outcome::Exit(e.exit_code());
        }
    };
    match cli.command {
        None => cli.file.map_or_else(|| Outcome::Converter(Vec::new()), Outcome::Viewer),
        Some(Command::Open { file }) => Outcome::Viewer(file),
        Some(Command::Removebg { webp, out_dir, files }) => Outcome::Exit(remove_background(webp, out_dir, files)),
        Some(Command::Add { files }) => Outcome::Converter(files),
        Some(Command::Convert { to, out_dir, quality, files }) => Outcome::Exit(convert(&to, out_dir, quality, files)),
        Some(Command::Register) => Outcome::Exit(report(shell::register(Settings::load().language))),
        Some(Command::Unregister) => Outcome::Exit(report(shell::unregister())),
    }
}

fn report(result: anyhow::Result<()>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e:#}");
            1
        }
    }
}

fn remove_background(webp: bool, out_dir: Option<PathBuf>, files: Vec<PathBuf>) -> i32 {
    let settings = Settings::load();
    let out_dir = out_dir.or(settings.output_dir);
    let target = if webp { Target::Webp } else { Target::Png };
    let inputs: Vec<_> = core::collect_files(&files).into_iter().filter(|f| core::kind_of(f) == Some(core::Kind::Image)).collect();
    let mut errors = Vec::new();
    if inputs.is_empty() {
        errors.push(settings.language.tr("Keine lesbaren Bilder", "No readable images").to_string());
    } else {
        // Das Laden des Modells dauert ein paar Sekunden.
        let _ = toast(settings.language.tr("Hintergrund wird entfernt …", "Removing background …"), "RustyVert");
    }
    let mut done = Vec::new();
    for file in inputs {
        match rustyvert_bgremove::remove_file(&file, target, Default::default(), out_dir.as_deref()) {
            Ok(out) => {
                println!("{}", out.display());
                done.push(out);
            }
            Err(e) => errors.push(format!("{}: {e}", file.display())),
        }
    }
    finish(settings.language, &done, &errors)
}

fn convert(to: &str, out_dir: Option<PathBuf>, quality: Option<u8>, files: Vec<PathBuf>) -> i32 {
    let Some(target) = Target::parse(to) else {
        eprintln!("Unbekanntes Zielformat: {to}");
        return 2;
    };
    let settings = Settings::load();
    let out_dir = out_dir.or(settings.output_dir);
    let mut opts = core::Options { hardware: settings.hardware, ..Default::default() };
    if let Some(q) = quality {
        opts.quality = q;
    }
    let mut done = Vec::new();
    let mut errors: Vec<String> = files
        .iter()
        .filter(|f| !f.is_dir() && !(f.is_file() && core::is_supported(f)))
        .map(|f| format!("{}: {}", f.display(), settings.language.tr("nicht gefunden oder nicht lesbar", "not found or unsupported")))
        .collect();
    let inputs = core::collect_files(&files);
    if inputs.is_empty() && errors.is_empty() {
        errors.push(settings.language.tr("Keine lesbaren Dateien", "No readable files").into());
    }
    // Video/Audio dauern: kurz Bescheid geben.
    if inputs.iter().any(|f| core::kind_of(f) != Some(core::Kind::Image)) {
        let _ = toast(settings.language.tr("Konvertiere …", "Converting …"), &format!("→ {}", target.ext().to_uppercase()));
    }
    for file in inputs {
        match core::convert(&file, target, &opts, out_dir.as_deref()) {
            Ok(out) => {
                println!("{}", out.display());
                done.push(out);
            }
            Err(e) => errors.push(format!("{}: {e}", file.display())),
        }
    }
    finish(settings.language, &done, &errors)
}

/// Ergebnis melden: Benachrichtigung oder Fehlerfenster.
fn finish(lang: core::Language, done: &[PathBuf], errors: &[String]) -> i32 {
    if errors.is_empty() {
        let text = match done {
            [one] => one.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            many => format!("{} {}", many.len(), lang.tr("Dateien", "files")),
        };
        if let Err(e) = toast(lang.tr("Konvertiert", "Converted"), &text) {
            tracing::warn!(%e, "Benachrichtigung fehlgeschlagen");
        }
        0
    } else {
        let text = errors.iter().take(15).cloned().collect::<Vec<_>>().join("\n");
        eprintln!("{text}");
        // SAFETY: beide Strings leben bis zum Ende des Aufrufs.
        unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("RustyVert"), MB_OK | MB_ICONERROR) };
        1
    }
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn toast(title: &str, body: &str) -> windows::core::Result<()> {
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        escape_xml(title),
        escape_xml(body)
    )))?;
    let notification = ToastNotification::CreateToastNotification(&xml)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(shell::APP_ID))?.Show(&notification)
}
