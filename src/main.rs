mod device;
mod eq;
mod protocol;

use device::{Device, DeviceLock};
use std::io::{self, Write};

const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Options {
    device: Option<String>,
    debug: bool,
    command: Vec<String>,
    help: bool,
    version: bool,
}

fn parse_options() -> Result<Options, String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let mut options = Options {
        device: None,
        debug: false,
        command: Vec::new(),
        help: false,
        version: false,
    };
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        match argument.as_str() {
            "--device" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "--device requires a path".to_string())?;
                options.device = Some(value.clone());
            }
            "--debug" => options.debug = true,
            "-h" | "--help" => options.help = true,
            "-V" | "--version" => options.version = true,
            _ if argument.starts_with("--device=") => {
                options.device = Some(argument["--device=".len()..].to_string());
            }
            _ if argument.starts_with("--") => {
                return Err(format!("unknown option: {argument}"));
            }
            _ => options.command.push(argument.clone()),
        }
        index += 1;
    }
    Ok(options)
}

fn print_usage() {
    println!(
        r#"MCHOSE V9 Pro 2 EQ {VERSION}

Usage: mchose-eq [--device PATH] [--debug] <command> [arguments]

Commands:
  list                         List matching hidraw interfaces
  status                       Show power and active preset
  auto-off [minutes]           Show or set auto power-off (0 = never)
  presets                      List the three headset presets
  show <slot>                  Show all bands in a preset
  use <slot>                   Switch the active headset preset
  rename <slot> <name>         Rename a headset preset
  set <slot> <gains>           Set comma-separated gains in dB
  reset <slot>                 Restore a preset's factory values
  tui                          Open the interactive terminal menu

Slots are 1, 2, or 3. With no command, the TUI is opened.
Gains are clamped to -12..+12 dB; use --device for a specific hidraw node."#
    );
}

fn parse_slot(value: &str) -> Result<usize, String> {
    let slot = value
        .parse::<usize>()
        .map_err(|_| format!("invalid preset slot: {value}"))?;
    if (1..=eq::PRESET_COUNT).contains(&slot) {
        Ok(slot - 1)
    } else {
        Err(format!(
            "preset slot must be between 1 and {}",
            eq::PRESET_COUNT
        ))
    }
}

fn parse_gains(value: &str) -> Result<Vec<i16>, String> {
    if value.trim().is_empty() {
        return Err("gain list cannot be empty".to_string());
    }
    value
        .split(',')
        .map(|item| {
            let gain = item
                .trim()
                .parse::<f64>()
                .map_err(|_| format!("invalid gain: {}", item.trim()))?;
            if !gain.is_finite() {
                return Err(format!("invalid gain: {}", item.trim()));
            }
            Ok((gain.clamp(-12.0, 12.0) * 10.0).round() as i16)
        })
        .collect()
}

fn parse_auto_off(value: &str) -> Result<u16, String> {
    value
        .parse::<u16>()
        .map_err(|_| format!("invalid auto-off duration: {value}; expected 0-65535 minutes"))
}

fn open_device(override_path: Option<&str>, debug: bool) -> Result<(DeviceLock, Device), String> {
    let lock = DeviceLock::acquire()?;
    let candidates = device::candidates(override_path)?;
    let mut errors = Vec::new();
    for info in candidates {
        match Device::open(info.clone(), debug) {
            Ok(mut device) => match eq::read_battery(&mut device) {
                Ok(_) => return Ok((lock, device)),
                Err(error) => errors.push(format!("{}: {error}", info.path.display())),
            },
            Err(error) => errors.push(error),
        }
    }
    if errors.is_empty() {
        Err("no usable MCHOSE V9 Pro 2 interface found".to_string())
    } else {
        Err(format!(
            "no responsive dongle interface: {}",
            errors.join("; ")
        ))
    }
}

fn print_bands(preset: &eq::Preset) {
    println!("\nPreset {}: {}", preset.slot + 1, preset.name);
    println!(
        "  {:>8} {:>10} {:>6} {:>10} {:>7}",
        "Hz", "Gain dB", "Q", "Filter", "Enabled"
    );
    for band in &preset.bands {
        println!(
            "  {:>8} {:>10.1} {:>6.1} {:>10} {:>7}",
            band.frequency_hz,
            band.gain_tenths as f64 / 10.0,
            band.q_tenths as f64 / 10.0,
            eq::filter_type_name(band.filter_type),
            if band.enabled { "yes" } else { "no" }
        );
    }
}

