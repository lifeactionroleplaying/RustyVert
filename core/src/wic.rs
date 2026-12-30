//! HEIC, AVIF und RAW über die Codecs von Windows.

use image::{DynamicImage, RgbaImage};
use std::path::Path;
use windows::core::HSTRING;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

pub fn load(path: &Path) -> crate::Result<DynamicImage> {
    let path = std::path::absolute(path)?;
    // SAFETY: reine COM-Aufrufe; der Puffer ist genau w*h*4 Bytes groß.
    unsafe {
        // Schlägt fehl, wenn der Thread schon anders initialisiert ist; das ist in Ordnung.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = factory.CreateDecoderFromFilename(
            &HSTRING::from(path.as_os_str()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let (mut w, mut h) = (0, 0);
        converter.GetSize(&mut w, &mut h)?;
        let bytes = (w as u64) * (h as u64) * 4;
        if bytes > 1 << 30 {
            return Err(crate::Error::Unsupported);
        }
        let mut buf = vec![0u8; bytes as usize];
        converter.CopyPixels(std::ptr::null(), w * 4, &mut buf)?;
        RgbaImage::from_raw(w, h, buf).map(DynamicImage::ImageRgba8).ok_or(crate::Error::Unsupported)
    }
}
