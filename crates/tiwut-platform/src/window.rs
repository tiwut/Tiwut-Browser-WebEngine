use std::ffi::{CStr, CString};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub cmd: bool,
}

impl Modifiers {
    fn from_bits(bits: u32) -> Self {
        Self {
            shift: (bits & 1) != 0,
            ctrl: (bits & 2) != 0,
            alt: (bits & 4) != 0,
            cmd: (bits & 8) != 0,
        }
    }

    pub fn shortcut_mod(self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.cmd
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.ctrl
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CursorKind {
    Default = 0,
    Pointer = 1,
    Text = 2,
    Grab = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCode {
    Backspace,
    Delete,
    Enter,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Space,
    A,
    C,
    F,
    L,
    R,
    T,
    V,
    W,
    X,
    Comma,
    LeftBracket,
    RightBracket,
    Num(u8),
    Unknown(u32),
}

impl KeyCode {
    #[cfg(target_os = "macos")]
    fn from_native(code: u32) -> Self {
        match code {
            0x33 => KeyCode::Backspace,
            0x75 => KeyCode::Delete,
            0x24 | 0x4c => KeyCode::Enter,
            0x30 => KeyCode::Tab,
            0x35 => KeyCode::Escape,
            0x7b => KeyCode::Left,
            0x7c => KeyCode::Right,
            0x7e => KeyCode::Up,
            0x7d => KeyCode::Down,
            0x73 => KeyCode::Home,
            0x77 => KeyCode::End,
            0x74 => KeyCode::PageUp,
            0x79 => KeyCode::PageDown,
            0x31 => KeyCode::Space,
            0x00 => KeyCode::A,
            0x08 => KeyCode::C,
            0x03 => KeyCode::F,
            0x25 => KeyCode::L,
            0x0f => KeyCode::R,
            0x11 => KeyCode::T,
            0x09 => KeyCode::V,
            0x0d => KeyCode::W,
            0x07 => KeyCode::X,
            0x2b => KeyCode::Comma,
            0x21 => KeyCode::LeftBracket,
            0x1e => KeyCode::RightBracket,
            0x12 => KeyCode::Num(1),
            0x13 => KeyCode::Num(2),
            0x14 => KeyCode::Num(3),
            0x15 => KeyCode::Num(4),
            0x17 => KeyCode::Num(5),
            0x16 => KeyCode::Num(6),
            0x1a => KeyCode::Num(7),
            0x1c => KeyCode::Num(8),
            0x19 => KeyCode::Num(9),
            0x1d => KeyCode::Num(0),
            other => KeyCode::Unknown(other),
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn from_native(code: u32) -> Self {
        KeyCode::Unknown(code)
    }
}

#[derive(Debug, Clone)]
pub enum WindowEvent {
    Resize { width: f32, height: f32, scale: f32 },
    MouseMove { x: f32, y: f32, modifiers: Modifiers },
    MouseDown { button: MouseButton, x: f32, y: f32, modifiers: Modifiers },
    MouseUp { button: MouseButton, x: f32, y: f32, modifiers: Modifiers },
    Scroll { x: f32, y: f32, dx: f32, dy: f32, modifiers: Modifiers },
    KeyDown { key: KeyCode, modifiers: Modifiers },
    KeyUp { key: KeyCode, modifiers: Modifiers },
    TextInput(String),
    CloseRequested,
    Wake,
}

#[repr(C)]
struct NativeEvent {
    kind: u32,
    button: u32,
    modifiers: u32,
    key_code: u32,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    scale: f32,
    text: [u8; 64],
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn tiwut_window_create(
        title: *const std::ffi::c_char,
        width: f32,
        height: f32,
        cb_ctx: *mut std::ffi::c_void,
        cb: extern "C" fn(*mut std::ffi::c_void, *const NativeEvent),
    ) -> *mut std::ffi::c_void;
    fn tiwut_window_get_size(
        handle: *mut std::ffi::c_void,
        out_w: *mut f32,
        out_h: *mut f32,
        out_scale: *mut f32,
    );
    fn tiwut_window_present_bgra(
        handle: *mut std::ffi::c_void,
        bgra: *const u8,
        w: u32,
        h: u32,
    );
    fn tiwut_window_set_title(handle: *mut std::ffi::c_void, title: *const std::ffi::c_char);
    fn tiwut_window_set_cursor(handle: *mut std::ffi::c_void, cursor_kind: u32);
    fn tiwut_window_begin_drag(handle: *mut std::ffi::c_void);
    fn tiwut_window_toggle_zoom(handle: *mut std::ffi::c_void);
    fn tiwut_window_poll_events(handle: *mut std::ffi::c_void, wait: i32) -> i32;
    fn tiwut_window_wake();
    fn tiwut_clipboard_set(utf8: *const std::ffi::c_char);
    fn tiwut_clipboard_get() -> *mut std::ffi::c_char;
    fn tiwut_clipboard_free(s: *mut std::ffi::c_char);
    fn tiwut_macos_is_dark_mode() -> i32;
    fn tiwut_platform_decode_image(
        bytes: *const u8,
        len: usize,
        out_w: *mut u32,
        out_h: *mut u32,
    ) -> *mut u8;
    fn tiwut_platform_free_image(rgba: *mut u8);
}

extern "C" fn native_event_trampoline(ctx: *mut std::ffi::c_void, evt: *const NativeEvent) {
    if ctx.is_null() || evt.is_null() {
        return;
    }
    let queue = unsafe { &mut *ctx.cast::<Vec<WindowEvent>>() };
    let e = unsafe { &*evt };
    let mods = Modifiers::from_bits(e.modifiers);
    let btn = match e.button {
        2 => MouseButton::Right,
        3 => MouseButton::Middle,
        _ => MouseButton::Left,
    };
    let mapped = match e.kind {
        1 => WindowEvent::Resize {
            width: e.x,
            height: e.y,
            scale: e.scale.max(1.0),
        },
        2 => WindowEvent::MouseMove {
            x: e.x,
            y: e.y,
            modifiers: mods,
        },
        3 => WindowEvent::MouseDown {
            button: btn,
            x: e.x,
            y: e.y,
            modifiers: mods,
        },
        4 => WindowEvent::MouseUp {
            button: btn,
            x: e.x,
            y: e.y,
            modifiers: mods,
        },
        5 => WindowEvent::Scroll {
            x: e.x,
            y: e.y,
            dx: e.dx,
            dy: e.dy,
            modifiers: mods,
        },
        6 => WindowEvent::KeyDown {
            key: KeyCode::from_native(e.key_code),
            modifiers: mods,
        },
        7 => WindowEvent::KeyUp {
            key: KeyCode::from_native(e.key_code),
            modifiers: mods,
        },
        8 => {
            let end = e.text.iter().position(|&b| b == 0).unwrap_or(e.text.len());
            let s = String::from_utf8_lossy(&e.text[..end]).into_owned();
            WindowEvent::TextInput(s)
        }
        9 => WindowEvent::CloseRequested,
        11 => WindowEvent::Wake,
        _ => return,
    };
    queue.push(mapped);
}

pub struct PlatformWindow {
    handle: *mut std::ffi::c_void,
    events: Box<Vec<WindowEvent>>,
}

impl PlatformWindow {
    pub fn create(title: &str, width: f32, height: f32) -> Self {
        let mut events = Box::new(Vec::<WindowEvent>::with_capacity(64));
        let ctx_ptr: *mut std::ffi::c_void = (&mut *events as *mut Vec<WindowEvent>).cast();
        let c_title = CString::new(title).unwrap_or_else(|_| CString::new("Tiwut").unwrap());

        #[cfg(target_os = "macos")]
        let handle = unsafe {
            tiwut_window_create(
                c_title.as_ptr(),
                width,
                height,
                ctx_ptr,
                native_event_trampoline,
            )
        };

        #[cfg(not(target_os = "macos"))]
        let handle = {
            let _ = (c_title, ctx_ptr, width, height);
            std::ptr::null_mut()
        };

        Self { handle, events }
    }

    pub fn size(&self) -> (f32, f32, f32) {
        #[cfg(target_os = "macos")]
        {
            let (mut w, mut h, mut s) = (1180.0f32, 760.0f32, 2.0f32);
            unsafe { tiwut_window_get_size(self.handle, &mut w, &mut h, &mut s) };
            return (w.max(1.0), h.max(1.0), s.max(1.0));
        }
        #[cfg(not(target_os = "macos"))]
        {
            (1180.0, 760.0, 1.0)
        }
    }

    pub fn present_bgra(&self, bgra: &[u8], width: u32, height: u32) {
        #[cfg(target_os = "macos")]
        unsafe {
            tiwut_window_present_bgra(self.handle, bgra.as_ptr(), width, height);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (bgra, width, height);
    }

    pub fn set_title(&self, title: &str) {
        #[cfg(target_os = "macos")]
        if let Ok(c) = CString::new(title) {
            unsafe { tiwut_window_set_title(self.handle, c.as_ptr()) };
        }
        #[cfg(not(target_os = "macos"))]
        let _ = title;
    }

    pub fn set_cursor(&self, cursor: CursorKind) {
        #[cfg(target_os = "macos")]
        unsafe {
            tiwut_window_set_cursor(self.handle, cursor as u32);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = cursor;
    }

    pub fn begin_window_drag(&self) {
        #[cfg(target_os = "macos")]
        unsafe {
            tiwut_window_begin_drag(self.handle);
        }
    }

    pub fn toggle_zoom(&self) {
        #[cfg(target_os = "macos")]
        unsafe {
            tiwut_window_toggle_zoom(self.handle);
        }
    }

    /// Waits/polls native OS events and returns `(events, should_quit)`.
    pub fn poll_events(&mut self, wait: bool) -> (Vec<WindowEvent>, bool) {
        #[cfg(target_os = "macos")]
        let quit = unsafe { tiwut_window_poll_events(self.handle, if wait { 1 } else { 0 }) } != 0;
        #[cfg(not(target_os = "macos"))]
        let quit = {
            let _ = wait;
            true
        };
        let out = std::mem::take(&mut *self.events);
        (out, quit)
    }

    /// Thread-safe wakeup signal to break out of `poll_events(true)`.
    pub fn wake_ui() {
        #[cfg(target_os = "macos")]
        unsafe {
            tiwut_window_wake();
        }
    }

    pub fn clipboard_set(text: &str) {
        #[cfg(target_os = "macos")]
        if let Ok(c) = CString::new(text) {
            unsafe { tiwut_clipboard_set(c.as_ptr()) };
        }
        #[cfg(not(target_os = "macos"))]
        let _ = text;
    }

    pub fn clipboard_get() -> Option<String> {
        #[cfg(target_os = "macos")]
        unsafe {
            let ptr = tiwut_clipboard_get();
            if ptr.is_null() {
                return None;
            }
            let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
            tiwut_clipboard_free(ptr);
            return Some(s);
        }
        #[cfg(not(target_os = "macos"))]
        None
    }

    pub fn system_prefers_dark() -> bool {
        #[cfg(target_os = "macos")]
        {
            unsafe { tiwut_macos_is_dark_mode() != 0 }
        }
        #[cfg(not(target_os = "macos"))]
        {
            true
        }
    }
}

#[cfg(target_os = "macos")]
pub fn decode_macos_image(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if bytes.is_empty() {
        return None;
    }
    let (mut w, mut h) = (0u32, 0u32);
    let ptr = unsafe { tiwut_platform_decode_image(bytes.as_ptr(), bytes.len(), &mut w, &mut h) };
    if ptr.is_null() || w == 0 || h == 0 {
        return None;
    }
    let len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    let mut out = vec![0u8; len];
    unsafe {
        std::ptr::copy_nonoverlapping(ptr, out.as_mut_ptr(), len);
        tiwut_platform_free_image(ptr);
    }
    Some((w, h, out))
}
