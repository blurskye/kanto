//! Optional raster projection. Decoder resource exhaustion never rejects storage.
pub(super) mod video;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use image::ImageDecoder;
use std::{
    fs::File,
    io::{self, BufReader, Cursor, Read, Seek, SeekFrom},
    os::unix::fs::FileExt,
    sync::Arc,
};

pub(super) const MAX_INPUT_BYTES: u64 = 512 * 1024 * 1024;

pub(super) async fn render(file: Arc<File>, edge: u32) -> Option<String> {
    static DECODERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let permit = DECODERS.acquire().await.ok()?;
    // The owned permit stays inside the worker even if its requesting view leaves.
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        raster(file, edge)
    })
    .await
    .ok()
    .flatten()
}
fn raster(file: Arc<File>, edge: u32) -> Option<String> {
    // Some codecs buffer encoded input before accepting allocation limits.
    // Omit only this optional projection if its decoder budget is exhausted.
    if file.metadata().ok()?.len() > MAX_INPUT_BYTES {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    let mut reader = image::ImageReader::new(BufReader::new(Positioned { file, offset: 0 }))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().ok()?;
    limits.reserve(decoder.total_bytes()).ok()?;
    decoder.set_limits(limits).ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut image = image::DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let budget = if edge > 256 {
        kanto_contracts::attachments::ATTACHMENT_EXPANDED_PREVIEW_BYTES
    } else {
        kanto_contracts::attachments::ATTACHMENT_PREVIEW_BYTES
    };
    let mut edge = edge.clamp(256, 2048);
    loop {
        let projection = image::DynamicImage::ImageRgba8(
            image
                .thumbnail(edge.min(image.width()), edge.min(image.height()))
                .to_rgba8(),
        );
        let mut png = Cursor::new(Vec::new());
        projection
            .write_to(&mut png, image::ImageFormat::Png)
            .ok()?;
        let encoded = STANDARD.encode(png.into_inner());
        if encoded.len() <= budget {
            return Some(encoded);
        }
        if edge == 256 {
            return None;
        }
        edge = (edge / 2).max(256);
    }
}
// Cloned file descriptors share their cursor. Positional reads keep simultaneous
// decoders and ordinary chunk reads independent on the verified disk cache.
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn raster_is_small_real_and_independent_of_shared_descriptor_position() {
        let root = std::env::temp_dir().join(format!("kanto-preview-{}", uuid::Uuid::new_v4()));
        let mut file = super::super::blob_store::files::temporary(&root).unwrap();
        let image = image::RgbaImage::from_fn(600, 400, |x, y| {
            image::Rgba([(x % 255) as u8, (y % 255) as u8, 90, 255])
        });
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut file, image::ImageFormat::Png)
            .unwrap();
        let position = file.stream_position().unwrap();
        let file = Arc::new(file);
        let (a, b) = tokio::join!(render(file.clone(), 256), render(file.clone(), 256));
        assert_eq!(a, b);
        let encoded = a.unwrap();
        assert!(encoded.len() < kanto_contracts::attachments::ATTACHMENT_PREVIEW_BYTES);
        let decoded = image::load_from_memory(&STANDARD.decode(encoded).unwrap()).unwrap();
        assert_eq!(decoded.width(), 256);
        assert!(decoded.height() <= 256);
        assert_eq!(
            file.try_clone().unwrap().stream_position().unwrap(),
            position
        );
        let expanded = render(file.clone(), 2048).await.unwrap();
        let decoded = image::load_from_memory(&STANDARD.decode(expanded).unwrap()).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (600, 400));
        let empty = super::super::blob_store::files::temporary(&root).unwrap();
        assert!(render(Arc::new(empty), 256).await.is_none());
        let oversized_projection = super::super::blob_store::files::temporary(&root).unwrap();
        oversized_projection.set_len(512 * 1024 * 1024 + 1).unwrap();
        assert!(render(Arc::new(oversized_projection), 2048).await.is_none());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        drop(file);
        std::fs::remove_dir(root).unwrap();
    }
}
struct Positioned {
    file: Arc<File>,
    offset: u64,
}
impl Read for Positioned {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read_at(bytes, self.offset)?;
        self.offset += n as u64;
        Ok(n)
    }
}
impl Seek for Positioned {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.offset = match from {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::Current(delta) => self.offset.checked_add_signed(delta),
            SeekFrom::End(delta) => self.file.metadata()?.len().checked_add_signed(delta),
        }
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid image offset"))?;
        Ok(self.offset)
    }
}
