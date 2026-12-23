//! Images for the Markdown view.
//!
//! GPUI's own image element decides its size during layout and does not share
//! it. Badges sit inside a line of text, so the line breaker has to know how
//! large an image is before it can place it. This loader decodes the same
//! formats and reports the natural size along with the pixels.

use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use bromine_core::ImageLocation;
use futures::AsyncReadExt;
use gpui::{App, Asset, RenderImage, Window, http_client::HttpClient};
use image::{AnimationDecoder, Frame, ImageFormat, RgbaImage};
use resvg::{tiny_skia, usvg};

/// SVGs are drawn at this many pixels per point so they stay sharp on Retina.
const SVG_SCALE: f32 = 2.0;

/// The largest side an SVG is rasterized to, whatever size it asks for.
const SVG_MAX_SIDE: f32 = 4096.0;

/// What to load. It is also the cache key, so equal requests share one image.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ImageRequest {
    File(Arc<Path>),
    Url(Arc<str>),
    /// A drawing compiled into the app.
    Svg(Arc<str>),
}

impl ImageRequest {
    pub fn new(location: &ImageLocation) -> Option<Self> {
        match location {
            ImageLocation::Local(path) => Some(Self::File(path.as_path().into())),
            ImageLocation::Remote(url) => Some(Self::Url(url.as_str().into())),
            ImageLocation::Unresolved(_) => None,
        }
    }
}

/// A decoded image and the size it asks to be shown at.
#[derive(Debug, Clone)]
pub(crate) struct LoadedImage {
    pub data: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    /// The length of one loop, for an animation.
    pub duration: Duration,
}

impl LoadedImage {
    /// The frame to show, and how long until the next one.
    pub fn frame_at(&self, elapsed: Duration) -> (usize, Option<Duration>) {
        if self.data.frame_count() < 2 || self.duration.is_zero() {
            return (0, None);
        }
        let mut position =
            Duration::from_nanos((elapsed.as_nanos() % self.duration.as_nanos()) as u64);
        for index in 0..self.data.frame_count() {
            let delay = frame_delay(self.data.delay(index).into());
            if position < delay {
                return (index, Some(delay - position));
            }
            position -= delay;
        }
        (0, Some(self.duration))
    }
}

/// Browsers slow down frames that ask to be shown for almost no time.
fn frame_delay(delay: Duration) -> Duration {
    if delay <= Duration::from_millis(10) {
        Duration::from_millis(100)
    } else {
        delay
    }
}

#[derive(Debug, Clone)]
pub(crate) enum ImageState {
    Loading,
    Failed,
    Ready(LoadedImage),
}

/// Look an image up, starting to load it if this is the first request. The
/// current view is redrawn once it arrives.
pub(crate) fn image_state(
    request: Option<&ImageRequest>,
    window: &mut Window,
    cx: &mut App,
) -> ImageState {
    let Some(request) = request else {
        return ImageState::Failed;
    };
    match window.use_asset::<Loader>(request, cx) {
        None => ImageState::Loading,
        Some(None) => ImageState::Failed,
        Some(Some(image)) => ImageState::Ready(image),
    }
}

enum Loader {}

impl Asset for Loader {
    type Source = ImageRequest;
    type Output = Option<LoadedImage>;

    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let client = cx.http_client();
        async move {
            let bytes = match source {
                ImageRequest::File(path) => std::fs::read(path).ok()?,
                ImageRequest::Url(url) => fetch(client, &url).await?,
                ImageRequest::Svg(source) => source.as_bytes().to_vec(),
            };
            decode_bitmap(&bytes).or_else(|| decode_svg(&bytes))
        }
    }
}

async fn fetch(client: Arc<dyn HttpClient>, url: &str) -> Option<Vec<u8>> {
    let mut response = client.get(url, ().into(), true).await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut bytes = Vec::new();
    response.body_mut().read_to_end(&mut bytes).await.ok()?;
    Some(bytes)
}

