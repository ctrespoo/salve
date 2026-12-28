//! Processes, folders and other Windows services.

use anyhow::{Context as _, Result, bail, ensure};
use std::{
    ffi::OsString,
    os::windows::process::CommandExt as _,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
        Globalization::GetUserDefaultUILanguage,
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories},
            Threading::{
                CREATE_NO_WINDOW, CreateMutexW, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
                QueryFullProcessImageNameW, TerminateProcess, WaitForInputIdle, WaitForSingleObject,
            },
        },
        UI::Shell::{FOLDERID_Profile, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::{GUID, HSTRING, PWSTR},
};

/// Load libraries requested at run time only from System32.
pub(crate) fn restrict_library_search() -> Result<()> {
    // SAFETY: The function has no preconditions.
    Ok(unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) }?)
}

pub(crate) fn portuguese() -> bool {
    const PRIMARY_LANGUAGE: u16 = 0x3ff;
    const PORTUGUESE: u16 = 0x16;
    // SAFETY: The function has no preconditions.
    unsafe { GetUserDefaultUILanguage() & PRIMARY_LANGUAGE == PORTUGUESE }
}

pub(crate) fn known_folder(id: &GUID) -> Result<PathBuf> {
    // SAFETY: The shell returns an allocated string. Copy it and free it exactly once.
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).context("find a Windows folder")?;
        let path = raw.to_hstring().to_os_string();
        CoTaskMemFree(Some(raw.0.cast_const().cast()));
        Ok(path.into())
    }
}

/// COM on the current thread.
pub(crate) struct Com;

impl Com {
    pub(crate) fn new() -> Result<Self> {
        // SAFETY: Balanced by `CoUninitialize` in `Drop`.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().context("start COM")?;
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: `new` initialized COM on this thread.
        unsafe { CoUninitialize() };
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: This type owns a valid handle.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Handle {
    fn wait(&self, limit: Duration) -> bool {
        let limit = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: The handle is valid and opened with the right to wait.
        let result = unsafe { WaitForSingleObject(self.0, limit) };
        result == WAIT_OBJECT_0 || result == WAIT_ABANDONED
    }
}

/// Held while this process changes an installation. Windows releases it on exit.
pub(crate) struct Exclusive {
    _mutex: Handle,
}

impl Exclusive {
    /// Fails if another setup process keeps working past the limit.
    pub(crate) fn acquire(id: &str, limit: Duration) -> Result<Self> {
        // SAFETY: The name is NUL-terminated and lives for the duration of the call.
        let mutex = unsafe { CreateMutexW(None, false, &HSTRING::from(format!("Local\\{id}.setup"))) }
            .context("create the setup lock")?;
        let mutex = Handle(mutex);
        ensure!(mutex.wait(limit), "another installation is still running");
        Ok(Self { _mutex: mutex })
    }
}

fn open(process: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<Handle> {
    // SAFETY: The function has no preconditions. The result is owned by `Handle`.
    unsafe { OpenProcess(access, false, process) }.ok().map(Handle)
}

/// Wait for a process of this user. Return immediately if it no longer exists.
pub(crate) fn wait_for_process(process: u32, limit: Duration) {
    if let Some(handle) = open(process, PROCESS_SYNCHRONIZE) {
        handle.wait(limit);
    }
}

fn image(process: &Handle) -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32 * 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: `length` is the capacity of the writable buffer. The handle has query access.
    unsafe {
        QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length)
    }
    .ok()?;
    Some(String::from_utf16(buffer.get(..length as usize)?).ok()?.into())
}

fn processes() -> Result<Vec<u32>> {
    // SAFETY: The snapshot handle is owned. `entry` declares its size as the API requires.
    unsafe {
        let snapshot = Handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).context("list processes")?);
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = Vec::new();
        let mut next = Process32FirstW(snapshot.0, &mut entry);
        while next.is_ok() {
            found.push(entry.th32ProcessID);
            next = Process32NextW(snapshot.0, &mut entry);
        }
        Ok(found)
    }
}

