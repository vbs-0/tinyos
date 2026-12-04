#![windows_subsystem = "windows"]

//! The double-click launcher for the Windows emulator. It is a GUI-subsystem executable so
//! Explorer shows only the TinyOS icon, then starts `emu.exe` with the files beside it. The
//! emulator stays a console binary so the command-line tests keep their output.

use std::env;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::ptr::null_mut;

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: *mut c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
}

const MB_ICONERROR: u32 = 0x10;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn error(message: &str) {
    unsafe {
        MessageBoxW(null_mut(), wide(message).as_ptr(), wide("TinyOS").as_ptr(), MB_ICONERROR);
    }
}

fn main() -> ExitCode {
    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("TinyOS.exe"));
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let emu = dir.join("emu.exe");
    if !emu.is_file() {
        error(&format!("Cannot find emu.exe next to TinyOS.exe.\n\n{}", dir.display()));
        return ExitCode::FAILURE;
    }

    let args: Vec<String> = env::args().skip(1).collect();
    let mut command = Command::new(&emu);
    command.current_dir(&dir);
    if args.is_empty() {
        let kernel = dir.join("kernel.efi");
        if !kernel.is_file() {
            error(&format!("Cannot find kernel.efi next to TinyOS.exe.\n\n{}", dir.display()));
            return ExitCode::FAILURE;
        }
        let disk = dir.join("disk.img");
        if !disk.is_file() {
            let original = dir.join("disk.img.orig");
            if !original.is_file() {
                error(&format!("Cannot find disk.img (or disk.img.orig) next to TinyOS.exe.\n\n{}", dir.display()));
                return ExitCode::FAILURE;
            }
            if let Err(copy_error) = std::fs::copy(&original, &disk) {
                error(&format!("Cannot create disk.img from disk.img.orig: {copy_error}"));
                return ExitCode::FAILURE;
            }
        }
        command.arg("--boot").arg(&kernel).arg("--disk").arg(&disk).creation_flags(CREATE_NO_WINDOW);
    } else {
        command.args(&args).creation_flags(CREATE_NEW_CONSOLE);
    }

    match command.spawn() {
        Ok(mut child) => match child.wait() {
            Ok(status) if status.success() => ExitCode::SUCCESS,
            Ok(status) => {
                error(&format!("The TinyOS emulator exited with {status}."));
                ExitCode::FAILURE
            }
            Err(wait_error) => {
                error(&format!("Cannot wait for the TinyOS emulator: {wait_error}"));
                ExitCode::FAILURE
            }
        },
        Err(spawn_error) => {
            error(&format!("Cannot start emu.exe: {spawn_error}"));
            ExitCode::FAILURE
        }
    }
}
