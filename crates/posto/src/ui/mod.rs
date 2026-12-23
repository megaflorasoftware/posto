//! Small controls shared by every screen.

mod glide;
mod header;
mod icon_button;
mod notice;
mod palette;
mod split;
mod sticky;
mod thumbnail;

#[cfg(test)]
pub use glide::GLIDE;
pub use glide::{Glide, Slide};
pub use header::{header, header_title};
pub use icon_button::{icon_button, icon_toggle, plain_button, strip_button, ICON};
pub use notice::notify_error;
pub use palette::{DrawLeading, Palette};
pub use split::{divider, drag_layer, Split};
pub use sticky::sticky;
pub use thumbnail::{preview_image, ImagePreview, Thumbnail};
