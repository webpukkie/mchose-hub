use crate::device::Device;
use crate::protocol::{build_frame, TYPE_REQUEST, TYPE_SET};
use std::thread::sleep;
use std::time::Duration;

pub const PRESET_COUNT: usize = 3;
pub const EQ_NAME_MAX_BYTES: usize = 54;
const CMD_SET_ACTIVE: u8 = 0x01;
const CMD_READ_VALUES: u8 = 0x04;
const CMD_READ_NAME: u8 = 0x05;
const CMD_SET_NAME: u8 = 0x18;
const CMD_RESTORE: u8 = 0x19;
const CMD_SET_GAINS: u8 = 0x12;
const CMD_READ_ACTIVE: u8 = 0x0c;
const CMD_READ_BATTERY: u8 = 0x0b;
const CMD_READ_AUTO_OFF: u8 = 0x0e;
const CMD_SET_AUTO_OFF: u8 = 0x1a;
const GET_ENABLE: u8 = 250;
const GET_TYPE: u8 = 251;
const GET_Q: u8 = 252;
const GET_GAIN: u8 = 253;
const GET_FREQUENCY: u8 = 254;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerState {
    Sleep,
    Discharging,
    Charging,
    Full,
}

impl PowerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sleep => "off/asleep",
            Self::Discharging => "discharging",
            Self::Charging => "charging",
            Self::Full => "full",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Battery {
    pub state: PowerState,
    pub percent: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetInfo {
    pub slot: usize,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetList {
    pub active: usize,
    pub presets: Vec<PresetInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Band {
    pub frequency_hz: u16,
    pub gain_tenths: i16,
    pub q_tenths: u8,
    pub filter_type: u8,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub slot: usize,
    pub name: String,
    pub bands: Vec<Band>,
}

fn request(device: &mut Device, cmd: u8, body: &[u8], prefix: &[u8]) -> Result<Vec<u8>, String> {
    let frame = build_frame(TYPE_REQUEST, cmd, body)?;
    device.transact(&frame, cmd, prefix, Duration::from_millis(400), 3)
}

fn write_frame(device: &mut Device, cmd: u8, body: &[u8]) -> Result<(), String> {
    let frame = build_frame(TYPE_SET, cmd, body)?;
    device.send_frame(&frame)?;
    sleep(Duration::from_millis(200));
    Ok(())
}

fn validate_slot(slot: usize) -> Result<(), String> {
    if slot < PRESET_COUNT {
        Ok(())
    } else {
        Err(format!("preset slot must be between 1 and {PRESET_COUNT}"))
    }
}

pub fn read_battery(device: &mut Device) -> Result<Battery, String> {
    let body = request(device, CMD_READ_BATTERY, &[], &[])?;
    if body.is_empty() {
        return Err("battery response is empty".to_string());
    }
    if body[0] == 0 {
        return Ok(Battery {
            state: PowerState::Sleep,
            percent: None,
        });
    }
    let value = *body
        .get(1)
        .ok_or_else(|| "battery response is missing its percentage".to_string())?;
    let percent = value & 0x7f;
    let state = if value & 0x80 != 0 {
        PowerState::Charging
    } else if percent == 100 {
        PowerState::Full
    } else {
        PowerState::Discharging
    };
    Ok(Battery {
        state,
        percent: Some(percent),
    })
}

pub fn ensure_awake(device: &mut Device) -> Result<(), String> {
    let battery = read_battery(device)?;
    if battery.state == PowerState::Sleep {
        Err("the headset is off; turn it on to change settings".to_string())
    } else {
        Ok(())
    }
}

pub fn read_auto_off(device: &mut Device) -> Result<u16, String> {
    let body = request(device, CMD_READ_AUTO_OFF, &[], &[])?;
    if body.len() < 2 {
        return Err("auto-off response is missing its duration".to_string());
    }
    Ok(u16::from_be_bytes([body[0], body[1]]))
}

pub fn set_auto_off(device: &mut Device, minutes: u16) -> Result<(), String> {
    ensure_awake(device)?;
    write_frame(device, CMD_SET_AUTO_OFF, &minutes.to_be_bytes())?;
    let after = read_auto_off(device)?;
    if after == minutes {
        Ok(())
    } else {
        Err(format!(
            "auto-off readback was {after} minutes, expected {minutes}"
        ))
    }
}

pub fn active_slot(device: &mut Device) -> Result<usize, String> {
    let body = request(device, CMD_READ_ACTIVE, &[], &[])?;
    let slot = *body
        .first()
        .ok_or_else(|| "active preset response is empty".to_string())? as usize;
    validate_slot(slot)?;
    Ok(slot)
}

pub fn preset_name(device: &mut Device, slot: usize) -> Result<String, String> {
    validate_slot(slot)?;
    let body = request(device, CMD_READ_NAME, &[slot as u8], &[slot as u8])?;
    if body.len() < 2 {
        return Err("preset name response is empty".to_string());
    }
    let raw = &body[1..];
    let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
    Ok(String::from_utf8_lossy(&raw[..end]).trim().to_string())
}

pub fn preset_list(device: &mut Device) -> Result<PresetList, String> {
    let active = active_slot(device)?;
    let mut presets = Vec::with_capacity(PRESET_COUNT);
    for slot in 0..PRESET_COUNT {
        presets.push(PresetInfo {
            slot,
            name: preset_name(device, slot)?,
        });
    }
    Ok(PresetList { active, presets })
}

fn read_value_bytes(
    device: &mut Device,
    slot: usize,
    what: u8,
    width: usize,
) -> Result<Vec<Vec<u8>>, String> {
    let prefix = [slot as u8, what];
    let body = request(device, CMD_READ_VALUES, &prefix, &prefix)?;
    if body.len() < 3 || body[0] != slot as u8 || body[1] != what {
        return Err(format!("invalid EQ value response for selector {what}"));
    }
    let count = body[2] as usize;
    let start = if body.len() >= 4 + count * width {
        4
    } else {
        3
    };
    if start + count * width > body.len() {
        return Err(format!("truncated EQ value response for selector {what}"));
    }
    Ok((0..count)
        .map(|index| {
            let begin = start + index * width;
            body[begin..begin + width].to_vec()
        })
        .collect())
}

fn read_frequencies(device: &mut Device, slot: usize) -> Result<Vec<u16>, String> {
    Ok(read_value_bytes(device, slot, GET_FREQUENCY, 2)?
        .into_iter()
        .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
        .collect())
}

fn read_gains(device: &mut Device, slot: usize) -> Result<Vec<i16>, String> {
    Ok(read_value_bytes(device, slot, GET_GAIN, 2)?
        .into_iter()
        .map(|bytes| i16::from_be_bytes([bytes[0], bytes[1]]))
        .collect())
}

fn read_q(device: &mut Device, slot: usize) -> Result<Vec<u8>, String> {
    Ok(read_value_bytes(device, slot, GET_Q, 1)?
        .into_iter()
        .map(|bytes| bytes[0])
        .collect())
}

fn read_types(device: &mut Device, slot: usize) -> Result<Vec<u8>, String> {
    Ok(read_value_bytes(device, slot, GET_TYPE, 1)?
        .into_iter()
        .map(|bytes| bytes[0])
        .collect())
}

fn read_enabled(device: &mut Device, slot: usize) -> Result<Vec<bool>, String> {
    Ok(read_value_bytes(device, slot, GET_ENABLE, 1)?
        .into_iter()
        .map(|bytes| bytes[0] == 1)
        .collect())
}

pub fn read_preset(device: &mut Device, slot: usize) -> Result<Preset, String> {
    validate_slot(slot)?;
    let name = preset_name(device, slot)?;
    let frequencies = read_frequencies(device, slot)?;
    let gains = read_gains(device, slot)?;
    let q_values = read_q(device, slot)?;
    let types = read_types(device, slot)?;
    let enabled = read_enabled(device, slot)?;
    let count = gains.len();
    if frequencies.len() != count
        || q_values.len() != count
        || types.len() != count
        || enabled.len() != count
    {
        return Err(format!("inconsistent band counts in preset {}", slot + 1));
    }
    let bands = (0..count)
        .map(|index| Band {
            frequency_hz: frequencies[index],
            gain_tenths: gains[index],
            q_tenths: q_values[index],
            filter_type: types[index],
            enabled: enabled[index],
        })
        .collect();
    Ok(Preset { slot, name, bands })
}

pub fn set_active(device: &mut Device, slot: usize) -> Result<(), String> {
    validate_slot(slot)?;
    ensure_awake(device)?;
    write_frame(device, CMD_SET_ACTIVE, &[slot as u8])?;
    let after = active_slot(device)?;
    if after == slot {
        Ok(())
    } else {
        Err(format!(
            "active preset readback was {after}, expected {slot}"
        ))
    }
}

pub fn normalize_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("preset name cannot be empty".to_string());
    }
    let mut end = trimmed.len().min(EQ_NAME_MAX_BYTES);
    while !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    let normalized = &trimmed[..end];
    if normalized.is_empty() {
        Err("preset name cannot be empty".to_string())
    } else {
        Ok(normalized.to_string())
    }
}

pub fn rename(device: &mut Device, slot: usize, name: &str) -> Result<String, String> {
    validate_slot(slot)?;
    let normalized = normalize_name(name)?;
    ensure_awake(device)?;
    let mut body = vec![slot as u8];
    body.extend_from_slice(normalized.as_bytes());
    write_frame(device, CMD_SET_NAME, &body)?;
    let after = preset_name(device, slot)?;
    if after == normalized {
        Ok(after)
    } else {
        Err(format!(
            "preset name readback was {after:?}, expected {normalized:?}"
        ))
    }
}

pub fn set_gains(device: &mut Device, slot: usize, gains: &[i16]) -> Result<(), String> {
    validate_slot(slot)?;
    ensure_awake(device)?;
    let current = read_gains(device, slot)?;
    if current.is_empty() {
        return Err("the headset did not report any EQ bands".to_string());
    }
    if gains.len() != current.len() {
        return Err(format!(
            "preset {} has {} bands; got {} gains",
            slot + 1,
            current.len(),
            gains.len()
        ));
    }
    let normalized = gains
        .iter()
        .map(|gain| (*gain).clamp(-120, 120))
        .collect::<Vec<_>>();
    let mut body = vec![slot as u8, normalized.len() as u8];
    for gain in &normalized {
        body.extend_from_slice(&gain.to_be_bytes());
    }
    write_frame(device, CMD_SET_GAINS, &body)?;
    let after = read_gains(device, slot)?;
    if after == normalized {
        Ok(())
    } else {
        Err("EQ gain readback did not match the requested values".to_string())
    }
}

pub fn restore(device: &mut Device, slot: usize) -> Result<(), String> {
    validate_slot(slot)?;
    ensure_awake(device)?;
    write_frame(device, CMD_RESTORE, &[slot as u8])
}

pub fn filter_type_name(filter_type: u8) -> &'static str {
    match filter_type {
        0 => "peaking",
        1 => "high-pass",
        2 => "low-pass",
        3 => "low-shelf",
        4 => "high-shelf",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_names_without_splitting_utf8() {
        assert_eq!(normalize_name("  Music  ").unwrap(), "Music");
        assert!(normalize_name("   ").is_err());
        let long = "é".repeat(40);
        let normalized = normalize_name(&long).unwrap();
        assert!(normalized.len() <= EQ_NAME_MAX_BYTES);
        assert_eq!(normalized, "é".repeat(27));
    }

    #[test]
    fn filter_names_are_stable() {
        assert_eq!(filter_type_name(0), "peaking");
        assert_eq!(filter_type_name(4), "high-shelf");
        assert_eq!(filter_type_name(99), "unknown");
    }
}
