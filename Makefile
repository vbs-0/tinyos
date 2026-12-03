KERNEL := target/x86_64-unknown-uefi/release/kernel.efi
QEMU ?= qemu-system-x86_64

.PHONY: kernel emu check run run-disk run-emu image test clean

kernel:
	cargo +stable-x86_64-pc-windows-gnu build -p kernel --release --target x86_64-unknown-uefi

emu:
	cargo +stable-x86_64-pc-windows-gnu build -p emu --release

check:
	cargo +stable-x86_64-pc-windows-gnu check -p emu

run: kernel
	powershell -NoProfile -ExecutionPolicy Bypass -File scripts/run-ovmf.ps1

run-disk: kernel
	powershell -NoProfile -ExecutionPolicy Bypass -File scripts/run-disk.ps1

run-emu: kernel emu
	target/release/emu.exe --boot $(KERNEL) --disk disk.img

image:
	powershell -NoProfile -ExecutionPolicy Bypass -File scripts/make-image.ps1

test:
	powershell -NoProfile -ExecutionPolicy Bypass -File scripts/smoke-test.ps1

# The tinyweb app is a Linux/musl program baked into the kernel as /bin/tinyweb.
tinyweb:
	cd apps/tinyweb && cargo build --release
	cp apps/tinyweb/target/x86_64-unknown-linux-musl/release/tinyweb kernel/assets/tinyweb

clean:
	cargo clean

