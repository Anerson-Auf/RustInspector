use super::{Cx, Inspector};
use gpui_kit::RenderImage;
use std::{
    collections::{HashMap, HashSet},
    ptr::null_mut,
    sync::Arc,
};
use windows_sys::Win32::{
    Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GdiFlush, SelectObject,
    },
    Storage::FileSystem::GetDriveTypeW,
    UI::WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx, PrivateExtractIconsW},
};

const SIDE: i32 = 32;
const CACHE_LIMIT: usize = 256;
type Picture = Arc<RenderImage>;

pub struct Icons {
    cache: HashMap<String, (Option<Picture>, u64)>,
    pending: HashSet<String>,
    requests: async_channel::Sender<String>,
    tick: u64,
}

impl Icons {
    pub fn new(cx: &mut Cx) -> Self {
        let (requests, rx) = async_channel::bounded::<String>(64);
        cx.spawn(async move |weak, cx| {
            while let Ok(path) = rx.recv().await {
                let mut batch = vec![path];
                while batch.len() < 12
                    && let Ok(next) = rx.try_recv()
                {
                    batch.push(next)
                }
                let images = cx
                    .background_executor()
                    .spawn(async move {
                        batch
                            .into_iter()
                            .map(|path| {
                                let image = extract(&path);
                                (path, image)
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                if weak
                    .update(cx, |s: &mut Inspector, cx| {
                        for (path, image) in images {
                            s.icons.pending.remove(&path);
                            if let Some(old) = s.icons.insert(path, image) {
                                cx.drop_image(old, None)
                            }
                        }
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            cache: HashMap::new(),
            pending: HashSet::new(),
            requests,
            tick: 0,
        }
    }

    fn insert(&mut self, path: String, image: Option<Picture>) -> Option<Picture> {
        self.tick += 1;
        self.cache.insert(path, (image, self.tick));
        if self.cache.len() <= CACHE_LIMIT {
            return None;
        }
        let oldest = self.cache.iter().min_by_key(|(_, (_, at))| *at)?.0.clone();
        self.cache.remove(&oldest)?.0
    }

    pub fn get(&mut self, path: &str) -> Option<Picture> {
        if path.is_empty() {
            return None;
        }
        if let Some((image, at)) = self.cache.get_mut(path) {
            self.tick += 1;
            *at = self.tick;
            return image.clone();
        }
        if !self.pending.contains(path) && self.requests.try_send(path.to_owned()).is_ok() {
            self.pending.insert(path.to_owned());
        }
        None
    }
    pub fn cached(&self, path: &str) -> Option<Picture> {
        self.cache.get(path)?.0.clone()
    }
    #[cfg(feature = "preview")]
    pub fn prime(&mut self, path: &str) {
        if !self.cache.contains_key(path) {
            self.insert(path.to_owned(), extract(path));
        }
    }
}

fn local_exe(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 6
        && b[0].is_ascii_alphabetic()
        && b[1..3] == *b":\\"
        && b[b.len() - 4..].eq_ignore_ascii_case(b".exe")
        && !b.contains(&0)
        && !b[2..].contains(&b':')
}

fn extract(path: &str) -> Option<Picture> {
    if !local_exe(path) {
        return None;
    }
    let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
    let mut icon = null_mut();
    let mut bits = null_mut();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIDE,
            biHeight: -SIDE,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    // Draw twice to recover alpha for both mask-based and modern icons.
    let mut pixels = vec![0u8; (SIDE * SIDE * 4) as usize];
    unsafe {
        let drive = [wide[0], 58, 92, 0];
        if GetDriveTypeW(drive.as_ptr()) != 3 {
            return None;
        }
        if PrivateExtractIconsW(wide.as_ptr(), 0, SIDE, SIDE, &mut icon, null_mut(), 1, 0) != 1
            || icon.is_null()
        {
            return None;
        }
        let dc = CreateCompatibleDC(null_mut());
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let mut ok = false;
        if !dc.is_null() && !bitmap.is_null() && !bits.is_null() {
            let previous = SelectObject(dc, bitmap);
            if !previous.is_null() {
                let len = pixels.len();
                let draw = |fill: u8| {
                    std::ptr::write_bytes(bits.cast::<u8>(), fill, len);
                    DrawIconEx(dc, 0, 0, icon, SIDE, SIDE, 0, null_mut(), DI_NORMAL) != 0
                        && GdiFlush() != 0
                };
                if draw(0) {
                    std::ptr::copy_nonoverlapping(
                        bits.cast::<u8>(),
                        pixels.as_mut_ptr(),
                        pixels.len(),
                    );
                    if draw(255) {
                        let white = std::slice::from_raw_parts(bits.cast::<u8>(), pixels.len());
                        for (pixel, light) in pixels
                            .as_chunks_mut::<4>()
                            .0
                            .iter_mut()
                            .zip(white.as_chunks::<4>().0)
                        {
                            let a = 255 - light[1].saturating_sub(pixel[1]);
                            pixel[3] = a;
                            if a > 0 && a < 255 {
                                for v in &mut pixel[..3] {
                                    *v = ((*v as u16 * 255) / a as u16).min(255) as u8
                                }
                            }
                        }
                        ok = true;
                    }
                }
                SelectObject(dc, previous);
            }
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !dc.is_null() {
            DeleteDC(dc);
        }
        DestroyIcon(icon);
        if !ok {
            return None;
        }
    }
    let img = image::RgbaImage::from_raw(SIDE as u32, SIDE as u32, pixels)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(img)])))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_icon_sources() {
        for p in [
            r"\\host\share\x.exe",
            r"C:\a.exe:other.exe",
            "cmd.exe",
            r"C:\cmd.bat",
            "",
        ] {
            assert!(!local_exe(p))
        }
        assert!(local_exe(r"C:\Program Files\Opera.EXE"));
    }
    #[test]
    fn read_windows_icon() {
        let path = format!(r"{}\explorer.exe", std::env::var("WINDIR").unwrap());
        let icon = extract(&path).unwrap();
        let data = icon.as_bytes(0).unwrap();
        assert_eq!(data.len(), 4096);
        assert!(data.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
    }
}
