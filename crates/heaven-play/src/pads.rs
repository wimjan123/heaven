//! The controllers on this computer, through SDL: it knows how nearly every one of them is laid out, on Linux and on Windows,
//! and they can be plugged in at any moment. What their buttons mean is in [`heaven_game::pad`].

use std::ffi::CStr;

use glam::Vec2;
use heaven_game::pad::{Button, Make, PULLED};
use heaven_game::ride::Rumble;
use sdl3_sys::everything as sdl;

pub enum News {
    /// This button went down, or up.
    Press(Button, bool),
    /// The one he played with is gone.
    Gone,
}

struct Pad {
    id: sdl::SDL_JoystickID,
    raw: *mut sdl::SDL_Gamepad,
    make: Make,
    left: Vec2,
    right: Vec2,
    triggers: [f32; 2],
    pulled: [bool; 2],
    running: [bool; 2],
    /// The buttons and triggers that are down.
    down: Vec<Button>,
}

/// This far out a stick says that somebody holds this controller.
const PUSHED: f32 = 0.6;

/// SDL belongs to the thread that started it, and the raw pointers keep this on that one.
pub struct Pads {
    all: Vec<Pad>,
    /// The one that somebody touched last.
    last: Option<sdl::SDL_JoystickID>,
    /// One that is only made up, for a program that plays.
    made: Option<*mut sdl::SDL_Joystick>,
}

fn make(kind: sdl::SDL_GamepadType) -> Make {
    use sdl::SDL_GamepadType as T;
    match kind {
        T::PS3 | T::PS4 | T::PS5 => Make::PlayStation,
        T::NINTENDO_SWITCH_PRO | T::NINTENDO_SWITCH_JOYCON_LEFT | T::NINTENDO_SWITCH_JOYCON_RIGHT | T::NINTENDO_SWITCH_JOYCON_PAIR | T::GAMECUBE => {
            Make::Nintendo
        }
        _ => Make::Xbox,
    }
}

/// What a button means, by where it is. Whoever plays on a Nintendo picks with the right one, because that is their A.
fn button(it: sdl::SDL_GamepadButton, make: Make) -> Option<Button> {
    use sdl::SDL_GamepadButton as B;
    let swapped = make == Make::Nintendo;
    Some(match it {
        B::SOUTH => {
            if swapped {
                Button::No
            } else {
                Button::Yes
            }
        }
        B::EAST => {
            if swapped {
                Button::Yes
            } else {
                Button::No
            }
        }
        B::WEST => Button::West,
        B::NORTH => Button::North,
        B::START => Button::Start,
        B::BACK => Button::Select,
        B::LEFT_STICK => Button::LeftStick,
        B::RIGHT_STICK => Button::RightStick,
        B::LEFT_SHOULDER => Button::LeftShoulder,
        B::RIGHT_SHOULDER => Button::RightShoulder,
        B::DPAD_UP => Button::Up,
        B::DPAD_DOWN => Button::Down,
        B::DPAD_LEFT => Button::Left,
        B::DPAD_RIGHT => Button::Right,
        _ => return None,
    })
}

fn wrong() -> String {
    // SAFETY: SDL always gives a text that ends, also when nothing went wrong.
    unsafe { CStr::from_ptr(sdl::SDL_GetError()) }.to_string_lossy().into_owned()
}

impl Pads {
    /// None on a computer where that does not work. The game goes on without them.
    pub fn new() -> Option<Self> {
        // SAFETY: called once, by the thread that also asks for news and closes it. All texts end with a zero.
        let ready = unsafe {
            // The window is not one of SDL, so it would think that nobody looks at the game.
            sdl::SDL_SetHint(sdl::SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, c"1".as_ptr());
            // Ctrl+C in a terminal stays what it is.
            sdl::SDL_SetHint(sdl::SDL_HINT_NO_SIGNAL_HANDLERS, c"1".as_ptr());
            sdl::SDL_Init(sdl::SDL_INIT_GAMEPAD)
        };
        if !ready {
            crate::tell::log(&format!("no controllers here: {}", wrong()));
            return None;
        }
        Some(Self { all: Vec::new(), last: None, made: None })
    }

