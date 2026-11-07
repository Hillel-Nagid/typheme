//! The Typheme mark, in the menu bar and on the native window.

use std::io::Cursor;

use rune::Pixels;

const PNG: &[u8] = include_bytes!("../assets/typheme-32.png");

pub fn mark() -> Pixels {
    let (width, height, rgba) = decode();
    let pixels = Pixels::new();
    pixels.set(width, height, rgba);
    pixels
}

pub fn install(handle: &rune::WindowHandle) {
    let (width, height, rgba) = decode();
    let _ = handle.with_raw_handle(|window| apply(window.as_raw(), width, height, &rgba));
}

fn decode() -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(Cursor::new(PNG));
    let mut reader = decoder.read_info().expect("typheme icon");
    let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let info = reader.next_frame(&mut buf).expect("typheme icon frame");
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks(3)
            .flat_map(|px| [px[0], px[1], px[2], 255])
            .collect(),
        _ => buf
            .iter()
            .copied()
            .flat_map(|px| [px, px, px, 255])
            .collect(),
    };
    (info.width, info.height, rgba)
}

fn apply(raw: winit::raw_window_handle::RawWindowHandle, width: u32, height: u32, rgba: &[u8]) {
    match raw {
        #[cfg(not(windows))]
        winit::raw_window_handle::RawWindowHandle::Xlib(handle) => {
            set_x11(handle, width, height, rgba);
        }
        #[cfg(windows)]
        winit::raw_window_handle::RawWindowHandle::Win32(handle) => {
            set_win32(handle, width, height, rgba);
        }
        _ => {}
    }
}

#[cfg(not(windows))]
#[cfg(not(windows))]
fn set_x11(
    handle: winit::raw_window_handle::XlibWindowHandle,
    width: u32,
    height: u32,
    rgba: &[u8],
) {
    let mut data = Vec::with_capacity(2 + rgba.len() / 4);
    data.push(width);
    data.push(height);
    let mut index = 0;
    while index + 4 <= rgba.len() {
        let px = &rgba[index..index + 4];
        let argb = (u32::from(px[3]) << 24)
            | (u32::from(px[0]) << 16)
            | (u32::from(px[1]) << 8)
            | u32::from(px[2]);
        data.push(argb);
        index += 4;
    }
    unsafe {
        let display = XOpenDisplay(std::ptr::null());
        if display.is_null() {
            return;
        }
        let net = XInternAtom(display, c"_NET_WM_ICON".as_ptr().cast(), 0);
        let cardinal = XInternAtom(display, c"CARDINAL".as_ptr().cast(), 0);
        XChangeProperty(
            display,
            handle.window,
            net,
            cardinal,
            32,
            0,
            data.as_ptr().cast(),
            data.len() as i32,
        );
        XFlush(display);
        XCloseDisplay(display);
    }
}

#[cfg(windows)]
fn set_win32(
    handle: winit::raw_window_handle::Win32WindowHandle,
    width: u32,
    height: u32,
    rgba: &[u8],
) {
    unsafe {
        let hwnd = handle.hwnd.get() as isize;
        if let Some(icon) = hicon(width, height, rgba) {
            SendMessageW(hwnd, 0x0080, 1, icon);
            SendMessageW(hwnd, 0x0080, 0, icon);
        }
    }
}

#[cfg(windows)]
unsafe fn hicon(width: u32, height: u32, rgba: &[u8]) -> Option<isize> {
    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_pels: i32,
        y_pels: i32,
        clr_used: u32,
        clr_important: u32,
    }
    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
    }
    #[repr(C)]
    struct IconInfo {
        icon: i32,
        x_hotspot: u32,
        y_hotspot: u32,
        mask: isize,
        color: isize,
    }
    unsafe extern "system" {
        fn CreateDIBSection(
            hdc: isize,
            bmi: *const BitmapInfo,
            usage: u32,
            bits: *mut *mut u8,
            section: isize,
            offset: u32,
        ) -> isize;
        fn CreateBitmap(
            width: i32,
            height: i32,
            planes: u32,
            bits: u32,
            bits_ptr: *const u8,
        ) -> isize;
        fn CreateIconIndirect(info: *const IconInfo) -> isize;
        fn DeleteObject(object: isize) -> i32;
    }
    let info = BitmapInfo {
        header: BitmapInfoHeader {
            size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            width: width as i32,
            height: -(height as i32),
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_pels: 0,
            y_pels: 0,
            clr_used: 0,
            clr_important: 0,
        },
    };
    let mut bits = std::ptr::null_mut();
    let color = CreateDIBSection(0, &info, 0, &mut bits, 0, 0);
    if color == 0 || bits.is_null() {
        return None;
    }
    let count = (width as usize) * (height as usize);
    for index in 0..count {
        let px = &rgba[index * 4..index * 4 + 4];
        let pixel = bits.add(index * 4);
        *pixel = px[2];
        *pixel.add(1) = px[1];
        *pixel.add(2) = px[0];
        *pixel.add(3) = px[3];
    }
    let mask = CreateBitmap(width as i32, height as i32, 1, 1, std::ptr::null());
    let icon = CreateIconIndirect(&IconInfo {
        icon: 1,
        x_hotspot: 0,
        y_hotspot: 0,
        mask,
        color,
    });
    DeleteObject(color);
    DeleteObject(mask);
    (icon != 0).then_some(icon)
}

#[cfg(windows)]
unsafe extern "system" {
    fn SendMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
}

#[cfg(not(windows))]
#[link(name = "X11")]
unsafe extern "C" {
    fn XOpenDisplay(name: *const u8) -> *mut std::ffi::c_void;
    fn XCloseDisplay(display: *mut std::ffi::c_void) -> i32;
    fn XInternAtom(display: *mut std::ffi::c_void, name: *const u8, only_if_exists: i32) -> u64;
    fn XChangeProperty(
        display: *mut std::ffi::c_void,
        window: u64,
        property: u64,
        kind: u64,
        format: i32,
        mode: i32,
        data: *const u8,
        nelements: i32,
    ) -> i32;
    fn XFlush(display: *mut std::ffi::c_void) -> i32;
}