fn print_presets(list: &eq::PresetList) {
    for preset in &list.presets {
        let marker = if preset.slot == list.active { "*" } else { " " };
        println!("{} {}  {}", marker, preset.slot + 1, preset.name);
    }
    println!("* active preset");
}

fn print_auto_off(minutes: u16) {
    if minutes == 0 {
        println!("Auto power-off: never");
    } else {
        println!("Auto power-off: {minutes} minutes");
    }
}

fn prompt(label: &str) -> Result<String, String> {
    print!("{label}");
    io::stdout()
        .flush()
        .map_err(|error| format!("cannot write terminal: {error}"))?;
    let mut input = String::new();
    let count = io::stdin()
        .read_line(&mut input)
        .map_err(|error| format!("cannot read terminal: {error}"))?;
    if count == 0 {
        return Ok(String::new());
    }
    Ok(input.trim().to_string())
}

fn run_tui(device: &mut Device) -> Result<(), String> {
    loop {
        println!("\nMCHOSE V9 Pro 2 EQ");
        println!("  1) List presets");
        println!("  2) Show/edit a preset");
        println!("  3) Switch active preset");
        println!("  4) Rename a preset");
        println!("  5) Restore factory preset");
        println!("  q) Quit");
        let choice = prompt("> ")?;
        match choice.to_ascii_lowercase().as_str() {
            "" | "q" | "quit" | "exit" => return Ok(()),
            "1" => match eq::preset_list(device) {
                Ok(list) => print_presets(&list),
                Err(error) => eprintln!("error: {error}"),
            },
            "2" => {
                let slot_text = prompt("Preset slot (1-3): ")?;
                if slot_text.is_empty() {
                    continue;
                }
                let slot = match parse_slot(&slot_text) {
                    Ok(slot) => slot,
                    Err(error) => {
                        eprintln!("error: {error}");
                        continue;
                    }
                };
                let preset = match eq::read_preset(device, slot) {
                    Ok(preset) => preset,
                    Err(error) => {
                        eprintln!("error: {error}");
                        continue;
                    }
                };
                print_bands(&preset);
                let gains_text = prompt("New gains in dB, comma-separated (blank to keep): ")?;
                if gains_text.is_empty() {
                    continue;
                }
                match parse_gains(&gains_text) {
                    Ok(gains) => match eq::set_gains(device, slot, &gains) {
                        Ok(()) => println!("Preset {} updated.", slot + 1),
                        Err(error) => eprintln!("error: {error}"),
                    },
                    Err(error) => eprintln!("error: {error}"),
                }
            }
            "3" => {
                let slot_text = prompt("Preset slot (1-3): ")?;
                match parse_slot(&slot_text) {
                    Ok(slot) => match eq::set_active(device, slot) {
                        Ok(()) => println!("Active preset is now {}.", slot + 1),
                        Err(error) => eprintln!("error: {error}"),
                    },
                    Err(error) => eprintln!("error: {error}"),
                }
            }
            "4" => {
                let slot_text = prompt("Preset slot (1-3): ")?;
                let slot = match parse_slot(&slot_text) {
                    Ok(slot) => slot,
                    Err(error) => {
                        eprintln!("error: {error}");
                        continue;
                    }
                };
                let name = prompt("New preset name: ")?;
                if name.is_empty() {
                    continue;
                }
                match eq::rename(device, slot, &name) {
                    Ok(name) => println!("Preset {} is now named {name}.", slot + 1),
                    Err(error) => eprintln!("error: {error}"),
                }
            }
            "5" => {
                let slot_text = prompt("Preset slot (1-3): ")?;
                let slot = match parse_slot(&slot_text) {
                    Ok(slot) => slot,
                    Err(error) => {
                        eprintln!("error: {error}");
                        continue;
                    }
                };
                let confirmation = prompt(&format!(
                    "Restore preset {} to factory values? Type yes to confirm: ",
                    slot + 1
                ))?;
                if confirmation.eq_ignore_ascii_case("yes") {
                    match eq::restore(device, slot) {
                        Ok(()) => println!("Preset {} restored.", slot + 1),
                        Err(error) => eprintln!("error: {error}"),
                    }
                }
            }
            _ => eprintln!("unknown menu choice"),
        }
    }
}

fn require_len(args: &[String], length: usize, usage: &str) -> Result<(), String> {
    if args.len() == length {
        Ok(())
    } else {
        Err(format!("usage: {usage}"))
    }
}

