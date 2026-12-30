//! IExplorerCommand für das neue Windows-11-Kontextmenü.
#![allow(non_snake_case)]

use rustyvert_core::{kind_of, menu_targets, targets_for, Kind, Language, Settings, Target};
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use windows::core::{Error, Interface, Result, BOOL, GUID, HRESULT, HSTRING, PWSTR};
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_NOTIMPL, E_POINTER, HMODULE, S_FALSE, S_OK};
use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx, IClassFactory, IClassFactory_Impl};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::UI::Shell::{
    IEnumExplorerCommand, IEnumExplorerCommand_Impl, IExplorerCommand, IExplorerCommand_Impl, IShellItemArray, SHStrDupW,
    ECF_DEFAULT, ECF_HASSUBCOMMANDS, ECS_ENABLED, ECS_HIDDEN, SIGDN_FILESYSPATH,
};
use windows_core::{implement, IUnknown, Ref};

/// Muss zur CLSID in packaging/AppxManifest.xml passen.
const CLSID_ROOT: GUID = GUID::from_u128(0x7b1f4c2e_9a53_4d8e_b6a1_2f0c5e7d9a41);

/// rustyvert.exe liegt neben dieser DLL.
fn exe_path() -> Result<PathBuf> {
    let mut module = HMODULE::default();
    let mut buf = [0u16; 1024];
    // SAFETY: die Adresse liegt in diesem Modul, der Puffer ist gültig.
    let len = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            windows::core::PCWSTR(exe_path as *const () as *const u16),
            &mut module,
        )?;
        GetModuleFileNameW(Some(module), &mut buf)
    };
    Ok(PathBuf::from(OsString::from_wide(&buf[..len as usize])).with_file_name("rustyvert.exe"))
}

fn selected(items: Ref<'_, IShellItemArray>) -> Vec<PathBuf> {
    let Some(items) = items.as_ref() else { return Vec::new() };
    // SAFETY: COM-Aufrufe; der von GetDisplayName gelieferte String wird freigegeben.
    unsafe {
        (0..items.GetCount().unwrap_or(0))
            .filter_map(|i| {
                let name = items.GetItemAt(i).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
                let path = PathBuf::from(OsString::from_wide(name.as_wide()));
                CoTaskMemFree(Some(name.0 as *const c_void));
                Some(path)
            })
            .collect()
    }
}

fn dup(text: &str) -> Result<PWSTR> {
    // SAFETY: HSTRING ist nullterminiert; der Aufrufer gibt die Kopie frei.
    unsafe { SHStrDupW(&HSTRING::from(text)) }
}

#[derive(Clone, Copy)]
enum Action {
    Root,
    Convert(Target),
    RemoveBg,
    Open,
}

#[implement(IExplorerCommand)]
struct Command(Action);

impl IExplorerCommand_Impl for Command_Impl {
    fn GetTitle(&self, _: Ref<'_, IShellItemArray>) -> Result<PWSTR> {
        let lang: Language = Settings::load().language;
        match self.0 {
            Action::Root => dup(lang.tr("Mit RustyVert konvertieren", "Convert with RustyVert")),
            Action::Convert(t) => dup(&format!("{} {}", lang.tr("In", "To"), t.ext().to_uppercase())),
            Action::RemoveBg => dup(lang.tr("Hintergrund entfernen", "Remove background")),
            Action::Open => dup(lang.tr("Mit RustyVert öffnen", "Open with RustyVert")),
        }
    }

    fn GetIcon(&self, _: Ref<'_, IShellItemArray>) -> Result<PWSTR> {
        match self.0 {
            Action::Root => dup(&format!("{},0", exe_path()?.display())),
            _ => Err(E_NOTIMPL.into()),
        }
    }

