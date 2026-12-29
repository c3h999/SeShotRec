pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
pub const MOD_NOREPEAT: u32 = 0x4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum HotkeyAction {
    CaptureRegion = 1,
    CaptureRegionFallback = 2,
    RecordFullscreen = 3,
    PauseRecording = 4,
    StopRecording = 5,
}

impl HotkeyAction {
    pub const fn from_id(id: i32) -> Option<Self> {
        match id {
            1 => Some(Self::CaptureRegion),
            2 => Some(Self::CaptureRegionFallback),
            3 => Some(Self::RecordFullscreen),
            4 => Some(Self::PauseRecording),
            5 => Some(Self::StopRecording),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeySpec {
    pub modifiers: u32,
    pub vk: u32,
}

pub fn try_parse_hotkey(text: &str) -> Option<HotkeySpec> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    let parts: Vec<&str> = trimmed
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }

    let mut modifiers = 0u32;
    for &part in &parts[..parts.len() - 1] {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= MOD_CONTROL,
            "shift" => modifiers |= MOD_SHIFT,
            "alt" => modifiers |= MOD_ALT,
            "win" | "windows" => modifiers |= MOD_WIN,
            _ => return None,
        }
    }

    let key_token = parts[parts.len() - 1];
    let vk = token_to_vk(key_token)?;
    Some(HotkeySpec { modifiers, vk })
}

pub fn format_hotkey(modifiers: u32, vk: u32) -> String {
    if is_modifier_vk(vk) || vk == 0 {
        return String::new();
    }
    let Some(key_name) = vk_to_token(vk) else {
        return String::new();
    };

    let mut tokens: Vec<&str> = Vec::with_capacity(5);
    if (modifiers & MOD_CONTROL) != 0 {
        tokens.push("Ctrl");
    }
    if (modifiers & MOD_SHIFT) != 0 {
        tokens.push("Shift");
    }
    if (modifiers & MOD_ALT) != 0 {
        tokens.push("Alt");
    }
    if (modifiers & MOD_WIN) != 0 {
        tokens.push("Win");
    }
    let mut out = tokens.join("+");
    if !out.is_empty() {
        out.push('+');
    }
    out.push_str(&key_name);
    out
}

pub const fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk,
        0x10 | 0x11 | 0x12 | 0xA0 | 0xA1 | 0xA2 | 0xA3 | 0xA4 | 0xA5 | 0x5B | 0x5C
    )
}

fn token_to_vk(token: &str) -> Option<u32> {
    let lower = token.to_ascii_lowercase();
    match lower.as_str() {
        "printscreen" | "prtsc" | "snapshot" => return Some(0x2C),
        "space" => return Some(0x20),
        "tab" => return Some(0x09),
        "enter" | "return" => return Some(0x0D),
        "escape" | "esc" => return Some(0x1B),
        "back" | "backspace" => return Some(0x08),
        "insert" | "ins" => return Some(0x2D),
        "delete" | "del" => return Some(0x2E),
        "home" => return Some(0x24),
        "end" => return Some(0x23),
        "pageup" | "pgup" | "prior" => return Some(0x21),
        "pagedown" | "pgdn" | "next" => return Some(0x22),
        "pause" => return Some(0x13),
        "scroll" | "scrolllock" => return Some(0x91),
        "left" => return Some(0x25),
        "up" => return Some(0x26),
        "right" => return Some(0x27),
        "down" => return Some(0x28),
        "oem3" | "oemtilde" | "`" => return Some(0xC0),
        "oemminus" | "-" => return Some(0xBD),
        "oemplus" | "=" => return Some(0xBB),
        _ => {}
    }

    // Single ASCII digit 0-9 or D0-D9
    if lower.len() == 1 {
        let b = lower.as_bytes()[0];
        if b.is_ascii_digit() {
            return Some(b as u32);
        }
        if b.is_ascii_lowercase() {
            return Some((b - b'a' + b'A') as u32);
        }
    }

    if lower.len() == 2 && lower.starts_with('d') && lower.as_bytes()[1].is_ascii_digit() {
        return Some(lower.as_bytes()[1] as u32);
    }

    // Function keys F1..F24
    if let Some(num_str) = lower.strip_prefix('f') {
        if let Ok(n) = num_str.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(0x70 + (n - 1));
            }
        }
    }

    // Numpad 0..9
    if let Some(num_str) = lower.strip_prefix("numpad") {
        if let Ok(n) = num_str.parse::<u32>() {
            if n <= 9 {
                return Some(0x60 + n);
            }
        }
    }

    None
}

fn vk_to_token(vk: u32) -> Option<String> {
    match vk {
        0x2C => Some("PrintScreen".to_string()),
        0x20 => Some("Space".to_string()),
        0x09 => Some("Tab".to_string()),
        0x0D => Some("Enter".to_string()),
        0x1B => Some("Escape".to_string()),
        0x08 => Some("Back".to_string()),
        0x2D => Some("Insert".to_string()),
        0x2E => Some("Delete".to_string()),
        0x24 => Some("Home".to_string()),
        0x23 => Some("End".to_string()),
        0x21 => Some("PageUp".to_string()),
        0x22 => Some("PageDown".to_string()),
        0x13 => Some("Pause".to_string()),
        0x91 => Some("Scroll".to_string()),
        0x25 => Some("Left".to_string()),
        0x26 => Some("Up".to_string()),
        0x27 => Some("Right".to_string()),
        0x28 => Some("Down".to_string()),
        0x30..=0x39 => Some(((vk as u8) as char).to_string()),
        0x41..=0x5A => Some(((vk as u8) as char).to_string()),
        0x70..=0x87 => Some(format!("F{}", vk - 0x70 + 1)),
        0x60..=0x69 => Some(format!("NumPad{}", vk - 0x60)),
        0xC0 => Some("Oem3".to_string()),
        0xBD => Some("OemMinus".to_string()),
        0xBB => Some("OemPlus".to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_print_screen_and_combos() {
        assert_eq!(
            try_parse_hotkey("PrintScreen"),
            Some(HotkeySpec { modifiers: 0, vk: 0x2C })
        );
        assert_eq!(
            try_parse_hotkey("Ctrl+Shift+1"),
            Some(HotkeySpec { modifiers: MOD_CONTROL | MOD_SHIFT, vk: b'1' as u32 })
        );
        assert_eq!(
            try_parse_hotkey("Ctrl+Shift+R"),
            Some(HotkeySpec { modifiers: MOD_CONTROL | MOD_SHIFT, vk: b'R' as u32 })
        );
        assert_eq!(
            try_parse_hotkey("Alt+F12"),
            Some(HotkeySpec { modifiers: MOD_ALT, vk: 0x7B })
        );
        assert_eq!(try_parse_hotkey(""), None);
        assert_eq!(try_parse_hotkey("Foo+A"), None);
    }

    #[test]
    fn formats_hotkeys_and_rejects_bare_modifiers() {
        assert_eq!(format_hotkey(MOD_CONTROL | MOD_SHIFT, b'S' as u32), "Ctrl+Shift+S");
        assert_eq!(format_hotkey(0, 0x2C), "PrintScreen");
        assert_eq!(format_hotkey(MOD_CONTROL, 0x11), "");
    }
}
