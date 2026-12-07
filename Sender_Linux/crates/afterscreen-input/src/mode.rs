use afterscreen_protocol::input::InputSide;

/// How the sender's keyboard and mouse reach the receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputSharingMode {
    #[default]
    Off,
    /// The hotkey alone.
    HotkeyOnly,
    /// The hotkey and a click on the receiver's window.
    Hotkey,
    /// Those, and pushing a screen edge too.
    Edge,
}

impl InputSharingMode {
    /// As sent in `InputControl::Mode`.
    pub fn wire(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Edge => 1,
            Self::Hotkey => 2,
            Self::HotkeyOnly => 3,
        }
    }

    /// What the router runs: while the stream is full screen and the option is on, any mode but off switches by the
    /// right or left edge too; otherwise the mode and edge as chosen. Nothing known of the presentation (an old
    /// receiver) is not full screen.
    pub fn resolve(
        self,
        side: InputSide,
        full_screen: bool,
        edge_in_full_screen: bool,
        full_screen_side: InputSide,
    ) -> (Self, InputSide) {
        if self == Self::Off || !full_screen || !edge_in_full_screen {
            return (self, side);
        }
        (Self::Edge, full_screen_side.left_or_right())
    }
}
