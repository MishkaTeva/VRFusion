//! Isolated Windows XInput dynamic loading and gamepad polling.

#[repr(C)]
#[derive(Default)]
struct XInputGamepad {
    w_buttons: u16,
    b_left_trigger: u8,
    b_right_trigger: u8,
    s_thumb_lx: i16,
    s_thumb_ly: i16,
    s_thumb_rx: i16,
    s_thumb_ry: i16,
}

#[repr(C)]
#[derive(Default)]
struct XInputState {
    dw_packet_number: u32,
    gamepad: XInputGamepad,
}

extern "system" {
    fn LoadLibraryExA(lp_lib_file_name: *const u8, h_file: isize, flags: u32) -> isize;
    fn FreeLibrary(h_module: *mut std::ffi::c_void) -> i32;
    fn GetProcAddress(h_module: isize, lp_proc_name: *const u8) -> *const std::ffi::c_void;
}

type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

fn get_xinput_fn() -> Option<XInputGetStateFn> {
    static FN_CACHE: std::sync::OnceLock<Option<XInputGetStateFn>> = std::sync::OnceLock::new();
    *FN_CACHE.get_or_init(|| unsafe {
        for dll in [b"xinput1_4.dll\0".as_ptr(), b"xinput9_1_0.dll\0".as_ptr()] {
            const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x00000800;
            let h = LoadLibraryExA(dll, 0, LOAD_LIBRARY_SEARCH_SYSTEM32);
            if h != 0 {
                let p = GetProcAddress(h, b"XInputGetState\0".as_ptr());
                if !p.is_null() {
                    // Retain the successful loaded module for the process lifetime:
                    // the cached function pointer must never outlive its module.
                    return Some(std::mem::transmute::<*const std::ffi::c_void, XInputGetStateFn>(p));
                }
                let _ = FreeLibrary(h as *mut std::ffi::c_void);
            }
        }
        None
    })
}

fn normalize_thumb(v: i16) -> f32 { (v as f32 / 32767.0).clamp(-1.0,1.0) }

pub(super) fn poll_local_xinput(req_slot: i32) -> (i32, u32, [f32; 6]) {
    let Some(xinput_get_state) = get_xinput_fn() else {
        return (-1, 0, [0.0; 6]);
    };
    let one = [req_slot.max(0) as u32];
    let all = [0u32, 1, 2, 3];
    let slots: &[u32] = if (0..=3).contains(&req_slot) { &one } else { &all };
    for &s in slots {
        let mut xs = XInputState::default();
        let res = unsafe { xinput_get_state(s, &mut xs) };
        if res == 0 {
            let b = xs.gamepad.w_buttons;
            let mut mask = 0u32;
            if (b & 0x1000) != 0 { mask |= 1 << 0; } // A
            if (b & 0x2000) != 0 { mask |= 1 << 1; } // B
            if (b & 0x4000) != 0 { mask |= 1 << 2; } // X
            if (b & 0x8000) != 0 { mask |= 1 << 3; } // Y
            if (b & 0x0100) != 0 { mask |= 1 << 4; } // LB
            if (b & 0x0200) != 0 { mask |= 1 << 5; } // RB
            if (b & 0x0020) != 0 { mask |= 1 << 6; } // Back
            if (b & 0x0010) != 0 { mask |= 1 << 7; } // Start
            if (b & 0x0040) != 0 { mask |= 1 << 8; } // L3
            if (b & 0x0080) != 0 { mask |= 1 << 9; } // R3
            if (b & 0x0001) != 0 { mask |= 1 << 10; } // D-Up
            if (b & 0x0002) != 0 { mask |= 1 << 11; } // D-Down
            if (b & 0x0004) != 0 { mask |= 1 << 12; } // D-Left
            if (b & 0x0008) != 0 { mask |= 1 << 13; } // D-Right
            if xs.gamepad.b_left_trigger > 120 { mask |= 1 << 14; } // LT
            if xs.gamepad.b_right_trigger > 120 { mask |= 1 << 15; } // RT
            let axes = [
                normalize_thumb(xs.gamepad.s_thumb_lx),
                normalize_thumb(xs.gamepad.s_thumb_ly),
                normalize_thumb(xs.gamepad.s_thumb_rx),
                normalize_thumb(xs.gamepad.s_thumb_ry),
                xs.gamepad.b_left_trigger as f32 / 255.0,
                xs.gamepad.b_right_trigger as f32 / 255.0,
            ];
            return (s as i32, mask, axes);
        }
    }
    (-1, 0, [0.0; 6])
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thumb_axis_always_unit_interval() {
        assert_eq!(normalize_thumb(i16::MIN),-1.0);
        assert_eq!(normalize_thumb(i16::MAX),1.0);
        assert_eq!(normalize_thumb(0),0.0);
        assert!((-1.0..=1.0).contains(&normalize_thumb(-12345)));
    }
}
