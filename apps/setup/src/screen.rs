//! The setup window. It asks nothing and closes by itself.

use crate::{
    run::is_disk_full,
    scene::{HEIGHT, Phase, Scene, WIDTH},
    system,
};
use anyhow::{Result, bail};
use minifb::{Key, MouseButton, MouseMode, Window, WindowOptions};
use std::{
    io::{self, Read},
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    thread,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::GetDpiForSystem,
            WindowsAndMessaging::{
                GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadImageW,
                SM_CXSCREEN, SM_CYSCREEN, SendMessageW, WM_SETICON,
            },
        },
    },
    core::PCWSTR,
};

const FULL: u32 = 1000;
/// Time to read that the application was removed.
const FAREWELL: f32 = 2.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Task {
    Install,
    Uninstall,
}

/// Shared between the window and the work it reports.
#[derive(Default)]
pub(crate) struct Progress {
    /// Thousandths of the package already extracted.
    done: AtomicU32,
    finished: AtomicBool,
    cancelled: AtomicBool,
}

impl Progress {
    /// Track how much of a package was read. Closing the window interrupts the extraction.
    pub(crate) fn reader<R: Read>(&self, package: R, size: u64) -> impl Read {
        Tracked { package, size: size.max(1), read: 0, progress: self }
    }

    /// Last chance to cancel. Afterwards the work runs to the end.
    pub(crate) fn commit(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            bail!("closed by the user");
        }
        Ok(())
    }

    /// Everything is in place and the application is about to open.
    pub(crate) fn finish(&self) {
        self.finished.store(true, Ordering::Relaxed);
    }
}

struct Tracked<'a, R> {
    package: R,
    size: u64,
    read: u64,
    progress: &'a Progress,
}

impl<R: Read> Read for Tracked<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.progress.cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::other("closed by the user"));
        }
        let read = self.package.read(buffer)?;
        self.read += read as u64;
        let done = self.read.saturating_mul(u64::from(FULL)) / self.size;
        self.progress.done.store(done.min(u64::from(FULL)) as u32, Ordering::Relaxed);
        Ok(read)
    }
}

/// Run `work` behind the window, or alone when `silent`.
pub(crate) fn run(task: Task, silent: bool, work: impl FnOnce(&Progress) -> Result<()> + Send) -> Result<()> {
    let progress = Progress::default();
    if silent {
        return work(&progress);
    }
    thread::scope(|scope| {
        let mut worker = Some(scope.spawn(|| work(&progress)));
        let mut result = None;
        let window = show(task, &progress, || {
            if worker.as_ref().is_some_and(thread::ScopedJoinHandle::is_finished) {
                result = worker.take().map(join);
            }
            result.as_ref().map(|result| result.as_ref().map(|_| ()).map_err(|error| failed(task, error)))
        });
        // The work matters more than its window, which may be unavailable or closed early.
        let result = result.or_else(|| worker.map(join)).unwrap_or(Ok(()));
        result.and(window)
    })
}

fn join(worker: thread::ScopedJoinHandle<'_, Result<()>>) -> Result<()> {
    worker.join().unwrap_or_else(|_| bail!("setup stopped unexpectedly"))
}

fn failed(task: Task, error: &anyhow::Error) -> Phase {
    match task {
        Task::Install if is_disk_full(error) => Phase::DiskFull,
        Task::Install => Phase::InstallFailed,
        Task::Uninstall => Phase::RemoveFailed,
    }
}