fn run() -> Result<(), String> {
    let mut options = parse_options()?;
    if options.help {
        print_usage();
        return Ok(());
    }
    if options.version {
        println!("mchose-eq {VERSION}");
        return Ok(());
    }
    if options.command.is_empty() {
        options.command.push("tui".to_string());
    }
    let command = options.command[0].as_str();
    let args = &options.command;
    if command == "list" {
        require_len(args, 1, "mchose-eq list")?;
        let devices = device::list_devices()?;
        if devices.is_empty() {
            println!("No MCHOSE V9 Pro 2 dongle (3837:6011) found.");
        } else {
            for info in devices {
                println!(
                    "{}  {:04x}:{:04x}  report-0x55={}  descriptor={}",
                    info.path.display(),
                    info.vid,
                    info.pid,
                    info.has_report_55,
                    info.descriptor_read
                );
            }
        }
        return Ok(());
    }
    let (_lock, mut device) = open_device(options.device.as_deref(), options.debug)?;
    match command {
        "status" => {
            require_len(args, 1, "mchose-eq status")?;
            let battery = eq::read_battery(&mut device)?;
            match battery.percent {
                Some(percent) => println!("Headset: {} ({}%)", battery.state.as_str(), percent),
                None => println!("Headset: {}", battery.state.as_str()),
            }
            if battery.state != eq::PowerState::Sleep {
                let active = eq::active_slot(&mut device)?;
                let name = eq::preset_name(&mut device, active)?;
                println!("Active preset: {}  {}", active + 1, name);
            }
        }
        "auto-off" => {
            if args.len() > 2 {
                return Err("usage: mchose-eq auto-off [minutes]".to_string());
            }
            let minutes = if args.len() == 1 {
                eq::read_auto_off(&mut device)?
            } else {
                let minutes = parse_auto_off(&args[1])?;
                eq::set_auto_off(&mut device, minutes)?;
                minutes
            };
            print_auto_off(minutes);
        }
        "presets" => {
            require_len(args, 1, "mchose-eq presets")?;
            print_presets(&eq::preset_list(&mut device)?);
        }
        "show" => {
            require_len(args, 2, "mchose-eq show <slot>")?;
            let slot = parse_slot(&args[1])?;
            print_bands(&eq::read_preset(&mut device, slot)?);
        }
        "use" => {
            require_len(args, 2, "mchose-eq use <slot>")?;
            let slot = parse_slot(&args[1])?;
            eq::set_active(&mut device, slot)?;
            println!("Active preset is now {}.", slot + 1);
        }
        "rename" => {
            if args.len() < 3 {
                return Err("usage: mchose-eq rename <slot> <name>".to_string());
            }
            let slot = parse_slot(&args[1])?;
            let name = eq::rename(&mut device, slot, &args[2..].join(" "))?;
            println!("Preset {} is now named {name}.", slot + 1);
        }
        "set" => {
            require_len(args, 3, "mchose-eq set <slot> <gains>")?;
            let slot = parse_slot(&args[1])?;
            let gains = parse_gains(&args[2])?;
            eq::set_gains(&mut device, slot, &gains)?;
            println!("Preset {} updated.", slot + 1);
        }
        "reset" => {
            require_len(args, 2, "mchose-eq reset <slot>")?;
            let slot = parse_slot(&args[1])?;
            eq::restore(&mut device, slot)?;
            println!("Preset {} restored to factory values.", slot + 1);
        }
        "tui" => {
            require_len(args, 1, "mchose-eq tui")?;
            run_tui(&mut device)?;
        }
        _ => {
            print_usage();
            return Err(format!("unknown command: {command}"));
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_slots() {
        assert_eq!(parse_slot("1"), Ok(0));
        assert_eq!(parse_slot("3"), Ok(2));
        assert!(parse_slot("0").is_err());
        assert!(parse_slot("4").is_err());
    }

    #[test]
    fn parses_and_clamps_gains() {
        assert_eq!(parse_gains("-3, 0, 12.5").unwrap(), vec![-30, 0, 120]);
        assert!(parse_gains("").is_err());
        assert!(parse_gains("1,nope").is_err());
        assert!(parse_gains("NaN").is_err());
    }

    #[test]
    fn parses_auto_off_durations() {
        assert_eq!(parse_auto_off("0"), Ok(0));
        assert_eq!(parse_auto_off("30"), Ok(30));
        assert_eq!(parse_auto_off("65535"), Ok(65535));
        assert!(parse_auto_off("-1").is_err());
        assert!(parse_auto_off("65536").is_err());
        assert!(parse_auto_off("later").is_err());
    }
}
