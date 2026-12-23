use std::ptr;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, HBITMAP, HDC, HGDIOBJ,
    SelectObject,
};

#[derive(Default)]
pub(crate) struct BackBuffer {
    surface: Option<Surface>,
}

impl BackBuffer {
    pub(super) fn prepare(&mut self, target: HDC, width: i32, height: i32) -> Option<HDC> {
        let size = (width, height);
        if let Some(surface) = &self.surface
            && surface.size == size
        {
            return Some(surface.dc);
        }
        self.clear();
        self.surface = Surface::new(target, size);
        self.surface.as_ref().map(|surface| surface.dc)
    }

    pub(crate) fn clear(&mut self) {
        self.surface = None;
    }
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    size: (i32, i32),
}

impl Surface {
    fn new(target: HDC, size: (i32, i32)) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(target);
            if dc.is_null() {
                return None;
            }
            let mut surface = Self {
                dc,
                bitmap: ptr::null_mut(),
                previous: ptr::null_mut(),
                size,
            };
            surface.bitmap = CreateCompatibleBitmap(target, size.0, size.1);
            if surface.bitmap.is_null() {
                return None;
            }
            let previous = SelectObject(dc, surface.bitmap);
            if previous.is_null() || previous as isize == -1 {
                return None;
            }
            surface.previous = previous;
            Some(surface)
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            DeleteDC(self.dc);
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}