    fn GetToolTip(&self, _: Ref<'_, IShellItemArray>) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }

    fn GetCanonicalName(&self) -> Result<GUID> {
        Ok(GUID::zeroed())
    }

    fn GetState(&self, items: Ref<'_, IShellItemArray>, _: BOOL) -> Result<u32> {
        // Nur anzeigen, was zur Auswahl passt.
        let files = selected(items);
        let visible = match self.0 {
            Action::Root => files.iter().any(|f| !targets_for(f).is_empty()),
            Action::Convert(t) => files.iter().any(|f| menu_targets(f).contains(&t)),
            Action::RemoveBg => files.iter().any(|f| kind_of(f) == Some(Kind::Image)),
            Action::Open => true,
        };
        Ok(if visible { ECS_ENABLED.0 as u32 } else { ECS_HIDDEN.0 as u32 })
    }

    fn Invoke(&self, items: Ref<'_, IShellItemArray>, _: Ref<'_, IBindCtx>) -> Result<()> {
        let files = selected(items);
        let exe = exe_path()?;
        let spawn = |args: &[&str], files: &[PathBuf]| {
            std::process::Command::new(&exe)
                .args(args)
                .args(files)
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .spawn()
                .map_err(Error::from)
        };
        match self.0 {
            Action::Convert(t) => {
                let files: Vec<_> = files.into_iter().filter(|f| targets_for(f).contains(&t)).collect();
                // Windows begrenzt die Länge der Kommandozeile.
                for chunk in files.chunks(100) {
                    spawn(&["convert", "--to", t.ext()], chunk)?;
                }
            }
            Action::RemoveBg => {
                let files: Vec<_> = files.into_iter().filter(|f| kind_of(f) == Some(Kind::Image)).collect();
                for chunk in files.chunks(100) {
                    spawn(&["removebg"], chunk)?;
                }
            }
            Action::Open => {
                if let Some(first) = files.first() {
                    spawn(&["open"], std::slice::from_ref(first))?;
                }
            }
            Action::Root => {}
        }
        Ok(())
    }

    fn GetFlags(&self) -> Result<u32> {
        Ok(match self.0 {
            Action::Root => ECF_HASSUBCOMMANDS.0 as u32,
            _ => ECF_DEFAULT.0 as u32,
        })
    }

    fn EnumSubCommands(&self) -> Result<IEnumExplorerCommand> {
        if !matches!(self.0, Action::Root) {
            return Err(E_NOTIMPL.into());
        }
        // Die Auswahl ist hier unbekannt: alle Ziele anbieten, unpassende blendet GetState aus.
        let actions = Target::ALL.iter().copied().map(Action::Convert).chain([Action::RemoveBg, Action::Open]);
        let items: Vec<IExplorerCommand> = actions.map(|a| Command(a).into()).collect();
        Ok(Enum { items, next: AtomicUsize::new(0) }.into())
    }
}

#[implement(IEnumExplorerCommand)]
struct Enum {
    items: Vec<IExplorerCommand>,
    next: AtomicUsize,
}

impl IEnumExplorerCommand_Impl for Enum_Impl {
    fn Next(&self, count: u32, out: *mut Option<IExplorerCommand>, fetched: *mut u32) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        let mut n = 0;
        while n < count {
            let Some(item) = self.items.get(self.next.fetch_add(1, Ordering::Relaxed)) else { break };
            // SAFETY: der Aufrufer stellt `count` Plätze bereit.
            unsafe { out.add(n as usize).write(Some(item.clone())) };
            n += 1;
        }
        if !fetched.is_null() {
            // SAFETY: optionaler Ausgabeparameter, geprüft.
            unsafe { fetched.write(n) };
        }
        if n == count {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, count: u32) -> Result<()> {
        self.next.fetch_add(count as usize, Ordering::Relaxed);
        Ok(())
    }

    fn Reset(&self) -> Result<()> {
        self.next.store(0, Ordering::Relaxed);
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumExplorerCommand> {
        Ok(Enum { items: self.items.clone(), next: AtomicUsize::new(self.next.load(Ordering::Relaxed)) }.into())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<'_, IUnknown>, iid: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let command: IExplorerCommand = Command(Action::Root).into();
        // SAFETY: COM liefert gültige Zeiger.
        unsafe { command.query(iid, object).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

/// # Safety
/// Wird nur von COM mit gültigen Zeigern aufgerufen.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(clsid: *const GUID, iid: *const GUID, object: *mut *mut c_void) -> HRESULT {
    if clsid.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    if *clsid != CLSID_ROOT {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = Factory.into();
    factory.query(iid, object)
}

/// Die DLL bleibt geladen, bis der Surrogat-Prozess endet.
#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SHCreateShellItemArrayFromShellItem};

    #[test]
    fn menu_shows_only_fitting_targets() {
        let file = std::env::temp_dir().join(format!("rustyvert-shell-{}.png", std::process::id()));
        std::fs::write(&file, b"x").unwrap();
        // SAFETY: gültige Zeiger, Aufrufe wie durch den Explorer.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let mut raw = std::ptr::null_mut();
            DllGetClassObject(&CLSID_ROOT, &IClassFactory::IID, &mut raw).ok().unwrap();
            let factory = IClassFactory::from_raw(raw);
            let root: IExplorerCommand = factory.CreateInstance(None).unwrap();

            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(file.as_os_str()), None).unwrap();
            let items: IShellItemArray = SHCreateShellItemArrayFromShellItem(&item).unwrap();
            assert_eq!(state_of(&root, &items), ECS_ENABLED.0 as u32);

            let subs = root.EnumSubCommands().unwrap();
            let mut visible = 0;
            loop {
                let mut one = [None];
                let mut fetched = 0;
                let _ = subs.Next(&mut one, Some(&mut fetched));
                let Some(cmd) = one[0].take() else { break };
                visible += (state_of(&cmd, &items) == ECS_ENABLED.0 as u32) as usize;
            }
            // Alle Ziele außer PNG selbst, plus "Hintergrund entfernen" und "Öffnen".
            assert_eq!(visible, menu_targets(&file).len() + 2);
        }
        std::fs::remove_file(file).unwrap();
    }

    unsafe fn state_of(command: &IExplorerCommand, items: &IShellItemArray) -> u32 {
        command.GetState(items, false).unwrap()
    }
}