/// `result` returns the outcome once the work ends, with the message for a failure.
fn show(
    task: Task,
    progress: &Progress,
    mut result: impl FnMut() -> Option<Result<(), Phase>>,
) -> Result<()> {
    // SAFETY: These functions have no preconditions. Both constants are valid metric indexes.
    let (dpi, screen) =
        unsafe { (GetDpiForSystem(), (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))) };
    let scale = dpi as f32 / 96.;
    let first = if task == Task::Install { Phase::Installing } else { Phase::Removing };
    let mut scene = Scene::new(scale, system::portuguese(), first)?;
    let (width, height) = ((WIDTH * scale).round() as usize, (HEIGHT * scale).round() as usize);
    let options = WindowOptions { borderless: true, title: false, none: true, ..WindowOptions::default() };
    let mut window = Window::new("Salve", width, height, options)?;
    window.set_position((screen.0 as isize - width as isize) / 2, (screen.1 as isize - height as isize) / 2);
    window.set_target_fps(60);
    set_icon(&window);

    let mut buffer = vec![0u32; width * height];
    let start = Instant::now();
    let (mut last, mut shown, mut leave) = (0f32, 0f32, f32::INFINITY);
    while window.is_open() && !window.is_key_down(Key::Escape) && !closes(&window, scale) {
        let time = start.elapsed().as_secs_f32();
        let phase = match (result(), task) {
            (Some(Err(failure)), _) => failure,
            (Some(Ok(())), Task::Install) => return Ok(()),
            (Some(Ok(())), Task::Uninstall) => Phase::Removed,
            (None, Task::Install) if progress.finished.load(Ordering::Relaxed) => Phase::Opening,
            (None, _) => scene.phase(),
        };
        if phase != scene.phase() {
            scene.show(phase);
            if phase == Phase::Removed {
                leave = time + FAREWELL;
            }
        }
        if time > leave {
            return Ok(());
        }
        let target = match phase {
            Phase::Installing => progress.done.load(Ordering::Relaxed) as f32 / FULL as f32 * 0.95,
            // Removal has no measurable steps. Approach the end without reaching it.
            Phase::Removing => 0.9 * (1. - (-time).exp()),
            Phase::Opening | Phase::Removed => 1.,
            Phase::InstallFailed | Phase::DiskFull | Phase::RemoveFailed => shown,
        };
        // Ease toward the real value so large steps do not jump.
        shown += (target - shown) * (1. - (-(time - last) * 9.).exp());
        last = time;
        for (pixel, color) in buffer.iter_mut().zip(scene.render(time, shown).pixels()) {
            *pixel = u32::from_be_bytes([0, color.red(), color.green(), color.blue()]);
        }
        window.update_with_buffer(&buffer, width, height)?;
    }
    progress.cancelled.store(true, Ordering::Relaxed);
    Ok(())
}

/// The close button in the upper right corner.
fn closes(window: &Window, scale: f32) -> bool {
    window.get_mouse_down(MouseButton::Left)
        && window
            .get_mouse_pos(MouseMode::Discard)
            .is_some_and(|(x, y)| x >= (WIDTH - 45.) * scale && y < 44. * scale)
}

/// Use the program's icon on the taskbar.
fn set_icon(window: &Window) {
    let handle = HWND(window.get_window_handle());
    // SAFETY: The window belongs to this thread. Resource 1 is the icon from setup.rc and a shared icon
    // stays valid until the process exits.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let name = PCWSTR(std::ptr::without_provenance(1));
        let flags = LR_DEFAULTSIZE | LR_SHARED;
        if let Ok(icon) = LoadImageW(Some(module.into()), name, IMAGE_ICON, 0, 0, flags) {
            for size in [ICON_BIG, ICON_SMALL] {
                SendMessageW(handle, WM_SETICON, Some(WPARAM(size as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_window_interrupts_only_the_extraction() {
        let progress = Progress::default();
        let mut reader = progress.reader(&[0; 100][..], 100);
        let mut buffer = [0; 50];
        assert_eq!(reader.read(&mut buffer).unwrap(), 50);
        assert_eq!(progress.done.load(Ordering::Relaxed), 500);
        progress.commit().unwrap();
        progress.cancelled.store(true, Ordering::Relaxed);
        assert!(reader.read(&mut buffer).is_err());
        assert!(progress.commit().is_err());
    }

    #[test]
    fn silent_work_reports_its_own_error() {
        assert!(run(Task::Install, true, |_| bail!("failed")).is_err());
        assert!(run(Task::Uninstall, true, |_| Ok(())).is_ok());
    }
}
