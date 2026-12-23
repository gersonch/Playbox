use std::time::{Duration, Instant};
use windows::Gaming::Input::{GameControllerSwitchPosition as Switch, RawGameController};
use windows_sys::Win32::UI::Input::XboxController::{
    XINPUT_GAMEPAD_A, XINPUT_GAMEPAD_B, XINPUT_GAMEPAD_X, XINPUT_GAMEPAD_Y,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputPrompts {
    Desktop,
    Xbox,
    DualSense,
}

impl InputPrompts {
    pub(crate) fn accept(self) -> &'static str {
        match self {
            Self::Desktop => "Enter",
            Self::Xbox => "A",
            Self::DualSense => "×",
        }
    }

    pub(crate) fn back(self) -> &'static str {
        match self {
            Self::Desktop => "Esc",
            Self::Xbox => "B",
            Self::DualSense => "○",
        }
    }

    pub(crate) fn secondary(self) -> &'static str {
        if self == Self::DualSense { "□" } else { "X" }
    }

    pub(crate) fn alternate(self) -> &'static str {
        if self == Self::DualSense {
            "△"
        } else if self == Self::Desktop {
            "Enter"
        } else {
            "Y"
        }
    }

    pub(crate) fn page_keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Desktop => ("Re Pág", "Av Pág"),
            Self::Xbox => ("LB", "RB"),
            Self::DualSense => ("L1", "R1"),
        }
    }
}

struct SonyPad {
    device: RawGameController,
    buttons: Vec<bool>,
    switches: Vec<Switch>,
    axes: Vec<f64>,
}

impl SonyPad {
    fn new(device: RawGameController) -> Option<Self> {
        // Sony DualSense and DualSense Edge USB/Bluetooth controller IDs.
        if device.HardwareVendorId().ok()? != 0x054c
            || !matches!(device.HardwareProductId().ok()?, 0x0ce6 | 0x0df2)
        {
            return None;
        }
        Some(Self {
            buttons: vec![false; usize::try_from(device.ButtonCount().ok()?).ok()?],
            switches: vec![Switch::Center; usize::try_from(device.SwitchCount().ok()?).ok()?],
            axes: vec![0.0; usize::try_from(device.AxisCount().ok()?).ok()?],
            device,
        })
    }

    fn pressed(&mut self) -> bool {
        self.device
            .GetCurrentReading(&mut self.buttons, &mut self.switches, &mut self.axes)
            .is_ok()
            && (self.buttons.contains(&true) || self.switches.iter().any(|s| *s != Switch::Center))
    }
}

pub(super) struct PromptState {
    preference: Option<InputPrompts>,
    detected: InputPrompts,
    sony: Vec<SonyPad>,
    next_refresh: Instant,
}

impl PromptState {
    pub(super) fn new(value: &str) -> Self {
        Self {
            preference: match value {
                "xbox" => Some(InputPrompts::Xbox),
                "dualsense" => Some(InputPrompts::DualSense),
                _ => None,
            },
            detected: InputPrompts::Xbox,
            sony: Vec::new(),
            next_refresh: Instant::now(),
        }
    }

    pub(super) fn current(&self, using_pad: bool) -> InputPrompts {
        if using_pad {
            self.preference.unwrap_or(self.detected)
        } else {
            InputPrompts::Desktop
        }
    }

    pub(super) fn observe(&mut self, keys: u16) {
        if self.preference.is_some() {
            return;
        }
        let now = Instant::now();
        // Probe on controller input in the foreground, never from repaint or while playing.
        if now >= self.next_refresh {
            self.next_refresh = now + Duration::from_secs(2);
            self.sony = RawGameController::RawGameControllers()
                .map(|devices| devices.into_iter().filter_map(SonyPad::new).collect())
                .unwrap_or_default();
        }
        if self.sony.iter_mut().any(SonyPad::pressed) {
            self.detected = InputPrompts::DualSense;
        } else if self.sony.is_empty()
            || keys & (XINPUT_GAMEPAD_A | XINPUT_GAMEPAD_B | XINPUT_GAMEPAD_X | XINPUT_GAMEPAD_Y)
                != 0
        {
            self.detected = InputPrompts::Xbox;
        }
    }

    pub(super) fn cycle(&mut self) {
        self.preference = match self.preference {
            None => Some(InputPrompts::Xbox),
            Some(InputPrompts::Xbox) => Some(InputPrompts::DualSense),
            _ => None,
        };
    }

    pub(super) fn label(&self) -> &'static str {
        match self.preference {
            Some(InputPrompts::Xbox) => "Xbox",
            Some(InputPrompts::DualSense) => "DualSense",
            _ => "Automático",
        }
    }

    pub(super) fn preference(&self) -> &'static str {
        match self.preference {
            Some(InputPrompts::Xbox) => "xbox",
            Some(InputPrompts::DualSense) => "dualsense",
            _ => "",
        }
    }
}
