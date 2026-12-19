//! What the engine needs of the controller's chip: [`ChipView`] to read it, [`EngineIo`] to
//! drive its inputs as well.

use std::cell::Ref;

/// One of a chip's timer inputs, as the chip numbers it: what [`ChipView::timer_input`] gives
/// for a name, for [`EngineIo::input_edge`] to take back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputId(pub u32);

/// What the engine reads of a controller's chip: its timer inputs by name, its registers (a
/// PWM output's duty and cycle, a port's bits) and the changes on its output pins (the
/// injectors, the coils, timer-driven loads).
pub trait ChipView {
    /// The timer input named `name` ("TIA0", "TI4C", ...); None: the chip has none of that
    /// name.
    fn timer_input(&self, name: &str) -> Option<InputId>;

    /// The 16-bit register at `addr`.
    fn word(&self, addr: u32) -> u16;

    /// Calls `each(cycle, pin, high)` for every output pin change after the first `seen` the
    /// chip has ever logged, in order (those it still holds); returns how many it has logged
    /// in all, the `seen` for the next call.
    fn pin_changes(&self, seen: u64, each: &mut dyn FnMut(u64, &str, bool)) -> u64;
}

/// What the engine needs of a controller's chip: what it reads ([`ChipView`]) and the inputs it
/// drives — the wheels' edges on the timer inputs, the sensors' readings on the analog inputs.
pub trait EngineIo: ChipView {
    /// Drive `input` with an edge at `cycle` (not before the last cycle run).
    fn input_edge(&mut self, cycle: u64, input: InputId, rising: bool);

    /// A 10-bit reading on analog input `channel`, at `position` of the board's analog
    /// multiplexer when it is behind it. A channel the chip does not have is ignored.
    fn set_analog(&mut self, channel: usize, position: Option<u32>, reading: u16);
}

/// A chip borrowed from its `RefCell` reads as the chip.
impl<T: ChipView + ?Sized> ChipView for Ref<'_, T> {
    fn timer_input(&self, name: &str) -> Option<InputId> {
        (**self).timer_input(name)
    }

    fn word(&self, addr: u32) -> u16 {
        (**self).word(addr)
    }

    fn pin_changes(&self, seen: u64, each: &mut dyn FnMut(u64, &str, bool)) -> u64 {
        (**self).pin_changes(seen, each)
    }
}
