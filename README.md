# MCHOSE V9 Pro 2 EQ CLI

A native Rust command-line/TUI tool for reading and changing equalizer presets stored on the MCHOSE V9 Pro 2 headset through its 2.4 GHz USB receiver on Linux.

## Features

- Direct Linux `hidraw` access with no background service or audio-stack changes.
- List, read, switch, rename, and edit the headset's three EQ presets.
- Read band frequencies, gains, Q values, filter types, and enabled flags.
- Read and set the auto-power-off delay, including `0` for never.
- Interactive terminal menu when run without a command or with `tui`.
- No Python, JavaScript, daemon, PipeWire equalizer, or dinit service.

## Build

```sh
cargo build --release
```

The resulting binary is `target/release/mchose-eq`.

## Device access

The dongle uses USB ID `3837:6011`. Install the included udev rule to give the logged-in user access without running the tool as root:

```sh
sudo install -m 0644 packaging/70-mchose-eq.rules /etc/udev/rules.d/70-mchose-eq.rules
sudo udevadm control --reload
sudo udevadm trigger
```

Unplug and reconnect the receiver. This is only a device-permission rule; it does not start a service. If your system does not use udev, use your existing device-permission mechanism or select a specific node with `--device /dev/hidrawN`.

## Usage

```sh
mchose-eq list                         # Show matching hidraw interfaces
mchose-eq status                       # Power state and active preset
mchose-eq auto-off                     # Show the auto-power-off delay
mchose-eq auto-off 0                   # Disable auto power-off
mchose-eq auto-off 30                  # Power off after 30 idle minutes
mchose-eq presets                      # List all three presets
mchose-eq show 1                       # Show every band in preset 1
mchose-eq use 2                        # Make preset 2 active
mchose-eq rename 2 Music               # Rename preset 2
mchose-eq set 2 "3,2,0,0,-1,0,0,1,2,3" # Set gains in dB
mchose-eq reset 2                      # Restore preset 2 factory values
mchose-eq tui                          # Interactive terminal menu
```

Slots are numbered 1 through 3. Gain lists must contain one value per band (normally 10), and values are clamped to -12 through +12 dB. `auto-off` accepts 0–65535 minutes; `0` disables automatic power-off. Every write is read back to confirm it. Use `--device /dev/hidrawN` if more than one matching interface is present, and `--debug` to print raw HID packets.

## Headset storage and phone use

These commands write to the headset's own EQ slots, not to a Linux system equalizer. The tool exits after each command and does not need to remain running. Phone-app interoperability depends on the MCHOSE app and headset firmware; it was not hardware-tested in this environment.

## Protocol reference

The V9 Pro 2 receiver uses HID report `0x55` with 63 data bytes. The implementation includes frame construction/parsing, checksum validation, report-descriptor detection, retries, and readback verification. Protocol and transport behavior were derived from the MIT-licensed [mchosectl](https://github.com/emanoelqueiroz/mchosectl) project; see `THIRD_PARTY_NOTICES.md`.

## Verification

```sh
cargo test
cargo clippy -- -D warnings
cargo build --release
```

Hardware communication requires a connected V9 Pro 2 and its 2.4 GHz receiver; unit tests do not require hardware.