fn decode_bitmap(bytes: &[u8]) -> Option<LoadedImage> {
    let format = image::guess_format(bytes).ok()?;
    let reader = std::io::Cursor::new(bytes);
    let mut frames = match format {
        ImageFormat::Gif => image::codecs::gif::GifDecoder::new(reader)
            .ok()?
            .into_frames()
            // A truncated animation still has the frames before the damage.
            .map_while(Result::ok)
            .collect(),
        ImageFormat::WebP => {
            let decoder = image::codecs::webp::WebPDecoder::new(reader).ok()?;
            if decoder.has_animation() {
                decoder.into_frames().map_while(Result::ok).collect()
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    };
    if frames.is_empty() {
        let bitmap = image::load_from_memory_with_format(bytes, format).ok()?;
        frames.push(Frame::new(bitmap.into_rgba8()));
    }

    let mut duration = Duration::ZERO;
    for frame in &mut frames {
        duration += frame_delay(frame.delay().into());
        // GPUI uploads BGRA.
        for pixel in frame.buffer_mut().as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
    let (width, height) = frames.first()?.buffer().dimensions();
    Some(LoadedImage {
        data: Arc::new(RenderImage::new(frames)),
        width: width as f32,
        height: height as f32,
        duration,
    })
}

fn decode_svg(bytes: &[u8]) -> Option<LoadedImage> {
    static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut fonts = usvg::fontdb::Database::new();
        fonts.load_system_fonts();
        // macOS has no family by the generic names badges end their list with.
        fonts.set_sans_serif_family("Helvetica");
        fonts.set_monospace_family("Menlo");
        Arc::new(fonts)
    });
    let options = usvg::Options {
        fontdb: FONTS.clone(),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(bytes, &options).ok()?;
    let size = tree.size();
    let longest = size.width().max(size.height());
    let scale = SVG_SCALE.min(SVG_MAX_SIDE / longest);
    let width = (size.width() * scale).ceil().max(1.0) as u32;
    let height = (size.height() * scale).ceil().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    // The renderer multiplies colour by opacity; GPUI wants them separate.
    let mut pixels = Vec::with_capacity(pixmap.pixels().len() * 4);
    for pixel in pixmap.pixels() {
        let color = pixel.demultiply();
        pixels.extend([color.blue(), color.green(), color.red(), color.alpha()]);
    }
    let buffer = RgbaImage::from_raw(width, height, pixels)?;
    Some(LoadedImage {
        data: Arc::new(RenderImage::new(vec![Frame::new(buffer)])),
        width: size.width(),
        height: size.height(),
        duration: Duration::ZERO,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn local_and_remote_locations_become_requests() {
        let local = ImageLocation::Local(PathBuf::from("/tmp/diagram.png"));
        assert_eq!(
            ImageRequest::new(&local),
            Some(ImageRequest::File(Path::new("/tmp/diagram.png").into()))
        );
        let remote = ImageLocation::Remote("https://example.com/badge.png".into());
        assert_eq!(
            ImageRequest::new(&remote),
            Some(ImageRequest::Url("https://example.com/badge.png".into()))
        );
        assert!(ImageRequest::new(&ImageLocation::Unresolved("data:x".into())).is_none());
    }

    #[test]
    fn an_svg_reports_its_own_size_not_its_pixel_size() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">
            <rect width="40" height="20" fill="#ff0000"/></svg>"##;
        let image = decode_svg(svg).expect("the drawing decodes");
        assert_eq!((image.width, image.height), (40.0, 20.0));
        assert_eq!(i32::from(image.data.size(0).width), 80);
        // Red, in the BGRA order the GPU upload expects.
        assert_eq!(&image.data.as_bytes(0).unwrap()[..4], [0, 0, 255, 255]);
    }

    #[test]
    fn an_animation_shows_each_frame_for_its_own_delay() {
        let frame = |delay| {
            Frame::from_parts(
                RgbaImage::new(1, 1),
                0,
                0,
                image::Delay::from_saturating_duration(Duration::from_millis(delay)),
            )
        };
        let image = LoadedImage {
            data: Arc::new(RenderImage::new(vec![frame(50), frame(200)])),
            width: 1.0,
            height: 1.0,
            duration: Duration::from_millis(250),
        };
        let at = |ms| image.frame_at(Duration::from_millis(ms));
        assert_eq!(at(20), (0, Some(Duration::from_millis(30))));
        assert_eq!(at(60).0, 1);
        assert_eq!(at(260).0, 0);
    }
}