/// Windows reports the real location of a running program. A profile moved with a junction, or a packaged
/// parent process with its own view of %LOCALAPPDATA%, gives the installation another path.
fn real(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

fn is_inside(path: &Path, directory: &Path) -> bool {
    let lower = |path: &Path| PathBuf::from(path.as_os_str().to_ascii_lowercase());
    lower(path).starts_with(lower(directory))
}

/// Close every program that runs from a directory.
pub(crate) fn stop_programs(directory: &Path) -> Result<()> {
    let directory = real(directory);
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
    for process in processes()?.into_iter().filter(|process| *process != std::process::id()) {
        // Processes of other users cannot be opened and do not run from this user's directory.
        let Some(process) = open(process, access) else { continue };
        if !image(&process).is_some_and(|path| is_inside(&real(&path), &directory)) {
            continue;
        }
        // SAFETY: The handle has the right to terminate. This can fail if the process just exited.
        let result = unsafe { TerminateProcess(process.0, 0) };
        if !process.wait(Duration::from_secs(10)) {
            result.context("close the application")?;
            bail!("the application did not close");
        }
    }
    Ok(())
}

/// Start the application outside its own directory, which must stay free for the next update.
pub(crate) fn launch(exe: &Path, args: &[OsString]) -> Result<Child> {
    Command::new(exe)
        .args(args)
        .current_dir(known_folder(&FOLDERID_Profile)?)
        .spawn()
        .with_context(|| format!("open {}", exe.display()))
}

/// Wait until a new application is ready to show its window.
pub(crate) fn wait_until_ready(child: &Child, limit: Duration) {
    use std::os::windows::io::AsRawHandle as _;
    // SAFETY: `child` keeps the process handle open.
    unsafe { WaitForInputIdle(HANDLE(child.as_raw_handle()), limit.as_millis() as u32) };
}

/// Delete the running helper and its empty directory after this process exits.
pub(crate) fn delete_after_exit(helper: &Path, root: &Path) -> Result<()> {
    let system = known_folder(&windows::Win32::UI::Shell::FOLDERID_System)?;
    // Paths travel in variables because the command line would interpret some of their characters.
    Command::new(system.join("cmd.exe"))
        .raw_arg(concat!(
            r#"/d /q /s /c "for /l %i in (1,1,60) do if exist "%SETUP_HELPER%" "#,
            r#"(del /f /q "%SETUP_HELPER%" 2>nul & if exist "%SETUP_HELPER%" ping -n 2 127.0.0.1 >nul)"#,
            r#" & rmdir "%SETUP_ROOT%"""#,
        ))
        .env("SETUP_HELPER", helper)
        .env("SETUP_ROOT", root)
        .current_dir(system)
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .context("schedule the last cleanup")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directories_compare_like_windows() {
        assert!(is_inside(
            Path::new(r"C:\Users\A\Salve\current\salve.exe"),
            Path::new(r"c:\users\a\salve\Current")
        ));
        assert!(!is_inside(
            Path::new(r"C:\Users\A\Salve\current2\salve.exe"),
            Path::new(r"C:\Users\A\Salve\current")
        ));
    }

    #[test]
    fn stops_only_programs_in_the_directory() {
        let directory = tempfile::tempdir().unwrap();
        let system = known_folder(&windows::Win32::UI::Shell::FOLDERID_System).unwrap();
        let copy = directory.path().join("ping.exe");
        std::fs::copy(system.join("ping.exe"), &copy).unwrap();
        let start = |exe: &Path| {
            Command::new(exe)
                .args(["-n", "60", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .creation_flags(CREATE_NO_WINDOW.0)
                .spawn()
                .unwrap()
        };
        let (mut inside, mut outside) = (start(&copy), start(&system.join("ping.exe")));
        stop_programs(directory.path()).unwrap();
        assert!(inside.try_wait().unwrap().is_some());
        assert!(outside.try_wait().unwrap().is_none());
        outside.kill().unwrap();
        outside.wait().unwrap();
    }

    #[test]
    fn only_one_setup_changes_an_installation() {
        let id = format!("SetupTest{}", std::process::id());
        let first = Exclusive::acquire(&id, Duration::ZERO).unwrap();
        let other = std::thread::spawn(move || {
            Exclusive::acquire(&id, Duration::ZERO).err().map(|error| error.to_string())
        });
        assert_eq!(other.join().unwrap().as_deref(), Some("another installation is still running"));
        drop(first);
    }

    #[test]
    fn deletes_the_helper_and_its_directory() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("A & B (100%)");
        std::fs::create_dir(&root).unwrap();
        let helper = root.join("Update.exe");
        std::fs::write(&helper, "").unwrap();
        delete_after_exit(&helper, &root).unwrap();
        let gone = (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            !root.exists()
        });
        assert!(gone);
    }
}
