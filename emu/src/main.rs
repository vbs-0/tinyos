use std::env;
use std::fs;
use std::process::ExitCode;

mod boot;
mod shot;
mod webview;
mod whpx;
mod window;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        println!("tinyos-emu ÃƒÂ¢Ã¢â€šÂ¬Ã¢â‚¬Â TinyOS emulator (M5)");
        println!("usage: emu [--check] <kernel.efi|kernel.elf>");
        println!("       emu --whpx    probe Windows Hypervisor Platform");
        println!("       emu --boot <kernel.efi> [--disk disk.img] [--headless]");
        return ExitCode::SUCCESS;
    }
    if args[0] == "--webbench" {
        return match webview::bench() {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("emu: {message}");
                ExitCode::FAILURE
            }
        };
    }
    if args[0] == "--webtest" && args.len() >= 3 {
        return match webview::self_test(&args[1], &args[2]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("emu: {message}");
                ExitCode::FAILURE
            }
        };
    }
    if args[0] == "--guest" {
        return match whpx::run_test_guest() {
            Ok(output) => {
                println!("\nemu: guest output: {:?}", output);
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("emu: {message}");
                ExitCode::FAILURE
            }
        };
    }
    if args[0] == "--boot" {
        let mut options = boot::Options { kernel: String::new(), disk: None, headless: false, shot: None, inject: None };
        let mut index = 1;
        while index < args.len() {
            match args[index].as_str() {
                "--disk" if index + 1 < args.len() => {
                    options.disk = Some(args[index + 1].clone());
                    index += 1;
                }
                "--headless" => options.headless = true,
                "--inject" if index + 1 < args.len() => {
                    options.inject = Some(args[index + 1].clone());
                    index += 1;
                }
                "--shot" if index + 2 < args.len() => {
                    options.shot = Some((args[index + 1].clone(), args[index + 2].parse().unwrap_or(10)));
                    index += 2;
                }
                other => options.kernel = other.to_string(),
            }
            index += 1;
        }
        if options.kernel.is_empty() {
            eprintln!("usage: emu --boot <kernel.efi> [--disk disk.img] [--headless]");
            return ExitCode::FAILURE;
        }
        return match boot::run(options) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("emu: {message}");
                ExitCode::FAILURE
            }
        };
    }
    if args[0] == "--whpx" {
        return match whpx::probe() {
            Ok(message) => {
                println!("whpx: {message}");
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("whpx: {message}");
                ExitCode::FAILURE
            }
        };
    }
    let mut path = None;
    for arg in &args {
        if arg == "--check" {
            continue;
        }
        path = Some(arg.clone());
    }
    let Some(path) = path else {
        eprintln!("error: no kernel path");
        return ExitCode::FAILURE;
    };
    let data = match fs::read(&path) {
        Ok(data) => data,
        Err(err) => {
            eprintln!("error: cannot read {path}: {err}");
            return ExitCode::FAILURE;
        }
    };
    match classify(&data) {
        Some(Kind::Pe { entry }) => {
            println!("kernel: PE/COFF EFI application");
            println!("entry:  {entry:#x}");
            println!("size:   {} bytes", data.len());
            println!("status: loadable by UEFI firmware (OVMF); WHPX backend is M5");
            ExitCode::SUCCESS
        }
        Some(Kind::Elf { class, entry }) => {
            println!("kernel: ELF{class}-bit");
            println!("entry:  {entry:#x}");
            println!("size:   {} bytes", data.len());
            println!("status: ELF loader is M5");
            ExitCode::SUCCESS
        }
        None => {
            eprintln!("error: {path} is not a PE or ELF image");
            ExitCode::FAILURE
        }
    }
}

enum Kind {
    Pe { entry: u64 },
    Elf { class: u8, entry: u64 },
}

fn classify(data: &[u8]) -> Option<Kind> {
    if data.len() >= 0x40 && &data[0..2] == b"MZ" {
        let pe_offset = u32::from_le_bytes(data[0x3C..0x40].try_into().ok()?) as usize;
        if pe_offset + 24 <= data.len() && &data[pe_offset..pe_offset + 4] == b"PE\0\0" {
            let optional = pe_offset + 24;
            let magic = u16::from_le_bytes(data.get(optional..optional + 2)?.try_into().ok()?);
            let entry_offset = if magic == 0x20B { optional + 16 } else { optional + 16 };
            let entry = u32::from_le_bytes(data.get(entry_offset..entry_offset + 4)?.try_into().ok()?);
            return Some(Kind::Pe { entry: entry as u64 });
        }
    }
    if data.len() >= 0x40 && &data[0..4] == b"\x7fELF" {
        let class = data[4];
        if class == 2 {
            let entry = u64::from_le_bytes(data.get(0x18..0x20)?.try_into().ok()?);
            return Some(Kind::Elf { class: 64, entry });
        }
        if class == 1 {
            let entry = u32::from_le_bytes(data.get(0x18..0x1C)?.try_into().ok()?);
            return Some(Kind::Elf { class: 32, entry: entry as u64 });
        }
    }
    None
}