    /// Without the controllers of this computer, and with one that is made up as soon as somebody uses it.
    pub fn made_up() -> Option<Self> {
        // SAFETY: before anything of SDL runs, and the texts end with a zero.
        unsafe { sdl::SDL_SetHint(sdl::SDL_HINT_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT, c"0x0000/0x0000".as_ptr()) };
        Self::new()
    }

    /// Moves the one that is made up: `{"button": 0, "down": true}`, `{"axis": 1, "value": -1.0}` or `{"gone": true}`, with the numbers of SDL.
    pub fn plays(&mut self, what: &serde_json::Value) {
        let raw = match self.made {
            Some(raw) => raw,
            None => {
                let mut about = sdl::SDL_VirtualJoystickDesc { version: size_of::<sdl::SDL_VirtualJoystickDesc>() as u32, ..Default::default() };
                (about.r#type, about.naxes, about.nbuttons) = (sdl::SDL_JOYSTICK_TYPE_GAMEPAD.0 as u16, 6, 15);
                // SAFETY: the description lives through the call.
                let raw = unsafe { sdl::SDL_OpenJoystick(sdl::SDL_AttachVirtualJoystick(&about)) };
                if raw.is_null() {
                    crate::tell::log(&format!("no controller can be made up: {}", wrong()));
                    return;
                }
                *self.made.insert(raw)
            }
        };
        let number = |name: &str| what[name].as_i64().and_then(|it| i32::try_from(it).ok());
        // SAFETY: it is open until it is gone, and SDL knows which buttons and axes it has.
        unsafe {
            if what["gone"].as_bool() == Some(true) {
                sdl::SDL_DetachVirtualJoystick(sdl::SDL_GetJoystickID(raw));
                sdl::SDL_CloseJoystick(raw);
                self.made = None;
            } else if let Some(button) = number("button") {
                sdl::SDL_SetJoystickVirtualButton(raw, button, what["down"].as_bool() == Some(true));
            } else if let Some(axis) = number("axis") {
                let much = what["value"].as_f64().unwrap_or(0.0).clamp(-1.0, 1.0);
                sdl::SDL_SetJoystickVirtualAxis(raw, axis, (much * 32767.0) as i16);
            }
        }
    }

    /// The one that somebody touched last, or any that is there.
    pub fn make(&self) -> Option<Make> {
        self.all.iter().find(|it| Some(it.id) == self.last).or(self.all.first()).map(|it| it.make)
    }

    /// The left and the right stick of that one, to the right and up.
    pub fn sticks(&self) -> [Vec2; 2] {
        self.all.iter().find(|it| Some(it.id) == self.last).map_or([Vec2::ZERO; 2], |it| [it.left, it.right])
    }

    pub fn active(&self) -> Option<sdl::SDL_JoystickID> {
        self.last
    }

    pub fn triggers(&self) -> [f32; 2] {
        self.all.iter().find(|it| Some(it.id) == self.last).map_or([0.0; 2], |it| it.triggers)
    }

    pub fn rumble(&mut self, pulse: Rumble) {
        if let Some(pad) = self.all.iter_mut().find(|it| Some(it.id) == self.last) {
            pad.rumble(pulse);
        }
    }

    /// Everything that happened since the last time.
    pub fn listen(&mut self) -> Vec<News> {
        let mut out = Vec::new();
        let mut event = sdl::SDL_Event::default();
        // SAFETY: SDL fills the event, and its type says which part of it counts.
        while unsafe { sdl::SDL_PollEvent(&mut event) } {
            use sdl::SDL_EventType as E;
            // SAFETY: as above.
            unsafe {
                match E(event.r#type) {
                    E::GAMEPAD_ADDED => self.open(event.gdevice.which),
                    E::GAMEPAD_REMOVED => {
                        let id = event.gdevice.which;
                        let held = self.last == Some(id);
                        if held {
                            self.take(None, &mut out);
                        }
                        if let Some(at) = self.all.iter().position(|it| it.id == id) {
                            sdl::SDL_CloseGamepad(self.all.remove(at).raw);
                        }
                        if held {
                            out.push(News::Gone);
                        }
                    }
                    E::GAMEPAD_BUTTON_DOWN | E::GAMEPAD_BUTTON_UP => {
                        let about = event.gbutton;
                        let Some(make) = self.all.iter().find(|it| it.id == about.which).map(|it| it.make) else { continue };
                        if let Some(it) = button(sdl::SDL_GamepadButton(about.button.into()), make) {
                            self.press(about.which, it, about.down, &mut out);
                        }
                    }
                    E::GAMEPAD_AXIS_MOTION => self.axis(event.gaxis, &mut out),
                    _ => {}
                }
            }
        }
        out
    }

    /// Somebody takes this controller, and lets go of everything on the one before it.
    fn take(&mut self, id: Option<sdl::SDL_JoystickID>, out: &mut Vec<News>) {
        if self.last != id {
            if let Some(old) = self.all.iter_mut().find(|it| Some(it.id) == self.last) {
                old.rumble(Rumble::default());
                out.extend(old.down.drain(..).map(|it| News::Press(it, false)));
            }
            self.last = id;
        }
    }

    fn press(&mut self, id: sdl::SDL_JoystickID, button: Button, down: bool, out: &mut Vec<News>) {
        if down {
            self.take(Some(id), out);
        }
        let Some(pad) = self.all.iter_mut().find(|it| it.id == id) else { return };
        // One that was let go of when he took another controller comes up without anybody hearing it.
        let known = pad.down.contains(&button);
        if known != down {
            if down {
                pad.down.push(button)
            } else {
                pad.down.retain(|it| *it != button)
            }
            out.push(News::Press(button, down));
        }
    }

    fn open(&mut self, id: sdl::SDL_JoystickID) {
        // SAFETY: SDL gave this number, and null comes back when the controller is gone again.
        let raw = unsafe { sdl::SDL_OpenGamepad(id) };
        if raw.is_null() {
            crate::tell::log(&format!("a controller does not open: {}", wrong()));
            return;
        }
        // SAFETY: it is open, and its name is null or a text that ends.
        let (make, name) = unsafe {
            let name = sdl::SDL_GetGamepadName(raw);
            (make(sdl::SDL_GetGamepadType(raw)), if name.is_null() { String::new() } else { CStr::from_ptr(name).to_string_lossy().into_owned() })
        };
        crate::tell::log(&format!("a controller of {}: {name}", make.name()));
        self.all.push(Pad {
            id,
            raw,
            make,
            left: Vec2::ZERO,
            right: Vec2::ZERO,
            triggers: [0.0; 2],
            pulled: [false; 2],
            running: [false; 2],
            down: Vec::new(),
        });
    }

    fn axis(&mut self, about: sdl::SDL_GamepadAxisEvent, out: &mut Vec<News>) {
        use sdl::SDL_GamepadAxis as A;
        let Some(pad) = self.all.iter_mut().find(|it| it.id == about.which) else { return };
        let much = (f32::from(about.value) / 32767.0).max(-1.0);
        match sdl::SDL_GamepadAxis(about.axis.into()) {
            A::LEFTX => pad.left.x = much,
            // SDL counts down.
            A::LEFTY => pad.left.y = -much,
            A::RIGHTX => pad.right.x = much,
            A::RIGHTY => pad.right.y = -much,
            it @ (A::LEFT_TRIGGER | A::RIGHT_TRIGGER) => {
                let side = usize::from(it == A::RIGHT_TRIGGER);
                pad.triggers[side] = much.max(0.0);
                // A trigger held while changing controllers must come up before it can reclaim control.
                let was_pulled = pad.pulled[side];
                pad.pulled[side] = much > if was_pulled { 0.1 } else { 0.2 };
                let takes = pad.pulled[side] && !was_pulled;
                let button = if it == A::LEFT_TRIGGER { Button::LeftTrigger } else { Button::RightTrigger };
                // A little further to go down than to come up, so that it never trembles between the two.
                let was = pad.down.contains(&button);
                let down = much > if was { PULLED - 0.1 } else { PULLED };
                if takes {
                    self.take(Some(about.which), out);
                }
                if down != was && self.last == Some(about.which) {
                    self.press(about.which, button, down, out);
                }
                return;
            }
            _ => return,
        }
        // One that lies on the table with a stick that hangs does not take over.
        if pad.left.length().max(pad.right.length()) > PUSHED {
            self.take(Some(about.which), out);
        }
    }
}

impl Pad {
    fn rumble(&mut self, pulse: Rumble) {
        for (index, channels) in [pulse.motors, pulse.triggers].into_iter().enumerate() {
            let channels = if pulse.millis == 0 { [0.0; 2] } else { channels };
            let [a, b] = channels.map(|v| (v.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16);
            let on = pulse.millis > 0 && (a | b) != 0;
            if on || self.running[index] {
                // SAFETY: this pad is open on the SDL thread. A motor pair can be absent.
                let supported = unsafe {
                    if index == 0 { sdl::SDL_RumbleGamepad(self.raw, a, b, pulse.millis) } else { sdl::SDL_RumbleGamepadTriggers(self.raw, a, b, pulse.millis) }
                };
                self.running[index] = on && supported;
            }
        }
    }
}

impl Drop for Pads {
    fn drop(&mut self) {
        // SAFETY: nobody asks for a controller after this.
        unsafe {
            if let Some(raw) = self.made.take() {
                sdl::SDL_CloseJoystick(raw);
            }
            self.all.drain(..).for_each(|it| sdl::SDL_CloseGamepad(it.raw));
            sdl::SDL_Quit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A controller that SDL makes up is plugged in, used and pulled out, without touching the ones of this computer.
    #[test]
    fn a_controller_comes_while_the_game_runs_and_goes_again() {
        // SAFETY: before anything of SDL runs. Only made up controllers count here.
        unsafe { sdl::SDL_SetHint(sdl::SDL_HINT_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT, c"0x0000/0x0000".as_ptr()) };
        use std::sync::atomic::{AtomicU32, Ordering};
        static LEVELS: AtomicU32 = AtomicU32::new(0);
        unsafe extern "C" fn motors(_: *mut std::ffi::c_void, low: u16, high: u16) -> bool {
            LEVELS.store((u32::from(low) << 16) | u32::from(high), Ordering::Relaxed);
            true
        }
        let mut pads = Pads::new().expect("SDL works without a screen");
        pads.listen();
        let mut about = sdl::SDL_VirtualJoystickDesc { version: size_of::<sdl::SDL_VirtualJoystickDesc>() as u32, ..Default::default() };
        (about.r#type, about.naxes, about.nbuttons) = (sdl::SDL_JOYSTICK_TYPE_GAMEPAD.0 as u16, 6, 15);
        about.Rumble = Some(motors);
        // SAFETY: the description lives through the call, and the controller until it is detached.
        let (id, raw) = unsafe {
            let id = sdl::SDL_AttachVirtualJoystick(&about);
            (id, sdl::SDL_OpenJoystick(id))
        };
        assert!(!raw.is_null(), "{}", wrong());
        assert!(pads.listen().is_empty() && pads.make() == Some(Make::Xbox));
        // SAFETY: it is open.
        let press = |which: i32, down: bool| unsafe { assert!(sdl::SDL_SetJoystickVirtualButton(raw, which, down)) };
        let push = |which: i32, value: i16| unsafe { assert!(sdl::SDL_SetJoystickVirtualAxis(raw, which, value)) };
        // A worn stick that hangs is nobody who plays.
        push(sdl::SDL_GAMEPAD_AXIS_RIGHTX.0, 14000);
        push(sdl::SDL_GAMEPAD_AXIS_RIGHTY.0, 9000);
        assert!(pads.listen().is_empty() && pads.last.is_none() && pads.sticks() == [Vec2::ZERO; 2]);
        push(sdl::SDL_GAMEPAD_AXIS_RIGHTX.0, 0);
        push(sdl::SDL_GAMEPAD_AXIS_RIGHTY.0, 0);
        press(sdl::SDL_GAMEPAD_BUTTON_SOUTH.0, true);
        assert!(matches!(pads.listen()[..], [News::Press(Button::Yes, true)]));
        // Down and up between two pictures is still both of them.
        press(sdl::SDL_GAMEPAD_BUTTON_SOUTH.0, false);
        push(sdl::SDL_GAMEPAD_AXIS_LEFTX.0, 32767);
        push(sdl::SDL_GAMEPAD_AXIS_LEFTY.0, -32768);
        assert!(matches!(pads.listen()[..], [News::Press(Button::Yes, false)]));
        assert_eq!(pads.sticks()[0], Vec2::ONE);
        push(sdl::SDL_GAMEPAD_AXIS_LEFT_TRIGGER.0, -16384);
        assert!(pads.listen().is_empty());
        assert!((pads.triggers()[0] - 0.25).abs() < 0.01);
        push(sdl::SDL_GAMEPAD_AXIS_LEFT_TRIGGER.0, 32767);
        assert!(matches!(pads.listen()[..], [News::Press(Button::LeftTrigger, true)]));
        assert_eq!(pads.triggers(), [1.0, 0.0]);
        pads.rumble(Rumble { motors: [1.0, 0.5], millis: 500, ..Default::default() });
        assert_eq!(LEVELS.load(Ordering::Relaxed), 0xffff_7fff);
        pads.rumble(Rumble { motors: [1.0; 2], millis: 0, ..Default::default() });
        assert_eq!(LEVELS.load(Ordering::Relaxed), 0);
        pads.rumble(Rumble { motors: [1.0, 0.5], millis: 500, ..Default::default() });
        // Somebody takes a second one while he still runs with the first. That one lets go of everything, and does not count again
        // until he uses it.
        // SAFETY: as above.
        let (other, second) = unsafe {
            let id = sdl::SDL_AttachVirtualJoystick(&about);
            (id, sdl::SDL_OpenJoystick(id))
        };
        pads.listen();
        // SAFETY: it is open.
        unsafe { assert!(sdl::SDL_SetJoystickVirtualAxis(second, sdl::SDL_GAMEPAD_AXIS_RIGHT_TRIGGER.0, -13107)) };
        assert!(matches!(pads.listen()[..], [News::Press(Button::LeftTrigger, false)]));
        assert!((pads.triggers()[1] - 0.3).abs() < 0.01);
        push(sdl::SDL_GAMEPAD_AXIS_LEFT_TRIGGER.0, 32500);
        assert!(pads.listen().is_empty() && pads.active() == Some(other));
        // SAFETY: the second joystick is still attached.
        unsafe {
            assert!(sdl::SDL_SetJoystickVirtualAxis(second, sdl::SDL_GAMEPAD_AXIS_RIGHT_TRIGGER.0, -32768));
            assert!(sdl::SDL_SetJoystickVirtualButton(second, sdl::SDL_GAMEPAD_BUTTON_WEST.0, true));
        }
        assert!(matches!(pads.listen()[..], [News::Press(Button::West, true)]));
        assert_eq!(pads.triggers(), [0.0; 2]);
        assert_eq!(LEVELS.load(Ordering::Relaxed), 0, "the old controller stops");
        push(sdl::SDL_GAMEPAD_AXIS_LEFT_TRIGGER.0, -32768);
        assert!(pads.listen().is_empty(), "it was let go of already");
        // Pulled out with a button down, and nothing hangs. The first one is still there.
        // SAFETY: nobody uses it after this.
        unsafe { sdl::SDL_DetachVirtualJoystick(other) };
        assert!(matches!(pads.listen()[..], [News::Press(Button::West, false), News::Gone]));
        assert_eq!(pads.make(), Some(Make::Xbox));
        // SAFETY: it was opened above.
        unsafe { sdl::SDL_CloseJoystick(second) };
        press(sdl::SDL_GAMEPAD_BUTTON_SOUTH.0, true);
        press(sdl::SDL_GAMEPAD_BUTTON_SOUTH.0, false);
        pads.listen();
        // SAFETY: nobody uses it after this.
        unsafe { sdl::SDL_DetachVirtualJoystick(id) };
        assert!(pads.listen().iter().any(|it| matches!(it, News::Gone)) && pads.make().is_none() && pads.sticks() == [Vec2::ZERO; 2]);
        // SAFETY: it was opened above.
        unsafe { sdl::SDL_CloseJoystick(raw) };
    }

    #[test]
    fn the_one_that_says_a_picks_on_every_make() {
        for (make, place) in
            [(Make::Xbox, sdl::SDL_GamepadButton::SOUTH), (Make::PlayStation, sdl::SDL_GamepadButton::SOUTH), (Make::Nintendo, sdl::SDL_GamepadButton::EAST)]
        {
            assert_eq!(button(place, make), Some(Button::Yes));
        }
    }
}
