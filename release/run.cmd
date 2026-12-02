@echo off
"%~dp0emu.exe" --boot "%~dp0kernel.efi" --disk "%~dp0disk.img"
